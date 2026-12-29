//! One independent list/watch stream per resource. Keep summaries, not Pod specs.
use std::{collections::BTreeMap, fmt::Debug, time::Duration};

use futures::StreamExt;
use kube::{Api, Resource, ResourceExt};
use kube_runtime::watcher::{self, Event};
use serde::de::DeserializeOwned;
use tokio::{sync::broadcast, time::Instant};

use super::{Update, Worker};
use crate::{kube_client::*, ui::state::NavTab};

#[derive(Clone, Copy)]
pub(super) enum Refresh {
    Manual,
    Mutation,
}

#[derive(Default, Clone)]
pub(super) struct AlertInputs {
    pub pods: Vec<pods::PodSummary>,
    pub nodes: Vec<nodes::NodeSummary>,
    pub deployments: Vec<deployments::DeploymentSummary>,
}

pub(super) type Inputs = std::sync::Arc<std::sync::Mutex<AlertInputs>>;

pub(super) fn start(
    refresh: &broadcast::Sender<Refresh>,
    period: Duration,
    worker: &Worker,
    tasks: &mut tokio::task::JoinSet<()>,
) -> Inputs {
    let client = worker.backend.kube.client();
    let alerting = worker.backend.config.alerting.enabled;
    let channels = || (refresh.subscribe(), worker.updates.clone());
    let inputs = Inputs::default();
    macro_rules! watch {
        ($tab:ident, $convert:path, $variant:ident $(, $field:ident)?) => {{
            $(let $field = inputs.clone();)?
            tasks.spawn(run(Api::all(client.clone()), NavTab::$tab, channels(), period,
                $convert, |row, elapsed| row.age_secs += elapsed,
                move |rows| {
                    $(if alerting {
                        $field.lock().expect("alert inputs").$field = rows.clone();
                    })?
                    Update::$variant(rows)
                }));
        }};
    }
    watch!(Nodes, nodes::node_to_summary, Nodes, nodes);
    watch!(Pods, pods::pod_to_summary, Pods, pods);
    watch!(
        Deployments,
        deployments::deployment_to_summary,
        Deployments,
        deployments
    );
    watch!(Namespaces, namespaces::namespace_to_summary, Namespaces);
    watch!(Services, services::service_to_summary, Services);
    watch!(ConfigMaps, resources::config_map_to_summary, ConfigMaps);
    watch!(Secrets, resources::secret_to_summary, Secrets);
    watch!(
        StatefulSets,
        resources::stateful_set_to_summary,
        StatefulSets
    );
    watch!(DaemonSets, resources::daemon_set_to_summary, DaemonSets);
    watch!(Jobs, resources::job_to_summary, Jobs);
    watch!(CronJobs, resources::cron_job_to_summary, CronJobs);
    watch!(Ingresses, networking::ingress_to_summary, Ingresses);
    watch!(
        NetworkPolicies,
        networkpolicies::network_policy_to_summary,
        NetworkPolicies
    );
    watch!(Volumes, volumes::pv_to_summary, PersistentVolumes);
    watch!(Volumes, volumes::pvc_to_summary, Claims);
    tasks.spawn(run(
        Api::all(client.clone()),
        NavTab::Events,
        channels(),
        period,
        events::event_to_summary,
        |row, elapsed| row.age_secs += elapsed,
        |mut rows| {
            events::sort_events(&mut rows);
            Update::Events(rows)
        },
    ));
    tasks.spawn(run(
        Api::all(client.clone()),
        NavTab::Endpoints,
        channels(),
        period,
        std::convert::identity,
        |_, _| {},
        |slices| Update::Endpoints(networking::group_endpoints(slices)),
    ));
    inputs
}

type Cache<S> = BTreeMap<(Option<String>, String), (S, Instant)>;

fn update<K: Resource, S>(cache: &mut Cache<S>, event: Event<K>, convert: fn(K) -> S) {
    match event {
        Event::Init => cache.clear(),
        Event::InitApply(item) | Event::Apply(item) => {
            cache.insert(
                (item.namespace(), item.name_any()),
                (convert(item), Instant::now()),
            );
        }
        Event::Delete(item) => {
            cache.remove(&(item.namespace(), item.name_any()));
        }
        Event::InitDone => {}
    }
}

async fn run<K, S>(
    api: Api<K>,
    tab: NavTab,
    (mut refresh, updates): (
        broadcast::Receiver<Refresh>,
        std::sync::mpsc::Sender<Update>,
    ),
    period: Duration,
    convert: fn(K) -> S,
    age: fn(&mut S, i64),
    publish: impl Fn(Vec<S>) -> Update,
) where
    K: Resource + Clone + Debug + DeserializeOwned + Send + 'static,
    S: Clone,
{
    'relist: loop {
        let stream = watcher::watcher(api.clone(), watcher::Config::default());
        tokio::pin!(stream);
        let mut cache = Cache::new();
        let emit = |cache: &Cache<S>| {
            let rows = cache
                .values()
                .map(|(row, since)| {
                    let mut row = row.clone();
                    age(&mut row, since.elapsed().as_secs() as i64);
                    row
                })
                .collect();
            let _ = updates.send(publish(rows));
        };
        let mut ready = false;
        let mut dirty = false;
        let mut deadline = Instant::now() + period;
        loop {
            tokio::select! {
                signal = refresh.recv() => match signal {
                    Ok(Refresh::Mutation) => continue,
                    Err(broadcast::error::RecvError::Closed) => return,
                    _ => continue 'relist,
                },
                _ = tokio::time::sleep_until(deadline), if ready => {
                    emit(&cache);
                    dirty = false;
                    deadline = Instant::now() + period;
                }
                item = stream.next() => match item {
                    Some(Ok(event)) => {
                        match &event {
                            Event::Init => { ready = false; dirty = false; }
                            Event::InitDone => {
                                ready = true;
                                emit(&cache);
                                deadline = Instant::now() + period;
                            }
                            Event::Apply(_) | Event::Delete(_) if !dirty => {
                                // Coalesce bursts without postponing a busy stream forever.
                                dirty = true;
                                deadline = Instant::now() + Duration::from_millis(100);
                            }
                            _ => {}
                        }
                        update(&mut cache, event, convert);
                    }
                    Some(Err(error)) => {
                        tracing::warn!(resource = tab.label(), %error, "watch interrupted; retrying with a list");
                        if let watcher::Error::InitialListFailed(error) = error && tab != NavTab::Endpoints {
                            let _ = updates.send(Update::ListFailed(tab, error.into()));
                        }
                        break;
                    }
                    None => break,
                }
            }
        }
        if ready && dirty {
            emit(&cache);
        }
        // A list-only RBAC role can still read each snapshot, even if the
        // server rejects the watch immediately after InitDone.
        tokio::select! {
            _ = tokio::time::sleep(period) => {},
            signal = refresh.recv() => if matches!(signal, Err(broadcast::error::RecvError::Closed)) {return;},
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::core::v1::Pod;

    fn pod(ns: &str, version: &str) -> Pod {
        let mut p = Pod::default();
        p.metadata.namespace = Some(ns.into());
        p.metadata.name = Some("api".into());
        p.metadata.resource_version = Some(version.into());
        p
    }

    #[test]
    fn watch_replaces_deletes_and_relists_by_namespace() {
        let mut cache = Cache::new();
        let version = |item: Pod| item.metadata.resource_version.unwrap();
        for event in [
            Event::Init,
            Event::InitApply(pod("dev", "1")),
            Event::InitApply(pod("prod", "2")),
            Event::InitDone,
            Event::Apply(pod("prod", "3")),
            Event::Delete(pod("dev", "1")),
        ] {
            update(&mut cache, event, version);
        }
        assert_eq!(cache.len(), 1);
        assert_eq!(cache[&(Some("prod".into()), "api".into())].0, "3");
        update(&mut cache, Event::Init, version);
        update(&mut cache, Event::InitDone, version);
        assert!(cache.is_empty());
    }
}

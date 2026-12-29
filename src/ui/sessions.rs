//! Pod connections are scoped to one bridge worker. Dropping a UI handle
//! closes its stop channel, even while the initial handshake is pending.
use anyhow::{Context, Result, bail};
use futures::SinkExt;
use k8s_openapi::api::core::v1::Pod;
use kube::{
    Api, Client,
    api::{AttachParams, Portforwarder, TerminalSize},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
};

const WIDTH: u16 = 80;
const HEIGHT: u16 = 24;

#[derive(Debug, Clone)]
pub struct Target {
    pub namespace: String,
    pub pod: String,
}

#[derive(Debug)]
enum Kind {
    Terminal {
        container: String,
        shell: String,
        input: mpsc::Receiver<String>,
    },
    Forward {
        local: u16,
        remote: u16,
    },
}

#[derive(Debug)]
pub struct Job {
    target: Target,
    kind: Kind,
    stop: oneshot::Receiver<()>,
    status: watch::Sender<String>,
    output: watch::Sender<String>,
}

pub struct Session {
    pub label: String,
    pub input: Option<mpsc::Sender<String>>,
    pub status: watch::Receiver<String>,
    pub output: watch::Receiver<String>,
    _stop: oneshot::Sender<()>,
}

impl Job {
    fn new(
        target: Target,
        kind: Kind,
        label: String,
        input: Option<mpsc::Sender<String>>,
    ) -> (Self, Session) {
        let (cancel, stop) = oneshot::channel();
        let (status, state) = watch::channel("Connecting…".to_string());
        let (output, screen) = watch::channel(String::new());
        (
            Self {
                target,
                kind,
                stop,
                status,
                output,
            },
            Session {
                label,
                input,
                status: state,
                output: screen,
                _stop: cancel,
            },
        )
    }

    pub fn terminal(target: Target, container: String, shell: &str) -> (Self, Session) {
        let label = format!(
            "{}/{} · {container} · {shell}",
            target.namespace, target.pod
        );
        let (tx, input) = mpsc::channel(256);
        Self::new(
            target,
            Kind::Terminal {
                container,
                shell: shell.into(),
                input,
            },
            label,
            Some(tx),
        )
    }

    pub fn forward(target: Target, local: u16, remote: u16) -> (Self, Session) {
        let label = format!("{}/{}:{remote}", target.namespace, target.pod);
        Self::new(target, Kind::Forward { local, remote }, label, None)
    }

    pub async fn run(self, client: Client) {
        let api = Api::<Pod>::namespaced(client, &self.target.namespace);
        let pod = &self.target.pod;
        let result = tokio::select! {
            biased;
            _=self.stop=>return,
            result=async {
                match self.kind {
                    Kind::Terminal{container,shell,input} => terminal(api,pod,container,shell,input,&self.status,&self.output).await,
                    Kind::Forward{local,remote}=>forward(api,pod,local,remote,&self.status).await,
                }
            }=>result,
        };
        self.status.send_replace(match result {
            Ok(()) => "Disconnected".into(),
            Err(error) => format!("Error: {error:#}"),
        });
    }
}

fn render(screen: &vt100::Screen) -> String {
    let (row, col) = screen.cursor_position();
    let mut lines: Vec<_> = screen.rows(0, WIDTH).collect();
    if !screen.hide_cursor()
        && let Some(line) = lines.get_mut(row as usize)
    {
        let index = col as usize;
        let len = line.chars().count();
        if index >= len {
            line.push_str(&" ".repeat(index - len));
            line.push('▏');
        } else if let Some((pos, _)) = line.char_indices().nth(index) {
            line.insert(pos, '▏');
        }
    }
    lines.join("\n")
}

async fn terminal(
    api: Api<Pod>,
    pod: &str,
    container: String,
    shell: String,
    mut input: mpsc::Receiver<String>,
    status: &watch::Sender<String>,
    output: &watch::Sender<String>,
) -> Result<()> {
    let mut child = api
        .exec(
            pod,
            [shell],
            &AttachParams::interactive_tty().container(container),
        )
        .await?;
    let mut stdin = child.stdin().context("missing stdin")?;
    let mut stdout = child.stdout().context("missing stdout")?;
    let exit = child.take_status().context("missing exec status")?;
    if let Some(mut resize) = child.terminal_size() {
        let _ = resize
            .send(TerminalSize {
                width: WIDTH,
                height: HEIGHT,
            })
            .await;
    }
    let mut parser = vt100::Parser::new(HEIGHT, WIDTH, 0);
    let mut buf = [0; 8192];
    status.send_replace("Connected".into());
    loop {
        tokio::select! {
            data=input.recv()=>match data {
                Some(keys)=>stdin.write_all(keys.as_bytes()).await?,
                None=>return Ok(()),
            },
            size=stdout.read(&mut buf)=>{
                let size=size?;
                if size==0 {break;}
                parser.process(&buf[..size]);
                output.send_replace(render(parser.screen()));
            }
        }
    }
    child.join().await?;
    if let Some(exit) = exit.await
        && exit.status.as_deref() == Some("Failure")
    {
        bail!(
            "{}",
            exit.message
                .unwrap_or_else(|| "shell exited with an error".into())
        );
    }
    Ok(())
}

async fn forward(
    api: Api<Pod>,
    pod: &str,
    local: u16,
    remote: u16,
    status: &watch::Sender<String>,
) -> Result<()> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, local)).await?;
    let address = listener.local_addr()?;
    let mut connections = JoinSet::new();
    let mut error = String::new();
    loop {
        status.send_replace(format!("{address} · {} active{error}", connections.len()));
        tokio::select! {
            incoming=listener.accept(), if connections.len()<64=>{
                let (socket,_)=incoming?;
                let api=api.clone();
                let pod=pod.to_owned();
                connections.spawn(async move { relay(api,&pod,remote,socket).await });
                error.clear();
            }
            Some(result)=connections.join_next()=>{
                if let Err(e)=result? {error=format!(" · {e:#}");}
            }
        }
    }
}

// kube's port forwarder owns a detached WebSocket task. Abort it on Stop
// as well as on normal TCP disconnect, including idle connections.
struct Tunnel(Portforwarder);
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn relay(api: Api<Pod>, pod: &str, remote: u16, mut socket: TcpStream) -> Result<()> {
    let mut tunnel = Tunnel(api.portforward(pod, &[remote]).await?);
    let mut stream = tunnel
        .0
        .take_stream(remote)
        .context("missing port stream")?;
    let error = tunnel.0.take_error(remote).context("missing port status")?;
    tokio::select! {
        biased;
        Some(message)=error=>bail!("{message}"),
        copied=tokio::io::copy_bidirectional(&mut socket,&mut stream)=>{copied?;}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::{
            Message,
            handshake::server::{Request, Response},
        },
    };

    async fn mock() -> (Client, TcpListener, Target) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = kube::Config::new(
            format!("http://{}", listener.local_addr().unwrap())
                .parse()
                .unwrap(),
        );
        (
            Client::try_from(config).unwrap(),
            listener,
            Target {
                namespace: "test".into(),
                pod: "web".into(),
            },
        )
    }

    #[expect(
        clippy::result_large_err,
        reason = "tungstenite fixes the handshake callback error type"
    )]
    async fn accept(
        listener: TcpListener,
        resource: &str,
    ) -> tokio_tungstenite::WebSocketStream<TcpStream> {
        let (socket, _) = listener.accept().await.unwrap();
        accept_hdr_async(socket, |req: &Request, mut resp: Response| {
            assert_eq!(
                req.uri().path(),
                format!("/api/v1/namespaces/test/pods/web/{resource}")
            );
            resp.headers_mut().insert(
                "sec-websocket-protocol",
                "v4.channel.k8s.io".parse().unwrap(),
            );
            Ok(resp)
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn tty_forwards_keys_and_renders_escape_sequences() {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let (client, listener, target) = mock().await;
            let (job, mut ui) = Job::terminal(target, "app".into(), "sh");
            let task = tokio::spawn(job.run(client));
            let mut socket = accept(listener, "exec").await;
            ui.input
                .as_ref()
                .unwrap()
                .send("test\r".into())
                .await
                .unwrap();
            loop {
                let bytes = socket.next().await.unwrap().unwrap().into_data();
                if bytes.first() == Some(&0) {
                    assert_eq!(&bytes[1..], b"test\r");
                    break;
                }
            }
            socket
                .send(Message::binary(b"\x01old\r\x1b[2Kdone".to_vec()))
                .await
                .unwrap();
            ui.output.changed().await.unwrap();
            assert!(ui.output.borrow().starts_with("done"));
            drop(ui);
            task.await.unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn forward_relays_both_directions_and_stops() {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let (client, listener, target) = mock().await;
            let (job, mut ui) = Job::forward(target, 0, 80);
            let task = tokio::spawn(job.run(client));
            ui.status.changed().await.unwrap();
            let address = ui
                .status
                .borrow()
                .split_whitespace()
                .next()
                .unwrap()
                .to_string();
            assert!(address.starts_with("127.0.0.1:"));
            let mut local = TcpStream::connect(&address).await.unwrap();
            let mut socket = accept(listener, "portforward").await;
            for ch in [0, 1] {
                socket.send(Message::binary(vec![ch, 80, 0])).await.unwrap();
            }
            local.write_all(b"ping").await.unwrap();
            assert_eq!(
                &socket.next().await.unwrap().unwrap().into_data()[..],
                b"\x00ping"
            );
            socket
                .send(Message::binary(b"\x00pong".to_vec()))
                .await
                .unwrap();
            let mut data = [0; 4];
            local.read_exact(&mut data).await.unwrap();
            assert_eq!(&data, b"pong");
            drop(ui);
            task.await.unwrap();
            assert!(TcpStream::connect(&address).await.is_err());
        })
        .await
        .unwrap();
    }
}

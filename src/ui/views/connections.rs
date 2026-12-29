use std::collections::BTreeMap;

use crate::ui::{
    components::{button, section_title},
    sessions::{Job, Session, Target},
    state::{AppState, NavTab, UiEvent},
};
use rune::{
    El, Key, KeyEvent, TextEdit, TextStyle, col, row, text, text_input,
    tok::{self, type_},
};

#[derive(Default)]
pub(crate) struct Tools {
    target: Option<Target>,
    containers: Vec<String>,
    container: usize,
    local: TextEdit,
    remote: TextEdit,
    pub terminal: Option<Session>,
    forwards: BTreeMap<u64, Session>,
    next_id: u64,
}

impl Tools {
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for session in self.terminal.iter_mut().chain(self.forwards.values_mut()) {
            changed |= session.status.borrow_and_update().has_changed();
            changed |= session.output.borrow_and_update().has_changed();
        }
        changed
    }
}

pub(super) fn select_pod(st: &mut AppState) {
    let Some(detail) = &st.pod_detail else { return };
    st.tools.target = Some(Target {
        namespace: detail.namespace.clone(),
        pod: detail.name.clone(),
    });
    st.tools.containers = detail.containers.iter().map(|c| c.name.clone()).collect();
    st.tools.container = 0;
    st.tools.remote = TextEdit::default();
    st.tools.local = TextEdit::default();
    st.active_tab = NavTab::Connections;
}

fn ports(local: &str, remote: &str) -> Option<(u16, u16)> {
    let remote = remote.trim().parse::<u16>().ok().filter(|v| *v != 0)?;
    let local = match local.trim() {
        "" => 0,
        s => s.parse().ok()?,
    };
    Some((local, remote))
}

fn start_forward(st: &mut AppState) {
    let Some(target) = st.tools.target.clone() else {
        return;
    };
    let Some((local, remote)) = ports(&st.tools.local.text, &st.tools.remote.text) else {
        st.push_toast(
            false,
            "Enter a TCP port from 1 to 65535. Leave local blank for automatic.",
        );
        return;
    };
    let (job, session) = Job::forward(target, local, remote);
    st.dispatch(UiEvent::StartSession(job));
    st.tools.next_id += 1;
    st.tools.forwards.insert(st.tools.next_id, session);
}

fn start_terminal(st: &mut AppState, shell: &str) {
    let Some(target) = st.tools.target.clone() else {
        return;
    };
    let Some(container) = st.tools.containers.get(st.tools.container) else {
        return;
    };
    if st.tools.terminal.is_some() {
        return;
    }
    let (job, session) = Job::terminal(target, container.clone(), shell);
    st.dispatch(UiEvent::StartSession(job));
    st.tools.terminal = Some(session);
}

fn keys(ev: &KeyEvent) -> Option<String> {
    let bytes = match &ev.key {
        Key::Command(c) if ev.mods.ctrl && c.is_ascii_alphabetic() => {
            return Some(((*c as u8 & 31) as char).to_string());
        }
        Key::Text(s) if ev.mods.ctrl && !ev.mods.alt && s.len() == 1 => {
            return Some(((s.as_bytes()[0] & 31) as char).to_string());
        }
        Key::Text(s) => s.as_str(),
        Key::Enter => "\r",
        Key::Backspace => "\x7f",
        Key::Escape => "\x1b",
        Key::Tab if !ev.mods.shift => "\t",
        Key::Up => "\x1b[A",
        Key::Down => "\x1b[B",
        Key::Right => "\x1b[C",
        Key::Left => "\x1b[D",
        Key::Home => "\x1b[H",
        Key::End => "\x1b[F",
        Key::Delete => "\x1b[3~",
        _ => return None,
    };
    Some(bytes.into())
}

fn send(st: &mut AppState, data: String) {
    if let Some(tx) = st
        .tools
        .terminal
        .as_ref()
        .and_then(|term| term.input.as_ref())
        && tx.try_send(data).is_err()
    {
        st.push_toast(false, "Terminal disconnected or input buffer full");
    }
}

pub fn view(s: &AppState, t: &tok::Theme) -> El {
    let tools = &s.tools;
    let line = || row().w_full().flex_wrap().gap(8.0).items_center();
    let mut body = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(Default::default())
        .gap(12.0)
        .padding(10.0)
        .child(
            line()
                .child(text("Connections").font(type_::TITLE).color(t.text))
                .child(
                    button("Choose pod", t)
                        .on_press(|st: &mut AppState| st.active_tab = NavTab::Pods),
                ),
        );
    if let Some(target) = &tools.target {
        body = body.child(
            text(format!("Target: {}/{}", target.namespace, target.pod))
                .font(type_::SECTION)
                .color(t.text)
                .w_full(),
        );
        let field = |edit: &TextEdit, label: &str| {
            text_input(edit, TextStyle::new(13.0, 400.0))
                .single_line()
                .label(label.to_string())
                .placeholder(label.to_string(), t.text_secondary)
                .padding(7.0)
                .w(155.0)
                .radius(5.0)
                .fill(t.control_track)
        };
        body = body
            .child(section_title("Port forwarding · localhost TCP", t))
            .child(
                line()
                    .child(
                        field(&tools.local, "Local (auto)")
                            .on_edit(|st: &mut AppState| &mut st.tools.local),
                    )
                    .child(text("→").color(t.text_secondary))
                    .child(
                        field(&tools.remote, "Pod port")
                            .on_edit(|st: &mut AppState| &mut st.tools.remote),
                    )
                    .child(button("Forward", t).on_press(start_forward)),
            );
    } else {
        body = body.child(
            text("Open a pod in Pods, then select Terminal & ports.").color(t.text_secondary),
        );
    }
    for (&id, session) in &tools.forwards {
        body = body.child(
            line()
                .key(format!("forward-{id}"))
                .child(button("Stop", t).on_press(move |st: &mut AppState| {
                    st.tools.forwards.remove(&id);
                }))
                .child(text(session.label.clone()).font(type_::LABEL).color(t.text))
                .child(
                    text(session.status.borrow().clone())
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .shrink(),
                ),
        );
    }
    body = body.child(section_title("Terminal", t));
    if let Some(term) = &tools.terminal {
        body = body
            .child(
                line()
                    .child(
                        button("Close", t).on_press(|st: &mut AppState| st.tools.terminal = None),
                    )
                    .child(
                        button("Ctrl+C", t).on_press(|st: &mut AppState| send(st, "\x03".into())),
                    )
                    .child(text(term.label.clone()).font(type_::LABEL).color(t.text))
                    .child(
                        text(term.status.borrow().clone())
                            .color(t.text_secondary)
                            .shrink(),
                    ),
            )
            .child(
                col()
                    .key("terminal-screen")
                    .w_full()
                    .h(418.0)
                    .scroll_xy()
                    .padding(10.0)
                    .radius(6.0)
                    .fill(t.control_track)
                    .focusable(true)
                    .autofocus()
                    .label("Interactive terminal")
                    .on_key_preview(|st: &mut AppState, ev, tx| {
                        let Some(data) = keys(ev) else { return false };
                        tx.instant();
                        send(st, data);
                        true
                    })
                    .child(
                        text(term.output.borrow().clone())
                            .font(type_::MONO_CAPTION)
                            .color(t.text)
                            .w(720.0),
                    ),
            );
    } else if !tools.containers.is_empty() {
        let mut controls = line();
        for (index, container) in tools.containers.iter().enumerate() {
            controls = controls.child(
                super::inspector::toggle(container, index == tools.container, t)
                    .on_press(move |st: &mut AppState| st.tools.container = index),
            );
        }
        body = body.child(controls).child(
            line()
                .child(button("Open sh", t).on_press(|st: &mut AppState| start_terminal(st, "sh")))
                .child(
                    button("Open bash", t).on_press(|st: &mut AppState| start_terminal(st, "bash")),
                ),
        );
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_forward_ports() {
        assert_eq!(ports("", "8080"), Some((0, 8080)));
        assert_eq!(ports("3000", "80"), Some((3000, 80)));
        assert_eq!(ports("65536", "80"), None);
        assert_eq!(ports("3000", "0"), None);
    }
    #[test]
    fn forwards_terminal_controls() {
        let mut ev = KeyEvent {
            key: Key::Up,
            mods: Default::default(),
        };
        assert_eq!(keys(&ev).unwrap(), "\x1b[A");
        ev.mods.ctrl = true;
        ev.key = Key::Command('c');
        assert_eq!(keys(&ev).unwrap(), "\x03");
    }
}

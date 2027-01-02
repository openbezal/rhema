//! Remote control end to end: real sockets on this computer, the real desk.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use rhema_core::{Action, QueueOrigin};
use rhema_remote::{Proto, REMOTE_SOURCE, RemoteRequest};
use rhema_ui::AppState;
use rhema_ui::data::{RemoteSettings, RemoteState, set_remote};
use rune::Runtime;

use super::home::{Home, act, quit, until};
use super::v;
use crate::services::{keys, remote};

pub(crate) fn turn_on(rt: &mut Runtime<AppState>, other_devices: bool) -> (String, Option<String>) {
    let settings = RemoteSettings {
        http: true,
        osc: true,
        other_devices,
        http_port: 0,
        osc_port: 0,
        ..RemoteSettings::default()
    };
    rt.update(|s, _| set_remote(s, settings));
    until(rt, "the servers", |s| s.ui.data.remote_state != RemoteState::Off);
    match rt.state.ui.data.remote_state.clone() {
        RemoteState::On { http, token, .. } => (
            http.expect("an address"),
            token.map(|t| t.expose(str::to_owned)),
        ),
        other => panic!("{other:?}"),
    }
}

/// Sends a request from another thread while the desk keeps drawing.
fn http(rt: &mut Runtime<AppState>, addr: &str, request: String) -> String {
    let addr = addr.replace("0.0.0.0", "127.0.0.1");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut c = TcpStream::connect(addr).unwrap();
        c.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        tx.send(out).unwrap();
    });
    let answer = Mutex::new(None);
    until(rt, "an answer", |_| {
        let mut a = answer.lock().unwrap();
        if a.is_none() {
            *a = rx.try_recv().ok();
        }
        a.is_some()
    });
    answer.into_inner().unwrap().unwrap()
}

fn command(rt: &mut Runtime<AppState>, addr: &str, name: &str) -> String {
    let body = format!("{{\"command\":\"{name}\"}}");
    let head = format!(
        "POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    http(rt, addr, head + &body)
}

pub(crate) fn status(rt: &mut Runtime<AppState>, addr: &str) -> String {
    http(rt, addr, "GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n".into())
}

#[test]
fn next_moves_live_and_status_says_so() {
    let home = Home::new();
    let mut rt = home.launch();
    assert_eq!(rt.state.ui.data.remote_state, RemoteState::Off, "off until asked for");
    act(&mut rt, Action::QueueAddPassage(v(43, 3, 16), QueueOrigin::Manual));
    act(&mut rt, Action::QueueAddPassage(v(45, 8, 28), QueueOrigin::Manual));
    let (addr, token) = turn_on(&mut rt, false);
    assert!(addr.starts_with("127.0.0.1:") && token.is_none(), "this computer only");

    for want in [v(43, 3, 16), v(45, 8, 28)] {
        let r = command(&mut rt, &addr, "next");
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert_eq!(rt.state.core.live_passage(), Some(want));
        assert!(status(&mut rt, &addr).contains(&format!("\"reference\":\"{want}\"")));
    }

    let off = RemoteSettings::default();
    rt.update(|s, _| set_remote(s, off));
    until(&mut rt, "off", |s| s.ui.data.remote_state == RemoteState::Off);
    assert!(TcpStream::connect(&addr).is_err(), "the port is closed");
    quit(rt);
}

#[test]
fn other_devices_need_the_code() {
    let home = Home::new();
    let mut rt = home.launch();
    let (addr, token) = turn_on(&mut rt, true);
    let token = token.expect("a code");
    assert_eq!(keys::read(&home.keys, keys::REMOTE_TOKEN).unwrap(), Some(token.clone()));
    assert!(status(&mut rt, &addr).starts_with("HTTP/1.1 401"));
    let with = format!("GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Rhema-Token: {token}\r\nConnection: close\r\n\r\n");
    assert!(http(&mut rt, &addr, with).starts_with("HTTP/1.1 200"));
    quit(rt);
}

#[test]
fn a_command_whose_sender_gave_up_is_not_applied() {
    let home = Home::new();
    let mut rt = home.launch();
    act(
        &mut rt,
        Action::QueueAddPassage(v(43, 3, 16), QueueOrigin::Manual),
    );
    let mut send = |gave_up: bool| {
        let abandoned = Arc::new(AtomicBool::new(false));
        let (reply, answer) = mpsc::sync_channel(1);
        let req = RemoteRequest {
            action: Action::QueueNext,
            source: REMOTE_SOURCE,
            wire: "next",
            proto: Proto::Http,
            peer: "127.0.0.1:9".parse().unwrap(),
            reply: Some(reply),
            abandoned: abandoned.clone(),
        };
        abandoned.store(gave_up, Ordering::Release);
        rt.update(|s, _| remote::apply(s, req));
        (rt.state.core.live_passage(), answer.try_recv().is_ok())
    };
    assert_eq!(send(true), (None, false));
    assert_eq!(send(false), (Some(v(43, 3, 16)), true));
    let said: Vec<_> = rt
        .state
        .ui
        .data
        .commands
        .iter()
        .map(|c| c.said.clone())
        .collect();
    assert_eq!(said, ["applied", "too late, not applied"]);
    quit(rt);
}

//! End-to-end remote tests against a fake app thread that owns a real `Core`.
//! Every server binds 127.0.0.1 only.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rhema_core::{Action, Core, Input, Outcome, Passage, PassageRef, TranslationCode, VerseLookup};
use rhema_remote::http::StartError;
use rhema_remote::{
    HttpConfig, HttpServer, OscConfig, OscServer, Proto, RemoteAction, RemoteReply, RemoteRequest,
    StatusExtras, StatusFn, StatusSnapshot, WireValue, parse_command,
};
use rosc::{OscBundle, OscMessage, OscPacket, OscTime, OscType};

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

struct Bible;
impl VerseLookup for Bible {
    fn text(&self, code: &TranslationCode, v: PassageRef) -> Option<Arc<str>> {
        let max = self.max_verse(v.book, v.chapter)?;
        (matches!(code.as_str(), "KJV" | "NIV") && v.verse <= max)
            .then(|| Arc::from(format!("{code} {} {}:{}", v.book, v.chapter, v.verse)))
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        match (book, chapter) {
            (43, 3) => Some(36),
            (43, 4) => Some(54),
            (65, 1) => Some(25),
            _ => None,
        }
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        matches!(code.as_str(), "KJV" | "NIV")
    }
}

fn passage(book: u8, chapter: u16, verse: u16) -> Passage {
    Passage::verse(PassageRef::new(book, chapter, verse).unwrap())
}

type Seen = Arc<Mutex<Vec<(Proto, &'static str, RemoteAction)>>>;

/// The app side: applies requests to `Core` in arrival order and publishes the status snapshot.
struct FakeApp {
    core: Arc<Mutex<Core>>,
    seen: Seen,
    status: StatusFn,
}

fn spawn_app(rx: Receiver<RemoteRequest>, core: Core) -> FakeApp {
    let core = Arc::new(Mutex::new(core));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let extras = StatusExtras {
        active_theme: Some("Vespers".into()),
        confidence_threshold: 0.8,
        version: "test".into(),
        ..Default::default()
    };
    let published = Arc::new(Mutex::new(Arc::new(StatusSnapshot::from_core(
        &core.lock().unwrap(),
        &extras,
    ))));
    let (c, s, p) = (core.clone(), seen.clone(), published.clone());
    thread::spawn(move || {
        let mut extras = extras;
        for req in rx {
            s.lock()
                .unwrap()
                .push((req.proto, req.wire, req.action.clone()));
            let mut core = c.lock().unwrap();
            let outcome = match req.action.clone() {
                RemoteAction::Core(action) => {
                    core.apply(
                        Input::Action {
                            action,
                            source: req.source,
                        },
                        &Bible,
                    )
                    .0
                }
                RemoteAction::ThemeSet(name) if name.eq_ignore_ascii_case("vespers") => {
                    extras.active_theme = Some("Vespers".into());
                    Outcome::Applied
                }
                RemoteAction::ThemeSet(name) => Outcome::Rejected(format!("no theme named {name}")),
                RemoteAction::DetectThreshold(v) => {
                    extras.confidence_threshold = v;
                    Outcome::Applied
                }
                RemoteAction::OutputFade(_) | RemoteAction::PresentDetection(_) => Outcome::Applied,
            };
            *p.lock().unwrap() = Arc::new(StatusSnapshot::from_core(&core, &extras));
            let rev = core.live.rev.0;
            drop(core);
            req.respond(RemoteReply {
                outcome,
                live_revision: rev,
            });
        }
    });
    let status: StatusFn = Arc::new(move || published.lock().unwrap().clone());
    FakeApp { core, seen, status }
}

fn core_with_preview(p: Passage) -> Core {
    let mut core = Core::new(TranslationCode::new("KJV").unwrap());
    core.apply(
        Input::Action {
            action: Action::PreviewSet(p),
            source: rhema_remote::REMOTE_SOURCE,
        },
        &Bible,
    );
    core
}

fn start(token: Option<&str>, core: Core) -> (HttpServer, FakeApp) {
    let (tx, rx) = mpsc::sync_channel(64);
    let app = spawn_app(rx, core);
    let cfg = HttpConfig {
        bind: LOOPBACK,
        port: 0,
        token: token.map(str::to_owned),
        ..Default::default()
    };
    (HttpServer::start(cfg, tx, app.status.clone()).unwrap(), app)
}

struct Resp {
    code: u16,
    head: String,
    body: serde_json::Value,
}

fn raw(addr: SocketAddr, req: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    let code = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    Resp {
        code,
        head: head.to_owned(),
        body: serde_json::from_str(body).unwrap_or(serde_json::Value::Null),
    }
}

fn post(addr: SocketAddr, path: &str, body: &str, extra: &str) -> Resp {
    raw(
        addr,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
            addr.port(),
            body.len()
        ),
    )
}

fn get(addr: SocketAddr, path: &str, extra: &str) -> Resp {
    raw(
        addr,
        &format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{extra}Connection: close\r\n\r\n",
            addr.port()
        ),
    )
}

fn cmd(addr: SocketAddr, body: &str) -> Resp {
    post(addr, "/api/v1/command", body, "")
}

/// (wire JSON, expected action) for all 20 commands.
type Case = (
    &'static str,
    Option<serde_json::Value>,
    RemoteAction,
    Option<OscType>,
);

fn every_command() -> Vec<Case> {
    use RemoteAction::Core as C;
    use serde_json::json;
    let kjv = TranslationCode::new("KJV").unwrap();
    vec![
        ("next", None, C(Action::QueueNext), None),
        ("prev", None, C(Action::QueuePrev), None),
        ("show", None, C(Action::LiveSet(true)), None),
        ("hide", None, C(Action::LiveSet(false)), None),
        (
            "on_air",
            Some(json!(true)),
            C(Action::LiveSet(true)),
            Some(OscType::Int(1)),
        ),
        (
            "theme",
            Some(json!("Vespers")),
            RemoteAction::ThemeSet("Vespers".into()),
            Some(OscType::String("Vespers".into())),
        ),
        (
            "opacity",
            Some(json!(0.25)),
            RemoteAction::OutputFade(0.25),
            Some(OscType::Float(0.25)),
        ),
        (
            "confidence",
            Some(json!(0.9)),
            RemoteAction::DetectThreshold(0.9),
            Some(OscType::Int(90)),
        ),
        ("send_to_live", None, C(Action::PresentPreview), None),
        ("bible_next", None, C(Action::VerseNext), None),
        ("bible_prev", None, C(Action::VersePrev), None),
        ("add_to_queue", None, C(Action::QueueAdd), None),
        ("auto_broadcast", None, C(Action::AutoToggle), None),
        (
            "set_auto_broadcast",
            Some(json!("on")),
            C(Action::AutoSet(true)),
            Some(OscType::String("on".into())),
        ),
        ("black", None, C(Action::Black), None),
        ("clear", None, C(Action::Clear), None),
        (
            "present_detection",
            Some(json!(3)),
            RemoteAction::PresentDetection(3),
            Some(OscType::Float(3.0)),
        ),
        ("follow", None, C(Action::FollowToggle), None),
        (
            "set_follow",
            Some(json!(false)),
            C(Action::FollowSet(false)),
            Some(OscType::Bool(false)),
        ),
        (
            "translation",
            Some(json!("kjv")),
            C(Action::TranslationSet(kjv)),
            Some(OscType::String("kjv".into())),
        ),
    ]
}

#[test]
fn every_wire_command_maps_to_its_action_on_both_paths_and_osc() {
    let (server, app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    let (tx, rx) = mpsc::sync_channel(64);
    let osc_app = spawn_app(rx, core_with_preview(passage(43, 3, 16)));
    let osc = OscServer::start(
        OscConfig {
            bind: LOOPBACK,
            port: 0,
            allowlist: vec![],
        },
        tx,
    )
    .unwrap();
    let sock = UdpSocket::bind((LOOPBACK, 0)).unwrap();

    let cases = every_command();
    assert_eq!(cases.len(), 20);
    for (name, value, expected, osc_arg) in &cases {
        let mut body = serde_json::json!({ "command": name });
        if let Some(v) = value {
            body["value"] = v.clone();
        }
        // Pure mapping.
        let wv = match value {
            None => WireValue::None,
            Some(serde_json::Value::Bool(b)) => WireValue::Bool(*b),
            Some(serde_json::Value::String(s)) => WireValue::Str(s.clone()),
            Some(serde_json::Value::Number(n)) => n
                .as_i64()
                .map_or(WireValue::Float(n.as_f64().unwrap()), WireValue::Int),
            _ => unreachable!(),
        };
        assert_eq!(parse_command(name, wv).as_ref(), Ok(expected), "{name}");
        for path in ["/api/v1/command", "/api/v1/control"] {
            let r = post(addr, path, &body.to_string(), "");
            assert!(
                r.code == 200 || r.code == 409,
                "{name} via {path}: {} {}",
                r.code,
                r.body
            );
            let last = app.seen.lock().unwrap().last().cloned().unwrap();
            assert_eq!(
                last,
                (Proto::Http, *name, expected.clone()),
                "{name} via {path}"
            );
        }
        // OSC, with a junk extra arg on argument-free commands (ignored).
        let args = osc_arg
            .clone()
            .map_or_else(|| vec![OscType::Int(99)], |a| vec![a]);
        let pkt = rosc::encoder::encode(&OscPacket::Message(OscMessage {
            addr: format!("/rhema/{name}"),
            args,
        }))
        .unwrap();
        sock.send_to(&pkt, osc.local_addr()).unwrap();
        let mut got = None;
        for _ in 0..200 {
            got = osc_app
                .seen
                .lock()
                .unwrap()
                .last()
                .cloned()
                .filter(|s| s.1 == *name);
            if got.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            got,
            Some((Proto::Osc, *name, expected.clone())),
            "{name} via OSC"
        );
    }
}

#[test]
fn command_and_control_are_one_handler_the_146_fix() {
    let (server, app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    let a = cmd(addr, r#"{"command":"send_to_live"}"#);
    assert_eq!((a.code, a.body["outcome"].as_str()), (200, Some("applied")));
    let b = post(addr, "/api/v1/control", r#"{"command":"bible_next"}"#, "");
    assert_eq!((b.code, b.body["success"].as_bool()), (200, Some(true)));
    assert_eq!(
        app.core.lock().unwrap().live_passage(),
        Some(passage(43, 3, 17))
    );
    assert_eq!(b.body["live_revision"], 2);
    assert_eq!(get(addr, "/api/v1/nope", "").code, 404);
    let wrong = get(addr, "/api/v1/command", "");
    assert_eq!(wrong.code, 405);
    assert!(wrong.head.contains("Allow: POST"));
}

#[test]
fn bible_next_goes_straight_to_live_in_order_and_stops_at_book_end() {
    let (server, app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    // Nothing live: steps from Preview straight to Live, no on-air change, no queue change.
    for _ in 0..3 {
        assert_eq!(cmd(addr, r#"{"command":"bible_next"}"#).code, 200);
    }
    {
        let core = app.core.lock().unwrap();
        assert_eq!(core.live_passage(), Some(passage(43, 3, 19)));
        assert!(!core.on_air);
        assert!(core.queue.is_empty());
    }
    let s = get(addr, "/api/v1/status", "").body;
    assert_eq!(s["live_verse"], "John 3:19 (KJV)");
    assert_eq!(s["live"]["verses"], serde_json::json!([19]));

    let (server, app) = start(None, core_with_preview(passage(65, 1, 24)));
    let addr = server.local_addr();
    assert_eq!(cmd(addr, r#"{"command":"bible_next"}"#).code, 200);
    let end = cmd(addr, r#"{"command":"bible_next"}"#);
    assert_eq!(
        (
            end.code,
            end.body["outcome"].as_str(),
            end.body["reason"].as_str()
        ),
        (200, Some("noop"), Some("End of book"))
    );
    assert_eq!(
        app.core.lock().unwrap().live_passage(),
        Some(passage(65, 1, 25))
    );
}

#[test]
fn status_reflects_core_and_reports_cleared_values_as_null() {
    let (server, _app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    cmd(addr, r#"{"command":"send_to_live"}"#);
    let s = get(addr, "/api/v1/status", "").body;
    assert_eq!(s["live_verse"], "John 3:16 (KJV)");
    assert_eq!(s["cleared"], false);
    for key in [
        "on_air",
        "live_verse",
        "queue_length",
        "active_theme",
        "confidence_threshold",
        "auto_broadcast",
    ] {
        assert!(s.get(key).is_some(), "{key} kept");
    }
    cmd(addr, r#"{"command":"clear"}"#);
    let s = get(addr, "/api/v1/status", "").body;
    assert_eq!(s["cleared"], true);
    assert!(s["live_verse"].is_null());
    assert!(s["live"]["reference"].is_null());
    cmd(addr, r#"{"command":"set_auto_broadcast","value":true}"#);
    cmd(addr, r#"{"command":"set_auto_broadcast","value":true}"#);
    assert_eq!(
        get(addr, "/api/v1/status", "").body["auto_broadcast"],
        true,
        "idempotent set"
    );
    cmd(addr, r#"{"command":"auto_broadcast"}"#);
    assert_eq!(
        get(addr, "/api/v1/status", "").body["auto_broadcast"],
        false
    );
    cmd(addr, r#"{"command":"confidence","value":0.1}"#);
    assert_eq!(
        get(addr, "/api/v1/status", "").body["confidence_threshold"],
        0.5
    );
}

#[test]
fn needs_confirm_and_rejected_are_409_with_the_reason() {
    let (server, _app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    let r = cmd(addr, r#"{"command":"show"}"#);
    assert_eq!(r.code, 409);
    assert_eq!(r.body["outcome"], "needs_confirm");
    assert_eq!(
        r.body["reason"],
        "No visible display or active NDI feed. Go live anyway?"
    );
    let r = cmd(addr, r#"{"command":"theme","value":"Nope"}"#);
    assert_eq!(
        (r.code, r.body["outcome"].as_str()),
        (409, Some("rejected"))
    );
    let r = cmd(addr, r#"{"command":"translation","value":"ESV"}"#);
    assert_eq!(r.code, 409, "ESV is not installed");
}

#[test]
fn token_rules() {
    let (server, _app) = start(Some("s3cret-token"), core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    assert_eq!(get(addr, "/api/v1/health", "").code, 200, "health is open");
    assert_eq!(get(addr, "/api/v1/status", "").code, 401);
    assert_eq!(cmd(addr, r#"{"command":"clear"}"#).code, 401);
    assert_eq!(
        post(
            addr,
            "/api/v1/command",
            r#"{"command":"clear"}"#,
            "Authorization: Bearer wrong\r\n"
        )
        .code,
        401
    );
    assert_eq!(
        post(
            addr,
            "/api/v1/command",
            r#"{"command":"clear"}"#,
            "Authorization: Bearer s3cret-token\r\n"
        )
        .code,
        200
    );
    assert_eq!(
        post(
            addr,
            "/api/v1/control",
            r#"{"command":"clear"}"#,
            "X-Rhema-Token: s3cret-token\r\n"
        )
        .code,
        200
    );
    assert_eq!(
        post(
            addr,
            "/api/v1/command?token=s3cret-token",
            r#"{"command":"clear"}"#,
            ""
        )
        .code,
        200
    );
    assert_eq!(get(addr, "/api/v1/status?token=s3cret-token", "").code, 200);

    // No token on loopback: allowed.
    let (open, _app2) = start(None, core_with_preview(passage(43, 3, 16)));
    assert_eq!(get(open.local_addr(), "/api/v1/status", "").code, 200);
}

#[test]
fn lan_bind_without_token_is_refused_before_binding() {
    let (tx, _rx) = mpsc::sync_channel(1);
    let status: StatusFn = Arc::new(|| Arc::new(StatusSnapshot::default()));
    for token in [None, Some(String::new())] {
        let cfg = HttpConfig {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            token,
            ..Default::default()
        };
        assert!(matches!(
            HttpServer::start(cfg, tx.clone(), status.clone()),
            Err(StartError::TokenRequired)
        ));
    }
}

#[test]
fn browsers_cannot_drive_it() {
    let (server, app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    let body = r#"{"command":"send_to_live"}"#;
    let plain = raw(
        addr,
        &format!(
            "POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(plain.code, 415);
    let none = raw(
        addr,
        &format!(
            "POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(none.code, 415);
    let form = raw(
        addr,
        &format!(
            "POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(form.code, 415);
    assert_eq!(
        post(
            addr,
            "/api/v1/command",
            body,
            "Origin: https://evil.example\r\n"
        )
        .code,
        403
    );
    // DNS rebinding: a page on evil.example resolving to 127.0.0.1.
    let rebind = raw(
        addr,
        "GET /api/v1/status HTTP/1.1\r\nHost: evil.example:8080\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(rebind.code, 403);
    let preflight = raw(
        addr,
        "OPTIONS /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\nAccess-Control-Request-Method: POST\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(preflight.code, 405);
    for r in [
        &plain,
        &preflight,
        &get(addr, "/api/v1/status", ""),
        &cmd(addr, r#"{"command":"clear"}"#),
    ] {
        assert!(
            !r.head.to_ascii_lowercase().contains("access-control-"),
            "CORS header sent:\n{}",
            r.head
        );
    }
    assert!(
        app.seen
            .lock()
            .unwrap()
            .iter()
            .all(|(_, w, _)| *w == "clear"),
        "only the JSON request reached the app"
    );
}

#[test]
fn malformed_unknown_and_bad_values() {
    let (server, app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    assert_eq!(cmd(addr, "not json").code, 400);
    assert_eq!(cmd(addr, "[1,2]").code, 400);
    assert_eq!(cmd(addr, r#"{"value":1}"#).code, 400);
    assert_eq!(cmd(addr, r#"{"command":"self_destruct"}"#).code, 400);
    assert_eq!(
        cmd(addr, r#"{"command":"next","value":1}"#).code,
        422,
        "argument-free command with a value"
    );
    assert_eq!(
        cmd(addr, r#"{"command":"next","value":null}"#).code,
        200,
        "null counts as absent"
    );
    assert_eq!(cmd(addr, r#"{"command":"on_air"}"#).code, 422);
    assert_eq!(
        cmd(addr, r#"{"command":"on_air","value":"maybe"}"#).code,
        422
    );
    assert_eq!(cmd(addr, r#"{"command":"opacity","value":[1]}"#).code, 422);
    assert_eq!(
        cmd(addr, r#"{"command":"present_detection","value":10}"#).code,
        422
    );
    assert_eq!(
        cmd(addr, r#"{"command":"translation","value":"no way"}"#).code,
        422
    );
    let big = format!(r#"{{"command":"theme","value":"{}"}}"#, "x".repeat(5000));
    assert_eq!(cmd(addr, &big).code, 413);
    let seen: Vec<_> = app.seen.lock().unwrap().iter().map(|s| s.1).collect();
    assert_eq!(seen, vec!["next"]);
}

#[test]
fn opacity_and_confidence_clamp_identically_on_http_and_osc() {
    let cases: &[(serde_json::Value, OscType, f32)] = &[
        (serde_json::json!(1.7), OscType::Float(1.7), 1.0),
        (serde_json::json!(-0.3), OscType::Double(-0.3), 0.0),
        (serde_json::json!(75), OscType::Int(75), 0.75),
        (serde_json::json!(300), OscType::Long(300), 1.0),
    ];
    for (json, osc, want) in cases {
        let (server, app) = start(None, core_with_preview(passage(43, 3, 16)));
        cmd(
            server.local_addr(),
            &serde_json::json!({"command":"opacity","value":json}).to_string(),
        );
        let http = app.seen.lock().unwrap().last().unwrap().2.clone();
        let msg = OscMessage {
            addr: "/rhema/opacity".into(),
            args: vec![osc.clone()],
        };
        let (_, osc_action) = rhema_remote::osc::parse_message(&msg).unwrap();
        assert_eq!(http, RemoteAction::OutputFade(*want));
        assert_eq!(osc_action, http);
    }
}

#[test]
fn slow_app_gets_503_after_the_timeout() {
    let (tx, rx) = mpsc::sync_channel::<RemoteRequest>(8);
    let status: StatusFn = Arc::new(|| Arc::new(StatusSnapshot::default()));
    let cfg = HttpConfig {
        bind: LOOPBACK,
        port: 0,
        reply_timeout: Duration::from_millis(150),
        ..Default::default()
    };
    let server = HttpServer::start(cfg, tx, status).unwrap();
    let r = cmd(server.local_addr(), r#"{"command":"clear"}"#);
    assert_eq!(r.code, 503);
    let req = rx
        .try_recv()
        .expect("the command was delivered, just not answered in time");
    assert!(
        req.is_abandoned(),
        "the client was told 503, so the app must be able to see it should not apply it late"
    );
}

#[test]
fn osc_bundles_allowlist_and_unknown_addresses() {
    let (tx, rx) = mpsc::sync_channel(64);
    let app = spawn_app(rx, core_with_preview(passage(43, 3, 16)));
    let osc = OscServer::start(
        OscConfig {
            bind: LOOPBACK,
            port: 0,
            allowlist: vec![],
        },
        tx,
    )
    .unwrap();
    let sock = UdpSocket::bind((LOOPBACK, 0)).unwrap();
    let msg = |a: &str| {
        OscPacket::Message(OscMessage {
            addr: a.into(),
            args: vec![],
        })
    };
    let inner = OscPacket::Bundle(OscBundle {
        timetag: OscTime {
            seconds: 0,
            fractional: 1,
        },
        content: vec![msg("/rhema/bible_next"), msg("/other/thing")],
    });
    let outer = OscPacket::Bundle(OscBundle {
        timetag: OscTime {
            seconds: 0,
            fractional: 1,
        },
        content: vec![msg("/rhema/send_to_live"), inner, msg("/rhema/nope")],
    });
    sock.send_to(&rosc::encoder::encode(&outer).unwrap(), osc.local_addr())
        .unwrap();
    sock.send_to(b"garbage", osc.local_addr()).unwrap();
    for _ in 0..200 {
        if app.seen.lock().unwrap().len() >= 2 {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(50));
    let wires: Vec<_> = app.seen.lock().unwrap().iter().map(|s| s.1).collect();
    assert_eq!(
        wires,
        vec!["send_to_live", "bible_next"],
        "in order, recursively, unknown ignored"
    );
    assert_eq!(
        app.core.lock().unwrap().live_passage(),
        Some(passage(43, 3, 17))
    );

    // Allowlist that excludes 127.0.0.1: nothing arrives.
    let (tx, rx) = mpsc::sync_channel(8);
    let osc = OscServer::start(
        OscConfig {
            bind: LOOPBACK,
            port: 0,
            allowlist: vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 9))],
        },
        tx,
    )
    .unwrap();
    sock.send_to(
        &rosc::encoder::encode(&msg("/rhema/clear")).unwrap(),
        osc.local_addr(),
    )
    .unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn actions_and_health_endpoints() {
    let (server, _app) = start(None, core_with_preview(passage(43, 3, 16)));
    let addr = server.local_addr();
    let h = get(addr, "/api/v1/health", "").body;
    assert_eq!(h["status"], "ok");
    assert_eq!(h["service"], "rhema");
    let a = get(addr, "/api/v1/actions", "").body;
    let list = a["actions"].as_array().unwrap();
    assert_eq!(list.len(), 20);
    assert!(
        list.iter()
            .any(|x| x["command"] == "bible_next" && x["action"] == "verse.next")
    );
}

/// Opens a connection, writes `head`, and leaves it open without sending the promised body.
fn stalled(addr: SocketAddr, head: &str) -> TcpStream {
    let mut s = TcpStream::connect(addr).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    s
}

/// `GET /api/v1/health` with a hard client-side deadline; `None` if the server did not answer.
fn health_within(addr: SocketAddr, limit: Duration) -> Option<u16> {
    let mut s = TcpStream::connect(addr).ok()?;
    s.set_read_timeout(Some(limit)).ok()?;
    s.write_all(
        format!(
            "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            addr.port()
        )
        .as_bytes(),
    )
    .ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    out.split_whitespace().nth(1)?.parse().ok()
}

#[test]
fn unauthenticated_stalled_bodies_cannot_take_the_server_down() {
    let (mut server, _app) = start(
        Some("secret"),
        Core::new(TranslationCode::new("KJV").unwrap()),
    );
    let addr = server.local_addr();
    // No token: each is refused with 401, but promises a body it never sends.
    let held: Vec<TcpStream> = (0..16)
        .map(|_| {
            stalled(
                addr,
                &format!(
                    "POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: 4000\r\n\r\n",
                    addr.port()
                ),
            )
        })
        .collect();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(health_within(addr, Duration::from_secs(3)), Some(200));
    // Stopping must not wait on the stalled clients either.
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        server.stop();
        let _ = done_tx.send(());
    });
    assert!(
        done_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "stop() hung on stalled connections"
    );
    drop(held);
}

#[test]
fn stalled_bodies_get_408_and_free_their_slots() {
    let (tx, rx) = mpsc::sync_channel(64);
    let app = spawn_app(rx, Core::new(TranslationCode::new("KJV").unwrap()));
    let cfg = HttpConfig {
        bind: LOOPBACK,
        port: 0,
        io_timeout: Duration::from_millis(300),
        ..Default::default()
    };
    let per_peer = cfg.max_connections_per_peer;
    let server = HttpServer::start(cfg, tx, app.status.clone()).unwrap();
    let addr = server.local_addr();
    // Allowed to send a command (no token on loopback), but the body never completes.
    let stall = || {
        stalled(
            addr,
            &format!(
                "POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: 2000\r\n\r\n{{\"comm",
                addr.port()
            ),
        )
    };
    let mut held: Vec<TcpStream> = (0..per_peer - 1).map(|_| stall()).collect();
    assert_eq!(
        health_within(addr, Duration::from_secs(3)),
        Some(200),
        "stalled requests must not block other clients"
    );
    // One more fills this address's share; all of them are released by the deadline.
    held.push(stall());
    thread::sleep(Duration::from_millis(700));
    assert_eq!(health_within(addr, Duration::from_secs(3)), Some(200));
    let mut first = held.remove(0);
    first
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut out = String::new();
    let _ = first.read_to_string(&mut out);
    assert!(out.starts_with("HTTP/1.1 408 "), "got {out:?}");
    assert!(app.seen.lock().unwrap().is_empty());
}

#[test]
fn slow_or_oversized_headers_are_cut_off() {
    let (tx, rx) = mpsc::sync_channel(64);
    let app = spawn_app(rx, Core::new(TranslationCode::new("KJV").unwrap()));
    let cfg = HttpConfig {
        bind: LOOPBACK,
        port: 0,
        io_timeout: Duration::from_millis(300),
        ..Default::default()
    };
    let server = HttpServer::start(cfg, tx, app.status.clone()).unwrap();
    let addr = server.local_addr();
    // Headers that never finish: the connection is closed at the deadline.
    let mut slow = stalled(
        addr,
        "GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Slow: ",
    );
    slow.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut out = Vec::new();
    assert!(
        slow.read_to_end(&mut out).is_ok(),
        "server did not close a connection with unfinished headers"
    );
    assert!(out.is_empty());
    let huge = raw(
        addr,
        &format!(
            "GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Pad: {}\r\nConnection: close\r\n\r\n",
            "a".repeat(20_000)
        ),
    );
    assert_eq!(huge.code, 431);
    // A length that does not parse, two lengths, and chunked bodies are refused, never guessed at.
    for (extra, want) in [
        ("Content-Length: 5\r\nContent-Length: 27\r\n", 400),
        ("Content-Length: -1\r\n", 400),
        ("Content-Length: 99999999999999999999999999\r\n", 413),
        ("Transfer-Encoding: chunked\r\n", 411),
    ] {
        let r = raw(
            addr,
            &format!(
                "POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{extra}Connection: close\r\n\r\n{{\"command\":\"clear\"}}"
            ),
        );
        assert_eq!(r.code, want, "{extra}");
    }
    assert!(app.seen.lock().unwrap().is_empty());
}

#[test]
fn two_host_headers_do_not_get_past_the_rebinding_check() {
    let (server, _app) = start(None, Core::new(TranslationCode::new("KJV").unwrap()));
    let r = raw(
        server.local_addr(),
        "GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(r.code, 403);
}

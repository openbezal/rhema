//! Remote control (CTL §3, CTL-30): off until turned on, this computer only until allowed, and what
//! has come in.

use rune::{El, LocalTime, Tx, col, row, text};

use super::super::widgets::{Size, Variant, button, grow, header_sub, zone, zone_header};
use super::parts::{body, group, half, note, segments, setting, state_line, toggle, typed_box};
use crate::data::{self, DataRequest, RemoteCommand, RemoteState};
use crate::settings::{self, HTTP_PORT_ID, OSC_FROM_ID, OSC_PORT_ID};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, icons};

/// The clipboard forgets a copied code after this long.
const CODE_ON_CLIPBOARD: std::time::Duration = std::time::Duration::from_secs(90);

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let w = half(room);
    row()
        .gap(sp::S2)
        .child(control(s).w(w).h(hgt))
        .child(commands(s, w).w(w).h(hgt))
}

fn port(addr: &str) -> &str {
    addr.rsplit_once(':').map_or("", |(_, p)| p)
}

fn control(s: &AppState) -> El {
    let t = &*NAVE;
    let set = &s.ui.data.remote;
    let head = zone_header("Remote control", None)
        .child(grow())
        .child(header_sub(if set.on() { "On" } else { "Off" }));
    if s.ui.data.folder.is_none() {
        let demo = note("This is a demo, so other software cannot control it.");
        return zone("settings-remote")
            .child(head)
            .child(body("remote").child(demo));
    }
    let on = match &s.ui.data.remote_state {
        RemoteState::On {
            http,
            osc,
            host,
            token,
        } => Some((
            http.as_deref(),
            osc.as_deref(),
            host.as_deref(),
            token.as_ref(),
        )),
        _ => None,
    };
    let host = on
        .and_then(|o| o.2)
        .filter(|_| set.other_devices)
        .unwrap_or("127.0.0.1");
    let mut http = vec![toggle(
        "remote-http",
        "Commands over HTTP",
        "For Bitfocus Companion, Stream Deck and scripts.",
        set.http,
        |s, on| settings::set_remote(s, |r| r.http = on),
    )];
    http.push(setting(
        "Port",
        "",
        port_box(s, HTTP_PORT_ID, set.http_port),
    ));
    if let Some(addr) = on.and_then(|o| o.0) {
        http.push(address(
            "http",
            &format!("http://{host}:{}/api/v1", port(addr)),
        ));
    }
    let mut osc = vec![toggle(
        "remote-osc",
        "Commands over OSC",
        "For lighting desks and show control.",
        set.osc,
        |s, on| settings::set_remote(s, |r| r.osc = on),
    )];
    osc.push(setting("Port", "", port_box(s, OSC_PORT_ID, set.osc_port)));
    if let Some(addr) = on.and_then(|o| o.1) {
        let host = if set.osc_from.is_empty() { "127.0.0.1" } else { host };
        osc.push(address("osc", &format!("{host}:{}  /rhema/…", port(addr))));
    }
    if set.other_devices {
        let list = set
            .osc_from
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let shown = if list.is_empty() { "No other device yet" } else { &list };
        osc.push(setting(
            "Other devices allowed over OSC",
            "Their addresses, separated by commas.",
            typed_box(
                s,
                OSC_FROM_ID,
                "Other devices allowed over OSC",
                shown,
                list.clone(),
                208.0,
            ),
        ));
    }
    let who = [(false, "This computer only"), (true, "Other devices too")];
    let mut reach = vec![setting(
        "Who can connect",
        "",
        segments("reach", set.other_devices, &who, settings::reach),
    )];
    if set.other_devices {
        if set.http {
            reach.push(code(s, on.and_then(|o| o.3)));
            reach.push(state_line(
                t.ok,
                "HTTP only works for a device that sends the access code.",
            ));
        }
        if set.osc {
            reach.push(if set.osc_from.is_empty() {
                state_line(t.warn, "OSC has no code, so it only works on this computer until you list the devices you trust above.")
            } else {
                state_line(t.ok, "OSC has no code. It only works for the devices you listed.")
            }
            .key("osc-note"));
        }
    }
    let mut b = body("remote");
    if let RemoteState::Failed(why) = &s.ui.data.remote_state
        && set.on()
    {
        b = b.child(
            state_line(t.warn, format!("Remote control is not running: {why}."))
                .key("remote-failed"),
        );
    }
    zone("settings-remote").child(head).child(
        b.child(group("HTTP", http))
            .child(group("OSC", osc))
            .child(group("Access", reach)),
    )
}

fn port_box(s: &AppState, id: &'static str, port: u16) -> El {
    typed_box(s, id, "Port", &port.to_string(), port.to_string(), 72.0)
}

/// An address to give the other software, and a button that copies it.
fn address(way: &str, addr: &str) -> El {
    let copy = addr.split("  ").next().unwrap_or(addr).to_owned();
    let value = text(addr.to_owned())
        .font(ty::META)
        .color(NAVE.ink)
        .truncate();
    let b = button(None, Some(&icons::COPY), Variant::Quiet, Size::Small)
        .key(format!("copy-{way}"))
        .label("Copy the address")
        .help("Copy the address")
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            tx.copy(copy.clone());
            s.toast("Address copied");
        });
    setting(
        "Address",
        "",
        row()
            .gap(sp::S1)
            .items_center()
            .mr(-6.0)
            .child(value)
            .child(b),
    )
}

fn code(s: &AppState, code: Option<&data::Secret>) -> El {
    let t = &*NAVE;
    let Some(code) = code.cloned() else {
        return setting(
            "Access code",
            "",
            text("Being made…").font(ty::META).color(t.mute),
        );
    };
    let show = s.ui.settings.show_code;
    let shown = if show {
        code.expose(str::to_owned)
    } else {
        "•".repeat(12)
    };
    let small = |key: &str, label: &str| {
        button(Some(label), None, Variant::Quiet, Size::Small).key(key.to_owned())
    };
    let line = row()
        .items_center()
        .mr(-10.0)
        .child(
            small("code-show", if show { "Hide" } else { "Show" })
                .on_press(move |s: &mut AppState| s.ui.settings.show_code = !show),
        )
        .child(
            small("code-copy", "Copy").on_press(move |s: &mut AppState, tx: &mut Tx| {
                let _ = tx.copy_secret(code.expose(str::to_owned), CODE_ON_CLIPBOARD);
                s.toast("Access code copied");
            }),
        )
        .child(
            small("code-new", "Replace")
                .help("Make a new code. Devices using this one stop working.")
                .on_press(|s: &mut AppState| {
                    s.toast("New access code made. Enter it on your devices.");
                    data::ask(s, DataRequest::NewRemoteCode);
                }),
        );
    col()
        .gap(2.0)
        .child(setting("Access code", "", line))
        .child(
            text(shown)
                .key("access-code")
                .font(ty::META)
                .color(if show { t.ink } else { t.mute })
                .wrap(),
        )
}

fn commands(s: &AppState, w: f32) -> El {
    let t = &*NAVE;
    let list = &s.ui.data.commands;
    let z = zone("settings-commands").child(
        zone_header("Recent commands", Some(list.len()))
            .child(grow())
            .child(header_sub(format!("Last {} received", data::COMMANDS_KEPT))),
    );
    if list.is_empty() {
        return z.child(
            col()
                .grow(1.0)
                .items_center()
                .justify_center()
                .gap(sp::S1)
                .px(sp::S4)
                .child(
                    text("Nothing received yet")
                        .font(ty::BASE_MEDIUM)
                        .color(t.soft),
                )
                .child(note(
                    "What other software asks Rhema to do is listed here, with who asked.",
                )),
        );
    }
    let wide = w >= 560.0;
    let rows = list
        .iter()
        .enumerate()
        .map(move |(i, c)| command(i, c, wide));
    z.child(
        col()
            .key("commands")
            .px(sp::S2)
            .pb(sp::S2)
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .children(rows),
    )
}

fn command(i: usize, c: &RemoteCommand, wide: bool) -> El {
    let t = &*NAVE;
    let at = LocalTime::at(c.at_ms);
    let cell = |s: &str, w: f32| {
        text(s.to_owned())
            .font(ty::META)
            .color(t.mute)
            .w(w)
            .truncate()
    };
    let good = c.said == "applied";
    let mut it = row()
        .key(format!("command-{i}"))
        .px(sp::S2)
        .min_h(30.0)
        .gap(sp::S3)
        .items_center()
        .radius(r::SM)
        .child(cell(
            &format!("{:02}:{:02}:{:02}", at.hour, at.minute, at.second),
            56.0,
        ))
        .child(
            text(c.command.clone())
                .font(ty::BASE_MEDIUM)
                .color(t.ink)
                .w(120.0)
                .truncate(),
        )
        .child(
            text(if good {
                "Done".to_owned()
            } else {
                capital(&c.said)
            })
            .font(ty::META)
            .color(if good { t.ok } else { t.soft })
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        );
    if wide {
        it = it.child(cell(&c.way, 36.0));
    }
    it.child(row().w(96.0).justify_end().child(text(c.from.clone()).font(ty::META).color(t.mute).truncate()))
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

//! OSC remote control over UDP (CTL §3 "OSC").
//!
//! Address `/rhema/<command>` for every wire command; bundles are walked recursively. OSC has no
//! reply channel and no auth field: in LAN mode an optional source-IP allowlist applies. Extra
//! arguments to argument-free commands are ignored.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rhema_core::Action;
use rosc::{OscMessage, OscPacket, OscType};

use crate::command::{CommandError, ValueKind, WireValue, parse_command, spec};
use crate::{Proto, REMOTE_SOURCE, RemoteRequest};

const PREFIX: &str = "/rhema/";

#[derive(Clone, Debug)]
pub struct OscConfig {
    /// `127.0.0.1` by default.
    pub bind: IpAddr,
    /// `8000` by default; `0` picks a free port (tests).
    pub port: u16,
    /// When non-empty, packets from other source addresses are ignored.
    pub allowlist: Vec<IpAddr>,
}

impl Default for OscConfig {
    fn default() -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 8000,
            allowlist: Vec::new(),
        }
    }
}

fn wire_value(arg: Option<&OscType>) -> WireValue {
    match arg {
        None => WireValue::None,
        Some(OscType::Bool(b)) => WireValue::Bool(*b),
        Some(OscType::Int(i)) => WireValue::Int(i64::from(*i)),
        Some(OscType::Long(l)) => WireValue::Int(*l),
        Some(OscType::Float(f)) => WireValue::Float(f64::from(*f)),
        Some(OscType::Double(d)) => WireValue::Float(*d),
        Some(OscType::String(s)) => WireValue::Str(s.clone()),
        Some(other) => WireValue::Unsupported(format!("{other:?}")),
    }
}

/// Maps one OSC message to a command (wire name + action).
pub fn parse_message(msg: &OscMessage) -> Result<(&'static str, Action), CommandError> {
    let name = msg
        .addr
        .strip_prefix(PREFIX)
        .ok_or_else(|| CommandError::Unknown(msg.addr.clone()))?;
    let spec = spec(name).ok_or_else(|| CommandError::Unknown(name.to_owned()))?;
    let value = if spec.value == ValueKind::None {
        WireValue::None
    } else {
        wire_value(msg.args.first())
    };
    Ok((spec.name, parse_command(name, value)?))
}

/// Flattens a packet (bundles recursively) into messages, in order.
pub fn messages(packet: OscPacket, out: &mut Vec<OscMessage>) {
    match packet {
        OscPacket::Message(m) => out.push(m),
        OscPacket::Bundle(b) => {
            for p in b.content {
                messages(p, out);
            }
        }
    }
}

/// A running OSC listener. Dropping it stops it.
pub struct OscServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl OscServer {
    pub fn start(cfg: OscConfig, tx: SyncSender<RemoteRequest>) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddr::new(cfg.bind, cfg.port))?;
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
        let addr = socket.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("remote-osc".into())
            .spawn(move || run(&socket, &cfg, &tx, &flag))?;
        tracing::info!(target: "rhema::remote", "OSC remote listening on {addr}");
        Ok(Self {
            addr,
            stop,
            thread: Some(thread),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
            tracing::info!(target: "rhema::remote", "OSC remote stopped");
        }
    }
}

impl Drop for OscServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// OSC has no authentication, so anything a stranger can make us log is rate limited: one line a
/// second per kind, with a count of the ones left out. Otherwise a flood of junk packets would
/// push the real history out of the rotated log.
#[derive(Default)]
struct Throttle {
    next: Option<Instant>,
    suppressed: u64,
}

impl Throttle {
    const EVERY: Duration = Duration::from_secs(1);

    /// `Some(lines left out since the last one)` when a line may be written now.
    fn allow(&mut self, now: Instant) -> Option<u64> {
        if self.next.is_some_and(|t| now < t) {
            self.suppressed += 1;
            return None;
        }
        self.next = Some(now + Self::EVERY);
        Some(std::mem::take(&mut self.suppressed))
    }
}

fn run(socket: &UdpSocket, cfg: &OscConfig, tx: &SyncSender<RemoteRequest>, stop: &AtomicBool) {
    let mut buf = vec![0u8; rosc::decoder::MTU];
    let (mut rejected_log, mut full_log) = (Throttle::default(), Throttle::default());
    while !stop.load(Ordering::Acquire) {
        let (n, peer) = match socket.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => {
                tracing::debug!(target: "rhema::remote", "osc recv error: {e}");
                continue;
            }
        };
        if !cfg.allowlist.is_empty() && !cfg.allowlist.contains(&peer.ip()) {
            tracing::debug!(target: "rhema::remote", "osc packet from {peer} not in allowlist");
            continue;
        }
        let Some(bytes) = buf.get(..n) else { continue };
        let packet = match rosc::decoder::decode_udp(bytes) {
            Ok((_, p)) => p,
            Err(e) => {
                tracing::debug!(target: "rhema::remote", "osc decode error from {peer}: {e:?}");
                continue;
            }
        };
        let mut msgs = Vec::new();
        messages(packet, &mut msgs);
        for m in &msgs {
            match parse_message(m) {
                Ok((wire, action)) => {
                    let req = RemoteRequest {
                        action,
                        source: REMOTE_SOURCE,
                        wire,
                        proto: Proto::Osc,
                        peer,
                        reply: None,
                        abandoned: Arc::default(),
                    };
                    match tx.try_send(req) {
                        Ok(()) => {}
                        Err(TrySendError::Full(_)) => {
                            if let Some(more) = full_log.allow(Instant::now()) {
                                tracing::warn!(target: "rhema::remote", "remote queue full, dropped OSC {wire} from {peer} (+{more} not logged)")
                            }
                        }
                        Err(TrySendError::Disconnected(_)) => return,
                    }
                }
                Err(e) => {
                    if let Some(more) = rejected_log.allow(Instant::now()) {
                        // The address is whatever the sender wrote: escape and bound it.
                        let addr: String = m.addr.chars().take(64).collect();
                        tracing::info!(target: "rhema::remote", "OSC {addr:?} from {peer} rejected: {e} (+{more} not logged)")
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_rejected_packets_logs_one_line_a_second() {
        let mut t = Throttle::default();
        let start = Instant::now();
        assert_eq!(t.allow(start), Some(0));
        for i in 1..=10_000u32 {
            assert_eq!(t.allow(start + Duration::from_micros(u64::from(i))), None);
        }
        assert_eq!(t.allow(start + Throttle::EVERY), Some(10_000));
        assert_eq!(t.allow(start + Throttle::EVERY * 2), Some(0));
    }
}

// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

//! The phone's one connection: the Mac's phone door over Tailscale.
//!
//! Wire: newline-delimited JSON, documented beside the Mac side in bboxy450-term
//! `crates/bbt-mux/src/phone_door.rs`. One thread owns the socket. It pages
//! questions and seats, forwards answers and steering messages, and redials
//! while the Mac is unreachable: after a jittered delay that doubles to a cap,
//! never while the app is in the background, and at once when it is opened.
//! Opening the app also checks a live connection, because a socket that died
//! during suspension reports nothing.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const RETRY_BASE: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(60);
/// A connection that lasted this long starts the delays over; a shorter one does not.
const STEADY: Duration = Duration::from_secs(30);
/// How long a connection may stay silent after the app is opened.
const RESUME_PROBE: Duration = Duration::from_secs(4);
const RESUME_SILENT: &str = "no answer after resume";

/// The wait before redial number `failures`: between half and all of a ceiling
/// that doubles from two seconds to a minute. `random` is in `0.0..=1.0`; the
/// spread keeps several phones and several Macs from dialing in step.
fn retry_delay(failures: u32, random: f64) -> Duration {
    let ceiling = RETRY_MAX.min(RETRY_BASE * 2u32.saturating_pow(failures.clamp(1, 16)));
    ceiling.mul_f64(0.5 + 0.5 * random.clamp(0., 1.))
}

fn random() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    bits as f64 / u64::MAX as f64
}

/// Whether the app is open, shared between the event loop and a link thread.
#[derive(Default)]
struct Gate {
    /// (in the background, times the app was opened)
    state: Mutex<(bool, u64)>,
    changed: Condvar,
}

impl Gate {
    fn set(&self, background: bool) {
        let mut state = self.state.lock().unwrap();
        state.0 = background;
        if !background {
            state.1 += 1;
        }
        self.changed.notify_all();
    }
    fn opens(&self) -> u64 {
        self.state.lock().unwrap().1
    }
    /// Wait out a redial delay. It does not end while the app is in the
    /// background: the system cuts a closed app's sockets, so dialing there only
    /// costs battery. True when the app was opened meanwhile: dial now.
    fn pause(&self, delay: Duration) -> bool {
        let mut state = self.state.lock().unwrap();
        let seen = state.1;
        let end = Instant::now() + delay;
        loop {
            if state.1 != seen {
                return true;
            }
            if state.0 {
                state = self.changed.wait(state).unwrap();
                continue;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self.changed.wait_timeout(state, left).unwrap().0;
        }
    }
}

/// A Mac this phone may dial, from its `bboxy://pair?...` link.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Pair {
    pub(crate) host: String,
    pub(crate) token: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) desktop: Option<String>,
    #[serde(default)]
    pub(crate) slot: String,
}

// The host tests exercise parsing only; the app stores the pair on the phone.
#[cfg_attr(test, allow(dead_code))]
impl Pair {
    /// `bboxy://pair?host=100.x.y.z:47450&token=<64 hex>&name=<mac>`
    pub(crate) fn from_url(url: &str) -> Option<Self> {
        let query = url.strip_prefix("bboxy://pair?")?;
        let mut pair = Pair {
            host: String::new(),
            token: String::new(),
            name: "Mac".into(),
            ..Self::default()
        };
        for part in query.split('&') {
            let (key, value) = part.split_once('=')?;
            match key {
                "desktop" => {
                    crate::relay::hex::<32>(value)?;
                    if pair.desktop.replace(value.into()).is_some() {
                        return None;
                    }
                    pair.slot = op_id();
                }
                "host" => pair.host = value.into(),
                "token" => pair.token = value.into(),
                "name" => pair.name = value.replace("%20", " "),
                _ => {}
            }
        }
        let token_ok = pair.token.len() == 64 && pair.token.bytes().all(|b| b.is_ascii_hexdigit());
        (token_ok && pair.host.contains(':')).then_some(pair)
    }

    pub(crate) fn label(&self) -> String {
        match &self.desktop {
            Some(pin) => format!(
                "{} · {}",
                self.name,
                pin.chars().take(8).collect::<String>()
            ),
            None => self.name.clone(),
        }
    }

    /// Where the paired Macs are kept; `pair.json` held the one Mac of earlier builds.
    fn path(file: &str) -> Option<PathBuf> {
        if cfg!(target_os = "ios") {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Documents").join(file))
        } else {
            None
        }
    }

    /// Every paired Mac, the one last open first.
    pub(crate) fn load_all() -> Vec<Self> {
        let read = |file: &str| std::fs::read(Self::path(file)?).ok();
        if let Some(all) = read("pairs.json") {
            return serde_json::from_slice(&all).unwrap_or_default();
        }
        read("pair.json")
            .and_then(|one| serde_json::from_slice(&one).ok())
            .into_iter()
            .collect()
    }

    pub(crate) fn save_all(pairs: &[Self]) -> std::io::Result<()> {
        let path =
            Self::path("pairs.json").ok_or_else(|| std::io::Error::other("no app storage"))?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, serde_json::to_vec(pairs)?)
    }
}

pub(crate) enum Outgoing {
    Mirror(Value),
    Answer {
        seat: String,
        generation: u64,
        item: String,
        op_id: String,
        reply: Value,
    },
    Steer {
        seat: String,
        text: String,
    },
    /// A swarm-control request (`spawn`, `role`, `close`, `archive`) carrying its `op_id`.
    Control(Value),
    /// Watch this swarm's Tasks and Chat.
    Board {
        swarm: String,
    },
    /// A message to every open seat of a swarm; answered as a steer.
    Say {
        swarm: String,
        text: String,
    },
}

pub(crate) enum Incoming {
    Ready(Sender<Outgoing>),
    Attached(String, String),
    Tick,
    Mirror(Value),
    Status(String),
    Questions(Vec<Value>),
    Seats(Vec<Value>),
    /// Every live swarm on the Mac (`{id,name,cwd}`), with or without seats.
    Swarms(Vec<Value>),
    /// The Mac's usage sample: AI tool limits and machine load.
    Usage(Value),
    /// A steering message was delivered, or refused with `error`.
    Steered {
        error: Option<String>,
    },
    Answered {
        op_id: String,
        error: Option<String>,
    },
    /// What this Mac can spawn: harnesses with their roles, and folders in use.
    Catalog(Value),
    /// A swarm-control request finished, or was refused with `error`.
    Done {
        op_id: String,
        error: Option<String>,
    },
    /// The watched swarm's tasks and recent chat (`{swarm,tasks,messages,notes}`).
    Board(Value),
}

pub(crate) struct Link {
    pub(crate) rx: Receiver<Incoming>,
    gate: Arc<Gate>,
}

impl Link {
    /// Start dialing `pair`; `wake` is called after every incoming message.
    pub(crate) fn start(pair: Pair, wake: impl Fn() + Send + 'static) -> Self {
        let (incoming, rx) = channel();
        let gate = Arc::new(Gate::default());
        let shared = gate.clone();
        std::thread::Builder::new()
            .name("bboxy-link".into())
            .spawn(move || run(pair, incoming, wake, &shared))
            .expect("link thread");
        Self { rx, gate }
    }

    /// The app was opened: redial at once, and check a connection that is up.
    pub(crate) fn foreground(&self) {
        self.gate.set(false);
    }

    /// The app left the screen: a live connection stays, redialing stops.
    pub(crate) fn background(&self) {
        self.gate.set(true);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // A link parked in the background would otherwise never see it was dropped.
        self.gate.set(false);
    }
}

fn run(pair: Pair, incoming: Sender<Incoming>, wake: impl Fn(), gate: &Gate) {
    let say = |message: Incoming| {
        let alive = incoming.send(message).is_ok();
        wake();
        alive
    };
    let mut failures = 0;
    loop {
        if !say(Incoming::Status(format!("Connecting to {}…", pair.name))) {
            return;
        }
        let mut up = None;
        let error = match session(&pair, &say, gate, &mut up) {
            Ok(()) => return, // the app dropped the link
            Err(error) => error,
        };
        if !say(Incoming::Status(format!(
            "{} unreachable · {error}",
            pair.name
        ))) {
            return;
        }
        if error == RESUME_SILENT {
            failures = 0;
            continue;
        }
        let lasted = up.is_some_and(|at: Instant| at.elapsed() >= STEADY);
        failures = if lasted { 1 } else { failures + 1 };
        if gate.pause(retry_delay(failures, random())) {
            failures = 0;
        }
    }
}

fn session(
    pair: &Pair,
    say: &dyn Fn(Incoming) -> bool,
    gate: &Gate,
    up: &mut Option<Instant>,
) -> Result<(), String> {
    let mut opens = gate.opens();
    let mut probe = None;
    let (mut reader, mut stream) = crate::relay::connect(pair, true)?;
    *up = Some(Instant::now());
    // Drop the entire write queue on disconnect. Only a fresh hello supplies a sender.
    let (tx, outgoing) = channel();
    if !say(Incoming::Ready(tx)) {
        return Ok(());
    }
    if !say(Incoming::Status(format!("Connected to {}", pair.name))) {
        return Ok(());
    }

    if let Some(pin) = &pair.desktop {
        say(Incoming::Attached(op_id(), pin.clone()));
    }
    let mut tick = Instant::now();
    let mut received = tick;
    let mut waiting = std::collections::HashMap::new();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut write = |stream: &mut TcpStream, value: Value| -> Result<(), String> {
        let mut line = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        line.push(b'\n');
        if value.get("mirror").is_some() && line.len() > 65536 {
            return Err("mirror request too large".into());
        }
        stream.write_all(&line).map_err(|e| e.to_string())
    };
    write(&mut stream, json!({"questions":{}}))?;
    write(&mut stream, json!({"seats":{}}))?;
    write(&mut stream, json!({"usage":{}}))?;
    write(&mut stream, json!({"catalog":{}}))?;
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;

    let mut line = Vec::new();
    loop {
        if received.elapsed() >= Duration::from_secs(30)
            || waiting
                .values()
                .any(|at: &Instant| at.elapsed() >= Duration::from_secs(30))
        {
            return Err("heartbeat missed".into());
        }
        // Opened again: ask once and expect any line back soon. Thirty seconds of
        // a dead socket is too long to show a stale list as live.
        let now = gate.opens();
        if now != opens {
            opens = now;
            write(&mut stream, json!({"questions":{}}))?;
            probe = Some(Instant::now());
        }
        if probe.is_some_and(|at: Instant| at.elapsed() >= RESUME_PROBE) {
            return Err(RESUME_SILENT.into());
        }
        if tick.elapsed() >= Duration::from_secs(if pair.desktop.is_some() { 1 } else { 10 }) {
            tick = Instant::now();
            if pair.desktop.is_some() {
                if !say(Incoming::Tick) {
                    return Ok(());
                }
            } else {
                write(&mut stream, json!({"questions":{}}))?;
            }
        }
        loop {
            match outgoing.try_recv() {
                Ok(Outgoing::Mirror(request)) => {
                    if pair.desktop.is_some() {
                        write(&mut stream, json!({"mirror":request}))?;
                    }
                }
                Ok(Outgoing::Answer {
                    seat,
                    generation,
                    item,
                    op_id,
                    reply,
                }) => {
                    waiting.insert(op_id.clone(), Instant::now());
                    write(
                        &mut stream,
                        json!({"answer":{"seat":seat,"generation":generation,"item":item,"op_id":op_id,"reply":reply}}),
                    )?;
                }
                Ok(Outgoing::Steer { seat, text }) => {
                    write(&mut stream, json!({"steer":{"seat":seat,"text":text}}))?
                }
                Ok(Outgoing::Control(request)) => write(&mut stream, request)?,
                Ok(Outgoing::Board { swarm }) => {
                    write(&mut stream, json!({"board":{"swarm":swarm}}))?
                }
                Ok(Outgoing::Say { swarm, text }) => {
                    write(&mut stream, json!({"say":{"swarm":swarm,"text":text}}))?
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        // A timeout keeps the bytes read so far in `line`; the next call continues it.
        match reader
            .by_ref()
            .take((1 << 20) + 1 - line.len() as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => return Err("closed".into()),
            Ok(_) if line.ends_with(b"\n") => {
                let value: Value = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
                if value.get("mirror").is_some() && line.len() > 65536 {
                    return Err("mirror frame too large".into());
                }
                if let Some(op) = value["answer"]["op_id"].as_str() {
                    waiting.remove(op);
                }
                received = Instant::now();
                probe = None;
                line.clear();
                if !dispatch(value, pair, &mut stream, &mut write, say)? {
                    return Ok(());
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.to_string()),
        }
        if line.len() > 1 << 20 {
            return Err("reply too long".into());
        }
    }
}

type Writer<'a> = dyn FnMut(&mut TcpStream, Value) -> Result<(), String> + 'a;

fn dispatch(
    value: Value,
    pair: &Pair,
    stream: &mut TcpStream,
    write: &mut Writer,
    say: &dyn Fn(Incoming) -> bool,
) -> Result<bool, String> {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let alive = if let Some(error) = value.get("error") {
        let error = text(error).unwrap_or_else(|| error.to_string());
        // Only a refused pairing ends the session. An older Mac answers a request it
        // does not know with an error; the rest of the link keeps working.
        if error.contains("not paired") {
            return Err(error);
        }
        true
    } else if let Some(reply) = value.get("mirror")
        && pair.desktop.is_some()
    {
        say(Incoming::Mirror(reply.clone()))
    } else if let Some(items) = value.get("questions").and_then(Value::as_array) {
        say(Incoming::Questions(items.clone()))
    } else if let Some(rows) = value.get("seats").and_then(Value::as_array) {
        // A Mac that knows its swarms sends them beside the seats.
        if let Some(swarms) = value.get("swarms").and_then(Value::as_array) {
            say(Incoming::Swarms(swarms.clone()));
        }
        say(Incoming::Seats(rows.clone()))
    } else if let Some(usage) = value.get("usage") {
        say(Incoming::Usage(usage.clone()))
    } else if let Some(board) = value.get("board") {
        say(Incoming::Board(board.clone()))
    } else if let Some(catalog) = value.get("catalog") {
        say(Incoming::Catalog(catalog.clone()))
    } else if let Some(done) = value.get("done") {
        say(Incoming::Done {
            op_id: done.get("op_id").and_then(text).unwrap_or_default(),
            error: done.get("error").and_then(text),
        })
    } else if value.get("changed").is_some() {
        write(stream, json!({"questions":{}}))?;
        true
    } else if let Some(steer) = value.get("steer") {
        say(Incoming::Steered {
            error: steer.get("error").and_then(text),
        })
    } else if let Some(answer) = value.get("answer") {
        let error = answer.get("error").and_then(text).or_else(|| {
            let result = &answer["result"];
            match result.get("status").and_then(Value::as_str) {
                Some("applied") => None,
                Some("already_answered") => Some("already answered".into()),
                Some(other) => Some(other.replace('_', " ")),
                None => Some("unknown".into()),
            }
        });
        say(Incoming::Answered {
            op_id: answer.get("op_id").and_then(text).unwrap_or_default(),
            error,
        })
    } else {
        true
    };
    Ok(alive)
}

/// A ULID-shaped operation ID: 48 bits of milliseconds and 80 random bits, Crockford base32.
pub(crate) fn op_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(ms);
    let high = hasher.finish() as u128;
    hasher.write_u64(0x9e37_79b9_7f4a_7c15);
    let low = hasher.finish() as u128;
    let random = ((high << 64) | low) & ((1u128 << 80) - 1);
    let mut value = (ms & ((1u128 << 48) - 1)) << 80 | random;
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut out = [0u8; 26];
    for slot in out.iter_mut().rev() {
        *slot = ALPHABET[(value & 31) as usize];
        value >>= 5;
    }
    String::from_utf8(out.to_vec()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    #[test]
    fn parses_pairing_links_and_refuses_bad_ones() {
        let token = "ab".repeat(32);
        let pair = Pair::from_url(&format!(
            "bboxy://pair?host=100.1.2.3:47450&token={token}&name=mini"
        ))
        .unwrap();
        assert_eq!(
            pair,
            Pair {
                host: "100.1.2.3:47450".into(),
                token: token.clone(),
                name: "mini".into(),
                ..Pair::default()
            }
        );
        assert!(Pair::from_url(&format!("bboxy://pair?host=100.1.2.3&token={token}")).is_none());
        assert!(Pair::from_url("bboxy://pair?host=100.1.2.3:1&token=short").is_none());
        assert!(Pair::from_url(&format!("https://pair?host=a:1&token={token}")).is_none());
    }

    #[test]
    fn mirror_proves_the_pin_before_receiving_any_token() {
        use ed25519_dalek::{Signer, SigningKey};
        use std::net::TcpListener;
        let key = SigningKey::from_bytes(&[7; 32]);
        let pin: String = key
            .verifying_key()
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "bboxy://pair?host={}&token={}&desktop=",
            listener.local_addr().unwrap(),
            "ab".repeat(32)
        );
        assert!(Pair::from_url(&format!("{url}bad")).is_none());
        let pair = Pair::from_url(&format!("{url}{pin}")).unwrap();
        let saved: Pair = serde_json::from_value(json!(pair)).unwrap();
        assert_eq!(pair, saved);
        let slot = pair.slot.clone();
        let door = std::thread::spawn(move || {
            let mut previous = String::new();
            for valid in [false, true] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let line = lines.next().unwrap().unwrap();
                assert!(!line.contains("token"));
                let challenge: Value = serde_json::from_str(&line).unwrap();
                let nonce = challenge["challenge"]["nonce"].as_str().unwrap();
                assert_eq!(nonce.len(), 64);
                assert_ne!(nonce, previous);
                previous = nonce.into();
                let signed = if valid { nonce } else { "old" };
                let signature: String = key
                    .sign(format!("bboxy-phone-mirror/1:{signed}").as_bytes())
                    .to_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                writeln!(
                    stream,
                    "{}",
                    json!({"proof":{"desktop":pin,"mirror":1,"signature":signature}})
                )
                .unwrap();
                if !valid {
                    assert!(lines.next().is_none());
                    continue;
                }
                let hello: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                assert_eq!(hello["hello"]["slot"], slot);
                assert_eq!(hello["hello"]["mirror"], 1);
                writeln!(stream, "{}", json!({"hello":{"mirror":1,"desktop":pin}})).unwrap();
                for local in ["questions", "seats", "usage", "catalog"] {
                    let msg: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                    assert!(msg.get(local).is_some());
                }
                let routes: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                assert_eq!(routes["mirror"]["method"], "routes");
                writeln!(
                    stream,
                    "{}",
                    json!({"mirror":{"id":routes["mirror"]["id"],"desktop":pin,"routes":[]}})
                )
                .unwrap();
            }
        });
        assert!(crate::relay::connect(&pair, true).is_err());
        let link = Link::start(saved, || {});
        let mut ui = crate::inbox::Inbox::paired("desktop");
        let mut old = None;
        loop {
            let msg = link.rx.recv_timeout(Duration::from_secs(5)).unwrap();
            match &msg {
                Incoming::Ready(tx) => old = Some(tx.clone()),
                Incoming::Mirror(v) => {
                    assert_eq!(v["routes"], json!([]));
                    break;
                }
                Incoming::Status(s) if s.contains("unreachable") => panic!("{s}"),
                _ => {}
            }
            ui.receive(msg);
            if !ui.outbox.is_empty() {
                ui.pump(&link);
            }
        }
        let closed = link.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(closed,Incoming::Status(ref s) if s.contains("unreachable")));
        assert!(
            old.unwrap()
                .send(Outgoing::Mirror(json!({"method":"status"})))
                .is_err()
        );
        door.join().unwrap();
    }

    #[test]
    fn op_ids_are_ulid_shaped_and_distinct() {
        let (a, b) = (op_id(), op_id());
        assert_eq!(a.len(), 26);
        assert!(
            a.bytes()
                .all(|c| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&c))
        );
        assert!(
            a.as_bytes()[0] <= b'7',
            "a ULID's first character is at most 7"
        );
        assert_ne!(a, b);
    }

    /// A real socket: a scripted Mac door answers hello, pages, a steer and a change.
    #[test]
    fn talks_to_a_scripted_door() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let token = "cd".repeat(32);
        let door = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut out = stream;
            let mut next = || {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                serde_json::from_str::<Value>(&line).unwrap()
            };
            let hello = next();
            assert_eq!(hello["hello"]["token"], "cd".repeat(32));
            writeln!(out, "{}", json!({"hello":{"host":"mini"}})).unwrap();
            assert!(next().get("questions").is_some());
            assert!(next().get("seats").is_some());
            assert!(next().get("usage").is_some());
            assert!(next().get("catalog").is_some());
            for reply in [
                json!({"questions":[{"item":"q"}]}),
                json!({"catalog":{"harnesses":[{"kind":"codex"}],"folders":["/tmp"]}}),
                json!({"seats":[{"id":"s","name":"atlas"}]}),
            ] {
                writeln!(out, "{reply}").unwrap();
            }
            let steer = next();
            assert_eq!(steer["steer"]["text"], "summarise");
            writeln!(out, "{}", json!({"steer":{"seat":"s","message":"m"}})).unwrap();
            writeln!(out, "{}", json!({"changed":{}})).unwrap();
            assert!(next().get("questions").is_some(), "a change pages again");
            // A control request goes out as written and its refusal comes back by op_id.
            let close = next();
            assert_eq!(close["close"]["seat"], "s");
            writeln!(
                out,
                "{}",
                json!({"done":{"op_id":close["close"]["op_id"],"error":"no window"}})
            )
            .unwrap();
        });
        let link = Link::start(
            Pair {
                host,
                token,
                name: "mini".into(),
                ..Pair::default()
            },
            || {},
        );
        let mut seen = Vec::new();
        let mut writer = None;
        while seen.len() < 6 {
            match link.rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                Incoming::Ready(tx) => writer = Some(tx),
                Incoming::Status(s) if s.starts_with("Connected") => seen.push("connected"),
                Incoming::Questions(q) if q.len() == 1 => seen.push("questions"),
                Incoming::Seats(s) => {
                    assert_eq!(s[0]["name"], "atlas");
                    seen.push("seats");
                    writer
                        .as_ref()
                        .unwrap()
                        .send(Outgoing::Steer {
                            seat: "s".into(),
                            text: "summarise".into(),
                        })
                        .unwrap();
                }
                Incoming::Steered { error: None } => {
                    seen.push("steered");
                    writer
                        .as_ref()
                        .unwrap()
                        .send(Outgoing::Control(
                            json!({"close":{"seat":"s","op_id":"OP"}}),
                        ))
                        .unwrap();
                }
                Incoming::Catalog(c) if c["folders"][0] == "/tmp" => seen.push("catalog"),
                Incoming::Done { op_id, error } if op_id == "OP" => {
                    assert_eq!(error.as_deref(), Some("no window"));
                    seen.push("done");
                }
                _ => {}
            }
        }
        door.join().unwrap();
        assert_eq!(
            seen,
            [
                "connected",
                "questions",
                "catalog",
                "seats",
                "steered",
                "done"
            ]
        );
    }

    #[test]
    fn redial_delay_doubles_to_a_minute_and_is_spread() {
        let secs = |failures, random| retry_delay(failures, random).as_secs_f64();
        assert_eq!([secs(1, 0.), secs(1, 1.)], [1., 2.]);
        assert_eq!([secs(2, 0.), secs(2, 1.)], [2., 4.]);
        assert_eq!([secs(6, 0.), secs(6, 1.)], [30., 60.]);
        assert_eq!(
            secs(40, 1.),
            60.,
            "the ceiling holds however long the Mac is away"
        );
        assert_eq!(secs(0, 1.), 2., "a first redial still waits");
        for _ in 0..64 {
            assert!((0. ..=1.).contains(&random()));
        }
    }

    #[test]
    fn no_redial_in_the_background_and_opening_dials_at_once() {
        let gate = Arc::new(Gate::default());
        let began = Instant::now();
        assert!(
            !gate.pause(Duration::from_millis(30)),
            "an open app waits the delay out"
        );
        assert!(began.elapsed() >= Duration::from_millis(30));

        gate.set(true);
        let (done, waited) = channel();
        let parked = gate.clone();
        std::thread::spawn(move || done.send(parked.pause(Duration::from_millis(10))).unwrap());
        assert!(
            waited.recv_timeout(Duration::from_millis(300)).is_err(),
            "the delay must not end while the app is in the background"
        );
        gate.set(false);
        assert!(
            waited.recv_timeout(Duration::from_secs(5)).unwrap(),
            "opened: dial now"
        );

        // A long delay ends the moment the app is opened again.
        let waiting = gate.clone();
        let (done, waited) = channel();
        std::thread::spawn(move || done.send(waiting.pause(Duration::from_secs(600))).unwrap());
        std::thread::sleep(Duration::from_millis(50));
        gate.set(false);
        assert!(waited.recv_timeout(Duration::from_secs(5)).unwrap());
    }

    /// A socket that died while the app was suspended says nothing. Opening the app
    /// asks once, and a silent door is replaced in seconds, not at the 30 s heartbeat.
    #[test]
    fn a_door_silent_after_the_app_opens_is_redialed_at_once() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let (asked, probes) = channel();
        let door = std::thread::spawn(move || {
            let mut held = Vec::new();
            for round in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut out = stream.try_clone().unwrap();
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                writeln!(out, "{}", json!({"hello":{"host":"mini"}})).unwrap();
                for _ in 0..4 {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                }
                writeln!(out, "{}", json!({"questions":[]})).unwrap();
                if round == 0 {
                    // Read the probe, then answer nothing and keep the socket open.
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    asked.send(line.clone()).unwrap();
                }
                held.push(stream);
            }
        });
        let link = Link::start(
            Pair {
                host,
                token: "cd".repeat(32),
                name: "mini".into(),
                ..Pair::default()
            },
            || {},
        );
        // Dropping a session's writer would end the link, so each one is kept.
        let mut writers = Vec::new();
        let mut status = |want: &str| loop {
            match link.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                Incoming::Status(s) if s.contains(want) => break,
                Incoming::Questions(_) if want == "questions" => break,
                Incoming::Ready(tx) => writers.push(tx),
                _ => {}
            }
        };
        status("Connected");
        // Any line proves the socket alive, so the first page is read before the app
        // leaves and comes back.
        status("questions");
        link.background();
        let opened = Instant::now();
        link.foreground();
        assert!(
            probes
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .contains("questions")
        );
        status(RESUME_SILENT);
        status("Connected");
        assert!(
            opened.elapsed() < Duration::from_secs(12),
            "replaced after the probe, not the heartbeat: {:?}",
            opened.elapsed()
        );
        door.join().unwrap();
    }
}

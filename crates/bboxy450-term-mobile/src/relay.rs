// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md
//! A seat's harness socket, on the phone.
//!
//! The harness view dials a Unix socket. On the phone that socket is this relay: each
//! connection it accepts becomes one `{"harness":{"seat":…}}` pipe through the Mac's
//! phone door (bboxy450-term `crates/bbt-mux/src/phone_door.rs`) to the seat's own
//! socket. The view and its protocol are the harness's, unchanged.
//!
//! One thing cannot cross as bytes: an image the view staged in a local file
//! (`bboxy-intake:<path>`). The relay uploads that file with `{"blob":…}` and rewrites
//! the reference to the Mac path the door returned, before the turn goes on.

use crate::link::Pair;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

const INTAKE: &str = "bboxy-intake:";

pub(crate) fn hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut bytes = [0; N];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

fn admission(reader: &mut BufReader<TcpStream>) -> Result<Value, String> {
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    reader
        .by_ref()
        .take(65536)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    reader
        .get_ref()
        .set_read_timeout(None)
        .map_err(|e| e.to_string())?;
    if !line.ends_with('\n') {
        return Err("incomplete admission".into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}

/// Dial the door and pass admission. The reader has consumed only the hello reply.
pub(crate) fn dial(pair: &Pair) -> Result<(BufReader<TcpStream>, TcpStream), String> {
    connect(pair, false)
}

pub(crate) fn connect(
    pair: &Pair,
    main: bool,
) -> Result<(BufReader<TcpStream>, TcpStream), String> {
    let addr = pair
        .host
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("no address")?;
    let mut stream =
        TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| e.to_string())?;
    stream.set_nodelay(true).ok();
    let device = if cfg!(target_os = "ios") {
        "iPhone"
    } else {
        "Android"
    };
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut hello = json!({"token":pair.token,"device":device});
    if let Some(pin) = &pair.desktop {
        use ed25519_dalek::{Signature, VerifyingKey};
        let mut bytes = [0u8; 32];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .map_err(|e| e.to_string())?;
        let nonce: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        request(
            &mut stream,
            &json!({"challenge":{"nonce":nonce,"mirror":1}}),
        )?;
        let proof = &admission(&mut reader)?["proof"];
        let denied = "desktop proof refused";
        if proof["desktop"].as_str() != Some(pin) || proof["mirror"] != 1 {
            return Err(denied.into());
        }
        let key = VerifyingKey::from_bytes(&hex(pin).ok_or(denied)?).map_err(|_| denied)?;
        let sig =
            Signature::from_bytes(&hex(proof["signature"].as_str().ok_or(denied)?).ok_or(denied)?);
        key.verify_strict(format!("bboxy-phone-mirror/1:{nonce}").as_bytes(), &sig)
            .map_err(|_| denied)?;
        if main {
            hello["mirror"] = json!(1);
            hello["slot"] = json!(pair.slot);
        }
    }
    request(&mut stream, &json!({"hello":hello}))?;
    let hello = admission(&mut reader)?;
    if main
        && let Some(pin) = &pair.desktop
        && (hello["hello"]["desktop"].as_str() != Some(pin) || hello["hello"]["mirror"] != 1)
    {
        return Err("mirror negotiation refused".into());
    }
    if hello.get("hello").is_none() {
        return Err(hello["error"].as_str().unwrap_or("refused").to_owned());
    }
    stream.set_write_timeout(None).map_err(|e| e.to_string())?;
    Ok((reader, stream))
}

#[cfg(any(target_os = "ios", test))]
pub(crate) fn task_document(pair: &Pair, swarm: &str, id: &str) -> Result<String, String> {
    let (mut reader, mut stream) = dial(pair)?;
    request(&mut stream, &json!({"task_document":{"swarm":swarm,"id":id}}))?;
    reader.get_ref().set_read_timeout(Some(Duration::from_secs(12))).map_err(|e| e.to_string())?;
    let mut line = String::new();
    reader.by_ref().take(4 * 1024 * 1024 + 1).read_line(&mut line).map_err(|e| e.to_string())?;
    if !line.ends_with('\n') || line.len() > 4 * 1024 * 1024 { return Err("Invalid task response".into()); }
    let reply: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    let doc = &reply["task_document"];
    if let Some(reason) = doc["error"].as_str() { return Err(reason.into()); }
    if doc["id"].as_str() != Some(id) || doc["swarm"].as_str() != Some(swarm) {
        return Err("Task unavailable. Check the pairing and update the Mac app.".into());
    }
    let mut text = doc["body"].as_str().ok_or("Missing task body")?.to_owned();
    if doc["truncated"] == true { text.push_str("\n\n_The Mac returned a shortened document._"); }
    Ok(text)
}

fn request(stream: &mut TcpStream, value: &Value) -> Result<(), String> {
    let mut line = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    line.push(b'\n');
    stream.write_all(&line).map_err(|e| e.to_string())
}

fn reply(reader: &mut BufReader<TcpStream>) -> Result<Value, String> {
    reply_within(reader, Duration::from_secs(20))
}

fn reply_within(reader: &mut BufReader<TcpStream>, wait: Duration) -> Result<Value, String> {
    let mut line = String::new();
    reader.get_ref().set_read_timeout(Some(wait)).ok();
    let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
    reader.get_ref().set_read_timeout(None).ok();
    if n == 0 {
        return Err("closed".into());
    }
    serde_json::from_str(&line).map_err(|e| e.to_string())
}

/// A link chooses an artifact on the currently paired Mac. Its authority comes
/// from the saved pairing; links never select a host, token, path, or tool grant.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ArtifactLink {
    pub(crate) swarm: String,
    pub(crate) id: String,
    pub(crate) revision: Option<u64>,
}

impl ArtifactLink {
    pub(crate) fn parse(url: &str) -> Option<Self> {
        let mut parts = url.strip_prefix("bboxy://artifact/")?.split('/');
        let ulid = |s: &str| {
            s.len() == 26
                && s.as_bytes()[0] <= b'7'
                && s.bytes()
                    .all(|c| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&c))
        };
        let swarm = parts.next()?;
        let id = parts.next()?;
        if !ulid(swarm) || !ulid(id) {
            return None;
        }
        let revision = match parts.next() {
            Some(text) => Some(text.parse::<u64>().ok().filter(|n| *n > 0)?),
            None => None,
        };
        parts.next().is_none().then(|| Self {
            swarm: swarm.into(),
            id: id.into(),
            revision,
        })
    }
}

pub(crate) struct ArtifactWatch {
    pub(crate) rx: std::sync::mpsc::Receiver<Result<(u64, Vec<u8>), String>>,
    cancel: std::sync::mpsc::Sender<()>,
}
impl Drop for ArtifactWatch {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
    }
}

impl ArtifactWatch {
    pub(crate) fn start(pair: Pair, link: ArtifactLink, wake: fn()) -> std::io::Result<Self> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (cancel, stop) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("artifact-revisions".into())
            .spawn(move || {
                let mut known = None;
                let mut root = None;
                let mut last_error = None;
                loop {
                    match read_artifact(&pair, &link, known, root.as_deref()) {
                        Ok((scope, revision, bytes)) => {
                            root = Some(scope);
                            known = Some(revision);
                            last_error = None;
                            if !bytes.is_empty() {
                                if tx.send(Ok((revision, bytes))).is_err() {
                                    break;
                                }
                                wake();
                            }
                            if link.revision.is_some() {
                                break;
                            }
                        }
                        Err(reason) if last_error.as_ref() != Some(&reason) => {
                            last_error = Some(reason.clone());
                            if tx.send(Err(reason)).is_err() {
                                break;
                            }
                            wake();
                        }
                        Err(_) => {}
                    }
                    if !matches!(
                        stop.recv_timeout(Duration::from_secs(2)),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })?;
        Ok(Self { rx, cancel })
    }
}

pub(crate) fn read_artifact(
    pair: &Pair,
    link: &ArtifactLink,
    known: Option<u64>,
    root: Option<&str>,
) -> Result<(String, u64, Vec<u8>), String> {
    use sha2::{Digest, Sha256};
    let (mut reader, mut stream) = dial(pair)?;
    request(
        &mut stream,
        &json!({"artifact":{"swarm":link.swarm,"id":link.id,
        "revision":link.revision,"known":known,"root":root}}),
    )?;
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(12)))
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    (&mut reader)
        .take(65537)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > 65536 || !line.ends_with('\n') {
        return Err("invalid artifact reply".into());
    }
    let header: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    let h = &header["artifact"];
    if let Some(error) = h["error"].as_str().or_else(|| header["error"].as_str()) {
        return Err(error.into());
    }
    let revision = h["revision"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or("missing artifact revision")?;
    let scope = h["root"].as_str().ok_or("missing artifact workspace")?;
    let digest = h["digest"].as_str().ok_or("missing artifact digest")?;
    let valid_hash = |v: &str| {
        v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    };
    let len = h["len"]
        .as_u64()
        .filter(|n| *n <= crate::cartridge::MAX_BYTES as u64)
        .ok_or("artifact length out of bounds")? as usize;
    if h["id"].as_str() != Some(link.id.as_str())
        || !valid_hash(scope)
        || !valid_hash(digest)
        || root.is_some_and(|r| r != scope)
        || known.is_some_and(|n| revision < n)
        || link.revision.is_some_and(|n| n != revision)
        || (len == 0 && (known != Some(revision) || root != Some(scope)))
    {
        return Err("artifact revision or workspace disagrees".into());
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    if len > 0 && format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err("artifact digest disagrees".into());
    }
    Ok((scope.into(), revision, bytes))
}

/// Put `bytes` on the Mac and return its path there.
pub(crate) fn upload(pair: &Pair, kind: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    let (mut reader, mut stream) = dial(pair)?;
    request(
        &mut stream,
        &json!({"blob":{"kind":kind,"len":bytes.len(),"name":name}}),
    )?;
    stream.write_all(bytes).map_err(|e| e.to_string())?;
    let answer = reply(&mut reader)?;
    match answer["blob"]["path"].as_str() {
        Some(path) => Ok(path.to_owned()),
        None => Err(answer["blob"]["error"]
            .as_str()
            .unwrap_or("upload refused")
            .to_owned()),
    }
}

/// An image a seat named by path on the Mac (`file:///…`, `/…`, `~/…`): its raw bytes.
pub(crate) fn image(pair: &Pair, path: &str) -> Result<Vec<u8>, String> {
    let (mut reader, mut stream) = dial(pair)?;
    request(&mut stream, &json!({"image":{"path":path}}))?;
    let answer = reply(&mut reader)?;
    let Some(len) = answer["image"]["len"].as_u64() else {
        return Err(answer["image"]["error"]
            .as_str()
            .unwrap_or("image refused")
            .to_owned());
    };
    if len > 16 * 1024 * 1024 {
        return Err("image too large".into());
    }
    let mut bytes = vec![0u8; len as usize];
    reader.get_ref().set_read_timeout(Some(Duration::from_secs(30))).ok();
    reader.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// What was said in a recording (16 kHz mono 16-bit WAV): the Mac runs whisper.cpp on it.
pub(crate) fn transcribe(pair: &Pair, wav: &[u8]) -> Result<String, String> {
    let (mut reader, mut stream) = dial(pair)?;
    request(
        &mut stream,
        &json!({"blob":{"kind":"file","len":wav.len(),"name":"voice.wav"}}),
    )?;
    stream.write_all(wav).map_err(|e| e.to_string())?;
    let staged = reply(&mut reader)?;
    let Some(path) = staged["blob"]["path"].as_str() else {
        return Err(staged["blob"]["error"]
            .as_str()
            .unwrap_or("upload refused")
            .to_owned());
    };
    request(&mut stream, &json!({"transcribe":{"path":path}}))?;
    // The first recording after a restart waits for the model to load.
    let answer = reply_within(&mut reader, Duration::from_secs(300))?;
    match answer["transcribed"]["text"].as_str() {
        Some(text) => Ok(text.to_owned()),
        None if answer.get("transcribed").is_none() => {
            Err("update bboxy on the Mac to use voice".into())
        }
        None => Err(answer["transcribed"]["error"]
            .as_str()
            .unwrap_or("not transcribed")
            .to_owned()),
    }
}

/// Upload every locally staged image a frame refers to; true when one was rewritten.
fn carry_images(pair: &Pair, value: &mut Value) -> Result<bool, String> {
    match value {
        Value::Object(map) => {
            let local = map
                .get("uri")
                .and_then(Value::as_str)
                .and_then(|uri| uri.strip_prefix(INTAKE))
                .map(str::to_owned);
            let mut changed = false;
            if let Some(local) = local {
                let bytes = std::fs::read(&local).map_err(|e| e.to_string())?;
                let remote = upload(pair, "image", "", &bytes)?;
                map.insert("uri".into(), Value::String(format!("{INTAKE}{remote}")));
                changed = true;
            }
            for (_, child) in map.iter_mut() {
                changed |= carry_images(pair, child)?;
            }
            Ok(changed)
        }
        Value::Array(items) => {
            let mut changed = false;
            for child in items {
                changed |= carry_images(pair, child)?;
            }
            Ok(changed)
        }
        _ => Ok(false),
    }
}

/// One frame from the view, as it goes to the Mac.
fn outbound(pair: &Pair, line: Vec<u8>) -> Vec<u8> {
    if !line
        .windows(INTAKE.len())
        .any(|window| window == INTAKE.as_bytes())
    {
        return line;
    }
    let Ok(mut value) = serde_json::from_slice::<Value>(&line) else {
        return line;
    };
    // A failed upload leaves the local reference; the harness refuses that turn's
    // image and says so in the view.
    match carry_images(pair, &mut value) {
        Ok(true) => {
            let mut out = serde_json::to_vec(&value).unwrap_or(line);
            if out.last() != Some(&b'\n') {
                out.push(b'\n');
            }
            out
        }
        _ => line,
    }
}

fn pipe(pair: &Pair, seat: &str, local: UnixStream) -> Result<(), String> {
    let (mut reader, mut stream) = dial(pair)?;
    request(&mut stream, &json!({"harness":{"seat":seat}}))?;
    let opened = reply(&mut reader)?;
    if let Some(error) = opened["harness"]["error"].as_str() {
        return Err(error.to_owned());
    }
    let mut down = local.try_clone().map_err(|e| e.to_string())?;
    let closer = (stream.try_clone(), local.try_clone());
    // Mac → view: bytes as they come, starting with what the reader already holds.
    let inbound = std::thread::spawn(move || {
        let mut buffer = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if down.write_all(&buffer[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        if let (Ok(stream), Ok(local)) = closer {
            let _ = stream.shutdown(Shutdown::Both);
            let _ = local.shutdown(Shutdown::Both);
        }
    });
    // View → Mac: one frame at a time, so a staged image can be carried first.
    let mut up = BufReader::new(local);
    loop {
        let mut line = Vec::new();
        match up.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if stream.write_all(&outbound(pair, line)).is_err() {
                    break;
                }
            }
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
    let _ = up.get_ref().shutdown(Shutdown::Both);
    let _ = inbound.join();
    Ok(())
}

/// The local socket for one seat. Dropping it stops accepting and removes the file.
pub(crate) struct Relay {
    pub(crate) socket: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake the accept loop so it sees the flag.
        let _ = UnixStream::connect(&self.socket);
        let _ = std::fs::remove_file(&self.socket);
    }
}

impl Relay {
    /// Listen in `dir` under a short relative name: a simulator's container path is
    /// longer than a socket address may be, so the app's working directory is `dir`.
    pub(crate) fn start(pair: Pair, seat: String, dir: &std::path::Path) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("h{}.sock", NEXT.fetch_add(1, Ordering::Relaxed));
        let bind = if std::env::current_dir().is_ok_and(|cwd| cwd == dir) {
            PathBuf::from(&name)
        } else {
            dir.join(&name)
        };
        let _ = std::fs::remove_file(&bind);
        let listener = UnixListener::bind(&bind)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("bboxy-relay".into())
            .spawn(move || {
                for local in listener.incoming() {
                    if stopped.load(Ordering::Acquire) {
                        return;
                    }
                    let Ok(local) = local else { continue };
                    let (pair, seat) = (pair.clone(), seat.clone());
                    let _ = std::thread::Builder::new()
                        .name("bboxy-relay-pipe".into())
                        .spawn(move || {
                            // The view reconnects by itself; an error here is its cue.
                            let _ = pipe(&pair, &seat, local);
                        });
                }
            })?;
        Ok(Self { socket: bind, stop })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A scripted Mac door: admits, then serves one blob upload or one harness echo
    /// per connection.
    fn door(staged: PathBuf) -> (Pair, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pair = Pair {
            host: listener.local_addr().unwrap().to_string(),
            token: "ab".repeat(32),
            name: "mini".into(),
            ..Pair::default()
        };
        let handle = std::thread::spawn(move || {
            // The upload dials while the harness pipe is open: serve both at once.
            let (tx, rx) = std::sync::mpsc::channel();
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let (tx, staged) = (tx.clone(), staged.clone());
                std::thread::spawn(move || {
                    let mut out = stream.try_clone().unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    writeln!(out, "{}", json!({"hello":{"host":"mini"}})).unwrap();
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    let ask: Value = serde_json::from_str(&line).unwrap();
                    if let Some(blob) = ask.get("blob") {
                        let mut bytes = vec![0u8; blob["len"].as_u64().unwrap() as usize];
                        reader.read_exact(&mut bytes).unwrap();
                        std::fs::write(&staged, &bytes).unwrap();
                        tx.send(format!("blob {}", blob["kind"].as_str().unwrap()))
                            .unwrap();
                        writeln!(out, "{}", json!({"blob":{"path":staged}})).unwrap();
                    } else {
                        writeln!(
                            out,
                            "{}",
                            json!({"harness":{"seat":ask["harness"]["seat"]}})
                        )
                        .unwrap();
                        // The seat's socket: greet, then record the turn the view sends.
                        out.write_all(b"{\"v\":1}\n").unwrap();
                        line.clear();
                        reader.read_line(&mut line).unwrap();
                        tx.send(line.trim().to_owned()).unwrap();
                    }
                });
            }
            // The blob is staged before the turn that names it goes on.
            vec![rx.recv().unwrap(), rx.recv().unwrap()]
        });
        (pair, handle)
    }

    #[test]
    fn a_view_reaches_the_seat_and_a_staged_image_arrives_as_the_mac_path() {
        let dir = tempfile::tempdir().unwrap();
        let local_image = dir.path().join("01HZX");
        std::fs::write(&local_image, b"\x89PNG\r\n\x1a\npixels").unwrap();
        let staged = dir.path().join("on-the-mac");
        let (pair, door) = door(staged.clone());
        let relay = Relay::start(pair, "seat-1".into(), dir.path()).unwrap();

        let view = UnixStream::connect(&relay.socket).unwrap();
        let mut hello = String::new();
        let mut reader = BufReader::new(view.try_clone().unwrap());
        reader.read_line(&mut hello).unwrap();
        assert_eq!(
            hello, "{\"v\":1}\n",
            "the seat's bytes reach the view as sent"
        );

        let turn = json!({"op":{"blocks":[
            {"text":"look"},
            {"uri":format!("{INTAKE}{}", local_image.display()),"mime":"image/png",
             "blob":{"sha256":"s","len":14,"mime":"image/png"}}]}});
        let mut view = view;
        writeln!(view, "{turn}").unwrap();

        let seen = door.join().unwrap();
        assert_eq!(seen[0], "blob image");
        let sent: Value = serde_json::from_str(&seen[1]).unwrap();
        assert_eq!(
            sent["op"]["blocks"][1]["uri"],
            format!("{INTAKE}{}", staged.display()),
            "the reference names the Mac's file"
        );
        assert_eq!(
            sent["op"]["blocks"][1]["blob"]["len"], 14,
            "the digest is untouched"
        );
        assert_eq!(sent["op"]["blocks"][0]["text"], "look");
        assert_eq!(std::fs::read(staged).unwrap(), b"\x89PNG\r\n\x1a\npixels");
    }

    #[test]
    fn frames_without_a_staged_image_pass_byte_for_byte() {
        let pair = Pair {
            host: "127.0.0.1:1".into(),
            token: "ab".repeat(32),
            name: "mini".into(),
            ..Pair::default()
        };
        let line = b"{ \"op\" : {\"text\":\"hi\"} }\n".to_vec();
        assert_eq!(outbound(&pair, line.clone()), line);
        // An upload that cannot happen leaves the frame as the view wrote it.
        let staged = format!("{{\"uri\":\"{INTAKE}/nowhere/x\"}}\n").into_bytes();
        assert_eq!(outbound(&pair, staged.clone()), staged);
    }

    #[test]
    fn a_recording_is_uploaded_then_transcribed_on_one_connection() {
        use std::io::{BufRead, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let door = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut out = stream;
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.contains("hello"));
            writeln!(out, "{}", json!({"hello":{"host":"mini"}})).unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            let ask: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(ask["blob"]["kind"], "file");
            assert_eq!(ask["blob"]["name"], "voice.wav");
            let mut bytes = vec![0u8; ask["blob"]["len"].as_u64().unwrap() as usize];
            reader.read_exact(&mut bytes).unwrap();
            writeln!(
                out,
                "{}",
                json!({"blob":{"path":"/run/phone/files/01-voice.wav"}})
            )
            .unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            let ask: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(ask["transcribe"]["path"], "/run/phone/files/01-voice.wav");
            writeln!(out, "{}", json!({"transcribed":{"text":"land it"}})).unwrap();
            bytes
        });
        let pair = Pair {
            host,
            token: "ab".repeat(32),
            name: "mini".into(),
            ..Pair::default()
        };
        assert_eq!(transcribe(&pair, b"RIFFwave").unwrap(), "land it");
        assert_eq!(door.join().unwrap(), b"RIFFwave");
    }
}

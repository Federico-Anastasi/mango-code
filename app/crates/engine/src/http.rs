//! The engine manager's port: forwards to the running `llama-server` and governs the GPUs.
//!
//! * `POST /v1/...` with the `"model"` field (key of mango-models.json): starts that model if needed (waiting for
//!   the other one's in-flight requests), then forwards. Every other route (`/health`, `/props`, `/slots`,
//!   `/metrics`, ...) goes to the running engine; 503 if no engine is running. A model the plan refuses (unknown,
//!   missing files, doesn't fit) gives 422: the agent doesn't retry and shows the sentence. So does a model whose
//!   load the user stopped by picking another one. A request to `/v1/chat/completions` gets the style of the answers and the reasoning the user chose for its model, where it does
//!   not say them itself (`EngineManager::set_request_defaults`).
//! * `GET /engine` → the state (`PublicState`).
//! * `POST /engine/release` `{"gpus": [0, 2], "pid"?: n}` (no body = all) → releases the GPUs; the loan belongs to
//!   the calling process (or to `pid`, `0` = to nobody) and ends when that process closes.
//! * `POST /engine/resume` → gives the GPUs back and restarts the model; replies when it's ready.
//! * `POST /engine/model` `{"model": "toq"}` → starts that model; replies when it's ready (422 if the plan refuses it).
//! * `/control/...` → the app's own routes (`Control`), which the manager only carries: what the app tells and does about
//!   the models, beyond the engine, and the pictures (`/control/image`, the `images` crate). Without an app behind (the
//!   tools, the tests) they are not there (404). A route of theirs may stay open and send events (`Control::events`).
//!
//! Forwarding is byte for byte, except the head of the reply (`Connection: close`, and the line a route adds) and a chat
//! request that lacks the defaults of its model (above), which gets those fields written in, and one of an engine with several slots, which
//! gets the field that names its slot (`slots`). The request goes to the engine with `Connection: close` and the reply returns to
//! the client as it arrives (the engine's headers and chunks), piece by piece. A thread watches the client's
//! socket: if the client closes (the «Stop» button), the connection to the engine is closed at once too, and the
//! engine cancels the task even while it is reading the prompt, when it has nothing to write yet.
//!
//! Every route rejects requests that come from a web page (`Origin` header, or a `Host` that is not `127.0.0.1` or
//! `localhost`: a name of the page's own pointing here): the engine is for the agent and for apps on the PC, which send
//! neither. Without this a site open in the browser could use the model or release the GPUs (a "simple" request doesn't
//! go through CORS). A request is read within bounded time and memory (`MAX_LINE`, `MAX_HEADERS`, `READ_TIMEOUT`).
//! Errors have the shape of OpenAI's (`{"error": {"message", "type"}}`).

use crate::share::Share;
use crate::EngineManager;
use anyhow::{bail, Context, Result};
use mango_common::tr;
use serde_json::{json, Value};
use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A request body larger than this (base64 images included) is an error.
const MAX_BODY: usize = 256 * 1024 * 1024;
/// The longest line of a request's head, and how many lines: a client that sends more is not an app of this computer.
const MAX_LINE: usize = 16 * 1024;
const MAX_HEADERS: usize = 100;
/// How long a client may stay silent while it sends the request: the thread of a connection that stops is not held for ever.
const READ_TIMEOUT: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(30) };
/// The time a PC of the network has to send the head of its request, however slowly it comes.
const HEAD_DEADLINE: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(10) };
/// The header of a request that is not a conversation's (a rewrite of what a person asks for a picture): the model it names takes
/// the engine for a while, and the conversations stay on the model they had.
pub const SIDE_REQUEST: &str = "X-Mango-Side-Request";
/// Request headers that pass on to the engine.
const FORWARDED: &[&str] = &["content-type", "accept", "authorization"];

/// The routes under `/control/` belong to whoever starts the manager (the app): the status and the JSON to answer for a
/// method, a path and a body. They are served on 127.0.0.1 only, never on the port shared with the other PCs.
pub trait Control: Send + Sync {
    fn handle(&self, method: &str, path: &str, body: &[u8]) -> (u16, Value);

    /// A route that stays open (`GET`): the values that come from the receiver are sent one by one as server-sent events,
    /// until the client leaves or the sender is dropped. `None` when `path` is not one; an error is the status and the body
    /// to answer instead.
    fn events(&self, _path: &str) -> Option<Events> {
        None
    }
}

pub type Events = std::result::Result<std::sync::mpsc::Receiver<Value>, (u16, Value)>;

/// How long an open route stays silent before a comment line is sent: a client that has left is found out by the failed write.
const KEEP_OPEN: Duration = Duration::from_secs(15);

/// Opens the port on 127.0.0.1 and serves on a thread of its own (one thread per connection).
pub fn serve(m: EngineManager, port: u16, control: Option<Arc<dyn Control>>) -> Result<()> {
    let l = TcpListener::bind(("127.0.0.1", port)).with_context(|| format!("engine port {port}"))?;
    std::thread::Builder::new().name("engine-http".into()).spawn(move || {
        for c in l.incoming().flatten() {
            let (m, control) = (m.clone(), control.clone());
            let _ = std::thread::Builder::new().name("engine-request".into()).spawn(move || handle(c, &m, None, control.as_deref()));
        }
    })?;
    Ok(())
}

struct Request {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// One line of the head, at most `MAX_LINE` bytes: a longer one is an error, not memory.
fn head_line(r: &mut BufReader<&Timed>, line: &mut String) -> Result<usize> {
    let n = r.by_ref().take(MAX_LINE as u64 + 1).read_line(line)?;
    if line.len() > MAX_LINE {
        bail!("{}", tr!("riga troppo lunga", "line too long"));
    }
    Ok(n)
}

/// The socket with an optional deadline for the whole head: a client that sends a byte at a time does not hold the thread.
struct Timed<'a> {
    stream: &'a TcpStream,
    deadline: Cell<Option<Instant>>,
}

impl Read for &Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(d) = self.deadline.get() {
            let left = d.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            self.stream.set_read_timeout(Some(left.min(READ_TIMEOUT)))?;
        }
        let mut s = self.stream;
        s.read(buf)
    }
}

/// What the network gate answers to a request it does not let through.
#[derive(Debug)]
struct Refused {
    status: u16,
    /// For the log, in English.
    reason: &'static str,
    /// For whoever uses the other PC, in the current language.
    message: String,
    path: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Refused {}

/// What a PC of the network may do, in order: no web pages, a numeric address (a name pointing here is another site's),
/// the key, and only the routes a PC that uses the engine needs. The loans of the GPUs and the writes to the engine stay
/// for the apps of this PC.
fn admit(method: &str, url: &str, headers: &[(String, String)], share: &Share) -> std::result::Result<(), Refused> {
    let header = |name: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    let path = url.split('?').next().unwrap_or("");
    let refuse = |status, reason, message: String| Err(Refused { status, reason, message, path: path.to_string() });
    if header("Origin").is_some() {
        return refuse(403, "request from a web page", tr!("il motore risponde ai tuoi PC, non alle pagine web", "the engine answers your PCs, not web pages"));
    }
    if !header("Host").is_some_and(|h| h.rsplit_once(':').map_or(h, |(ip, _)| ip).parse::<Ipv4Addr>().is_ok()) {
        return refuse(
            403,
            "the address must be numeric",
            tr!(
                "l'indirizzo del motore dev'essere fatto di numeri: copia di nuovo il codice dal PC con il motore",
                "the engine's address must be made of numbers: copy the code again from the PC with the engine"
            ),
        );
    }
    let key = header("Authorization").and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    if !share.right_key(key.trim()) {
        return refuse(
            401,
            "wrong or missing key",
            tr!(
                "La chiave non è giusta, oppure la condivisione è spenta: copia di nuovo il codice dal PC con il motore e incollalo in Impostazioni › Collegamenti.",
                "The key is not right, or sharing is off: copy the code again from the PC with the engine and paste it in Settings › Connections."
            ),
        );
    }
    // Decoded paths and `..` are not routes of the engine's: nothing that is not written here passes.
    let clean = !path.contains("..") && !path.contains('%');
    let allowed = clean
        && match method {
            "GET" => path.starts_with("/v1/") || matches!(path, "/health" | "/props" | "/metrics" | "/slots" | "/engine" | "/mango/models"),
            "POST" => path.starts_with("/v1/"),
            _ => false,
        };
    if !allowed {
        return refuse(403, "route not shared", tr!("questa rotta è solo per l'app sul PC con il motore", "this route is only for the app on the PC with the engine"));
    }
    Ok(())
}

/// `gate`: the request comes from the network. It is checked as soon as its head is read, before the body: whoever has no
/// right to ask does not make the manager read hundreds of MB.
fn read_request(c: &TcpStream, gate: Option<&Share>) -> Result<Request> {
    c.set_read_timeout(Some(READ_TIMEOUT))?;
    let timed = Timed { stream: c, deadline: Cell::new(gate.map(|_| Instant::now() + HEAD_DEADLINE)) };
    let mut r = BufReader::new(&timed);
    let mut line = String::new();
    head_line(&mut r, &mut line)?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(url)) = (parts.next(), parts.next()) else {
        bail!("{}", tr!("richiesta malformata", "malformed request"))
    };
    let (method, url) = (method.to_string(), url.to_string());
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if head_line(&mut r, &mut h)? == 0 || headers.len() > MAX_HEADERS {
            bail!("{}", tr!("connessione chiusa nelle intestazioni", "connection closed in the headers"));
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    timed.deadline.set(None);
    c.set_read_timeout(Some(READ_TIMEOUT))?;
    if let Some(share) = gate {
        admit(&method, &url, &headers, share)?;
    }
    let n: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    if n > MAX_BODY {
        bail!("{}", tr!("richiesta troppo grande", "request too large"));
    }
    // The memory grows with the bytes that arrive, not with the length the client announces.
    let mut body = Vec::new();
    r.take(n as u64).read_to_end(&mut body)?;
    if body.len() != n {
        bail!("{}", tr!("corpo della richiesta incompleto", "request body incomplete"));
    }
    // The wait is over: the socket is then watched for the client closing (`Stop`), with no time limit.
    c.set_read_timeout(None)?;
    Ok(Request { method, url, headers, body })
}

/// A request from another PC (`share.rs`): the gate is in `read_request`.
pub(crate) fn handle_network(c: TcpStream, share: &Share) {
    handle(c, share.manager(), Some(share), None);
}

fn handle(c: TcpStream, m: &EngineManager, net: Option<&Share>, app: Option<&dyn Control>) {
    let mut req = match read_request(&c, net) {
        Ok(r) => r,
        Err(e) => {
            return match (e.downcast_ref::<Refused>(), net) {
                (Some(r), Some(share)) => {
                    let address = c.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
                    share.refused(&address, r.status, r.reason, &r.path);
                    respond(&c, r.status, error(&r.message))
                }
                _ => respond(&c, 400, error(&format!("{e:#}"))),
            };
        }
    };
    if net.is_none() && (req.header("Origin").is_some() || req.header("Host").is_some_and(|h| !mango_common::loopback_host(h))) {
        return respond(&c, 403, error(&tr!("il motore risponde alle app sul PC, non alle pagine web", "the engine answers apps on the PC, not web pages")));
    }
    if net.is_some() {
        // The key is for this manager, not for the engine.
        req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
    }
    // The body is read only with `Content-Length`: a chunked one would arrive empty (and `release` without a body
    // releases all the GPUs), so it's rejected.
    if req.header("Transfer-Encoding").is_some() {
        return respond(
            &c,
            400,
            error(&tr!(
                "il corpo a blocchi (Transfer-Encoding) non è supportato: serve Content-Length",
                "a chunked body (Transfer-Encoding) is not supported: Content-Length is required"
            )),
        );
    }
    let path = req.url.split('?').next().unwrap_or("").to_string();
    if let (Some(share), "/mango/models") = (net, path.as_str()) {
        return respond(&c, 200, share.offered());
    }
    if path.starts_with("/control/") {
        return match app {
            Some(app) => {
                if let (true, Some(events)) = (req.method == "GET", app.events(&path)) {
                    return stream(&c, events);
                }
                let (status, v) = app.handle(&req.method, &path, &req.body);
                respond(&c, status, v)
            }
            None => respond(&c, 404, error(&tr!("rotta sconosciuta: {path}", "unknown route: {path}"))),
        };
    }
    if path == "/engine" || path.starts_with("/engine/") {
        let t0 = Instant::now();
        let (status, v) = control(&req, &path, &c, m);
        if req.method == "POST" {
            log_call(m, &c, &req, &path, status, &v, t0.elapsed());
        }
        return respond(&c, status, v);
    }
    // A request that generates is given a slot (`slots`) when the engine has room for it, and waits for its turn with the others;
    // the system prompt of a new conversation is put in the slot first, and the request names it. When it waits because another
    // conversation is at work on the engine's one slot, the engine is started again with more slots (`Admission::Restart`): the
    // permit is given up and the request asks for the engine again.
    let scheduled = if req.method == "POST" { crate::slots::cap_field(&path) } else { None };
    let mut defaulted = false;
    let mut hang_up = None;
    let (permit, turn, read) = loop {
        let permit = if path.starts_with("/v1/") && req.method == "POST" {
            let key = serde_json::from_slice::<Value>(&req.body).ok().and_then(|v| v.get("model").and_then(Value::as_str).map(str::to_string));
            match req.header(SIDE_REQUEST) {
                Some(_) => m.acquire_side(key.as_deref()),
                None => m.acquire(key.as_deref()),
            }
        } else {
            match m.phase() {
                crate::Phase::Running => m.acquire(None),
                f => return respond(&c, 503, error(&tr!("il motore non è acceso ({f:?})", "the engine is not running ({f:?})"))),
            }
        };
        let permit = match permit {
            Ok(u) => u,
            // A model that doesn't start as it is must not be retried, and the agent retries 5xx: 422, with the sentence that explains it
            // (the conversation shows it: the technical detail stays in the state, behind «Technical details»).
            Err(e) => return respond(&c, if crate::not_to_retry(&e) { 422 } else { 503 }, error(&mango_common::without_detail(&format!("{e:#}")))),
        };
        let chat = path == "/v1/chat/completions";
        if chat && !std::mem::replace(&mut defaulted, true) {
            req.body = m.with_request_defaults(&permit.key, std::mem::take(&mut req.body));
        }
        let Some(slots) = permit.slots.clone() else { break (permit, None, None) };
        // Whoever waits for a slot is watched on a copy of the socket, which keeps the connection open: it is closed at the end.
        hang_up.get_or_insert_with(|| HangUp(&c));
        let Some(field) = scheduled else { break (permit, None, None) };
        let mut who = slots.who(req.header(crate::prefix::CONVERSATION), &req.body);
        if chat {
            slots.count(&mut who, &permit.url, &req.body);
        }
        // The client that closes while it waits, or while its prompt is being read, does not get the engine's time.
        let t = match slots.admit(&who, m, &permit.url, &c) {
            crate::slots::Admission::Turn(t) => t,
            crate::slots::Admission::Gone => return,
            crate::slots::Admission::Restart => continue,
            crate::slots::Admission::Failed(why) => {
                return respond(&c, 503, error(&tr!("il motore non può mettere la richiesta in coda: {why}", "the engine cannot queue the request: {why}")));
            }
        };
        let mut read = None;
        if chat {
            let stable = req.header(crate::prefix::STABLE_PROMPT).map(str::to_string);
            match crate::prefix::prepare(&t, m, &permit.url, stable.as_deref(), &req.body, &c) {
                crate::prefix::Prepared::Gone => return t.end(m, &permit.url, false),
                crate::prefix::Prepared::Go { read: r } => read = r,
            }
        }
        if slots.swaps() {
            match crate::slots::in_slot(&req.body, t.id, t.cap.map(|cap| (field, cap))) {
                Ok(named) => req.body = named,
                Err(e) => {
                    t.end(m, &permit.url, false);
                    return respond(&c, 400, error(&tr!("la richiesta non è un oggetto JSON: {e:#}", "the request is not a JSON object: {e:#}")));
                }
            }
        }
        break (permit, Some(t), read);
    };
    let extra = read.map(|r| format!("{}: {r}", crate::prefix::PREFIX_READ));
    let observer = m.reply_observer().filter(|o| path == "/v1/chat/completions" && o.wanted());
    let complete = match forward(&c, &permit.url, &req, extra.as_deref(), observer.is_some()) {
        Ok(Forwarded { complete, timings }) => {
            if let (true, Some(observer), Some(timings)) = (complete, observer, timings) {
                observer.replied(m, &permit.key, &timings);
            }
            complete
        }
        Err(e) => {
            // Before anything has been written to the client the error can still be told; after that, the connection drops.
            respond(&c, 502, error(&tr!("il motore non risponde: {e:#}", "the engine does not answer: {e:#}")));
            false
        }
    };
    if let Some(t) = turn {
        t.end(m, &permit.url, complete);
    }
    drop(permit);
}

/// The client's connection, closed when the request is over: a thread that watches it holds a copy, and a copy of a socket keeps
/// the connection open for the client.
struct HangUp<'a>(&'a TcpStream);

impl Drop for HangUp<'_> {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// Who called what, when and with what outcome: one line in `manager.log` for every call that changes the engine's
/// state (`release`, `resume`, `model`). For the caller the PC gives the address and the `User-Agent`.
fn log_call(m: &EngineManager, c: &TcpStream, req: &Request, route: &str, status: u16, reply: &Value, duration: Duration) {
    let body = String::from_utf8_lossy(&req.body);
    let mut line = json!({
        "route": route,
        "body": body.chars().take(500).collect::<String>(),
        "status": status,
        "duration_ms": duration.as_millis() as u64,
        "address": c.peer_addr().map(|a| a.to_string()).unwrap_or_default(),
        "user_agent": req.header("User-Agent").unwrap_or(""),
    });
    if status != 200 {
        line["error"] = reply["error"]["message"].clone();
    }
    m.log(line);
}

fn control(req: &Request, path: &str, c: &TcpStream, m: &EngineManager) -> (u16, Value) {
    let body = &req.body;
    let json_body = || -> Value { if body.is_empty() { json!({}) } else { serde_json::from_slice(body).unwrap_or(Value::Null) } };
    let outcome = match (req.method.as_str(), path) {
        ("GET", "/engine") => Ok(m.state()),
        ("POST", "/engine/release") => {
            let v = json_body();
            // A body that isn't an object (a list, a number) doesn't say which GPUs: it doesn't become "all".
            if !v.is_object() {
                return (400, error(&tr!("il corpo non è un oggetto JSON", "the body is not a JSON object")));
            }
            let caller = || match (c.peer_addr(), c.local_addr()) {
                (Ok(client), Ok(server)) => crate::loan::owner_of(client, server),
                _ => None,
            };
            let pid = match loan_pid(&v, caller) {
                Ok(p) => p,
                Err(e) => return (400, error(&e)),
            };
            let who = crate::Requester { pid, who: req.header("User-Agent").unwrap_or("").to_string() };
            match v.get("gpus") {
                None | Some(Value::Null) => m.release(None, who),
                Some(Value::Array(a)) => {
                    let Some(gpus) = a.iter().map(|x| x.as_u64().and_then(|n| u32::try_from(n).ok())).collect::<Option<Vec<u32>>>() else {
                        return (400, error(&gpus_must_be_a_list()));
                    };
                    m.release(Some(&gpus), who)
                }
                Some(_) => return (400, error(&gpus_must_be_a_list())),
            }
        }
        ("POST", "/engine/resume") => m.resume(&mut |_| {}),
        ("POST", "/engine/model") => {
            let v = json_body();
            let Some(k) = v.get("model").and_then(Value::as_str) else {
                return (400, error(&tr!("manca «model»", "«model» is missing")));
            };
            m.start(k, &mut |_| {}).map(|_| m.state())
        }
        _ => return (404, error(&tr!("rotta sconosciuta: {path}", "unknown route: {path}"))),
    };
    match outcome {
        Ok(s) => (200, serde_json::to_value(s).unwrap_or(Value::Null)),
        // A model the plan refuses answers 422, as on `/v1/`: the sentence says why and nobody retries.
        Err(e) => (if crate::not_to_retry(&e) { 422 } else { 500 }, error(&format!("{e:#}"))),
    }
}

fn gpus_must_be_a_list() -> String {
    tr!("«gpus» deve essere un elenco di indici", "«gpus» must be a list of indexes")
}

/// Forwards the request to the engine and copies the reply until the engine closes: the body byte for byte, the head with
/// `Connection: close` and `extra`, a header line the route adds (`reply_head`).
/// `Err` only if nothing could be written to the client (the caller can still answer 502). `complete`: the reply was served to its
/// end, with a success status: not stopped by the client, not cut by the engine, not an error of the engine. `timings`: the engine's
/// own of the reply, when `sniff` asked for them and the reply has them.
fn forward(client: &TcpStream, base: &str, req: &Request, extra: Option<&str>, sniff: bool) -> Result<Forwarded> {
    let host = base.trim_start_matches("http://");
    let mut engine = TcpStream::connect(host).with_context(|| tr!("connessione a {host}", "connection to {host}"))?;
    engine.set_nodelay(true).ok();
    let mut head = format!("{} {} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", req.method, req.url, req.body.len());
    for name in FORWARDED {
        if let Some(v) = req.header(name) {
            head.push_str(&format!("{name}: {v}\r\n"));
        }
    }
    head.push_str("\r\n");
    engine.write_all(head.as_bytes())?;
    engine.write_all(&req.body)?;

    // The watchdog: after the request the client sends nothing more. If the read returns, it has closed.
    let client_guard = client.try_clone()?;
    let engine_guard = engine.try_clone()?;
    let stopped = Arc::new(AtomicBool::new(false));
    let by_client = stopped.clone();
    std::thread::Builder::new().name("engine-watchdog".into()).spawn(move || {
        let mut b = [0u8; 1];
        if let Ok(0) | Err(_) = client_guard.peek(&mut b) {
            by_client.store(true, Ordering::SeqCst);
            let _ = engine_guard.shutdown(Shutdown::Both);
        }
    })?;

    let mut to_client = client.try_clone()?;
    let mut buf = vec![0u8; 16 * 1024];
    let mut written = false;
    let mut complete = true;
    // The reply head is held until it's whole: the manager closes the connection after every reply, and if the
    // engine doesn't say so the manager does (a client that keeps connections open would reuse a closed one).
    let mut head: Option<Vec<u8>> = Some(Vec::new());
    let mut framing = Framing::default();
    let mut tail = Tail::keeping(sniff);
    loop {
        let n = match engine.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if !written => return Err(e.into()),
            Err(_) => {
                complete = false;
                break;
            }
        };
        let chunk = match head.as_mut() {
            Some(t) => {
                t.extend_from_slice(&buf[..n]);
                match reply_head(t, extra) {
                    Some(whole) => {
                        complete &= status_of(&whole).is_some_and(|s| s < 300);
                        let end = t.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(t.len());
                        framing = Framing::of(&t[..end]);
                        framing.take(&t[(end + 4).min(t.len())..]);
                        tail.take(&t[(end + 4).min(t.len())..]);
                        head = None;
                        whole
                    }
                    None => continue,
                }
            }
            None => {
                framing.take(&buf[..n]);
                tail.take(&buf[..n]);
                buf[..n].to_vec()
            }
        };
        if to_client.write_all(&chunk).and_then(|_| to_client.flush()).is_err() {
            complete = false;
            break;
        }
        written = true;
    }
    if let Some(t) = head.filter(|t| !t.is_empty()) {
        let _ = to_client.write_all(&t).and_then(|_| to_client.flush());
        written = true;
        complete = false;
    }
    // The reply is whole if the engine's framing says so; a reply that does not say where it ends is whole if the client did not close first.
    let complete = complete && framing.whole().unwrap_or_else(|| !stopped.load(Ordering::SeqCst));
    // End of the reply: close towards the client (the watchdog unblocks) and towards the engine.
    let _ = client.shutdown(Shutdown::Both);
    let _ = engine.shutdown(Shutdown::Both);
    if !written {
        bail!("{}", tr!("il motore ha chiuso senza rispondere", "the engine closed without answering"));
    }
    Ok(Forwarded { complete, timings: tail.timings() })
}

/// What `forward` made of a reply.
struct Forwarded {
    complete: bool,
    timings: Option<Value>,
}

/// The end of the body of a reply, kept to find the engine's `timings` in it: llama-server writes them in the last block of a
/// streamed reply, with the counts of tokens, and at the end of a whole one.
struct Tail {
    keep: bool,
    bytes: Vec<u8>,
}

/// More than the biggest block the engine writes at the end of a reply.
const TAIL: usize = 16 * 1024;

impl Tail {
    fn keeping(keep: bool) -> Tail {
        Tail { keep, bytes: Vec::new() }
    }

    fn take(&mut self, body: &[u8]) {
        if !self.keep {
            return;
        }
        self.bytes.extend_from_slice(body);
        if self.bytes.len() > 2 * TAIL {
            self.bytes.drain(..self.bytes.len() - TAIL);
        }
    }

    /// The last `"timings"` object of the body, if there is one that parses. A streamed reply is in chunks: one that cut the object
    /// in two leaves the reply without timings, which only costs a sample.
    fn timings(&self) -> Option<Value> {
        let at = self.bytes.windows(10).rposition(|w| w == b"\"timings\":")? + 10;
        serde_json::Deserializer::from_slice(&self.bytes[at..]).into_iter::<Value>().next()?.ok().filter(Value::is_object)
    }
}

/// How the body of a reply says where it ends: by its length or by chunks, the last of which is empty. What came of it is whole when
/// the length has come or the last chunk has.
#[derive(Default)]
struct Framing {
    length: Option<u64>,
    chunked: bool,
    body: u64,
    tail: Vec<u8>,
}

impl Framing {
    fn of(head: &[u8]) -> Framing {
        let text = String::from_utf8_lossy(head).to_ascii_lowercase();
        let value = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().to_string());
        Framing { length: value("content-length:").and_then(|v| v.parse().ok()), chunked: value("transfer-encoding:").is_some_and(|v| v.contains("chunked")), ..Framing::default() }
    }

    fn take(&mut self, bytes: &[u8]) {
        self.body += bytes.len() as u64;
        self.tail.extend_from_slice(bytes);
        let keep = self.tail.len().saturating_sub(5);
        self.tail.drain(..keep);
    }

    /// `None` when the reply does not say where it ends.
    fn whole(&self) -> Option<bool> {
        match (self.length, self.chunked) {
            (Some(n), _) => Some(self.body == n),
            (None, true) => Some(self.tail.ends_with(b"0\r\n\r\n")),
            (None, false) => None,
        }
    }
}

/// The status of an HTTP reply from its head.
fn status_of(head: &[u8]) -> Option<u16> {
    String::from_utf8_lossy(head).lines().next()?.split_whitespace().nth(1)?.parse().ok()
}

/// The head of an HTTP reply with `Connection: close` added if missing, and the `extra` header line. `None` until the
/// head is whole (beyond 64 KiB it isn't a head: it's left as it is).
fn reply_head(t: &[u8], extra: Option<&str>) -> Option<Vec<u8>> {
    let Some(end) = t.windows(4).position(|w| w == b"\r\n\r\n") else {
        return (t.len() > 64 * 1024).then(|| t.to_vec());
    };
    let lines = String::from_utf8_lossy(&t[..end]).to_ascii_lowercase();
    let mut v = t[..end].to_vec();
    if !lines.split("\r\n").skip(1).any(|r| r.starts_with("connection:")) {
        v.extend_from_slice(b"\r\nConnection: close");
    }
    if let Some(line) = extra {
        v.extend_from_slice(b"\r\n");
        v.extend_from_slice(line.as_bytes());
    }
    v.extend_from_slice(&t[end..]);
    Some(v)
}

/// The process a loan is tied to: that of «pid» (`0`: nobody, until resume), or without «pid» the one that calls,
/// recognized from the connection (`caller`). If it isn't recognized it's an error: a loan that never ends isn't
/// born by mistake.
fn loan_pid(v: &Value, caller: impl FnOnce() -> Option<u32>) -> Result<Option<u32>, String> {
    match v.get("pid") {
        None | Some(Value::Null) => caller().map(Some).ok_or_else(|| {
            tr!(
                "non riesco a riconoscere il processo che chiama: manda «pid» (il suo numero, o 0 per un prestito fino a «resume»)",
                "I can't recognize the calling process: send «pid» (its number, or 0 for a loan until «resume»)"
            )
        }),
        Some(x) => match x.as_u64().map(u32::try_from) {
            Some(Ok(0)) => Ok(None),
            Some(Ok(n)) => Ok(Some(n)),
            _ => Err(tr!("«pid» deve essere il numero di un processo", "«pid» must be a process number")),
        },
    }
}

/// The body of an error, in the shape of OpenAI's.
pub fn error(msg: &str) -> Value {
    json!({ "error": { "message": msg, "type": "mango_engine" } })
}

fn respond(c: &TcpStream, status: u16, v: Value) {
    let body = v.to_string();
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reason(status),
        body.len()
    );
    let mut c = c;
    let _ = c.write_all(head.as_bytes()).and_then(|_| c.write_all(body.as_bytes())).and_then(|_| c.flush());
    let _ = c.shutdown(Shutdown::Write);
    // The client is given time to read before the socket disappears.
    let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
    let mut discard = [0u8; 256];
    while matches!(c.read(&mut discard), Ok(n) if n > 0) {}
}

/// Sends the values of an open route as server-sent events, with a comment line when nothing comes for a while.
fn stream(c: &TcpStream, events: Events) {
    let events = match events {
        Ok(events) => events,
        Err((status, v)) => return respond(c, status, v),
    };
    let mut c = c;
    let _ = c.set_write_timeout(Some(HEAD_DEADLINE));
    let head = "HTTP/1.1 200 OK
Content-Type: text/event-stream
Cache-Control: no-cache
Connection: close

";
    if c.write_all(head.as_bytes()).and_then(|_| c.flush()).is_err() {
        return;
    }
    loop {
        let line = match events.recv_timeout(KEEP_OPEN) {
            Ok(v) => format!("data: {v}

"),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => ": still here

".to_string(),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        };
        if c.write_all(line.as_bytes()).and_then(|_| c.flush()).is_err() {
            return;
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        422 => "Unprocessable Content",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `read_request` makes of what a client sends and then stops sending: it must not wait for ever or reserve
    /// the memory of a length that is only announced.
    fn read(sent: &[u8]) -> (Result<Request>, Duration) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        client.write_all(sent).unwrap();
        let (server, _) = l.accept().unwrap();
        let t0 = Instant::now();
        let r = read_request(&server, None);
        (r, t0.elapsed())
    }

    #[test]
    fn a_client_that_stops_sending_does_not_hold_the_request_and_a_huge_header_is_refused() {
        let (r, took) = read(b"POST /v1/x HTTP/1.1\r\nContent-Length: 200000000\r\n\r\nabc");
        assert!(r.is_err() && took < Duration::from_secs(10), "{took:?}");
        let (r, took) = read(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n");
        assert!(r.is_err() && took < Duration::from_secs(10), "{took:?}");
        let (r, took) = read(format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_LINE + 10)).as_bytes());
        assert!(r.is_err() && took < Duration::from_secs(1), "{took:?}");
        let (r, _) = read(b"POST /v1/x HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc");
        assert_eq!(r.ok().map(|r| r.body), Some(b"abc".to_vec()));
    }

    /// A PC of the network that sends the head a byte at a time, always before the read times out, does not keep the thread.
    #[test]
    fn a_head_sent_drop_by_drop_is_cut_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let manager = EngineManager::new(Box::new(|k, _, _| bail!("no model in the tests ({k})")), Box::new(Vec::new), dir.path());
        let share = Share::new(dir.path(), manager, 0, true).unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (server, _) = l.accept().unwrap();
        let drip = std::thread::spawn(move || {
            for byte in b"GET / HTTP/1.1
X: aaaaaaaaaaaaaaaaaaaaaaaaaaaa" {
                if client.write_all(&[*byte]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let t0 = Instant::now();
        assert!(read_request(&server, Some(&share)).is_err());
        // Sent at this pace the head takes 9 s; the deadline (1 s in tests) is what ends it.
        assert!(t0.elapsed() < Duration::from_millis(4000), "{:?}", t0.elapsed());
        drop(server);
        drip.join().unwrap();
    }

    fn tail_of(body: &[u8], keep: bool) -> Tail {
        let mut tail = Tail::keeping(keep);
        tail.take(body);
        tail
    }

    #[test]
    fn the_timings_are_the_last_object_the_engine_wrote_in_a_streamed_or_a_whole_reply() {
        let streamed = b"4e\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"a\"}}],\"timings\":{\"prompt_n\":5,\"predicted_n\":1}}\n\n\r\n6d\r\ndata: {\"choices\":[],\"usage\":{},\"timings\":{\"prompt_n\":2310,\"prompt_per_second\":1190.5,\"predicted_n\":212}}\n\n\r\nd\r\ndata: [DONE]\n\n\r\n0\r\n\r\n";
        assert_eq!(tail_of(streamed, true).timings().unwrap()["prompt_n"], 2310);
        assert_eq!(tail_of(br#"{"choices":[],"timings": {"prompt_n": 7, "predicted_n": 3}}"#, true).timings().unwrap()["predicted_n"], 3);
        assert!(tail_of(br#"{"choices":[],"usage":{}}"#, true).timings().is_none());
        assert!(tail_of(br#"{"timings":"not an object"}"#, true).timings().is_none());
        assert!(tail_of(br#"{"timings":{"prompt_n":"#, true).timings().is_none(), "an object cut in two is no timings");
        assert!(tail_of(streamed, false).timings().is_none(), "nothing is kept for an observer that does not want it");
    }

    #[test]
    fn only_the_end_of_a_long_reply_is_kept() {
        let mut tail = Tail::keeping(true);
        for _ in 0..100 {
            tail.take(&[b'x'; 4096]);
        }
        tail.take(br#"data: {"timings":{"prompt_n":9}}"#);
        assert!(tail.bytes.len() <= 2 * TAIL + 64);
        assert_eq!(tail.timings().unwrap()["prompt_n"], 9);
    }

    #[test]
    fn the_loan_is_the_given_pids_or_the_callers_and_never_nobodys_by_mistake() {
        let nobody = || -> Option<u32> { None };
        assert_eq!(loan_pid(&json!({ "pid": 42 }), nobody), Ok(Some(42)));
        assert_eq!(loan_pid(&json!({ "pid": 0 }), nobody), Ok(None));
        assert_eq!(loan_pid(&json!({}), || Some(7)), Ok(Some(7)));
        // If the calling process isn't recognized, the loan doesn't become "until resume" without saying so.
        assert!(loan_pid(&json!({}), nobody).unwrap_err().contains("«pid»"));
        assert!(loan_pid(&json!({ "pid": "x" }), nobody).is_err());
        assert!(loan_pid(&json!({ "pid": 1u64 << 33 }), nobody).is_err());
    }
}

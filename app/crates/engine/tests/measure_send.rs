//! The sending of the measures with a fake server: nothing leaves while it is off, what leaves is exactly the allowed fields, a
//! combination goes once, what does not go through waits in the file and goes later, and turning it off empties the queue. The replies
//! of a conversation come through the manager over the fake engine. With `MANGO_MEASURE_SERVER` set, the last test runs the real server.

use anyhow::Result;
use engine::measure_send::{Sender, Settings, State, World};
use engine::ReplyObserver;
use engine_cfg::measure_send::{Item, Timings};
use engine_cfg::measure_send_file::SendStore;
use engine_cfg::EnginePlan;
use mango_common::Paths;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[allow(dead_code)] // each test file uses a part of it
mod support;
#[allow(dead_code)] // each test file uses a part of it
mod conversations;
use conversations::{chat, fixture, words, Engine};

/// The fields that may be on the wire, at every level: the contract of `docs/INTEGRATION.md` («What we send»).
const ALLOWED: &[&str] = &[
    "schema", "app", "origin", "date", "system", "system.name", "system.build",
    "cpu", "cpu.name", "cpu.performance_cores", "cpu.efficiency_cores", "cpu.threads", "cpu.avx2", "cpu.avx512", "cpu.vnni",
    "ram", "ram.gib", "ram.raw_bandwidth_gib_s",
    "gpus", "gpus[].name", "gpus[].vendor", "gpus[].memory_mib", "gpus[].driver", "gpus[].integrated",
    "model", "model.key", "model.quant", "engine", "engine.name", "engine.version", "engine.build",
    "place", "place.gpus", "place.threads", "context",
    "speed", "speed.read", "speed.read[].tokens", "speed.read[].tok_s", "speed.read[].noise", "speed.write", "speed.write.tokens", "speed.write.tok_s",
    "speed.write.noise", "speed.repeats", "speed.drifted",
];

fn key_paths(v: &Value, prefix: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                let path = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                out.push(path.clone());
                key_paths(v, &path, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| key_paths(v, &format!("{prefix}[]"), out)),
        _ => {}
    }
}

fn item(context: u32) -> Item {
    serde_json::from_value(json!({
        "schema": 1, "app": "0.2.1", "origin": "measure", "date": "2026-12-05",
        "system": { "name": "Windows 11", "build": 26300 },
        "cpu": { "name": "Intel Core Ultra 5 245K", "performance_cores": 6, "efficiency_cores": 8, "threads": 14, "avx2": true, "avx512": false, "vnni": true },
        "ram": { "gib": 32, "raw_bandwidth_gib_s": 61.4 },
        "gpus": [{ "name": "NVIDIA GeForce RTX 3060 Ti", "vendor": "nvidia", "memory_mib": 8192, "driver": "560.94", "integrated": false }],
        "model": { "key": "3.6", "quant": "IQ4_XS 4.09bpw" },
        "engine": { "name": "llamacpp", "version": "b12110", "build": "cuda-12" },
        "place": { "gpus": [0], "threads": null },
        "context": context,
        "speed": {
            "read": [{ "tokens": 1000, "tok_s": 1210.4, "noise": 0.021 }, { "tokens": 8000, "tok_s": 1020.9, "noise": 0.034 }],
            "write": { "tokens": 128, "tok_s": 88.25, "noise": 0.012 }, "repeats": 3, "drifted": false
        }
    }))
    .unwrap()
}

/// The computer of the tests: the choice, the rows of the measure, and what the replies of a conversation make of a plan.
struct Here {
    consent: AtomicBool,
    rows: Mutex<Vec<Item>>,
    asked: AtomicUsize,
    /// The replies it was asked to describe.
    described: AtomicUsize,
    saved: Mutex<Vec<bool>>,
    log: Mutex<Vec<Value>>,
}

impl Here {
    fn new(on: bool, rows: Vec<Item>) -> Arc<Here> {
        Arc::new(Here { consent: AtomicBool::new(on), rows: Mutex::new(rows), asked: AtomicUsize::new(0), described: AtomicUsize::new(0), saved: Mutex::new(Vec::new()), log: Mutex::new(Vec::new()) })
    }
}

impl World for Here {
    fn consent(&self) -> Result<bool> {
        Ok(self.consent.load(Ordering::SeqCst))
    }

    fn save_consent(&self, on: bool) -> Result<()> {
        self.saved.lock().unwrap().push(on);
        self.consent.store(on, Ordering::SeqCst);
        Ok(())
    }

    fn rows(&self) -> Result<Vec<Item>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(self.rows.lock().unwrap().clone())
    }

    fn reply(&self, plan: &EnginePlan, timings: &Timings) -> Result<Option<Item>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.described.fetch_add(1, Ordering::SeqCst);
        let mut sample = item(plan.ctx);
        sample.origin = engine_cfg::measure_send::Origin::Conversation;
        sample.model = engine_cfg::measure_send::ModelItem::Catalog { key: plan.key.clone(), quant: None };
        sample.speed.read.truncate(1);
        sample.speed.read[0].tokens = timings.prompt_n;
        sample.speed.read[0].tok_s = timings.prompt_per_second;
        sample.speed.write.tokens = timings.predicted_n;
        sample.speed.write.tok_s = timings.predicted_per_second;
        (sample.speed.repeats, sample.speed.drifted) = (None, None);
        Ok(Some(sample))
    }

    fn log(&self, line: Value) {
        self.log.lock().unwrap().push(line);
    }
}

/// What a server may be told to answer: the status, the body, a `Retry-After`.
type Answer = (u16, String, Option<u64>);

/// A server of the measures that counts what it receives and answers as it is told, `201` otherwise.
struct Server {
    url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
    script: Arc<Mutex<VecDeque<Answer>>>,
    _stop: Arc<AtomicBool>,
}

impl Server {
    fn start() -> Server {
        let http = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/measures", http.server_addr().to_ip().unwrap());
        let (bodies, script, stop) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(VecDeque::<Answer>::new())), Arc::new(AtomicBool::new(false)));
        let (b, s, st) = (bodies.clone(), script.clone(), stop.clone());
        std::thread::spawn(move || {
            while !st.load(Ordering::SeqCst) {
                let Ok(Some(mut request)) = http.recv_timeout(Duration::from_millis(50)) else { continue };
                let mut body = String::new();
                std::io::Read::read_to_string(request.as_reader(), &mut body).unwrap();
                let items: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let count = items.as_array().map_or(0, Vec::len);
                b.lock().unwrap().push(items);
                let (status, text, after) = s.lock().unwrap().pop_front().unwrap_or((201, json!({ "accepted": count }).to_string(), None));
                let mut reply = tiny_http::Response::from_string(text).with_status_code(status);
                if let Some(after) = after {
                    reply = reply.with_header(tiny_http::Header::from_bytes("Retry-After", after.to_string()).unwrap());
                }
                let _ = request.respond(reply);
            }
        });
        Server { url, bodies, script, _stop: stop }
    }

    fn calls(&self) -> usize {
        self.bodies.lock().unwrap().len()
    }

    fn answers(&self, answers: Vec<Answer>) {
        self.script.lock().unwrap().extend(answers);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self._stop.store(true, Ordering::SeqCst);
    }
}

struct Fixture {
    dir: std::path::PathBuf,
    _temp: Option<tempfile::TempDir>,
    here: Arc<Here>,
    sender: Sender,
    states: Arc<Mutex<Vec<State>>>,
}

fn settings(url: &str) -> Settings {
    Settings { endpoint: url.into(), first_wait: Duration::from_millis(100), longest_wait: Duration::from_millis(800) }
}

fn paths(dir: &std::path::Path) -> Paths {
    Paths { dist: dir.join("dist"), engines: dir.join("engines"), models: dir.join("models"), opencode: dir.join("o"), data: dir.join("data") }
}

impl Fixture {
    fn new(server: &Server, on: bool, rows: Vec<Item>) -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let mut fixture = Fixture::in_dir(temp.path(), settings(&server.url), on, rows);
        fixture._temp = Some(temp);
        fixture
    }

    /// The sender of an app whose data folder is `dir`.
    fn in_dir(dir: &std::path::Path, settings: Settings, on: bool, rows: Vec<Item>) -> Fixture {
        let here = Here::new(on, rows);
        let states = Arc::new(Mutex::new(Vec::new()));
        let heard = states.clone();
        let sender = Sender::new(here.clone(), SendStore::open(&paths(dir)), settings, Box::new(move |s| heard.lock().unwrap().push(s.clone())));
        Fixture { dir: dir.to_path_buf(), _temp: None, here, sender, states }
    }

    fn file(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.dir.join("data").join("measure-send.json")).unwrap_or_else(|_| "{}".into())).unwrap()
    }

    fn wait(&self, what: &str, done: impl Fn() -> bool) {
        let t0 = Instant::now();
        while !done() {
            assert!(t0.elapsed() < Duration::from_secs(20), "{what}: {:?}", self.sender.state());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.sender.stop();
    }
}

fn nothing_for(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn off_nothing_is_built_asked_or_sent_not_even_after_a_measure_or_a_reply() {
    let server = Server::start();
    let f = Fixture::new(&server, false, vec![item(32768)]);
    f.sender.measured();
    let b = fixture(Engine::one());
    b.m.set_reply_observer(Arc::new(f.sender.clone()));
    assert!(!f.sender.wanted(), "off, the manager is not even told of a reply");
    assert_eq!(b.send(&chat("a", &words("rule", 700), "C:/one", "a question").limit(64)), 200);
    nothing_for(300);
    assert_eq!((server.calls(), f.here.asked.load(Ordering::SeqCst)), (0, 0));
    assert_eq!(f.sender.state(), State { on: false, sent: 0, pending: 0, last: None });
    assert!(!f.dir.join("data").join("measure-send.json").exists(), "off, the file is not even written");
}

#[test]
fn on_a_measure_sends_its_rows_and_what_goes_has_the_allowed_fields_and_no_others() {
    let server = Server::start();
    let f = Fixture::new(&server, true, vec![item(32768), item(8192)]);
    f.wait("the first request", || server.calls() == 1);
    f.wait("the file", || f.sender.state().sent == 2);

    let body = server.bodies.lock().unwrap()[0].clone();
    assert_eq!(body.as_array().unwrap().len(), 2, "both rows in one request");
    for sent in body.as_array().unwrap() {
        let mut found = Vec::new();
        key_paths(sent, "", &mut found);
        found.sort();
        found.dedup();
        let mut allowed: Vec<String> = ALLOWED.iter().map(|s| s.to_string()).collect();
        allowed.sort();
        assert_eq!(found, allowed, "no key more, at any level");
    }
    let state = f.sender.state();
    assert_eq!((state.on, state.sent, state.pending), (true, 2, 0));
    assert!(state.last.is_some());
    assert_eq!(f.file()["sent"].as_array().unwrap().len(), 2);
}

#[test]
fn a_combination_that_went_does_not_go_again_and_a_new_one_does() {
    let server = Server::start();
    let f = Fixture::new(&server, true, vec![item(32768)]);
    f.wait("the first request", || server.calls() == 1);
    f.sender.measured();
    f.sender.measured();
    nothing_for(300);
    assert_eq!(server.calls(), 1, "the same row, measured again with the same numbers, is not sent again");

    f.here.rows.lock().unwrap().push(item(8192));
    f.sender.measured();
    f.wait("the second request", || server.calls() == 2);
    assert_eq!(server.bodies.lock().unwrap()[1].as_array().unwrap().len(), 1, "only what is new");
    assert_eq!(server.bodies.lock().unwrap()[1][0]["context"], 8192);

    let mut again = item(32768);
    again.speed.write.tok_s = 90.0;
    f.here.rows.lock().unwrap().push(again);
    f.sender.measured();
    f.wait("the measure taken again", || server.calls() == 3);
    f.wait("sent", || f.sender.state().sent == 3);
}

#[test]
fn a_reply_of_a_conversation_gives_one_sample_for_each_combination_and_a_short_one_none() {
    let server = Server::start();
    let f = Fixture::new(&server, true, vec![]);
    let b = fixture(Engine::one());
    b.m.set_reply_observer(Arc::new(f.sender.clone()));

    // too little read: the cache covered the prompt
    assert_eq!(b.send(&chat("a", &words("rule", 20), "C:/one", "hi").limit(64)), 200);
    nothing_for(200);
    assert_eq!(f.here.described.load(Ordering::SeqCst), 0);

    let long = chat("a", &words("rule", 700), "C:/one", "a question").limit(64);
    assert_eq!(b.send(&long), 200);
    f.wait("the sample", || server.calls() == 1);
    let sample = server.bodies.lock().unwrap()[0][0].clone();
    assert_eq!((sample["origin"].clone(), sample["context"].clone(), sample["model"]["key"].clone()), (json!("conversation"), json!(65536), json!("a")));
    assert!(sample["speed"]["read"][0]["tokens"].as_u64().unwrap() >= 700 && sample["speed"]["write"]["tokens"] == 64, "{sample}");

    assert_eq!(b.send(&long), 200);
    assert_eq!(b.send(&chat("a", &words("rule", 800), "C:/two", "another").limit(64)), 200);
    nothing_for(300);
    assert_eq!(server.calls(), 1, "the same combination is not sampled again");
    assert_eq!(f.here.described.load(Ordering::SeqCst), 1, "nor is it described again");
}

#[test]
fn a_streamed_reply_gives_its_sample_too() {
    let server = Server::start();
    let f = Fixture::new(&server, true, vec![]);
    let b = fixture(Engine::one());
    b.m.set_reply_observer(Arc::new(f.sender.clone()));
    let body = json!({ "model": "a", "stream": true, "max_tokens": 64, "messages": [{ "role": "user", "content": words("w", 300) }] });
    let reply = support::post(&b.url("/v1/chat/completions"), &[("Content-Type", "application/json")], &body.to_string());
    assert_eq!(support::code_of(&reply), 200);
    assert!(support::text_of(reply).contains("[DONE]"));
    f.wait("the sample of a streamed reply", || server.calls() == 1);
    assert_eq!(server.bodies.lock().unwrap()[0][0]["speed"]["read"][0]["tokens"], 300);
}

#[test]
fn a_request_that_does_not_go_through_leaves_the_queue_in_the_file_and_goes_later() {
    let server = Server::start();
    server.answers(vec![(503, r#"{"error":"down"}"#.into(), None), (500, "oops".into(), None)]);
    let f = Fixture::new(&server, true, vec![item(32768)]);
    f.wait("two failures and then the third request", || server.calls() == 3 && f.sender.state().sent == 1);
    assert_eq!(f.sender.state().pending, 0);
    assert!(f.here.log.lock().unwrap().len() >= 2, "a line of the log for each failure, no error shown: {:?}", f.here.log.lock().unwrap());
    let calls = server.bodies.lock().unwrap().clone();
    assert!(calls.iter().all(|c| *c == calls[0]), "the same object each time");
}

#[test]
fn no_network_keeps_the_queue_and_a_new_run_of_the_app_still_has_it() {
    let dir = tempfile::tempdir().unwrap();
    // an address where nothing listens
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api/measures", closed.local_addr().unwrap());
    drop(closed);
    let first = Fixture::in_dir(dir.path(), settings(&url), true, vec![item(32768)]);
    first.wait("the item is waiting", || first.sender.state().pending == 1);
    nothing_for(300);
    assert_eq!((first.sender.state().sent, first.sender.state().pending), (0, 1));
    assert_eq!(first.file()["pending"].as_array().unwrap().len(), 1);
    first.sender.stop();

    // the app starts again later, with the network back: the queue goes without a new measure
    let server = Server::start();
    let second = Fixture::in_dir(dir.path(), settings(&server.url), true, vec![]);
    second.wait("the queue goes", || server.calls() == 1 && second.sender.state().sent == 1);
    assert_eq!(second.sender.state().pending, 0);
}

#[test]
fn a_server_that_asks_to_wait_is_waited_for() {
    let server = Server::start();
    server.answers(vec![(429, r#"{"error":"slow down"}"#.into(), Some(1))]);
    let f = Fixture::new(&server, true, vec![item(32768)]);
    f.wait("the first request", || server.calls() == 1);
    let t0 = Instant::now();
    f.wait("the second", || server.calls() == 2);
    assert!(t0.elapsed() >= Duration::from_millis(700), "waited {:?}, the settings' longest wait is 800 ms", t0.elapsed());
}

#[test]
fn an_object_the_server_will_never_take_is_taken_out_of_the_queue_and_not_offered_again() {
    let server = Server::start();
    server.answers(vec![(400, r#"{"error":"gpus[0].vendor: must be one of nvidia, amd, intel, other","index":1}"#.into(), None)]);
    let f = Fixture::new(&server, true, vec![item(32768), item(8192)]);
    f.wait("the second request", || server.calls() == 2 && f.sender.state().sent == 1);
    assert_eq!(server.bodies.lock().unwrap()[1].as_array().unwrap().len(), 1, "the rest goes at once");
    assert_eq!(server.bodies.lock().unwrap()[1][0]["context"], 32768);
    assert_eq!(f.sender.state().pending, 0);
    assert_eq!(f.file()["refused"].as_array().unwrap().len(), 1);
    f.sender.measured();
    nothing_for(300);
    assert_eq!(server.calls(), 2, "the refused one is not offered again");
    assert!(f.here.log.lock().unwrap().iter().any(|l| l["refused"].as_str().is_some_and(|r| r.contains("vendor"))));
}

#[test]
fn an_answer_that_is_not_the_servers_keeps_the_queue() {
    let server = Server::start();
    // a portal or a rewrite gone wrong answers 200 with a page; a proxy answers 400 with no index
    server.answers(vec![(200, "<html>welcome</html>".into(), None), (400, "Bad Request".into(), None)]);
    let f = Fixture::new(&server, true, vec![item(32768)]);
    f.wait("two answers that are not the server's and then the third request", || server.calls() == 3 && f.sender.state().sent == 1);
    assert!(f.file()["refused"].as_array().unwrap().is_empty(), "nothing refused for good: {}", f.file());
    let calls = server.bodies.lock().unwrap().clone();
    assert!(calls.iter().all(|c| *c == calls[0]), "the same object each time");
}

#[test]
fn a_body_the_server_finds_too_large_is_split() {
    let server = Server::start();
    server.answers(vec![(413, r#"{"error":"too large"}"#.into(), None)]);
    let f = Fixture::new(&server, true, vec![item(1024), item(2048), item(4096), item(8192)]);
    f.wait("all sent", || f.sender.state().sent == 4);
    assert_eq!(server.bodies.lock().unwrap()[0].as_array().unwrap().len(), 4);
    assert!(server.bodies.lock().unwrap()[1].as_array().unwrap().len() <= 2, "half of it the second time");
}

#[test]
fn turning_it_off_empties_the_queue_and_stops_the_requests_and_turning_it_on_sends_the_rows() {
    let server = Server::start();
    server.answers(vec![(503, "down".into(), None); 50]);
    let f = Fixture::new(&server, true, vec![item(32768)]);
    f.wait("something waits", || f.sender.state().pending == 1 && server.calls() >= 1);

    let off = f.sender.set(false).unwrap();
    assert_eq!(off, State { on: false, sent: 0, pending: 0, last: None });
    assert_eq!(f.file()["pending"], json!([]));
    assert_eq!(*f.here.saved.lock().unwrap(), [false]);
    let calls = server.calls();
    nothing_for(500);
    assert_eq!(server.calls(), calls, "no request after it was turned off");
    f.sender.measured();
    nothing_for(200);
    assert_eq!(server.calls(), calls, "not even after a measure");

    server.script.lock().unwrap().clear();
    let on = f.sender.set(true).unwrap();
    assert!(on.on);
    f.wait("the rows go", || f.sender.state().sent == 1);
    assert_eq!(*f.here.saved.lock().unwrap(), [false, true]);
}

#[test]
fn every_change_is_told_and_the_last_event_is_the_state() {
    let server = Server::start();
    let f = Fixture::new(&server, true, vec![item(32768)]);
    f.wait("sent", || f.sender.state().sent == 1);
    f.wait("told", || f.states.lock().unwrap().last().is_some_and(|s| s.sent == 1));
    let states = f.states.lock().unwrap().clone();
    assert_eq!((states[0].pending, states[0].sent), (1, 0), "it waited first: {states:?}");
    assert_eq!(states.last().unwrap(), &f.sender.state());
    f.sender.set(false).unwrap();
    assert!(!f.states.lock().unwrap().last().unwrap().on);
}

#[test]
fn a_file_that_cannot_be_used_is_not_overwritten_and_the_sending_cannot_be_turned_on() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    let file = dir.path().join("data").join("measure-send.json");
    let server = Server::start();
    for text in ["{ not json", r#"{ "version": 99, "sent": [], "pending": [] }"#] {
        std::fs::write(&file, text).unwrap();
        let f = Fixture::in_dir(dir.path(), settings(&server.url), false, vec![item(32768)]);
        let e = f.sender.set(true).unwrap_err();
        assert!(mango_common::user_phrase(&e).len() > 20, "{e:#}");
        assert!(f.here.saved.lock().unwrap().is_empty(), "the choice was not saved");
        assert_eq!(f.sender.state(), State { on: false, sent: 0, pending: 0, last: None });
        assert!(f.sender.set(false).is_ok(), "it can always be turned off");
        nothing_for(100);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "the file was not touched");
    }
    assert_eq!(server.calls(), 0);
}

#[test]
fn what_the_user_would_see_is_what_would_go() {
    let server = Server::start();
    let f = Fixture::new(&server, false, vec![item(32768), item(8192)]);
    let shown = f.sender.preview().unwrap();
    assert_eq!(shown, vec![item(32768), item(8192)]);
    f.sender.set(true).unwrap();
    f.wait("sent", || server.calls() == 1);
    let sent: Vec<Item> = serde_json::from_value(server.bodies.lock().unwrap()[0].clone()).unwrap();
    assert_eq!(sent, shown, "the same objects, field by field");
}

/// The app's sender against the real server, started on a free port with a database of its own: what the server rejects and what it
/// keeps. Needs the server's program: `MANGO_MEASURE_SERVER=<path to mango-measure-server.exe> cargo test -p engine --test measure_send -- --ignored`.
#[test]
#[ignore = "needs the measures server's program in MANGO_MEASURE_SERVER"]
fn the_real_server_takes_what_the_app_sends_and_finds_it_by_hardware() {
    let program = std::env::var("MANGO_MEASURE_SERVER").expect("MANGO_MEASURE_SERVER is the path of the server's program");
    let dir = tempfile::tempdir().unwrap();
    let port = support::free_port();
    let mut server = std::process::Command::new(program)
        .env("MEASURE_LISTEN", format!("127.0.0.1:{port}"))
        .env("MEASURE_DB", dir.path().join("measures.db"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let t0 = Instant::now();
    while !support::get(&format!("{base}/api/health"), &[]).status().is_success() {
        assert!(t0.elapsed() < Duration::from_secs(20), "the server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }

    let store = tempfile::tempdir().unwrap();
    let f = Fixture::in_dir(store.path(), settings(&format!("{base}/api/measures")), true, vec![item(32768), item(8192)]);
    f.wait("sent to the real server", || f.sender.state().sent == 2);
    assert_eq!(f.file()["refused"], json!([]));

    let found = support::json_of(support::get(&format!("{base}/api/measures?gpu=NVIDIA%20GeForce%20RTX%203060%20Ti&cpu=Intel%20Core%20Ultra%205%20245K&ram_gib=32"), &[]));
    assert_eq!(found["items"].as_array().unwrap().len(), 2);
    let kept: Vec<Item> = found["items"].as_array().unwrap().iter().map(|i| serde_json::from_value(i["measure"].clone()).unwrap()).collect();
    assert!(kept.contains(&item(32768)) && kept.contains(&item(8192)), "the server keeps the object as the app sent it");

    let _ = server.kill();
    let _ = server.wait();
}

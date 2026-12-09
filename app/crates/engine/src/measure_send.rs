//! The sending of the measures to the Mango Code server, when the user turned it on (Settings › Computer). Off, nothing is built and
//! nothing is sent: no object, no request, not after a measure either.
//!
//! What goes: the rows of the computer's measure, once each (`engine_cfg::measure_send` builds the objects), and a sample of each
//! combination of cards, model, engine and context seen in a conversation, from the engine's own `timings` of a reply
//! (`ReplyObserver`: it is told after the reply was sent, and with the sending off it is not even asked). A combination that was sent is
//! not sent again (`Item::key`). What waits for the network is in `<data>\measure-send.json` and goes in order, one request at a
//! time; a request that does not go through (no network, a server that refuses or does not answer) leaves everything where it was
//! and is made again after a wait that doubles up to `Settings::longest_wait`. Nothing is shown to the user as a fault: a line of the
//! log tells it. The server's answer of an object it will never take (`400`) takes that object out of the queue for good.
//!
//! The work is done by a thread of its own, so that no request of a conversation, no click and no measure waits for the network or for
//! the description of the computer.

use anyhow::Result;
use engine_cfg::measure_send::{Item, Timings};
use engine_cfg::measure_send_file::{Pending, SendStore};
use engine_cfg::EnginePlan;
use mango_common::user_phrase;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Where the measures go: the one address of the app. A path of `ciaomango.com` that is forwarded to the server.
pub const ENDPOINT: &str = "https://ciaomango.com/api/measures";

/// The most objects in a request and the most bytes of its body: the server's limits are 50 and 64 KiB.
const MAX_OBJECTS: usize = 50;
const MAX_BODY: usize = 48 * 1024;
/// How long a request may take, all told.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// What the sending asks of the app around it.
pub trait World: Send + Sync {
    /// Whether the user turned sending on, from the saved choices.
    fn consent(&self) -> Result<bool>;
    fn save_consent(&self, on: bool) -> Result<()>;
    /// The objects of the rows of the measure as they are now.
    fn rows(&self) -> Result<Vec<Item>>;
    /// The object of a reply of `plan`, or none if the plan is not one of this computer.
    fn reply(&self, plan: &EnginePlan, timings: &Timings) -> Result<Option<Item>>;
    /// A line of the app's log.
    fn log(&self, line: Value);
}

pub struct Settings {
    pub endpoint: String,
    /// The wait after the first failure, and the longest the doubling reaches.
    pub first_wait: Duration,
    pub longest_wait: Duration,
}

impl Settings {
    /// A minute after the first failure, then two, four... up to six hours: a computer that is offline for a day tries a few times, not
    /// all day.
    pub fn standard() -> Settings {
        Settings { endpoint: ENDPOINT.into(), first_wait: Duration::from_secs(60), longest_wait: Duration::from_secs(6 * 3600) }
    }
}

/// What the interface shows (`computer.measureSendState`, and the event `mango-measure-send` at every change).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct State {
    pub on: bool,
    /// The combinations the server has.
    pub sent: usize,
    /// The objects that wait for the network.
    pub pending: usize,
    /// When the last object went through, RFC 3339; `None` before the first.
    pub last: Option<String>,
}

#[derive(Default)]
struct Work {
    /// The rows of the measure are to be looked at: a measure ended, the sending was turned on, the app started.
    scan: bool,
    replies: VecDeque<(EnginePlan, Timings)>,
    /// The combinations of replies taken in this run, whatever came of them.
    seen: HashSet<String>,
    /// Not before this, after a failure; and how long the next failure waits.
    retry_at: Option<Instant>,
    wait: Duration,
    /// The most objects to put in a request: less after the server said a body was too large.
    batch: usize,
    stop: bool,
}

struct Inner {
    world: Arc<dyn World>,
    /// The file, or the sentence that says why it cannot be used.
    store: Result<SendStore, String>,
    settings: Settings,
    on: AtomicBool,
    work: Mutex<Work>,
    changed: Condvar,
    /// The changes are told in the order they happened.
    announcing: Mutex<()>,
    on_change: Box<dyn Fn(&State) + Send + Sync>,
}

#[derive(Clone)]
pub struct Sender(Arc<Inner>);

/// How the server took a request.
enum Reply {
    Taken,
    /// `400` from our server: the object at `index` of the request is not one it will take, `why` says so.
    Refused { index: usize, why: String },
    /// `413`: the body is too large.
    TooLarge,
    /// Anything else: later. `after`: what the server asked to wait, in seconds.
    Later { why: String, after: Option<u64> },
}

impl Sender {
    /// `store`: the file, read once; an error is the sentence that says why nothing is sent. `on_change`: told after every change of
    /// the state, in order. Starts the thread that does the work.
    pub fn new(world: Arc<dyn World>, store: Result<SendStore>, settings: Settings, on_change: Box<dyn Fn(&State) + Send + Sync>) -> Sender {
        let on = world.consent().unwrap_or_else(|e| {
            world.log(json!({ "event": "measure send", "error": format!("{e:#}") }));
            false
        });
        let store = store.map_err(|e| user_phrase(&e));
        let work = Work { scan: on && store.is_ok(), wait: settings.first_wait, batch: MAX_OBJECTS, ..Work::default() };
        let sender = Sender(Arc::new(Inner { world, store, settings, on: AtomicBool::new(on), work: Mutex::new(work), changed: Condvar::new(), announcing: Mutex::new(()), on_change }));
        let thread = sender.clone();
        // The thread holds the sender: it ends with `stop`, or with the process.
        std::thread::Builder::new().name("measure-send".into()).spawn(move || thread.run()).expect("a thread for the sending");
        sender
    }

    fn lock(&self) -> MutexGuard<'_, Work> {
        self.0.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn on(&self) -> bool {
        self.0.on.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> State {
        let file = self.0.store.as_ref().ok().map(SendStore::snapshot);
        State { on: self.on(), sent: file.as_ref().map_or(0, |f| f.sent.len()), pending: file.as_ref().map_or(0, |f| f.pending.len()), last: file.and_then(|f| f.last.clone()) }
    }

    fn announce(&self) {
        let _in_order = self.0.announcing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (self.0.on_change)(&self.state());
    }

    /// Turns the sending on or off, as a choice the user makes. Off, what waited is thrown away and nothing leaves; what already left
    /// stays where it is. On, the rows of the measure that were not sent go. The answer is the new state; an error is the sentence for
    /// the user (the file of what was sent cannot be used, the choices cannot be saved).
    pub fn set(&self, on: bool) -> Result<State> {
        if let (true, Err(why)) = (on, &self.0.store) {
            anyhow::bail!("{why}");
        }
        self.0.world.save_consent(on)?;
        self.apply(on)?;
        Ok(self.state())
    }

    /// The choices were written: whether the sending is on is read again, as it may have been changed by hand.
    pub fn refresh_consent(&self) {
        match self.0.world.consent() {
            Ok(on) if on != self.on() => {
                if let Err(e) = self.apply(on) {
                    self.0.world.log(json!({ "event": "measure send", "error": format!("{e:#}") }));
                }
            }
            Ok(_) => {}
            Err(e) => self.0.world.log(json!({ "event": "measure send", "error": format!("{e:#}") })),
        }
    }

    fn apply(&self, on: bool) -> Result<()> {
        self.0.on.store(on, Ordering::SeqCst);
        if let Ok(store) = &self.0.store {
            if on {
                self.lock().scan = true;
            } else {
                // what was only seen and not sent is forgotten with the queue: turned on again, it may go
                let mut work = self.lock();
                work.seen.clear();
                work.replies.clear();
                drop(work);
                store.update(|f| f.pending.clear())?;
            }
        }
        self.0.changed.notify_all();
        self.announce();
        Ok(())
    }

    /// The measure's rows changed (a measure ended): what is new in them goes, if the sending is on.
    pub fn measured(&self) {
        if self.on() {
            self.lock().scan = true;
            self.0.changed.notify_all();
        }
    }

    /// The objects that the rows of the measure give now, exactly as they would be sent.
    pub fn preview(&self) -> Result<Vec<Item>> {
        self.0.world.rows()
    }

    /// The thread ends; what is not sent stays in the file.
    pub fn stop(&self) {
        self.lock().stop = true;
        self.0.changed.notify_all();
    }

    fn run(&self) {
        loop {
            let (scan, replies) = {
                let mut work = self.lock();
                loop {
                    if work.stop {
                        return;
                    }
                    let waiting = self.on() && self.0.store.as_ref().is_ok_and(|s| !s.snapshot().pending.is_empty());
                    let due = work.retry_at.is_none_or(|t| Instant::now() >= t);
                    if work.scan || !work.replies.is_empty() || (waiting && due) {
                        break;
                    }
                    work = match work.retry_at.filter(|_| waiting) {
                        Some(t) => self.0.changed.wait_timeout(work, t.saturating_duration_since(Instant::now())).unwrap_or_else(std::sync::PoisonError::into_inner).0,
                        None => self.0.changed.wait(work).unwrap_or_else(std::sync::PoisonError::into_inner),
                    };
                }
                (std::mem::take(&mut work.scan), std::mem::take(&mut work.replies))
            };
            self.take_in(scan, replies);
            self.send_what_waits();
        }
    }

    /// Puts in the queue what is new in the rows of the measure and in the replies seen.
    fn take_in(&self, scan: bool, replies: VecDeque<(EnginePlan, Timings)>) {
        let Ok(store) = &self.0.store else { return };
        if !self.on() {
            return;
        }
        let log = |e: anyhow::Error, model: Option<&str>| self.0.world.log(json!({ "event": "measure send", "model": model, "error": format!("{e:#}") }));
        let scanned = if scan { self.0.world.rows().unwrap_or_else(|e| { log(e, None); Vec::new() }) } else { Vec::new() };
        let seen = replies.into_iter().filter_map(|(plan, timings)| self.0.world.reply(&plan, &timings).unwrap_or_else(|e| { log(e, Some(&plan.key)); None }));
        let known = store.snapshot();
        let new: Vec<Pending> = scanned.into_iter().chain(seen).fold(Vec::new(), |mut new, item| {
            let key = item.key();
            if !known.knows(&key) && !new.iter().any(|p: &Pending| p.key == key) {
                new.push(Pending { key, item });
            }
            new
        });
        if new.is_empty() {
            return;
        }
        // Looked at again inside the file's lock: a sending turned off meanwhile has emptied the queue and leaves it so.
        match store.update(|f| {
            if self.on() {
                f.pending.extend(new);
            }
        }) {
            Ok(_) => self.announce(),
            Err(e) => self.0.world.log(json!({ "event": "measure send", "error": format!("{e:#}") })),
        }
    }

    /// Sends the queue, one request after the other, until it is empty or a request does not go through.
    fn send_what_waits(&self) {
        let Ok(store) = &self.0.store else { return };
        loop {
            let (batch, body) = {
                let work = self.lock();
                if !self.on() || work.stop || work.retry_at.is_some_and(|t| Instant::now() < t) {
                    return;
                }
                let pending = store.snapshot().pending.clone();
                let mut size = 2;
                let mut batch: Vec<Pending> = pending
                    .iter()
                    .take(work.batch)
                    .take_while(|p| {
                        size += serde_json::to_string(&p.item).map_or(usize::MAX, |s| s.len() + 1);
                        size <= MAX_BODY
                    })
                    .cloned()
                    .collect();
                // An object larger than the body goes alone and is the server's to refuse.
                if batch.is_empty() {
                    batch = pending.into_iter().take(1).collect();
                }
                if batch.is_empty() {
                    return;
                }
                let body = serde_json::to_string(&batch.iter().map(|p| &p.item).collect::<Vec<_>>()).expect("objects of plain data");
                (batch, body)
            };
            let sent_at = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            let keys: Vec<String> = batch.iter().map(|p| p.key.clone()).collect();
            let update = match self.post(&body, batch.len()) {
                Reply::Taken => {
                    let mut work = self.lock();
                    (work.retry_at, work.wait) = (None, self.0.settings.first_wait);
                    drop(work);
                    store.update(|f| {
                        f.pending.retain(|p| !keys.contains(&p.key));
                        for key in &keys {
                            if !f.sent.contains(key) {
                                f.sent.push(key.clone());
                            }
                        }
                        f.last = Some(sent_at);
                    })
                }
                Reply::Refused { index, why } => {
                    self.0.world.log(json!({ "event": "measure send", "refused": why, "index": index }));
                    let Some(key) = keys.get(index) else {
                        self.later(None);
                        return;
                    };
                    self.refuse(store, vec![key.clone()])
                }
                Reply::TooLarge if batch.len() > 1 => {
                    self.lock().batch = batch.len() / 2;
                    continue;
                }
                Reply::TooLarge => {
                    self.0.world.log(json!({ "event": "measure send", "refused": "the body is too large for the server" }));
                    self.refuse(store, keys)
                }
                Reply::Later { why, after } => {
                    self.0.world.log(json!({ "event": "measure send", "later": why }));
                    self.later(after);
                    return;
                }
            };
            match update {
                Ok(_) => self.announce(),
                Err(e) => {
                    self.0.world.log(json!({ "event": "measure send", "error": format!("{e:#}") }));
                    self.later(None);
                    return;
                }
            }
        }
    }

    /// Takes the objects out of the queue for good: the server will not take them, and they are not offered again.
    fn refuse(&self, store: &SendStore, keys: Vec<String>) -> Result<Arc<engine_cfg::measure_send_file::SendFile>> {
        store.update(|f| {
            f.pending.retain(|p| !keys.contains(&p.key));
            for key in keys {
                if !f.refused.contains(&key) {
                    f.refused.push(key);
                }
            }
        })
    }

    /// The next request waits: what the server asked for, or the wait that doubles at every failure.
    fn later(&self, after: Option<u64>) {
        let mut work = self.lock();
        let wait = after.map_or(work.wait, |s| Duration::from_secs(s).clamp(self.0.settings.first_wait, self.0.settings.longest_wait));
        work.retry_at = Some(Instant::now() + wait);
        work.wait = (work.wait * 2).min(self.0.settings.longest_wait);
    }

    /// `sent`: the objects in `body`, which the server's answer must count.
    fn post(&self, body: &str, sent: usize) -> Reply {
        let endpoint = &self.0.settings.endpoint;
        let agent = mango_common::internet::agent_with_replies(endpoint, REQUEST_TIMEOUT);
        let mut reply = match agent.post(endpoint).header("Content-Type", "application/json").send(body) {
            Ok(reply) => reply,
            Err(e) => return Reply::Later { why: mango_common::internet::explain(&e, endpoint).unwrap_or_else(|| e.to_string()), after: None },
        };
        let status = reply.status().as_u16();
        let after = reply.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
        let text = reply.body_mut().read_to_string().unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let short = || text.chars().take(200).collect::<String>();
        match status {
            // only our server's own answer counts as taken: a portal or a proxy may answer 200 with something else
            200..=299 if v["accepted"].as_u64() == Some(sent as u64) => Reply::Taken,
            200..=299 => Reply::Later { why: format!("{status} without the server's answer: {}", short()), after },
            // only our server's refusal of one object takes it out for good; any other 400 (a proxy, a rewrite) is passing
            400 if v["index"].as_u64().is_some() => {
                Reply::Refused { index: v["index"].as_u64().map_or(usize::MAX, |i| i as usize), why: v["error"].as_str().unwrap_or("refused").chars().take(300).collect() }
            }
            413 => Reply::TooLarge,
            _ => Reply::Later { why: format!("{status}: {}", short()), after },
        }
    }
}

impl crate::ReplyObserver for Sender {
    fn wanted(&self) -> bool {
        self.on() && self.0.store.is_ok()
    }

    fn replied(&self, manager: &crate::EngineManager, model: &str, timings: &Value) {
        let Some(timings) = Timings::of(timings) else { return };
        let Some(plan) = manager.running_plan().filter(|p| p.key == model) else { return };
        let combination = format!(
            "{model}|{}|{}|{:?}|{}",
            plan.ctx,
            plan.spec.exe.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            plan.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(),
            plan.spec.args.windows(2).find(|w| w[0] == "-t").map_or("", |w| w[1].as_str())
        );
        let mut work = self.lock();
        if work.seen.insert(combination) {
            work.replies.push_back((plan, timings));
            drop(work);
            self.0.changed.notify_all();
        }
    }
}

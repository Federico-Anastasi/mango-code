//! The slots of an official llama.cpp engine, scheduled by the manager: the engine runs what it is told and decides nothing.
//!
//! **One slot, and more only while they are needed.** With one slot the engine is at its fastest for a conversation alone (with
//! several, some models lose the reuse of the computation graph between tokens and a conversation alone runs a quarter slower),
//! so it starts with one. When a second conversation has to work together with the one at work, the engine is started again with
//! the slots its plan can take (`SlotCache::growth`, `-np`) over one pool of context (`SlotCache::pool`, `-c` with
//! `--kv-unified`): the reply being written is let finish, what is in the slot is saved in the conversation's file, and each
//! conversation comes back when its own request does. When only one conversation is left at work the engine goes back to one
//! slot the same way (`Slots::wait_for_one`, `EngineManager::back_to_one_slot`). Neither restart falls in a reply: the manager
//! waits until no request is in the engine.
//!
//! **Who is who.** A conversation is the one the agent names (`prefix::CONVERSATION`, the session's id). The manager never guesses it
//! from what a request says. A request without the header (the rewrite of a picture's description, the name of a copy of a
//! project, another program that uses the shared engine) belongs to no conversation: it takes an empty slot or, if there is none,
//! the one used longest ago, and clears it when it is done; what it displaced is saved on disk first and comes back when it is
//! asked for. Every route of the engine that generates is served this way (`cap_field`), not only the chat one; the engine reads
//! nothing of one conversation into another.
//!
//! **Admission.** A request goes to the engine when its slot is free and the pool has room for it: the contexts of the other
//! slots (what a request at work may take: its context and the growth of its answer, `margin`; the tokens of an idle one),
//! this request's expected context and its margin must add up to the pool at most. If not, the idle slots used longest ago
//! are saved and cleared until it does; if the others at work still do not leave room, it waits, in order of arrival (a request
//! of a conversation that is being served waits for it alone, and the ones after it do not wait for it). A request alone in the
//! engine goes whatever it needs: the pool is its, as with one slot.
//!
//! **The reserve is kept.** The engine answers every slot at work «Context size has been exceeded.» when the pool runs out, so
//! what a request may add to the pool is not left to the model: with several slots the request is written the limit of its answer
//! (`max_tokens` or the route's own field), the margin it was reserved. An answer that goes on stops there as an answer cut by its
//! length does (`finish_reason: length`), and the agent takes it up again.
//!
//! **Swapping.** A slot that is cleared to make room is first saved in a file of its own (`memory::chat_file`), unless it holds
//! what a file already has; when the conversation comes back its file is restored into the slot it is given, before the
//! request is sent, so it reads only what is new. A conversation whose slot is being saved waits for the file, and does not read
//! again. A restore the engine refuses for lack of room does not remove the file: room is made and it is tried once more. A file
//! that is not there, that the engine cannot read or that does not fit even with nothing else in the engine is removed, and the
//! conversation reads again; the log says it. As the engine stops every conversation in a slot is saved, and each comes back when
//! its own request arrives, not before.
//!
//! With one slot nothing is swapped: the engine's own cache of prompts does what it can, and the conversation in the slot is
//! the one saved as the engine stops.

use crate::prefix::{ask, QUICK, STATE};
use crate::EngineManager;
use engine_cfg::{memory, SlotCache};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

/// The least the answer of a request may grow its context by, whatever the pool: a long answer of a model that thinks.
const MIN_MARGIN: u64 = 8192;
/// A request's text is this many bytes for each token of its prompt, as far as nothing has been measured: no tokenizer of the
/// models used here does worse than two bytes a token on text, so the estimate is never below what the engine will read.
const FIRST_BYTES_PER_TOKEN: f64 = 2.0;
/// What a measurement of bytes per token may be: a body of a few lines says nothing of the rest.
const BYTES_PER_TOKEN: std::ops::RangeInclusive<f64> = 1.0..=4.0;
const MIN_BODY_TO_MEASURE: usize = 4096;
/// What a picture in a request is taken to cost the context, an estimate: the models' image encoders give from some hundreds
/// to a few thousand tokens, by the size of the picture, and a base64 text of hundreds of kilobytes says nothing of it. When the
/// request is over the engine says what it was.
const IMAGE_TOKENS: u64 = 4096;

/// The routes of the engine that generate, with the field that limits their answer. All of them are served in the slots.
const GENERATING: [(&str, &str); 9] = [
    ("/v1/chat/completions", "max_tokens"),
    ("/chat/completions", "max_tokens"),
    ("/v1/completions", "max_tokens"),
    ("/completions", "max_tokens"),
    ("/completion", "n_predict"),
    ("/infill", "n_predict"),
    ("/v1/messages", "max_tokens"),
    ("/v1/responses", "max_output_tokens"),
    ("/responses", "max_output_tokens"),
];
/// Every field by which a request may limit its answer, whatever the route.
const LIMITS: [&str; 4] = ["max_tokens", "max_completion_tokens", "n_predict", "max_output_tokens"];
/// The kinds of part of a message that are not text.
const MEDIA: [&str; 7] = ["image_url", "image", "input_image", "input_audio", "audio", "video_url", "video"];

/// The field that limits the answer of a request to this route, if the route generates.
pub(crate) fn cap_field(path: &str) -> Option<&'static str> {
    GENERATING.iter().find(|(route, _)| *route == path).map(|(_, field)| *field)
}

/// The slots of one running engine: who holds each, what they hold, who waits.
pub(crate) struct Slots {
    pub(crate) cache: SlotCache,
    table: Mutex<Table>,
    changed: Condvar,
}

struct Table {
    slots: Vec<Slot>,
    /// A clock that counts the requests admitted.
    tick: u64,
    next_ticket: u64,
    /// The requests waiting, in order of arrival, with the conversation each is of.
    queue: VecDeque<(u64, Option<String>)>,
    /// The conversations the manager knows, by id.
    chats: HashMap<String, Known>,
    /// The conversations whose slot was given to another and is being saved: they wait for their file.
    saving: HashSet<String>,
    /// How many bytes of text a request has for each token of its prompt, as the last big request showed.
    bytes_per_token: f64,
    /// When each conversation's last request began or ended, and when the engine started: what tells that the engine may go back
    /// to one slot.
    active: HashMap<String, Instant>,
    started: Instant,
    /// The engine has stopped: whoever waits for something to happen here has nothing to wait for.
    closed: bool,
}

#[derive(Default)]
struct Slot {
    /// The conversation whose context the slot holds or is reserved for.
    owner: Option<String>,
    /// The tokens of context in it, as far as is known (what the engine said when the last request ended).
    tokens: u64,
    /// While a request is served (or the slot is being saved and cleared): the most it may take of the pool.
    reserved: u64,
    busy: bool,
    /// The turn of the last use.
    used: u64,
    /// The slot holds what the conversation's file holds: nothing was said since it was restored or saved.
    clean: bool,
    /// How many times what the slot holds has changed: what was read from the engine before a change is not applied after it.
    gen: u64,
}

impl Slot {
    /// What the slot takes of the pool.
    fn footprint(&self) -> u64 {
        if self.busy {
            self.reserved.max(self.tokens)
        } else {
            self.tokens
        }
    }

    fn holds_something(&self) -> bool {
        self.tokens > 0
    }

    /// The slot becomes `next`, which is another state of it.
    fn replace(&mut self, next: Slot) {
        *self = Slot { gen: self.gen + 1, ..next };
    }
}

/// What the manager knows of a conversation, in a slot or not.
#[derive(Default)]
struct Known {
    /// The tokens of its context at the end of its last request, or in its file.
    tokens: u64,
    /// The bytes of text and the pictures of its last request, when that request was served to its end; 0 when they are not
    /// known (the conversation is known by its file, or its last request was stopped).
    text: usize,
    media: usize,
    /// The file in the slots' folder that holds its context.
    file: Option<String>,
}

/// Whose a request is and what it will ask of the pool.
pub(crate) struct Who {
    /// The conversation, as a hash that depends on the engine's signature (a file saved under another one is of no use).
    id: Option<String>,
    /// The bytes of the request that are not pictures, and how many pictures it has.
    text: usize,
    media: usize,
    /// The most the request lets the answer take, when it says.
    grow: Option<u64>,
    /// The tokens of its text, counted by the engine, for a conversation whose size the manager does not know.
    counted: Option<u64>,
}

/// The right to use a slot, until the reply is over.
pub(crate) struct Turn {
    pub(crate) slots: Arc<Slots>,
    /// The slot of the request.
    pub(crate) id: usize,
    /// The slot already holds the conversation: it was there or its file has been restored into it.
    pub(crate) reused: bool,
    /// How far the answer may grow, when the engine has several slots: what the pool keeps for it.
    pub(crate) cap: Option<u64>,
    text: usize,
    media: usize,
    ended: bool,
}

/// What `Slots::admit` comes to.
pub(crate) enum Admission {
    Turn(Turn),
    /// The client closed while it waited.
    Gone,
    /// The engine is to be started again with more slots, for this request among others: it asks again when it has.
    Restart,
    /// The manager could not wait for the slot; the reason is for the client.
    Failed(String),
}

/// A slot to save and clear before it is used for something else.
struct Eviction {
    slot: usize,
    owner: Option<String>,
    tokens: u64,
    clean: bool,
}

struct Plan {
    slot: usize,
    evict: Vec<Eviction>,
    /// The conversation was not in a slot and has a file: its name and the tokens it holds.
    restore: Option<(String, u64)>,
    resident: bool,
    cap: Option<u64>,
}

/// What a request admitted took of the pool: the reply of the engine's `GET /slots`.
fn live(url: &str) -> Result<Vec<u64>, String> {
    let route = format!("{url}/slots");
    let mut reply = mango_common::internet::agent(&route, QUICK).get(&route).call().map_err(|e| format!("{e:#}"))?;
    let slots: Value = serde_json::from_reader(reply.body_mut().as_reader()).map_err(|e| format!("{e:#}"))?;
    let slots = slots.as_array().ok_or("the engine's slots are not a list")?;
    // The engine leaves `n_prompt_tokens` out of a slot that was never used.
    Ok(slots.iter().map(|s| s["n_prompt_tokens"].as_u64().unwrap_or(0)).collect())
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// What a request has that is not a picture and what it has of them: the size of its serialized parts and their number.
fn media_of(v: &Value) -> (usize, usize) {
    match v {
        Value::Object(o) if o.get("type").and_then(Value::as_str).is_some_and(|t| MEDIA.contains(&t)) => (v.to_string().len(), 1),
        Value::Object(o) => o
            .iter()
            .map(|(k, x)| match (k.as_str(), x) {
                ("multimodal_data", Value::Array(a)) => (x.to_string().len(), a.len()),
                _ => media_of(x),
            })
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        Value::Array(a) => a.iter().map(media_of).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        _ => (0, 0),
    }
}

impl Table {
    /// The most a request's answer may grow its context by, that the pool keeps for it: a quarter of the pool at most, an
    /// eighth of it or `MIN_MARGIN` otherwise, and what the request itself limits it to.
    fn margin(&self, who: &Who, pool: u64) -> u64 {
        let base = (pool / 8).max(MIN_MARGIN).min(pool / 4);
        who.grow.map_or(base, |g| base.min(g))
    }

    /// The context the request will have: what the conversation held at the end of its last request and what the request
    /// has beyond it, or all of it if the conversation is new. The text's bytes count with the measured bytes per token only
    /// when they are fewer than the first estimate: a tool's output of code or of another language holds more tokens per byte
    /// than the prose it was measured on, and the reserve must not fall short of it.
    fn expected(&self, who: &Who) -> u64 {
        let per_token = self.bytes_per_token.min(FIRST_BYTES_PER_TOKEN);
        let tokens = |bytes: usize| (bytes as f64 / per_token).ceil() as u64;
        let pictures = |n: usize| n as u64 * IMAGE_TOKENS;
        let whole = who.counted.map_or_else(|| tokens(who.text), |c| c) + pictures(who.media);
        match who.id.as_ref().and_then(|c| self.chats.get(c)) {
            Some(k) if k.text > 0 => k.tokens + tokens(who.text.saturating_sub(k.text)) + pictures(who.media.saturating_sub(k.media)),
            Some(k) => k.tokens.max(whole),
            None => whole,
        }
    }

    /// The conversation's own slot is at work, or is being saved: its request waits for that alone.
    fn waits_for_itself(&self, id: &str) -> bool {
        self.saving.contains(id) || self.slots.iter().any(|s| s.busy && s.owner.as_deref() == Some(id))
    }

    /// The request goes first among those that wait: the ones before it wait for their own conversation, which it does not hold
    /// up, or it is the first.
    fn may_go(&self, ticket: u64) -> bool {
        for (t, id) in &self.queue {
            if *t == ticket {
                return true;
            }
            if !id.as_ref().is_some_and(|c| self.waits_for_itself(c)) {
                return false;
            }
        }
        false
    }

    /// The engine has one slot, it is at work for another conversation, and this request is of a conversation: the two have to work
    /// together, which one slot cannot do.
    fn wants_growth(&self, who: &Who) -> bool {
        let Some(id) = who.id.as_ref() else { return false };
        self.slots.len() == 1 && self.slots[0].busy && self.slots[0].owner.as_ref().is_some_and(|o| o != id)
    }

    /// How long until the engine may go back to one slot: `None` while a request is served or waits, otherwise the time that is
    /// left of `linger` since the conversation before the last to work was last at it (or since the engine started).
    fn left_before_one_slot(&self, linger: Duration, now: Instant) -> Option<Duration> {
        if self.slots.iter().any(|s| s.busy) || !self.queue.is_empty() {
            return None;
        }
        let mut times: Vec<Instant> = self.active.values().copied().collect();
        times.sort();
        let second = times.len().checked_sub(2).map(|i| times[i]);
        let since = second.map_or(self.started, |t| t.max(self.started));
        Some((since + linger).saturating_duration_since(now))
    }

    /// The slot and the clearing that serve the request now, with the slots taken; `None` if it must wait.
    fn plan(&mut self, who: &Who, pool: u64, swaps: bool) -> Option<Plan> {
        if who.id.as_ref().is_some_and(|c| self.saving.contains(c)) {
            return None;
        }
        let own = who.id.as_ref().and_then(|c| self.slots.iter().position(|s| s.owner.as_ref() == Some(c)));
        let target = match own {
            Some(i) => (!self.slots[i].busy).then_some(i)?,
            None if !swaps => (!self.slots[0].busy).then_some(0)?,
            None => {
                let free = || self.slots.iter().enumerate().filter(|(_, s)| !s.busy);
                free().find(|(_, s)| s.owner.is_none() && !s.holds_something()).or_else(|| free().min_by_key(|(_, s)| s.used)).map(|(i, _)| i)?
            }
        };
        let resident = own.is_some();
        let displaced = |i: usize, s: &Slot| Eviction { slot: i, owner: s.owner.clone(), tokens: s.tokens, clean: s.clean };
        let mut evict = Vec::new();
        if swaps && !resident && (self.slots[target].holds_something() || self.slots[target].owner.is_some()) {
            evict.push(displaced(target, &self.slots[target]));
        }
        let expected = self.expected(who);
        let margin = self.margin(who, pool);
        let need = expected + margin;
        let others = |evict: &[Eviction]| -> u64 { self.slots.iter().enumerate().filter(|(i, _)| *i != target && !evict.iter().any(|e| e.slot == *i)).map(|(_, s)| s.footprint()).sum() };
        while swaps && others(&evict) + need > pool {
            let oldest = self
                .slots
                .iter()
                .enumerate()
                .filter(|(i, s)| *i != target && !s.busy && s.holds_something() && !evict.iter().any(|e| e.slot == *i))
                .min_by_key(|(_, s)| s.used)
                .map(|(i, s)| displaced(i, s));
            let Some(oldest) = oldest else { break };
            evict.push(oldest);
        }
        let others_at_work = self.slots.iter().enumerate().any(|(i, s)| i != target && s.busy);
        if others(&evict) + need > pool && others_at_work {
            return None;
        }
        self.tick += 1;
        let tick = self.tick;
        // The conversation that leaves the target slot is saved while the new one takes it: if it asks meanwhile it waits for its file.
        if let Some(owner) = evict.iter().find(|e| e.slot == target).and_then(|e| e.owner.clone()) {
            self.saving.insert(owner);
        }
        for e in evict.iter().filter(|e| e.slot != target) {
            let s = &mut self.slots[e.slot];
            s.busy = true;
            s.reserved = e.tokens;
            s.gen += 1;
        }
        let restore = (!resident)
            .then(|| who.id.as_ref().and_then(|c| self.chats.get(c)).and_then(|k| k.file.clone().map(|f| (f, k.tokens))))
            .flatten()
            // With one slot the content of another conversation is left to the engine.
            .filter(|_| swaps || !self.slots[target].holds_something());
        if let Some(id) = &who.id {
            self.active.insert(id.clone(), Instant::now());
        }
        let slot = &mut self.slots[target];
        let tokens = slot.tokens;
        slot.replace(Slot { owner: who.id.clone(), tokens, reserved: need.min(pool), busy: true, used: tick, clean: false, gen: 0 });
        // With several slots the answer may not pass what the pool kept for it; alone and over the pool, it is left to the engine.
        let cap = swaps.then(|| if need <= pool { margin } else { pool.saturating_sub(expected) }).filter(|c| *c > 0);
        Some(Plan { slot: target, evict, restore, resident, cap })
    }

    /// What a request that is over leaves in the table. `counted` is what the engine says its slots hold, read when the request
    /// ended, and `before` how often each slot had changed then; `complete`: the request was served to its end. The slots that
    /// were lost: the engine cleared them by itself.
    fn ended(&mut self, over: Over) -> Vec<(usize, u64, Option<String>)> {
        self.tick += 1;
        let tick = self.tick;
        let tokens = if over.erased { 0 } else { over.counted.map_or(self.slots[over.slot].reserved, |c| c[over.slot]) };
        // A request that was stopped or failed has read part of its text, and what it says of its size is not what the next will
        // be measured by.
        let measured = over.counted.map(|c| c[over.slot]).filter(|&n| n > 0 && over.complete && over.media == 0 && over.text >= MIN_BODY_TO_MEASURE);
        if let Some(n) = measured {
            self.bytes_per_token = (over.text as f64 / n as f64).clamp(*BYTES_PER_TOKEN.start(), *BYTES_PER_TOKEN.end());
        }
        let slot = &mut self.slots[over.slot];
        let owner = slot.owner.clone();
        slot.replace(Slot { owner: owner.clone().filter(|_| !over.erased), tokens, reserved: 0, busy: false, used: tick, clean: false, gen: 0 });
        if let Some(id) = owner.filter(|_| !over.erased) {
            self.active.insert(id.clone(), Instant::now());
            let known = self.chats.entry(id).or_default();
            known.tokens = tokens;
            (known.text, known.media) = if over.complete { (over.text, over.media) } else { (0, 0) };
        }
        let mut lost = Vec::new();
        // What the engine cleared by itself (it does when the pool is full) is no longer in the slot; a slot that a request has
        // changed since the engine was asked is left as that request made it.
        if let Some(counted) = over.counted {
            for (j, slot) in self.slots.iter_mut().enumerate().filter(|(j, s)| *j != over.slot && !s.busy && over.before.get(*j) == Some(&s.gen)) {
                let n = counted.get(j).copied().unwrap_or(slot.tokens);
                if n == 0 && slot.tokens > 0 {
                    lost.push((j, slot.tokens, slot.owner.take()));
                }
                slot.tokens = n;
            }
        }
        lost
    }

    /// The files that are no longer anyone's, and the slots that held what they held: they no longer have a copy on disk.
    fn forget(&mut self, gone: &[String]) {
        let ids: Vec<String> = self.chats.iter_mut().filter(|(_, k)| k.file.as_ref().is_some_and(|f| gone.contains(f))).map(|(id, k)| {
            k.file = None;
            id.clone()
        }).collect();
        for slot in self.slots.iter_mut().filter(|s| s.owner.as_ref().is_some_and(|o| ids.contains(o))) {
            slot.clean = false;
        }
    }
}

/// What a request that is over tells the table (`Table::ended`).
struct Over<'a> {
    slot: usize,
    counted: Option<&'a [u64]>,
    before: &'a [u64],
    erased: bool,
    text: usize,
    media: usize,
    complete: bool,
}

impl Slots {
    /// The slots of an engine that starts, with the conversations the folder has files of (`memory::chat_file`).
    pub(crate) fn new(cache: SlotCache) -> Slots {
        let slots = (0..cache.parallel.max(1)).map(|_| Slot::default()).collect();
        let mut chats = HashMap::new();
        for entry in std::fs::read_dir(&cache.folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((id, tokens)) = memory::parse_chat_file(&cache.model, &name) {
                chats.insert(id, Known { tokens, file: Some(name), ..Known::default() });
            }
        }
        let table = Table {
            slots,
            tick: 0,
            next_ticket: 0,
            queue: VecDeque::new(),
            chats,
            saving: HashSet::new(),
            bytes_per_token: FIRST_BYTES_PER_TOKEN,
            active: HashMap::new(),
            started: Instant::now(),
            closed: false,
        };
        Slots { cache, table: Mutex::new(table), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The engine has several slots: the manager names the slot of every request and swaps the conversations.
    pub(crate) fn swaps(&self) -> bool {
        self.cache.parallel > 1
    }

    /// How many conversations have a file from before the engine started.
    pub(crate) fn conversations(&self) -> usize {
        self.lock().chats.len()
    }

    /// The engine is ready: the time the conversations have to come back to it before it goes back to one slot counts from here, not
    /// from the start of its load, which takes as long as the model needs.
    pub(crate) fn ready(&self) {
        self.lock().started = Instant::now();
    }

    /// The engine has stopped.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    /// Waits until the engine may go back to one slot: only one conversation is left at work, nothing is being served or waits, and
    /// the others have been quiet for `linger`. `false` if the engine stops first.
    pub(crate) fn wait_for_one(&self, linger: Duration) -> bool {
        let mut table = self.lock();
        loop {
            if table.closed {
                return false;
            }
            table = match table.left_before_one_slot(linger, Instant::now()) {
                Some(left) if left.is_zero() => return true,
                Some(left) => self.changed.wait_timeout(table, left).unwrap_or_else(|e| e.into_inner()).0,
                None => self.changed.wait(table).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    /// Whose the request is, from the header `prefix::CONVERSATION` and the body.
    pub(crate) fn who(&self, header: Option<&str>, body: &[u8]) -> Who {
        let request: Value = serde_json::from_slice(body).unwrap_or_default();
        let grow = LIMITS.iter().filter_map(|field| request[*field].as_u64()).min();
        let (media_bytes, media) = media_of(&request);
        let id = header.map(str::trim).filter(|h| !h.is_empty()).map(|h| mango_common::sha256_hex(format!("{}\n{h}", self.cache.signature).as_bytes())[..16].to_string());
        Who { id, text: body.len().saturating_sub(media_bytes), media, grow, counted: None }
    }

    /// The request of a conversation whose size the manager does not know (a new one, one known by its file, one whose last request
    /// was stopped) is counted by the engine, so that the room it asks for is not a guess from its size: that costs a moment, once for
    /// each. If the engine cannot count it (a template that refuses the request) the guess from the size stands, which is never
    /// short; the request itself will meet the same error.
    pub(crate) fn count(&self, who: &mut Who, url: &str, body: &[u8]) {
        let unknown = who.id.as_ref().is_some_and(|id| self.lock().chats.get(id).is_none_or(|k| k.text == 0));
        if self.swaps() && unknown {
            who.counted = crate::prefix::count_tokens(url, body).ok();
        }
    }

    /// The slot for the request, ready: waits its turn, makes room (saving and clearing the slots used longest ago) and puts
    /// the conversation's file back if it has one. With one slot, a request of another conversation than the one at work asks the
    /// manager for more slots and comes back as `Restart`.
    pub(crate) fn admit(self: &Arc<Self>, who: &Who, m: &EngineManager, url: &str, client: &TcpStream) -> Admission {
        let gone = Arc::new(AtomicBool::new(false));
        let mut watching = false;
        let mut may_grow = self.cache.growth.is_some();
        let waited = Instant::now();
        let mut table = self.lock();
        let ticket = table.next_ticket;
        table.next_ticket += 1;
        table.queue.push_back((ticket, who.id.clone()));
        let leave = |mut table: MutexGuard<'_, Table>| {
            table.queue.retain(|(t, _)| *t != ticket);
            drop(table);
            self.changed.notify_all();
        };
        let plan = loop {
            if gone.load(Ordering::SeqCst) {
                leave(table);
                return Admission::Gone;
            }
            if table.may_go(ticket) {
                if let Some(plan) = table.plan(who, u64::from(self.cache.pool), self.swaps()) {
                    table.queue.retain(|(t, _)| *t != ticket);
                    break plan;
                }
            }
            if may_grow && table.wants_growth(who) {
                may_grow = false;
                drop(table);
                let restarts = m.want_more_slots(&self.cache.model);
                table = self.lock();
                if restarts {
                    leave(table);
                    return Admission::Restart;
                }
            }
            if !watching {
                watching = true;
                let stream = match client.try_clone() {
                    Ok(stream) => stream,
                    Err(e) => {
                        leave(table);
                        return Admission::Failed(format!("{e:#}"));
                    }
                };
                let (slots, flag) = (self.clone(), gone.clone());
                // Whoever waits is watched: if the client closes (the «Stop» button) it leaves the line at once.
                let spawned = std::thread::Builder::new().name("engine-waiting".into()).spawn(move || {
                    let mut b = [0u8; 1];
                    if let Ok(0) | Err(_) = stream.peek(&mut b) {
                        flag.store(true, Ordering::SeqCst);
                        let _table = slots.lock();
                        slots.changed.notify_all();
                    }
                });
                if let Err(e) = spawned {
                    leave(table);
                    return Admission::Failed(format!("{e:#}"));
                }
            }
            table = self.changed.wait(table).unwrap_or_else(|e| e.into_inner());
        };
        drop(table);
        // The next in line may be able to go now.
        self.changed.notify_all();
        if watching {
            m.log(json!({ "event": "swap", "action": "waited", "model": self.cache.model, "ms": waited.elapsed().as_millis() as u64 }));
        }
        Admission::Turn(self.carry_out(plan, who, m, url))
    }

    /// The clearing of the slots and the restore of the conversation that the plan calls for.
    fn carry_out(self: &Arc<Self>, plan: Plan, who: &Who, m: &EngineManager, url: &str) -> Turn {
        for e in &plan.evict {
            self.evict(m, url, e);
            let mut table = self.lock();
            if let (true, Some(owner)) = (e.slot == plan.slot, &e.owner) {
                table.saving.remove(owner);
            }
            let slot = &mut table.slots[e.slot];
            slot.tokens = 0;
            slot.clean = false;
            slot.gen += 1;
            if e.slot != plan.slot {
                let used = slot.used;
                slot.replace(Slot { used, ..Slot::default() });
            }
            drop(table);
            self.changed.notify_all();
        }
        let mut restored = false;
        if let (Some((file, tokens)), Some(id)) = (&plan.restore, &who.id) {
            let t0 = Instant::now();
            let mut line = json!({ "event": "swap", "action": "restore", "model": self.cache.model, "slot": plan.slot, "conversation": short(id), "file": file });
            match self.restore_file(m, url, plan.slot, file, *tokens) {
                Ok(v) => {
                    let n = v["n_restored"].as_u64().unwrap_or(0);
                    line["token"] = n.into();
                    line["bytes"] = v["n_read"].clone();
                    let mut table = self.lock();
                    table.slots[plan.slot].tokens = n;
                    table.slots[plan.slot].clean = true;
                    table.slots[plan.slot].gen += 1;
                    table.chats.entry(id.clone()).or_default().tokens = n;
                    restored = true;
                }
                Err(e) => {
                    line["error"] = e.into();
                    line["rereads"] = true.into();
                }
            }
            line["ms"] = (t0.elapsed().as_millis() as u64).into();
            m.log(line);
        }
        Turn { slots: self.clone(), id: plan.slot, reused: plan.resident || restored, cap: plan.cap, text: who.text, media: who.media, ended: false }
    }

    /// The slot is saved in the conversation's file, unless it holds what the file has, and cleared.
    fn evict(&self, m: &EngineManager, url: &str, e: &Eviction) {
        let model = &self.cache.model;
        if let (Some(id), true, false) = (&e.owner, e.tokens > 0, e.clean) {
            let t0 = Instant::now();
            let mut line = json!({ "event": "swap", "action": "save", "model": model, "slot": e.slot, "conversation": short(id) });
            match self.save(url, id, e.slot) {
                Ok(v) => {
                    line["token"] = v["n_saved"].clone();
                    line["bytes"] = v["n_written"].clone();
                    if let Some(t) = v.get("trim_error") {
                        line["trim_error"] = t.clone();
                    }
                }
                Err(err) => {
                    line["error"] = format!("{err:#}").into();
                    line["rereads"] = true.into();
                }
            }
            line["ms"] = (t0.elapsed().as_millis() as u64).into();
            m.log(line);
        }
        let t0 = Instant::now();
        let mut line = json!({ "event": "swap", "action": "erase", "model": model, "slot": e.slot, "token": e.tokens });
        if let Err(err) = ask(url, &format!("/slots/{}?action=erase", e.slot), &json!({}), Some(QUICK), None) {
            line["error"] = format!("{err:#}").into();
        }
        line["ms"] = (t0.elapsed().as_millis() as u64).into();
        m.log(line);
    }

    /// The slot saved as the conversation `id`'s file, which replaces the one it had once the engine says what it saved. The
    /// engine's reply on success, with `trim_error` if the space budget could not be kept. When it fails the conversation keeps
    /// the file it had: what is in it is still a beginning of the conversation, which the engine restores and goes on from.
    fn save(&self, url: &str, id: &str, slot: usize) -> anyhow::Result<Value> {
        let cache = &self.cache;
        let pending = memory::pending_chat_file(&cache.model, id);
        let outcome = ask(url, &format!("/slots/{slot}?action=save"), &json!({ "filename": pending }), Some(STATE), None).and_then(|v| {
            let n = v["n_saved"].as_u64().unwrap_or(0);
            anyhow::ensure!(n > 0, "the engine saved no tokens");
            let file = memory::chat_file(&cache.model, id, n);
            std::fs::rename(cache.folder.join(&pending), cache.folder.join(&file))?;
            Ok((v, file, n))
        });
        let (reply, old) = match outcome {
            Ok((mut v, file, n)) => {
                let mut table = self.lock();
                let known = table.chats.entry(id.to_string()).or_default();
                known.tokens = n;
                let old = known.file.replace(file.clone()).filter(|o| *o != file);
                drop(table);
                if let Some(error) = self.trimmed(memory::trim_slots(&cache.memory, &cache.folder, Some(&cache.folder.join(&file)))) {
                    v["trim_error"] = error.into();
                }
                (Ok(v), old)
            }
            Err(e) => (Err(e), None),
        };
        let _ = std::fs::remove_file(cache.folder.join(&pending));
        if let Some(old) = old {
            let _ = std::fs::remove_file(cache.folder.join(old));
        }
        reply
    }

    /// The files the space budget removed are no longer anyone's. The error, if the budget could not be kept.
    pub(crate) fn trimmed(&self, removed: anyhow::Result<Vec<std::path::PathBuf>>) -> Option<String> {
        let removed = match removed {
            Ok(r) => r,
            Err(e) => return Some(format!("{e:#}")),
        };
        let names: Vec<String> = removed.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        self.lock().forget(&names);
        None
    }

    /// The file restored into the slot: the engine's reply. If the engine says it has no room (it says that also of a file it
    /// cannot read) room is made, the slot used longest ago saved and cleared, and the restore is tried once more. The file is kept
    /// if the other slots at work leave no room for the `tokens` it holds; if it is not there, if it is not read with room for it
    /// or if it is bigger than the whole pool, it is removed and the error is the answer.
    pub(crate) fn restore_file(&self, m: &EngineManager, url: &str, slot: usize, file: &str, tokens: u64) -> Result<Value, String> {
        let path = self.cache.folder.join(file);
        if !path.is_file() {
            self.forget_file(file);
            return Err("the file is not there".into());
        }
        let mut made_room = false;
        loop {
            let error = match ask(url, &format!("/slots/{slot}?action=restore"), &json!({ "filename": file }), Some(STATE), None) {
                Ok(v) if v["n_restored"].as_u64().is_some_and(|n| n > 0) => {
                    if let Ok(f) = std::fs::File::options().write(true).open(&path) {
                        let _ = f.set_modified(SystemTime::now());
                    }
                    return Ok(v);
                }
                Ok(v) => format!("restored {}", v["n_restored"]),
                Err(e) => format!("{e:#}"),
            };
            let no_room = error.contains("No available space");
            if no_room && !made_room {
                made_room = true;
                if self.make_room(m, url, slot) {
                    continue;
                }
            }
            let pool = u64::from(self.cache.pool);
            let others: u64 = self.lock().slots.iter().enumerate().filter(|(i, _)| *i != slot).map(|(_, s)| s.footprint()).sum();
            if no_room && tokens <= pool && others + tokens > pool {
                return Err(format!("{error}: the other slots leave no room, the file is kept"));
            }
            let _ = std::fs::remove_file(&path);
            self.forget_file(file);
            return Err(error);
        }
    }

    fn forget_file(&self, file: &str) {
        self.lock().forget(&[file.to_string()]);
    }

    /// The slot used longest ago that is idle, other than `except`, saved and cleared: `false` if there is none.
    fn make_room(&self, m: &EngineManager, url: &str, except: usize) -> bool {
        let mut table = self.lock();
        let oldest = table.slots.iter().enumerate().filter(|(i, s)| *i != except && !s.busy && s.holds_something()).min_by_key(|(_, s)| s.used).map(|(i, _)| i);
        let Some(i) = oldest else { return false };
        let s = &mut table.slots[i];
        let e = Eviction { slot: i, owner: s.owner.clone(), tokens: s.tokens, clean: s.clean };
        s.busy = true;
        s.reserved = s.tokens;
        s.gen += 1;
        drop(table);
        self.evict(m, url, &e);
        let mut table = self.lock();
        let used = table.slots[i].used;
        table.slots[i].replace(Slot { used, ..Slot::default() });
        drop(table);
        self.changed.notify_all();
        true
    }

    /// Every conversation in a slot is saved as the engine stops: the log lines. Only what was said since the slot was
    /// restored or saved (a conversation whose file is as it is needs nothing); an engine that served nothing leaves the files
    /// of the last time alone.
    pub(crate) fn save_all(&self, url: &str) -> Vec<Value> {
        let held: Vec<(usize, String, bool)> =
            self.lock().slots.iter().enumerate().filter_map(|(i, s)| s.owner.clone().filter(|_| s.holds_something()).map(|id| (i, id, s.clean))).collect();
        if held.is_empty() {
            return vec![json!({ "event": "save", "model": self.cache.model, "written": false, "reason": "no conversation since the start" })];
        }
        held.into_iter()
            .map(|(slot, id, clean)| {
                let t0 = Instant::now();
                let mut line = json!({ "event": "save", "model": self.cache.model, "slot": slot, "conversation": short(&id), "written": false });
                if clean {
                    line["reason"] = "the file holds it already".into();
                    return line;
                }
                match self.save(url, &id, slot) {
                    Ok(v) => {
                        line["token"] = v["n_saved"].clone();
                        line["bytes"] = v["n_written"].clone();
                        line["written"] = true.into();
                        if let Some(t) = v.get("trim_error") {
                            line["trim_error"] = t.clone();
                        }
                    }
                    Err(e) => line["error"] = format!("{e:#}").into(),
                }
                line["ms"] = (t0.elapsed().as_millis() as u64).into();
                line
            })
            .collect()
    }
}

impl Turn {
    /// The reply is over: what the slot holds is what the engine says, and a request that belongs to no conversation leaves
    /// nothing in it. `complete`: the reply was served to its end, not stopped by the client nor cut by a failure.
    pub(crate) fn end(mut self, m: &EngineManager, url: &str, complete: bool) {
        self.ended = true;
        let slots = self.slots.clone();
        let before: Vec<u64> = slots.lock().slots.iter().map(|s| s.gen).collect();
        let counted = live(url);
        if let Err(e) = &counted {
            m.log(json!({ "event": "swap", "action": "count", "model": slots.cache.model, "error": e, "rereads": false }));
        }
        let counted = counted.ok();
        let ephemeral = slots.lock().slots[self.id].owner.is_none();
        let erased = ephemeral && slots.swaps() && ask(url, &format!("/slots/{}?action=erase", self.id), &json!({}), Some(QUICK), None).is_ok();
        let lost = slots.lock().ended(Over { slot: self.id, counted: counted.as_deref(), before: &before, erased, text: self.text, media: self.media, complete });
        slots.changed.notify_all();
        for (slot, tokens, owner) in lost {
            m.log(json!({ "event": "swap", "action": "lost", "model": slots.cache.model, "slot": slot, "token": tokens, "conversation": owner.as_deref().map(short), "rereads": true }));
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        // The request left without saying what the slot holds: it is taken to be full of nothing that anybody can use.
        let mut table = self.slots.lock();
        let (tokens, used) = (u64::from(self.slots.cache.pool), table.slots[self.id].used);
        table.slots[self.id].replace(Slot { tokens, used, ..Slot::default() });
        drop(table);
        self.slots.changed.notify_all();
    }
}

/// The request body with the slot it is to be served in named and, when the engine keeps a reserve for the answer, the answer
/// limited to `cap` tokens: by the route's own field (`cap_field`) and by every other field the engine takes as the limit
/// (`LIMITS`; it reads `n_predict` before its aliases) that the request has, never above what the request asked.
pub(crate) fn in_slot(body: &[u8], id: usize, cap: Option<(&str, u64)>) -> anyhow::Result<Vec<u8>> {
    use serde_json::value::{to_raw_value, RawValue};
    let mut request: std::collections::BTreeMap<String, Box<RawValue>> = serde_json::from_slice(body)?;
    request.insert("id_slot".into(), to_raw_value(&id)?);
    if let Some((field, cap)) = cap {
        for name in std::iter::once(field).chain(LIMITS) {
            let asked = request.get(name).and_then(|v| v.get().parse::<u64>().ok());
            if name == field || request.contains_key(name) {
                request.insert(name.into(), to_raw_value(&asked.map_or(cap, |a| a.min(cap)))?);
            }
        }
    }
    Ok(serde_json::to_vec(&request)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(slots: usize) -> Table {
        Table {
            slots: (0..slots).map(|_| Slot::default()).collect(),
            tick: 0,
            next_ticket: 0,
            queue: VecDeque::new(),
            chats: HashMap::new(),
            saving: HashSet::new(),
            bytes_per_token: FIRST_BYTES_PER_TOKEN,
            active: HashMap::new(),
            started: Instant::now(),
            closed: false,
        }
    }

    fn who(id: &str, text: usize) -> Who {
        Who { id: Some(id.into()), text, media: 0, grow: None, counted: None }
    }

    const POOL: u64 = 100_000;

    /// The tokens of a request of `tokens` and the margin it will be asked to keep (an eighth of the pool).
    fn of(id: &str, tokens: usize) -> Who {
        who(id, tokens * 2)
    }

    fn ended(t: &mut Table, slot: usize, tokens: u64) {
        let s = &mut t.slots[slot];
        s.busy = false;
        s.reserved = 0;
        s.tokens = tokens;
        let id = s.owner.clone().unwrap();
        t.chats.entry(id).or_default().tokens = tokens;
    }

    /// The margin is an eighth of the pool, never less than 8,192 nor more than a quarter of it, and no more than the request
    /// says its answer will take.
    #[test]
    fn the_margin_is_what_an_answer_may_grow_by() {
        let t = table(2);
        let margin = |pool: u64, grow: Option<u64>| t.margin(&Who { id: None, text: 0, media: 0, grow, counted: None }, pool);
        assert_eq!(margin(131_072, None), 16_384);
        assert_eq!(margin(65_536, None), 8192);
        assert_eq!(margin(20_000, None), 5000);
        assert_eq!(margin(131_072, Some(200)), 200);
        assert_eq!(margin(131_072, Some(1_000_000)), 16_384);
    }

    /// The limit written into the request is the margin the pool kept for the answer, and nothing when the request is alone and the
    /// pool is not enough for what it asks, or when the engine has one slot.
    #[test]
    fn the_answer_is_limited_to_what_the_pool_kept_for_it() {
        let mut t = table(2);
        assert_eq!(t.plan(&of("a", 1000), POOL, true).unwrap().cap, Some(12_500), "an eighth of the pool");
        let mut limited = of("b", 1000);
        limited.grow = Some(300);
        assert_eq!(t.plan(&limited, POOL, true).unwrap().cap, Some(300));
        let mut t = table(2);
        assert_eq!(t.plan(&of("a", 95_000), POOL, true).unwrap().cap, Some(5000), "what is left of the pool");
        let mut t = table(2);
        assert_eq!(t.plan(&of("a", 300_000), POOL, true).unwrap().cap, None, "it passes the pool already: left to the engine");
        let mut t = table(1);
        assert_eq!(t.plan(&of("a", 1000), POOL, false).unwrap().cap, None, "one slot: the engine's own");
    }

    /// A conversation goes back to its slot; a new one takes an empty slot and, when there is none, the one used longest ago,
    /// which is saved first; the slot at work is not taken.
    #[test]
    fn the_slots_follow_their_conversations() {
        let mut t = table(2);
        let a = t.plan(&of("a", 1000), POOL, true).unwrap();
        let b = t.plan(&of("b", 1000), POOL, true).unwrap();
        assert_eq!((a.slot, b.slot, a.resident, b.resident), (0, 1, false, false));
        assert!(a.evict.is_empty() && b.evict.is_empty());
        assert!(t.plan(&of("a", 1000), POOL, true).is_none(), "a's slot is at work");
        ended(&mut t, 0, 1000);
        ended(&mut t, 1, 1000);
        let again = t.plan(&of("a", 1200), POOL, true).unwrap();
        assert_eq!((again.slot, again.resident), (0, true));
        ended(&mut t, 0, 1200);
        let c = t.plan(&of("c", 1000), POOL, true).unwrap();
        assert_eq!(c.slot, 1, "b was used longest ago");
        assert_eq!(c.evict.len(), 1);
        assert_eq!((c.evict[0].slot, c.evict[0].owner.as_deref(), c.evict[0].tokens), (1, Some("b"), 1000));
    }

    /// The conversation that is given another's slot waits for the file that is being written, instead of being taken for a new
    /// one.
    #[test]
    fn a_conversation_that_is_being_saved_waits_for_its_file() {
        let mut t = table(1);
        let a = t.plan(&of("a", 1000), POOL, true).unwrap();
        ended(&mut t, a.slot, 1000);
        let b = t.plan(&of("b", 1000), POOL, true).unwrap();
        assert_eq!(b.evict.len(), 1);
        assert!(t.saving.contains("a"));
        assert!(t.plan(&of("a", 1200), POOL, true).is_none(), "its slot is b's and its file is not written yet");
        t.saving.clear();
        ended(&mut t, b.slot, 1000);
        assert!(t.plan(&of("a", 1200), POOL, true).is_some());
    }

    /// Two conversations at work whose contexts and margins do not fit the pool together do not work together; the second is
    /// let in when the first is done.
    #[test]
    fn what_does_not_fit_the_pool_waits() {
        let mut t = table(2);
        let first = t.plan(&of("a", 40_000), POOL, true).unwrap();
        assert!(t.plan(&of("b", 50_000), POOL, true).is_none(), "40,000 + 50,000 and two margins pass the pool");
        ended(&mut t, first.slot, 40_000);
        let second = t.plan(&of("b", 50_000), POOL, true).unwrap();
        assert_eq!(second.evict.iter().map(|e| e.slot).collect::<Vec<_>>(), [0], "a idles in its slot: it is saved and cleared for b");
    }

    /// Two short conversations fit together.
    #[test]
    fn what_fits_goes_together() {
        let mut t = table(2);
        assert!(t.plan(&of("a", 10_000), POOL, true).is_some());
        assert!(t.plan(&of("b", 10_000), POOL, true).is_some());
    }

    /// The idle slots are not cleared beyond what the request needs, the ones used longest ago first.
    #[test]
    fn the_idle_ones_go_in_order_of_use_and_only_as_far_as_needed() {
        let mut t = table(4);
        for (i, id) in ["a", "b", "c", "d"].into_iter().enumerate() {
            let p = t.plan(&of(id, 20_000), POOL, true).unwrap();
            assert_eq!(p.slot, i);
            ended(&mut t, i, 20_000);
        }
        // Using a again makes b the oldest.
        let a = t.plan(&of("a", 20_000), POOL, true).unwrap();
        ended(&mut t, a.slot, 20_000);
        let big = t.plan(&of("e", 30_000), POOL, true).unwrap();
        // 4 × 20,000 = 80,000 resident; e needs 30,000 + 12,500: the oldest one idle goes, b, and then c.
        assert_eq!(big.evict.iter().map(|e| e.slot).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(big.slot, 1);
    }

    /// A request that is alone in the engine goes whatever it asks: the pool is its, as with one slot; and one that is
    /// asked for by a conversation that is big takes the whole pool when the other slots are idle.
    #[test]
    fn a_request_alone_takes_the_whole_pool() {
        let mut t = table(2);
        let huge = t.plan(&of("a", 300_000), POOL, true).unwrap();
        assert!(huge.evict.is_empty());
        assert!(t.plan(&of("b", 1000), POOL, true).is_none(), "the one at work takes all that is expected of the pool");
    }

    /// A request that belongs to no conversation takes an empty slot and not that of a conversation; with none empty it takes the
    /// one used longest ago, which is saved first.
    #[test]
    fn a_request_without_a_conversation_does_not_take_the_place_of_one() {
        let mut t = table(2);
        let a = t.plan(&of("a", 1000), POOL, true).unwrap();
        ended(&mut t, a.slot, 1000);
        let small = Who { id: None, text: 2000, media: 0, grow: None, counted: None };
        let p = t.plan(&small, POOL, true).unwrap();
        assert_eq!((p.slot, p.evict.len()), (1, 0));
        ended_ephemeral(&mut t, 1);
        let b = t.plan(&of("b", 1000), POOL, true).unwrap();
        ended(&mut t, b.slot, 1000);
        let p = t.plan(&small, POOL, true).unwrap();
        assert_eq!((p.slot, p.evict.len(), p.evict[0].owner.as_deref()), (0, 1, Some("a")), "a is saved, not lost");
    }

    fn ended_ephemeral(t: &mut Table, slot: usize) {
        t.slots[slot] = Slot { used: t.tick, ..Slot::default() };
    }

    /// The conversation that has a file and is not in a slot gets it restored; one that is in a slot does not.
    #[test]
    fn a_conversation_with_a_file_restores_it() {
        let mut t = table(2);
        t.chats.insert("a".into(), Known { tokens: 5000, file: Some("m.chat-a-5000.bin".into()), ..Known::default() });
        let p = t.plan(&of("a", 5000), POOL, true).unwrap();
        assert_eq!(p.restore, Some(("m.chat-a-5000.bin".to_string(), 5000)));
        ended(&mut t, p.slot, 5200);
        let again = t.plan(&of("a", 5300), POOL, true).unwrap();
        assert!(again.restore.is_none() && again.resident);
    }

    /// With one slot nothing is cleared for another conversation, the request waits for the slot, and a file is restored only
    /// into an empty one.
    #[test]
    fn with_one_slot_the_conversations_take_turns() {
        let mut t = table(1);
        t.chats.insert("a".into(), Known { tokens: 5000, file: Some("f".into()), ..Known::default() });
        let a = t.plan(&of("a", 5000), POOL, false).unwrap();
        assert_eq!((a.slot, a.restore.is_some()), (0, true));
        assert!(t.plan(&of("b", 100), POOL, false).is_none());
        ended(&mut t, 0, 5200);
        t.chats.insert("b".into(), Known { tokens: 100, file: Some("g".into()), ..Known::default() });
        let b = t.plan(&of("b", 100), POOL, false).unwrap();
        assert!(b.evict.is_empty() && b.restore.is_none(), "the slot is not empty: the engine's own cache serves b");
    }

    /// With one slot at work for a conversation, another conversation's request means that the two have to work together; a request
    /// of the same conversation, one that belongs to none, an idle slot or several slots do not.
    #[test]
    fn a_second_conversation_at_work_asks_for_more_slots() {
        let mut t = table(1);
        assert!(!t.wants_growth(&of("b", 100)), "nothing is at work");
        t.plan(&of("a", 100), POOL, false).unwrap();
        assert!(t.wants_growth(&of("b", 100)));
        assert!(!t.wants_growth(&of("a", 100)), "its own conversation waits for itself");
        assert!(!t.wants_growth(&Who { id: None, text: 10, media: 0, grow: None, counted: None }), "a small request waits its turn");
        ended(&mut t, 0, 100);
        assert!(!t.wants_growth(&of("b", 100)), "the slot is idle: b takes it as the engine's own cache serves it");
        assert!(!table(2).wants_growth(&of("b", 100)));
    }

    /// The requests of a conversation that is being served wait for it alone: the ones after them are not held back. The others
    /// keep their order.
    #[test]
    fn the_line_has_no_overtaking_but_for_those_who_wait_for_themselves() {
        let mut t = table(2);
        t.plan(&of("a", 100), POOL, true).unwrap();
        t.queue.extend([(1, Some("a".into())), (2, Some("c".into())), (3, Some("d".into()))]);
        assert!(t.may_go(1) && t.plan(&of("a", 100), POOL, true).is_none(), "a is first, and waits for its own slot");
        assert!(t.may_go(2), "c is not held back by a's second request");
        assert!(!t.may_go(3), "d comes after c, who is not waiting for itself");
        t.queue.clear();
        t.queue.extend([(1, None), (2, Some("c".into()))]);
        assert!(!t.may_go(2), "a request that is held up by the room is not passed");
        assert!(!t.may_go(9), "a ticket that is not in the line does not go");
    }

    /// What a conversation is expected to have: its last context and what its request has beyond the last request's; a new
    /// one, all it has. Pictures are counted as pictures, whatever their bytes.
    #[test]
    fn the_context_is_expected_from_the_last_one_and_what_came_after() {
        let mut t = table(2);
        assert_eq!(t.expected(&who("new", 1000)), 500);
        let counted = Who { counted: Some(300), ..who("new", 1000) };
        assert_eq!(t.expected(&counted), 300, "what the engine counted, not the guess");
        t.chats.insert("a".into(), Known { tokens: 3000, text: 6000, ..Known::default() });
        assert_eq!(t.expected(&who("a", 6000)), 3000);
        assert_eq!(t.expected(&who("a", 8000)), 4000);
        t.chats.insert("b".into(), Known { tokens: 3000, file: Some("f".into()), ..Known::default() });
        assert_eq!(t.expected(&who("b", 2000)), 3000, "from a file: the larger");
        assert_eq!(t.expected(&who("b", 10_000)), 5000);
        t.bytes_per_token = 4.0;
        assert_eq!(t.expected(&who("new", 1000)), 500, "prose measured at 4 bytes does not make code count less");
        t.bytes_per_token = 1.25;
        assert_eq!(t.expected(&who("new", 1000)), 800, "a denser measure counts");
        t.bytes_per_token = 2.0;
        let with = |picture: usize, text: usize| Who { media: picture, ..who("a", text) };
        assert_eq!(t.expected(&with(1, 6000)), 3000 + IMAGE_TOKENS, "a picture the last request did not have");
        t.chats.get_mut("a").unwrap().media = 1;
        assert_eq!(t.expected(&with(1, 6000)), 3000, "a picture it had");
        assert_eq!(t.expected(&with(2, 6000)), 3000 + IMAGE_TOKENS);
        assert_eq!(t.expected(&Who { counted: Some(100), media: 1, ..who("new", 400_000) }), 100 + IMAGE_TOKENS, "the text counted by the engine and the picture");
    }

    /// The bytes of a picture are not the bytes of text: a request is told by what is not a picture in it, and the pictures by their
    /// number.
    #[test]
    fn the_pictures_of_a_request_are_told_from_its_text() {
        let slots = Slots::new(SlotCache { folder: "slots".into(), memory: "memory".into(), model: "m".into(), signature: "s".into(), parallel: 2, pool: 1000, growth: None });
        let picture = "A".repeat(50_000);
        let body = json!({ "messages": [{ "role": "user", "content": [
            { "type": "text", "text": "what is this?" },
            { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{picture}") } },
            { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{picture}") } },
        ] }], "max_tokens": 10 })
        .to_string();
        let w = slots.who(Some("ses_1"), body.as_bytes());
        assert_eq!(w.media, 2);
        assert!(w.text < 400 && w.text > 50, "{}", w.text);
        let plain = slots.who(Some("ses_1"), br#"{"messages":[{"role":"user","content":"hello"}]}"#);
        assert_eq!((plain.media, plain.text), (0, 48));
        let completion = slots.who(None, json!({ "prompt": "x", "multimodal_data": ["AAAA", "BBBB"], "n_predict": 5 }).to_string().as_bytes());
        assert_eq!((completion.media, completion.grow), (2, Some(5)));
    }

    /// What a request tells the table when it is over: the engine's account of the slots, what the conversation holds, what is
    /// learned of the size of text, and the slots the engine cleared by itself.
    #[test]
    fn a_request_that_is_over_tells_what_the_slots_hold() {
        let mut t = table(2);
        t.plan(&of("a", 1000), POOL, true).unwrap();
        let before: Vec<u64> = t.slots.iter().map(|s| s.gen).collect();
        let over = |t: &mut Table, counted: &[u64], complete: bool| {
            let before = before.clone();
            t.ended(Over { slot: 0, counted: Some(counted), before: &before, erased: false, text: 20_000, media: 0, complete })
        };
        // A stopped request has read part of what it was to read: it teaches nothing of the size of text and leaves the conversation's
        // size to the engine's count.
        over(&mut t, &[1000, 0], false);
        assert_eq!(t.bytes_per_token, FIRST_BYTES_PER_TOKEN);
        let k = &t.chats["a"];
        assert_eq!((k.tokens, k.text), (1000, 0));
        t.plan(&of("a", 1000), POOL, true).unwrap();
        let (before2, mut lost) = (t.slots.iter().map(|s| s.gen).collect::<Vec<_>>(), Vec::new());
        lost.extend(t.ended(Over { slot: 0, counted: Some(&[10_000, 0]), before: &before2, erased: false, text: 20_000, media: 0, complete: true }));
        assert_eq!(t.bytes_per_token, 2.0, "20,000 bytes of 10,000 tokens");
        assert_eq!((t.chats["a"].tokens, t.chats["a"].text), (10_000, 20_000));
        assert!(lost.is_empty());
        // A request that has pictures does not teach it either.
        t.plan(&of("a", 1000), POOL, true).unwrap();
        let before3: Vec<u64> = t.slots.iter().map(|s| s.gen).collect();
        t.ended(Over { slot: 0, counted: Some(&[12_000, 0]), before: &before3, erased: false, text: 40_000, media: 1, complete: true });
        assert_eq!(t.bytes_per_token, 2.0);
    }

    /// What the engine says of the other slots is applied only to the slots nobody has touched since it was asked: a slot that another
    /// request took or finished in the meantime is not declared lost for a count that was taken before.
    #[test]
    fn what_the_engine_said_before_a_slot_changed_is_not_applied_to_it() {
        let setup = || {
            let mut t = table(2);
            let a = t.plan(&of("a", 1000), POOL, true).unwrap();
            let b = t.plan(&of("b", 1000), POOL, true).unwrap();
            ended(&mut t, b.slot, 1000);
            (t, a.slot, b.slot)
        };
        // The engine says that b's slot is empty (b's request had not been read yet when it was asked).
        let (mut t, a, b) = setup();
        let before: Vec<u64> = t.slots.iter().map(|s| s.gen).collect();
        let lost = t.ended(Over { slot: a, counted: Some(&[1000, 0]), before: &before, erased: false, text: 10, media: 0, complete: true });
        assert_eq!(lost, [(b, 1000, Some("b".to_string()))], "nobody touched b's slot: the engine cleared it");
        // b was served meanwhile: the slot is what that request made of it.
        let (mut t, a, b) = setup();
        let before: Vec<u64> = t.slots.iter().map(|s| s.gen).collect();
        t.slots[b].replace(Slot { owner: Some("b".into()), tokens: 1500, used: 9, ..Slot::default() });
        let lost = t.ended(Over { slot: a, counted: Some(&[1000, 0]), before: &before, erased: false, text: 10, media: 0, complete: true });
        assert!(lost.is_empty() && t.slots[b].tokens == 1500 && t.slots[b].owner.as_deref() == Some("b"), "{lost:?}");
        // A slot at work is never the engine's to say.
        let (mut t, a, b) = setup();
        let before: Vec<u64> = t.slots.iter().map(|s| s.gen).collect();
        t.slots[b].busy = true;
        let lost = t.ended(Over { slot: a, counted: Some(&[1000, 0]), before: &before, erased: false, text: 10, media: 0, complete: true });
        assert!(lost.is_empty() && t.slots[b].tokens == 1000);
    }

    /// A file that the space budget removed is no longer the slot's copy: what the slot holds is to be saved again when it leaves.
    #[test]
    fn a_file_taken_away_makes_the_slot_that_held_what_it_held_worth_saving_again() {
        let mut t = table(2);
        t.plan(&of("a", 1000), POOL, true).unwrap();
        ended(&mut t, 0, 1000);
        t.slots[0].clean = true;
        t.chats.get_mut("a").unwrap().file = Some("m.chat-a-1000.bin".into());
        t.forget(&["another.bin".into()]);
        assert!(t.slots[0].clean && t.chats["a"].file.is_some());
        t.forget(&["m.chat-a-1000.bin".into()]);
        assert!(!t.slots[0].clean && t.chats["a"].file.is_none());
    }

    /// The engine may go back to one slot when nothing is served or waits and the conversations other than the last to work have been
    /// quiet for the time; a conversation that is at work, a request that waits and a quiet time that is not over say no.
    #[test]
    fn the_engine_goes_back_to_one_slot_when_one_conversation_is_left() {
        let linger = Duration::from_secs(300);
        let mut t = table(2);
        let now = t.started + Duration::from_secs(10);
        assert_eq!(t.left_before_one_slot(linger, now), Some(Duration::from_secs(290)), "nobody came: from the start");
        t.active.insert("a".into(), t.started + Duration::from_secs(20));
        assert_eq!(t.left_before_one_slot(linger, t.started + Duration::from_secs(400)), Some(Duration::ZERO), "one conversation at work: the rest of the time is the start's");
        t.active.insert("b".into(), t.started + Duration::from_secs(100));
        assert_eq!(t.left_before_one_slot(linger, t.started + Duration::from_secs(150)), Some(Duration::from_secs(170)), "b stays at work: from the last time a was");
        assert_eq!(t.left_before_one_slot(linger, t.started + Duration::from_secs(320)), Some(Duration::ZERO));
        t.active.insert("c".into(), t.started + Duration::from_secs(310));
        assert_eq!(t.left_before_one_slot(linger, t.started + Duration::from_secs(320)), Some(Duration::from_secs(80)), "c stays at work: from the last time b was");
        t.queue.push_back((0, None));
        assert_eq!(t.left_before_one_slot(linger, now), None, "a request waits");
        t.queue.clear();
        t.slots[0].busy = true;
        assert_eq!(t.left_before_one_slot(linger, now), None, "a reply is being written");
    }

    #[test]
    fn the_slot_is_named_in_the_request_and_the_rest_of_it_is_left_as_it_is() {
        let said = br#"{"model":"a","messages":[{"role":"user","content":"x"}],"id_slot":9,"temperature":0.70}"#.to_vec();
        let named: Value = serde_json::from_slice(&in_slot(&said, 2, None).unwrap()).unwrap();
        assert_eq!(named["id_slot"], 2);
        let mut expected: Value = serde_json::from_slice(&said).unwrap();
        expected["id_slot"] = 2.into();
        assert_eq!(named, expected);
        assert!(String::from_utf8(in_slot(&said, 2, None).unwrap()).unwrap().contains("0.70"), "the numbers are not rewritten");
        assert!(in_slot(b"not json", 1, None).is_err(), "a request that is not an object is not sent to a slot nobody named");
        assert!(in_slot(b"[1]", 1, None).is_err());
    }

    /// The limit of the answer is written into the field of the route, lowering the request's own and never raising it, and into
    /// `max_completion_tokens` only when the request has it.
    #[test]
    fn the_limit_of_the_answer_is_written_without_raising_what_the_request_asked() {
        let limited = |body: &str, field: &str, cap: u64| -> Value { serde_json::from_slice(&in_slot(body.as_bytes(), 0, Some((field, cap))).unwrap()).unwrap() };
        assert_eq!(limited(r#"{"a":1}"#, "max_tokens", 500)["max_tokens"], 500);
        assert_eq!(limited(r#"{"max_tokens":100}"#, "max_tokens", 500)["max_tokens"], 100);
        assert_eq!(limited(r#"{"max_tokens":9000}"#, "max_tokens", 500)["max_tokens"], 500);
        assert_eq!(limited(r#"{"max_tokens":-1}"#, "max_tokens", 500)["max_tokens"], 500, "no limit is the cap");
        let both = limited(r#"{"max_completion_tokens":9000}"#, "max_tokens", 500);
        assert_eq!((both["max_tokens"].clone(), both["max_completion_tokens"].clone()), (500.into(), 500.into()));
        assert!(limited(r#"{}"#, "n_predict", 5).get("max_completion_tokens").is_none());
        assert_eq!(limited(r#"{"n_predict":7}"#, "n_predict", 5)["n_predict"], 5);
        let over = limited(r#"{"max_tokens":50,"n_predict":100000}"#, "max_tokens", 500);
        assert_eq!((over["max_tokens"].clone(), over["n_predict"].clone()), (50.into(), 500.into()), "the engine reads n_predict first: it is lowered too");
        assert!(GENERATING.iter().all(|(route, field)| cap_field(route) == Some(*field)), "every route that generates has its field");
        assert_eq!(cap_field("/responses"), Some("max_output_tokens"));
        assert_eq!(cap_field("/v1/chat/completions"), Some("max_tokens"));
        assert_eq!(cap_field("/completion"), Some("n_predict"));
        assert_eq!(cap_field("/v1/messages/count_tokens"), None, "it does not generate");
        assert_eq!(cap_field("/slots"), None);
    }

    /// A conversation is told by the id the agent gives, in a hash that changes with the engine; without the header it has none.
    #[test]
    fn who_is_who_from_the_header_only() {
        let cache = |signature: &str| SlotCache { folder: "slots".into(), memory: "memory".into(), model: "m".into(), signature: signature.into(), parallel: 2, pool: 1000, growth: None };
        let (one, other) = (Slots::new(cache("s")), Slots::new(cache("t")));
        let body = br#"{"messages":[{"role":"system","content":"x"}],"max_tokens":50}"#;
        let w = one.who(Some("ses_1"), body);
        assert_eq!((w.text, w.grow), (body.len(), Some(50)));
        assert_eq!(w.id, one.who(Some(" ses_1 "), b"{}").id);
        assert_ne!(w.id, one.who(Some("ses_2"), body).id);
        assert_ne!(w.id, other.who(Some("ses_1"), body).id, "another engine, another file");
        assert_eq!(w.id.as_ref().map(String::len), Some(16));
        assert!(one.who(None, body).id.is_none() && one.who(Some("  "), body).id.is_none());
        assert_eq!(one.who(None, b"not json").grow, None);
        let smallest = one.who(None, br#"{"max_tokens":50,"max_completion_tokens":30,"n_predict":40}"#);
        assert_eq!(smallest.grow, Some(30), "the smallest limit it names");
    }
}

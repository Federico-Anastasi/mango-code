//! The companions: opening, asking, reading and stopping them, and what they have to say.
//!
//! Nothing here keeps the news in memory. The agent's records say what a companion reported and what waits for an
//! answer; the registry's marks say what Claude has been given. A wake-up (`watch.rs`) only says where to look. Every
//! companion belongs to one running `mango-mcp` (one session of Claude Code): the others' are not seen, listed, written to
//! or delivered.

use crate::agent::{Agent, Rule};
use crate::events::{self, Event};
use crate::registry::{self, Companion, Owner, Registry};
use anyhow::{bail, Context, Result};
use engine::launch::{self, State};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// How a delivery is made, which decides what counts as news.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// A channel message: not repeated unless Claude never took it by another way.
    Push,
    /// `mango_wait` and `mango-mcp wait`: what Claude has not taken, whether or not it was pushed.
    Take,
    /// The last look before a companion is stopped: like `Take`, but nobody is reminded of anything.
    Last,
    /// A look: nothing is marked and no reminder is sent.
    Peek,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub name: String,
    pub event: Event,
    pub already_pushed: bool,
}

impl Delivery {
    pub fn text(&self) -> String {
        self.event.render(&self.name, self.already_pushed)
    }
}

/// What a look found: the news, and what could not be looked at or done (a companion that could not be read, a reminder that
/// could not be sent), each as one sentence that names the companion.
#[derive(Debug, Default)]
pub struct Found {
    pub deliveries: Vec<Delivery>,
    pub problems: Vec<String>,
}

pub struct Hub {
    data: PathBuf,
    registry: Registry,
    me: Owner,
}

/// The harnesses are the user's choice per model in the app: one a session asks for must be the one in force.
const HARNESS_LIMIT: &str = "the harness is chosen for the model in Mango Code's settings, not per companion";

/// The model the companions work with: the one the user chose in Mango Code for new conversations.
struct Chosen {
    kind: &'static str,
    id: String,
    label: Option<String>,
    context: Option<u64>,
    /// Whether it can be used now. Not known for a server's model: nothing here reads the server.
    ready: Option<bool>,
    harness: String,
}

impl Hub {
    pub fn new(data: PathBuf, me: Owner) -> Self {
        let registry = Registry::new(&data);
        Hub { data, registry, me }
    }

    pub fn data(&self) -> &Path {
        &self.data
    }

    pub fn client(&self) -> &str {
        &self.me.client
    }

    /// Takes the companions whose owner is not running any more (a Claude Code that was closed and opened again): their
    /// names.
    pub fn adopt(&self) -> Result<Vec<String>> {
        self.registry.adopt(&self.me, Owner::alive)
    }

    /// The companions of this session of Claude Code.
    pub fn companions(&self) -> Result<Vec<Companion>> {
        Ok(self.registry.list()?.into_iter().filter(|c| c.owner.client == self.me.client).collect())
    }

    fn companion(&self, name: &str) -> Result<Companion> {
        let companion = self.registry.get(name)?;
        if companion.owner.client != self.me.client {
            bail!("there is no companion called {name} in this session: another session of Claude Code opened it, so it is not yours to use");
        }
        Ok(companion)
    }

    /// The agent's address: starting Mango Code without a window when it is not open, or only finding it.
    fn agent(&self, start: bool) -> Result<Agent> {
        if start {
            return Ok(Agent::new(launch::ready(&self.data)?));
        }
        match launch::state(&self.data) {
            State::Ready(base) => Ok(Agent::new(base)),
            State::Stuck(reason) => bail!("Mango Code is open but not ready: {reason}"),
            State::Absent => bail!("Mango Code is not running: mango_open or mango_ask start it"),
        }
    }

    pub fn open(&self, name: &str, folder: &str, harness: Option<&str>, rules: &[Rule]) -> Result<String> {
        registry::check_name(name)?;
        rules.iter().try_for_each(Rule::check)?;
        match self.registry.get(name) {
            Ok(c) if c.owner.client == self.me.client => bail!("a companion called {name} is already open: ask it, or stop it first"),
            Ok(_) => bail!("a companion called {name} is open in another session of Claude Code: use another name"),
            Err(_) => {}
        }
        let folder = PathBuf::from(folder);
        if !folder.is_absolute() || !folder.is_dir() {
            bail!("{} is not a folder that exists: give its full path", folder.display());
        }
        let agent = self.agent(true)?;
        let chosen = self.chosen(&agent)?;
        if let Some(wanted) = harness.filter(|wanted| *wanted != chosen.harness) {
            bail!("the companion would work with the harness {}, not {wanted}: {HARNESS_LIMIT}", chosen.harness);
        }
        let session = agent.create_session(&folder, name, rules)?;
        self.registry.add(&Companion { name: name.to_string(), folder: folder.clone(), session, owner: self.me.clone() })?;
        Ok(format!("{name} is open in {}. Give it its task with mango_ask.", folder.display()))
    }

    pub fn ask(&self, name: &str, message: &str) -> Result<String> {
        if message.trim().is_empty() {
            bail!("the message is empty");
        }
        let companion = self.companion(name)?;
        let agent = self.agent(true)?;
        let working = agent.busy(&companion.folder)?.contains(&companion.session);
        // What Claude writes now supersedes the turn before it: that one is not reminded, whatever the agent has recorded by then.
        if let Some(round) = events::turn(&agent.messages(&companion.session, &companion.folder)?).round {
            self.registry.claim(name, &format!("remind-{round}"))?;
        }
        agent.say(&companion.session, &companion.folder, message, false)?;
        Ok(if working {
            format!("Sent. {name} is working: it reads this at its next step.")
        } else {
            format!("Sent. {name} was idle: it starts now.")
        })
    }

    /// Interrupts the companion and forgets it, giving first what it wrote that Claude has not read.
    pub fn stop(&self, name: &str) -> Result<String> {
        if self.registry.get(name).is_err() && self.registry.stored(name) {
            self.registry.remove(name)?;
            return Ok(format!("{name}: its record was damaged and is removed. Its conversation stays among the folder's sessions in Mango Code."));
        }
        let companion = self.companion(name)?;
        let agent = self.agent(false).ok();
        let unread: String = agent.iter().flat_map(|agent| {
            let found = self.collect_with(agent, std::slice::from_ref(&companion), Route::Last);
            let given = found.deliveries.into_iter().map(|d| format!("

Its last message, which you had not read:
{}", d.text()));
            let failed = found.problems.into_iter().map(|p| format!("

(could not read what it wrote last: {p})"));
            given.chain(failed).collect::<Vec<_>>()
        }).collect();
        let aborted = agent.is_some_and(|agent| agent.post(&format!("/session/{}/abort", companion.session), &companion.folder, None).is_ok());
        self.registry.remove(name)?;
        Ok(format!(
            "{name} stopped{}. Its conversation stays among the folder's sessions in Mango Code.{unread}",
            if aborted { "" } else { " (its work could not be interrupted: Mango Code did not answer)" }
        ))
    }

    pub fn list(&self) -> Result<Value> {
        let companions = self.companions()?;
        let agent = self.agent(false).ok();
        let mut busy: BTreeMap<PathBuf, Result<Vec<String>>> = BTreeMap::new();
        if let Some(agent) = &agent {
            for c in &companions {
                busy.entry(c.folder.clone()).or_insert_with(|| agent.busy(&c.folder));
            }
        }
        Ok(Value::Array(
            companions
                .iter()
                .map(|c| {
                    let state = match (&agent, busy.get(&c.folder)) {
                        (Some(_), Some(Ok(working))) if working.contains(&c.session) => "working".to_string(),
                        (Some(_), Some(Ok(_))) => "idle".to_string(),
                        (Some(_), Some(Err(e))) => format!("unknown: {e:#}"),
                        _ => "mango code is not running".to_string(),
                    };
                    json!({ "name": c.name, "folder": c.folder, "state": state })
                })
                .collect(),
        ))
    }

    /// For one companion or all: how it is, what it did, what it wants.
    pub fn status(&self, name: Option<&str>) -> Result<Value> {
        let companions = match name {
            Some(name) => vec![self.companion(name)?],
            None => self.companions()?,
        };
        let agent = self.agent(false)?;
        let mut folders: BTreeMap<PathBuf, (Vec<String>, Value, Value)> = BTreeMap::new();
        for c in &companions {
            if !folders.contains_key(&c.folder) {
                folders.insert(c.folder.clone(), (agent.busy(&c.folder)?, agent.get("/permission", &c.folder)?, agent.get("/config/providers", &c.folder)?));
            }
        }
        let unread = self.collect_with(&agent, &companions, Route::Peek);
        if let Some(problem) = unread.problems.first() {
            bail!("{problem}");
        }
        let mut all = Vec::new();
        for c in &companions {
            let (busy, permissions, providers) = &folders[&c.folder];
            let messages = agent.messages(&c.session, &c.folder)?;
            let waiting: Vec<Event> = events::permissions(permissions, &c.session);
            let state = match (waiting.first(), busy.contains(&c.session)) {
                (Some(_), _) => "waiting_for_permission",
                (None, true) => "working",
                (None, false) => "idle",
            };
            let limit = events::model_of(&messages).and_then(|(provider, model)| {
                providers["providers"]
                    .as_array()?
                    .iter()
                    .find(|p| p["id"] == provider.as_str())?
                    .pointer(&format!("/models/{model}/limit/context"))?
                    .as_u64()
            });
            let todos = agent.get(&format!("/session/{}/todo", c.session), &c.folder)?;
            all.push(json!({
                "name": c.name,
                "folder": c.folder,
                "state": state,
                "context": { "used": events::context_used(&messages), "limit": limit },
                "todos": todos.as_array().into_iter().flatten().map(|t| json!({ "status": t["status"], "task": t["content"] })).collect::<Vec<_>>(),
                "last_words": events::last_words(&messages),
                "waiting_for_you": waiting.iter().map(|e| json!({ "id": e.request(), "kind": e.kind(), "text": e.body(&c.name) })).collect::<Vec<_>>(),
                "unread_messages": unread.deliveries.iter().filter(|d| d.name == c.name && matches!(d.event, Event::Report { .. } | Event::Silent { .. })).count(),
            }));
        }
        Ok(if name.is_some() { all.remove(0) } else { Value::Array(all) })
    }

    /// Answers a permission a companion waits for: `once`, `always` or `reject` (with a reason after a colon).
    pub fn answer(&self, name: &str, id: &str, reply: &str) -> Result<String> {
        let companion = self.companion(name)?;
        let agent = self.agent(false)?;
        let folder = &companion.folder;
        let waits = events::permissions(&agent.get("/permission", folder)?, &companion.session).iter().any(|e| e.request() == Some(id));
        if !waits {
            bail!("{name} waits for nothing under the id {id}: it was answered already, or the companion went on without it");
        }
        let reply = reply.trim();
        let (verdict, why) = match reply.split_once(':') {
            Some((verdict, why)) => (verdict.trim(), Some(why.trim())),
            None => (reply, None),
        };
        if !["once", "always", "reject"].contains(&verdict) {
            bail!("the reply to a permission is once, always or reject (reject may carry a reason: \"reject: do it in the src folder\")");
        }
        let body = match why.filter(|w| !w.is_empty()) {
            Some(message) => json!({ "reply": verdict, "message": message }),
            None => json!({ "reply": verdict }),
        };
        agent.post(&format!("/permission/{id}/reply"), folder, Some(&body))?;
        Ok(format!("{name}: permission answered ({verdict})."))
    }

    /// How Mango Code is set up for the companions: the model chosen for them, what it holds, how many work together.
    pub fn config(&self) -> Result<Value> {
        let agent = self.agent(true)?;
        let chosen = self.chosen(&agent)?;
        let state = agent.app("/mango/state")?;
        let engine = &state["model"];
        let harnesses = agent.app("/mango/harness")?;
        let exe = std::env::current_exe()?;
        let (program, client) = (exe.display().to_string(), &self.me.client);
        Ok(json!({
            "companion_model": { "kind": chosen.kind, "id": chosen.id, "label": chosen.label, "context_tokens": chosen.context, "ready": chosen.ready },
            "running_now": { "phase": engine["phase"], "model": engine["model"], "label": engine["label"], "context_tokens": engine["where"]["context"] },
            "working_together": { "count": "unknown", "why": "Mango Code does not report how many conversations the engine or the server serves at once: companions beyond that take their turns, and mango_status shows who is working" },
            "harness_in_force": chosen.harness,
            "harnesses": harnesses["harnesses"].as_array().into_iter().flatten().map(|h| json!({ "id": h["id"], "name": h["name"] })).collect::<Vec<_>>(),
            "open_companions": self.companions()?.len(),
            "wait_command": {
                "program": program,
                "arguments": ["wait", "--client", client],
                "example_powershell": format!("& \"{program}\" wait --client {client} <name>"),
                "example_bash": format!("\"{}\" wait --client {client} <name>", program.replace('\\', "/")),
            },
        }))
    }

    /// The model new conversations use, from how Mango Code is set up. One that is missing or unknown is an error.
    fn chosen(&self, agent: &Agent) -> Result<Chosen> {
        let state = agent.app("/mango/state")?;
        let harnesses = agent.app("/mango/harness")?;
        let default = harnesses["default"].as_str().context("Mango Code names no default harness")?.to_string();
        if let Some(reference) = state["server_model"].as_str() {
            let (context, name) = self.server_model(reference)?;
            let label = state["server_label"].as_str().map(str::to_string).or(name);
            return Ok(Chosen { kind: "server", id: reference.to_string(), label, context, ready: None, harness: default });
        }
        let key = state["default_model"].as_str().context("no model is chosen in Mango Code for the companions: choose one in its settings")?;
        let models = agent.app("/mango/models")?;
        let found = models["models"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["key"] == key)
            .with_context(|| format!("Mango Code lists no model {key}, which is the one it has chosen: open its settings and choose a model"))?;
        Ok(Chosen {
            kind: "local",
            id: key.to_string(),
            label: found["label"].as_str().map(str::to_string),
            context: found["verdict"]["where"]["context"].as_u64(),
            ready: Some(found["present"] == true && found["verdict"]["fits"] == true),
            harness: found["choices"]["harness"].as_str().map_or(default, str::to_string),
        })
    }

    /// The context and the name of a server's model (`<server>/<model>`), from the list of servers in the data folder.
    fn server_model(&self, reference: &str) -> Result<(Option<u64>, Option<String>)> {
        let file = self.data.join("servers.json");
        let text = std::fs::read_to_string(&file).with_context(|| format!("cannot read {}, where the server of {reference} is listed", file.display()))?;
        let servers: Value = serde_json::from_str(&text).with_context(|| format!("{} is damaged", file.display()))?;
        let found = reference
            .split_once('/')
            .and_then(|(server, model)| servers["list"].as_array()?.iter().find(|s| s["id"] == server)?["models"].as_array()?.iter().find(|m| m["id"] == model).cloned())
            .with_context(|| format!("{} does not list {reference}, the model Mango Code has chosen", file.display()))?;
        Ok((found["ctx"].as_u64(), found["id"].as_str().map(str::to_string)))
    }

    /// What is new for Claude from the companions `names` (all of this session's when empty), by the `route`. `only`: the
    /// sessions a wake-up named; without it, every one.
    pub fn collect(&self, names: &[String], only: Option<&HashSet<String>>, route: Route) -> Result<Found> {
        let companions: Vec<Companion> = self
            .companions()?
            .into_iter()
            .filter(|c| names.is_empty() || names.contains(&c.name))
            .filter(|c| only.is_none_or(|sessions| sessions.contains(&c.session)))
            .collect();
        if companions.is_empty() {
            return Ok(Found::default());
        }
        let agent = self.agent(false)?;
        Ok(self.collect_with(&agent, &companions, route))
    }

    fn collect_with(&self, agent: &Agent, companions: &[Companion], route: Route) -> Found {
        let mut found = Found::default();
        let mut permissions: BTreeMap<&Path, Value> = BTreeMap::new();
        for c in companions {
            if let Err(e) = self.collect_one(agent, c, route, &mut permissions, &mut found) {
                found.problems.push(format!("{}: {e:#}", c.name));
            }
        }
        found
    }

    fn collect_one<'a>(&self, agent: &Agent, c: &'a Companion, route: Route, permissions: &mut BTreeMap<&'a Path, Value>, found: &mut Found) -> Result<()> {
        // The messages first, then who is working: what is read last is the freshest, and a companion that has just been written to must not look idle.
        let messages = agent.messages(&c.session, &c.folder)?;
        let working = agent.busy(&c.folder)?.contains(&c.session);
        if !permissions.contains_key(c.folder.as_path()) {
            permissions.insert(&c.folder, agent.get("/permission", &c.folder)?);
        }
        let mut news = events::reports(&messages);
        news.extend(events::permissions(&permissions[c.folder.as_path()], &c.session));
        let waiting = news.iter().any(|e| e.request().is_some());
        let turn = events::turn(&messages);
        if let (Some(round), false, true, false, false) = (&turn.round, turn.reported, turn.finished, working, waiting) {
            if turn.reminded && turn.over_after_reminder {
                news.push(Event::Silent { id: round.clone(), text: turn.last_words.clone() });
            } else if !turn.reminded && matches!(route, Route::Push | Route::Take) {
                let key = format!("remind-{round}");
                if self.registry.claim(&c.name, &key)? {
                    if let Err(e) = agent.say(&c.session, &c.folder, events::REMINDER, true) {
                        self.registry.release(&c.name, &key)?;
                        found.problems.push(format!("{}: the reminder could not be sent, it is tried again: {e:#}", c.name));
                    }
                }
            }
        }
        for event in news {
            found.deliveries.extend(self.deliver(&c.name, event, route)?);
        }
        Ok(())
    }

    /// Whether `event` is news by this route, marking it when it is delivered. The marks are read again after one is taken, so
    /// that a channel message and a `wait` running at the same moment cannot both give the same thing without saying so.
    fn deliver(&self, name: &str, event: Event, route: Route) -> Result<Option<Delivery>> {
        let key = event.key();
        let (pushed, taken) = (format!("{key}.pushed"), format!("{key}.taken"));
        let already_pushed = match route {
            Route::Push => {
                if self.registry.marked(name, &taken) || !self.registry.claim(name, &pushed)? || self.registry.marked(name, &taken) {
                    return Ok(None);
                }
                false
            }
            Route::Take | Route::Last => {
                if !self.registry.claim(name, &taken)? {
                    return Ok(None);
                }
                self.registry.marked(name, &pushed)
            }
            Route::Peek => {
                if self.registry.marked(name, &taken) {
                    return Ok(None);
                }
                self.registry.marked(name, &pushed)
            }
        };
        Ok(Some(Delivery { name: name.to_string(), event, already_pushed }))
    }
}

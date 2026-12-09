//! Knowing when to look. The agent announces what happens in a folder on its event stream; a thread per folder listens
//! and rings a doorbell with the session that has news. Whoever waits (`mango_wait`, `mango-mcp wait`, the channel)
//! then asks the hub what is new: the doorbell carries no news itself, so one missed or repeated ring changes nothing.

use crate::agent::Agent;
use crate::hub::{Found, Hub, Route};
use crate::registry::Registry;
use anyhow::{bail, Result};
use engine::launch::{self, State};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::{timeout_at, Instant};

pub struct Doorbell {
    data: PathBuf,
    subscribers: Mutex<Vec<UnboundedSender<String>>>,
    watched: Mutex<HashSet<String>>,
}

/// The session an event of the agent is news for: a companion that spoke, asked, failed or stopped working.
pub fn session_with_news(event: &Value) -> Option<String> {
    let properties = &event["properties"];
    let session = match event["type"].as_str()? {
        "permission.asked" | "session.idle" | "session.error" => &properties["sessionID"],
        "message.part.updated" => {
            let part = &properties["part"];
            if part["type"] != "tool" || part["tool"] != "ask_manager" || part["state"]["status"] != "completed" {
                return None;
            }
            &part["sessionID"]
        }
        _ => return None,
    };
    session.as_str().map(str::to_string)
}

impl Doorbell {
    pub fn new(data: PathBuf) -> Arc<Self> {
        Arc::new(Doorbell { data, subscribers: Mutex::new(Vec::new()), watched: Mutex::new(HashSet::new()) })
    }

    pub fn subscribe(&self) -> UnboundedReceiver<String> {
        let (sender, receiver) = unbounded_channel();
        self.subscribers.lock().unwrap().push(sender);
        receiver
    }

    fn ring(&self, session: &str) {
        self.subscribers.lock().unwrap().retain(|s| s.send(session.to_string()).is_ok());
    }

    /// Listens to the folder's events from now on (once per folder), and rings for every companion of the folder each
    /// time the connection is made: what happened while it was down is looked at then.
    pub fn watch(self: &Arc<Self>, folder: &Path) {
        if !self.watched.lock().unwrap().insert(folder.to_string_lossy().to_lowercase()) {
            return;
        }
        let (bell, folder) = (self.clone(), folder.to_path_buf());
        std::thread::spawn(move || {
            let mut pause = Duration::from_millis(500);
            loop {
                if let State::Ready(base) = launch::state(&bell.data) {
                    if let Ok(events) = Agent::new(base).events(&folder) {
                        pause = Duration::from_millis(500);
                        match Registry::new(&bell.data).list() {
                            Ok(all) => all.iter().filter(|c| c.folder == folder).for_each(|c| bell.ring(&c.session)),
                            Err(e) => eprintln!("mango-mcp: {e:#}"),
                        }
                        events.filter_map(|event| session_with_news(&event)).for_each(|session| bell.ring(&session));
                    }
                }
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(5));
            }
        });
    }
}

/// The sessions that rang, all that are waiting in the queue.
pub async fn next_rings(receiver: &mut UnboundedReceiver<String>, deadline: Option<Instant>) -> Result<Option<HashSet<String>>> {
    let first = match deadline {
        Some(deadline) => match timeout_at(deadline, receiver.recv()).await {
            Ok(session) => session,
            Err(_) => return Ok(None),
        },
        None => receiver.recv().await,
    };
    let Some(first) = first else { bail!("the listening to Mango Code ended") };
    let mut sessions = HashSet::from([first]);
    while let Ok(more) = receiver.try_recv() {
        sessions.insert(more);
    }
    Ok(Some(sessions))
}

/// Runs the hub's look on a thread of its own: it asks the agent over HTTP.
pub async fn look(hub: &Arc<Hub>, names: &[String], only: Option<HashSet<String>>, route: Route) -> Result<Found> {
    let (hub, names) = (hub.clone(), names.to_vec());
    tokio::task::spawn_blocking(move || hub.collect(&names, only.as_ref(), route)).await?
}

/// Blocks until a companion of `names` (any of this session's, when empty) has news Claude has not taken, or `timeout` is over
/// (nothing found). When nothing is found and something could not be looked at, that is the error.
pub async fn wait(hub: &Arc<Hub>, bell: &Arc<Doorbell>, names: &[String], timeout: Option<Duration>) -> Result<Found> {
    let companions: Vec<_> = hub.companions()?.into_iter().filter(|c| names.is_empty() || names.contains(&c.name)).collect();
    if companions.is_empty() {
        bail!(
            "{}",
            if names.is_empty() { "no companion of yours is open: mango_open opens one".to_string() } else { format!("no companion of yours is called {}", names.join(", ")) }
        );
    }
    let mut receiver = bell.subscribe();
    companions.iter().for_each(|c| bell.watch(&c.folder));
    let deadline = timeout.map(|t| Instant::now() + t);
    let mut only = None;
    loop {
        let found = look(hub, names, only, Route::Take).await?;
        if !found.deliveries.is_empty() {
            return Ok(found);
        }
        if !found.problems.is_empty() {
            bail!("{}", found.problems.join("\n"));
        }
        match next_rings(&mut receiver, deadline).await? {
            Some(sessions) => only = Some(sessions),
            None => return Ok(Found::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_what_a_companion_does_for_claude_rings() {
        let called = |tool: &str, status: &str| json!({ "type": "message.part.updated", "properties": { "part": { "sessionID": "ses_1", "type": "tool", "tool": tool, "state": { "status": status } } } });
        assert_eq!(session_with_news(&called("ask_manager", "completed")), Some("ses_1".into()));
        assert_eq!(session_with_news(&called("ask_manager", "running")), None);
        assert_eq!(session_with_news(&called("bash", "completed")), None);
        for kind in ["permission.asked", "session.idle", "session.error"] {
            assert_eq!(session_with_news(&json!({ "type": kind, "properties": { "sessionID": "ses_2" } })), Some("ses_2".into()), "{kind}");
        }
        assert_eq!(session_with_news(&json!({ "type": "question.asked", "properties": { "sessionID": "ses_2" } })), None);
        assert_eq!(session_with_news(&json!({ "type": "message.part.delta", "properties": { "sessionID": "ses_2" } })), None);
        assert_eq!(session_with_news(&json!({ "type": "server.connected", "properties": {} })), None);
    }

    #[tokio::test]
    async fn the_rings_that_pile_up_are_one_look() {
        let bell = Doorbell::new(PathBuf::from("."));
        let mut receiver = bell.subscribe();
        for session in ["a", "b", "a"] {
            bell.ring(session);
        }
        let sessions = next_rings(&mut receiver, None).await.unwrap().unwrap();
        assert_eq!(sessions, HashSet::from(["a".to_string(), "b".to_string()]));
        let soon = Instant::now() + Duration::from_millis(30);
        assert_eq!(next_rings(&mut receiver, Some(soon)).await.unwrap(), None);
    }
}

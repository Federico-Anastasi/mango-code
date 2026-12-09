//! The agent server of Mango Code (docs/INTEGRATION.md, sections 2 to 4), as the companions use it.

use anyhow::{bail, Context, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest answer read: the messages of a long session are megabytes.
const ANSWER_LIMIT: u64 = 256 * 1024 * 1024;

/// A rule of a session's permissions, as the agent takes it when the session opens (`docs/INTEGRATION.md`, section 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Rule {
    /// What the rule is about: a tool (`bash`, `edit`, `webfetch`, the name of an MCP tool) or `external_directory`.
    pub permission: String,
    /// What it covers: `*` for everything, or a pattern (a command such as `npm *`, a path).
    pub pattern: String,
    /// `allow`, `deny` or `ask` (the companion waits for you to answer it with mango_answer).
    pub action: String,
}

impl Rule {
    pub fn check(&self) -> Result<()> {
        if self.permission.trim().is_empty() || self.pattern.trim().is_empty() {
            bail!("a permission rule names what it is about and what it covers: {{\"permission\": \"bash\", \"pattern\": \"*\", \"action\": \"ask\"}}");
        }
        if !["allow", "deny", "ask"].contains(&self.action.as_str()) {
            bail!("the action of a permission rule is allow, deny or ask, not {}", self.action);
        }
        Ok(())
    }
}

pub struct Agent {
    base: String,
}

/// A folder as the agent reads it in `?directory=`.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

impl Agent {
    pub fn new(base: String) -> Self {
        Agent { base }
    }

    /// `folder`: the project the call is about; the routes of the app itself (`/mango/…`) take none.
    fn url(&self, route: &str, folder: Option<&Path>) -> String {
        let Some(folder) = folder else { return format!("{}{route}", self.base) };
        format!("{}{route}{}directory={}", self.base, if route.contains('?') { '&' } else { '?' }, encoded(&folder.to_string_lossy()))
    }

    fn call(&self, method: &str, route: &str, folder: Option<&Path>, body: Option<&Value>) -> Result<Value> {
        let url = self.url(route, folder);
        let agent = mango_common::internet::agent_with_replies(&url, CALL_TIMEOUT);
        let mut response = match (method, body) {
            ("GET", _) => agent.get(&url).call(),
            (_, Some(body)) => agent.post(&url).header("Content-Type", "application/json").send(body.to_string().as_str()),
            _ => agent.post(&url).send_empty(),
        }
        .with_context(|| format!("Mango Code does not answer on {route}"))?;
        let status = response.status().as_u16();
        let text = response.body_mut().with_config().limit(ANSWER_LIMIT).read_to_string().with_context(|| format!("the answer of Mango Code to {route} could not be read"))?;
        if !(200..300).contains(&status) {
            let reason = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["error"].as_str().or_else(|| v["message"].as_str()).map(str::to_string));
            bail!("Mango Code refused {method} {route} ({status}): {}", reason.unwrap_or_else(|| text.chars().take(300).collect()));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).with_context(|| format!("Mango Code answered {route} with something that is not JSON: {}", text.chars().take(200).collect::<String>()))
    }

    pub fn get(&self, route: &str, folder: &Path) -> Result<Value> {
        self.call("GET", route, Some(folder), None)
    }

    /// A read of the app itself, not of a project.
    pub fn app(&self, route: &str) -> Result<Value> {
        self.call("GET", route, None, None)
    }

    pub fn post(&self, route: &str, folder: &Path, body: Option<&Value>) -> Result<Value> {
        self.call("POST", route, Some(folder), body)
    }

    /// `rules`: the session's permissions, which come after the configuration's and so win over it.
    pub fn create_session(&self, folder: &Path, title: &str, rules: &[Rule]) -> Result<String> {
        let body = if rules.is_empty() { json!({ "title": title }) } else { json!({ "title": title, "permission": rules }) };
        let session = self.post("/session", folder, Some(&body))?;
        session["id"].as_str().map(str::to_string).context("Mango Code opened no session")
    }

    pub fn messages(&self, session: &str, folder: &Path) -> Result<Vec<Value>> {
        Ok(self.get(&format!("/session/{session}/message"), folder)?.as_array().cloned().unwrap_or_default())
    }

    /// A message to the companion's session, queued if it is working. `synthetic`: a program's, not Claude's.
    pub fn say(&self, session: &str, folder: &Path, text: &str, synthetic: bool) -> Result<()> {
        let part = if synthetic { json!({ "type": "text", "text": text, "synthetic": true }) } else { json!({ "type": "text", "text": text }) };
        self.post(&format!("/session/{session}/prompt_async"), folder, Some(&json!({ "agent": mango_common::COMPANION_AGENT, "parts": [part] }))).map(drop)
    }

    /// The sessions of the folder that are working now.
    pub fn busy(&self, folder: &Path) -> Result<Vec<String>> {
        let status = self.get("/session/status", folder)?;
        Ok(status
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, s)| s["type"] != "idle")
            .map(|(id, _)| id.clone())
            .collect())
    }

    /// The events of the folder's sessions, one JSON value each, until the connection ends.
    pub fn events(&self, folder: &Path) -> Result<impl Iterator<Item = Value>> {
        let url = self.url("/event", Some(folder));
        let agent = ureq::Agent::new_with_config(mango_common::internet::config(&url).http_status_as_error(false).build());
        let response = agent.get(&url).call().context("Mango Code does not answer on /event")?;
        if response.status().as_u16() != 200 {
            bail!("Mango Code refused /event ({})", response.status());
        }
        let lines = BufReader::new(response.into_body().into_reader()).lines();
        Ok(lines.map_while(|line| line.ok()).filter_map(|line| line.strip_prefix("data:").and_then(|data| serde_json::from_str(data.trim()).ok())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_travels_in_the_address() {
        assert_eq!(encoded("C:\\My work\\a&b"), "C%3A%5CMy%20work%5Ca%26b");
        let agent = Agent::new("http://127.0.0.1:4096".into());
        assert_eq!(agent.url("/session", Some(Path::new("C:\\w"))), "http://127.0.0.1:4096/session?directory=C%3A%5Cw");
        assert_eq!(agent.url("/x?a=1", Some(Path::new("C:\\w"))),"http://127.0.0.1:4096/x?a=1&directory=C%3A%5Cw");
        assert_eq!(agent.url("/mango/state", None), "http://127.0.0.1:4096/mango/state");
    }
}

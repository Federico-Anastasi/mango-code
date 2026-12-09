//! What a companion's session says, read from the agent's own records: the messages of the session and the pending
//! permissions. Pure functions over JSON, so what Claude is told is tested without an agent.

use serde_json::Value;

/// The text the end-of-turn reminder starts with: how a reminder this program sent is told from a message of Claude's.
pub const REMINDER: &str = "Turn finished without a message to the manager. If the task is complete, or you need a decision or a \
permission, call the ask_manager tool NOW with a dense, verifiable summary (what you did, what you checked, the result). If you \
are still working, ignore this reminder and continue.";

const TEXT_LIMIT: usize = 4000;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The companion called `ask_manager`: `id` is the tool call's part.
    Report { id: String, text: String },
    Permission { id: String, tool: String, patterns: Vec<String>, detail: String },
    /// The turn ended, even after the reminder, without a call of `ask_manager`: its last words, or why it failed.
    Silent { id: String, text: String },
}

impl Event {
    pub fn kind(&self) -> &'static str {
        match self {
            Event::Report { .. } => "report",
            Event::Permission { .. } => "permission",
            Event::Silent { .. } => "silent",
        }
    }

    /// The name of the mark that follows this event (`<key>.pushed`, `<key>.taken`).
    pub fn key(&self) -> String {
        match self {
            Event::Report { id, .. } | Event::Permission { id, .. } | Event::Silent { id, .. } => format!("{}-{id}", self.kind()),
        }
    }

    /// The id to give back to `mango_answer`, for the kind that waits for an answer.
    pub fn request(&self) -> Option<&str> {
        match self {
            Event::Permission { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The message as Claude reads it: enough by itself, as the Team's manager reads the dev's.
    pub fn body(&self, name: &str) -> String {
        match self {
            Event::Report { text, .. } => text.clone(),
            Event::Silent { text, .. } => format!("(automatic: its turn ended without a message to you)\n{text}"),
            Event::Permission { id, tool, patterns, detail } => {
                let on = if patterns.is_empty() { String::new() } else { format!(" on {}", patterns.join(", ")) };
                let detail = if detail.is_empty() { String::new() } else { format!("\n{detail}") };
                format!(
                    "asks permission for {tool}{on}.{detail}\nAnswer with mango_answer(name=\"{name}\", id=\"{id}\", reply=\"once\" | \"always\" | \"reject\"); \
                     it waits for you."
                )
            }
        }
    }

    /// The text `mango_wait` and `mango-mcp wait` give: who it is from, then the message. A channel that Claude Code does not
    /// register drops what is pushed into it without telling the server, so a message that was pushed may not have arrived.
    pub fn render(&self, name: &str, already_pushed: bool) -> String {
        let note = if already_pushed { " (a channel message with this text may have reached you already)" } else { "" };
        format!("[{name}]{note}\n{}", self.body(name))
    }
}

fn parts(message: &Value) -> impl Iterator<Item = &Value> {
    message["parts"].as_array().into_iter().flatten()
}

fn role(message: &Value) -> &str {
    message["info"]["role"].as_str().unwrap_or_default()
}

fn id(message: &Value) -> &str {
    message["info"]["id"].as_str().unwrap_or_default()
}

fn text_of(message: &Value) -> String {
    parts(message)
        .filter(|p| p["type"] == "text" && p["synthetic"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn shorten(text: String, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text;
    }
    format!("{}…", text.chars().take(limit).collect::<String>())
}

/// A message the user (here Claude) wrote: it has text that no program added.
fn written(message: &Value) -> bool {
    role(message) == "user" && parts(message).any(|p| p["type"] == "text" && p["synthetic"] != true)
}

fn is_reminder(message: &Value) -> bool {
    role(message) == "user"
        && parts(message).any(|p| p["type"] == "text" && p["synthetic"] == true && p["text"].as_str().is_some_and(|t| t.starts_with(&REMINDER[..40])))
}

fn calls_manager(part: &Value) -> bool {
    part["type"] == "tool" && part["tool"] == "ask_manager" && part["state"]["status"] == "completed"
}

/// Every `ask_manager` call of the session, in order.
pub fn reports(messages: &[Value]) -> Vec<Event> {
    messages
        .iter()
        .flat_map(parts)
        .filter(|p| calls_manager(p))
        .filter_map(|p| {
            Some(Event::Report { id: p["id"].as_str()?.to_string(), text: p["state"]["input"]["message"].as_str()?.trim().to_string() })
        })
        .collect()
}

/// Where the session is in the turn that Claude's last message started.
#[derive(Debug, Default, PartialEq)]
pub struct Turn {
    /// The last message Claude wrote: the turn is named after it.
    pub round: Option<String>,
    /// The companion called `ask_manager` after it.
    pub reported: bool,
    /// The reminder was sent after it.
    pub reminded: bool,
    /// The last message of the session is an answer that is over: nothing is being written and nothing waits to be read. A message
    /// Claude has just sent, which the companion has not begun to answer, is not a turn that ended.
    pub finished: bool,
    /// An answer that is over came after the reminder.
    pub over_after_reminder: bool,
    /// The last words of the companion, or the error that ended its last answer.
    pub last_words: String,
}

pub fn turn(messages: &[Value]) -> Turn {
    let Some(start) = messages.iter().rposition(written) else {
        return Turn::default();
    };
    let after = &messages[start..];
    let reminder = after.iter().position(is_reminder);
    let over = |m: &Value| role(m) == "assistant" && !m["info"]["time"]["completed"].is_null();
    Turn {
        round: Some(id(&messages[start]).to_string()),
        reported: after.iter().flat_map(parts).any(calls_manager),
        reminded: reminder.is_some(),
        finished: messages.last().is_some_and(over),
        over_after_reminder: reminder.is_some_and(|r| after[r..].iter().any(over)),
        last_words: last_words(after),
    }
}

/// The last words of the companion, or the error that ended its last answer.
pub fn last_words(messages: &[Value]) -> String {
    let Some(last) = messages.iter().rev().find(|m| role(m) == "assistant" && (!text_of(m).is_empty() || !m["info"]["error"].is_null())) else {
        return "(no text)".to_string();
    };
    let text = text_of(last);
    let error = &last["info"]["error"];
    let why = error["data"]["message"].as_str().or_else(|| error["name"].as_str()).map(|e| format!("(failed: {e})"));
    let words = match (text.is_empty(), why) {
        (true, Some(why)) => why,
        (false, Some(why)) => format!("{text}\n{why}"),
        _ => text,
    };
    shorten(words, TEXT_LIMIT)
}

/// The tokens the session's context holds now: the last finished answer that is not a summary.
pub fn context_used(messages: &[Value]) -> Option<u64> {
    messages
        .iter()
        .rev()
        .map(|m| &m["info"])
        .find(|i| i["role"] == "assistant" && !i["finish"].is_null() && i["summary"] != true && i["tokens"]["total"].as_u64().is_some_and(|t| t > 0))
        .and_then(|i| i["tokens"]["total"].as_u64())
}

/// The model of the last answer, as the agent names it: `(providerID, modelID)`.
pub fn model_of(messages: &[Value]) -> Option<(String, String)> {
    let info = &messages.iter().rev().map(|m| &m["info"]).find(|i| i["role"] == "assistant" && i["modelID"].is_string())?;
    Some((info["providerID"].as_str()?.to_string(), info["modelID"].as_str()?.to_string()))
}

/// The permissions of a session among the agent's pending ones.
pub fn permissions(pending: &Value, session: &str) -> Vec<Event> {
    pending
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["sessionID"] == session)
        .filter_map(|p| {
            let detail = if p["metadata"].as_object().is_some_and(|m| !m.is_empty()) { shorten(p["metadata"].to_string(), 600) } else { String::new() };
            Some(Event::Permission {
                id: p["id"].as_str()?.to_string(),
                tool: p["permission"].as_str()?.to_string(),
                patterns: p["patterns"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
                detail,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(id: &str, text: &str, synthetic: bool) -> Value {
        json!({ "info": { "id": id, "role": "user" }, "parts": [{ "type": "text", "text": text, "synthetic": synthetic }] })
    }

    fn assistant(id: &str, text: &str, done: bool) -> Value {
        json!({ "info": { "id": id, "role": "assistant", "time": { "completed": if done { json!(1) } else { Value::Null } } },
                "parts": [{ "type": "text", "text": text }] })
    }

    fn call(id: &str, status: &str, message: &str) -> Value {
        json!({ "info": { "id": "m", "role": "assistant" },
                "parts": [{ "id": id, "type": "tool", "tool": "ask_manager", "state": { "status": status, "input": { "message": message } } }] })
    }

    #[test]
    fn a_report_is_a_finished_call_of_ask_manager() {
        let messages = vec![user("u1", "go", false), call("p1", "completed", " done: 3 files "), call("p2", "running", "later"), assistant("a", "x", true)];
        assert_eq!(reports(&messages), vec![Event::Report { id: "p1".into(), text: "done: 3 files".into() }]);
    }

    #[test]
    fn a_turn_without_a_call_is_told_from_one_with_it() {
        let silent = vec![user("u1", "go", false), assistant("a1", "all done", true)];
        let t = turn(&silent);
        assert_eq!((t.round.as_deref(), t.reported, t.reminded, t.last_words.as_str()), (Some("u1"), false, false, "all done"));
        let reported = vec![user("u1", "go", false), call("p1", "completed", "done")];
        assert!(turn(&reported).reported);
        // a call of the previous turn does not count for the new one
        let again = vec![user("u1", "go", false), call("p1", "completed", "done"), user("u2", "more", false), assistant("a2", "ok", true)];
        let t = turn(&again);
        assert_eq!((t.round.as_deref(), t.reported), (Some("u2"), false));
    }

    #[test]
    fn the_reminder_is_not_a_new_turn() {
        let reminder = user("u2", REMINDER, true);
        let waiting = vec![user("u1", "go", false), assistant("a1", "hm", true), reminder.clone()];
        let t = turn(&waiting);
        assert_eq!((t.round.as_deref(), t.reminded, t.over_after_reminder), (Some("u1"), true, false));
        let answered = vec![user("u1", "go", false), assistant("a1", "hm", true), reminder, assistant("a2", "still nothing", true)];
        let t = turn(&answered);
        assert_eq!((t.reminded, t.over_after_reminder, t.last_words.as_str()), (true, true, "still nothing"));
    }

    #[test]
    fn an_error_is_told_as_the_last_words() {
        let mut failed = assistant("a1", "", true);
        failed["info"]["error"] = json!({ "name": "APIError", "data": { "message": "the engine refused" } });
        assert_eq!(turn(&[user("u1", "go", false), failed]).last_words, "(failed: the engine refused)");
        assert_eq!(turn(&[user("u1", "go", false)]).last_words, "(no text)");
    }

    #[test]
    fn the_context_is_the_last_finished_answer() {
        let step = |total: u64, finish: Value, summary: bool| {
            json!({ "info": { "role": "assistant", "finish": finish, "summary": summary, "tokens": { "total": total }, "providerID": "mango", "modelID": "fake" } })
        };
        let messages = vec![step(100, json!("stop"), false), step(0, Value::Null, false), step(9000, json!("stop"), true)];
        assert_eq!(context_used(&messages), Some(100));
        assert_eq!(model_of(&messages), Some(("mango".into(), "fake".into())));
        assert_eq!(context_used(&[]), None);
    }

    #[test]
    fn what_waits_for_an_answer_is_read_from_the_pending_lists() {
        let pending = json!([
            { "id": "per_1", "sessionID": "ses_a", "permission": "bash", "patterns": ["ls *"], "metadata": { "command": "ls" } },
            { "id": "per_2", "sessionID": "ses_b", "permission": "edit", "patterns": [] },
        ]);
        let found = permissions(&pending, "ses_a");
        assert_eq!(found.len(), 1);
        let text = found[0].render("web", false);
        assert!(text.starts_with("[web]\nasks permission for bash on ls *."), "{text}");
        assert!(text.contains("mango_answer(name=\"web\", id=\"per_1\""), "{text}");
        let text = found[0].render("web", true);
        assert!(text.starts_with("[web] (a channel message with this text may have reached you already)\nasks permission"), "{text}");
    }

    #[test]
    fn a_message_that_has_no_answer_yet_is_not_a_turn_that_ended() {
        let asked = vec![user("u1", "go", false), assistant("a1", "done, I think", true), user("u2", "and one more thing", false)];
        let t = turn(&asked);
        assert_eq!((t.round.as_deref(), t.finished), (Some("u2"), false));
        let answered = vec![user("u1", "go", false), assistant("a1", "done, I think", true)];
        assert!(turn(&answered).finished);
        let writing = vec![user("u1", "go", false), assistant("a1", "so far", false)];
        assert!(!turn(&writing).finished);
        assert!(!turn(&[]).finished);
    }

    #[test]
    fn long_words_are_cut() {
        let long = "x".repeat(5000);
        let t = turn(&[user("u1", "go", false), assistant("a1", &long, true)]);
        assert_eq!(t.last_words.chars().count(), TEXT_LIMIT + 1);
    }
}

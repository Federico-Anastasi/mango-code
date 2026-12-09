//! The system prompt of a new conversation, read once and kept on disk, for an engine without its own on-disk memory
//! (official llama.cpp; the forks that have it use `--cache-disk`).
//!
//! The first request of a conversation carries the system prompt (the app's instructions, the tools) and, last, the
//! working folder and the date. The agent says how many bytes of the system message come before them
//! (`STABLE_PROMPT`); the engine is asked for the conversation's tokens with and without what comes after, and what the
//! two have in common is the *prefix*: the tokens every conversation with this model, whatever its folder or day, starts
//! with. It is read once (`/completion` with `n_predict: 0`) and the slot saved as `<model>.prefix-<key>.bin`; a new
//! conversation, a restart, another model that comes and goes, restore it and read only what is theirs.
//!
//! The key is made of what decides the prefix's tokens: the engine, model and cache type (`SlotCache::signature`), the
//! stable text, the tools and the template's variables. It is computed from the request, without asking the engine.
//!
//! Every new conversation starts from the file: a hybrid model cannot cut its slot back to the prompt, and a restore
//! (well under a second) keeps the file in use. It happens in the slot the conversation was given (`slots`), once the
//! conversation has its turn, so that a restore or a read never lands in the middle of another conversation's reply.
//! Nothing here fails a request: an error is written in the log, and the request goes on to the engine as it came.

use crate::slots::Turn;
use crate::EngineManager;
use anyhow::{bail, Context, Result};
use engine_cfg::{memory, SlotCache};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;


use std::time::{Duration, Instant};

/// The header with the bytes of the system message that come before the working folder and the date.
pub const STABLE_PROMPT: &str = "X-Mango-Stable-Prompt";

/// The header that names the conversation a request belongs to: the session's id (`slots`).
pub const CONVERSATION: &str = "X-Mango-Conversation";

/// The reply's header with the system prompt read for that request, `{"prompt_n": …, "prompt_ms": …}` as the engine
/// timed it: the engine's own timings in the reply count only what the request read after it.
pub const PREFIX_READ: &str = "X-Mango-Prefix-Read";

/// What `prepare` did before the request goes to the engine.
pub(crate) enum Prepared {
    /// The client closed while the prompt was being read: nobody waits for the request any more.
    Gone,
    /// The request goes on; `read` is the system prompt read for it, when it was read now.
    Go { read: Option<Value> },
}

/// A prefix shorter than this is not worth a file.
const MIN_PREFIX_TOKENS: usize = 512;
/// The calls that only ask the engine to compute something.
pub(crate) const QUICK: Duration = Duration::from_secs(30);
/// The calls that move a state between the engine and the disk: seconds for a big conversation, the rest is margin for
/// slow disks.
pub(crate) const STATE: Duration = Duration::from_secs(120);

/// The messages are those of a request that opens a conversation: a system prompt and the first message.
fn opens(messages: &[Value]) -> bool {
    messages.len() == 2 && messages[0]["role"] == "system" && messages[1]["role"] == "user"
}

/// The connection of the request closed while the engine was at work for it.
#[derive(Debug)]
struct ClientGone;

impl std::fmt::Display for ClientGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the client closed the connection")
    }
}

impl std::error::Error for ClientGone {}

/// A conversation request, read for what the prefix needs.
struct Chat {
    body: Value,
    stable: usize,
    key: String,
    /// The request opens the conversation: a system prompt and the first message.
    first: bool,
}

impl Chat {
    /// `None` if the request is not one the prefix can be made of: not JSON, no system message, a message that is not
    /// text, a byte count that does not fall on a character.
    fn read(body: &[u8], stable: usize, signature: &str) -> Option<Chat> {
        let body: Value = serde_json::from_slice(body).ok()?;
        let messages = body["messages"].as_array()?;
        let first_message = messages.first().filter(|m| m["role"] == "system")?;
        let system = first_message["content"].as_str()?;
        if stable > system.len() || !system.is_char_boundary(stable) {
            return None;
        }
        let first = opens(messages);
        let key = mango_common::sha256_hex(format!("{signature}\n{}\n{}\n{}", &system[..stable], body["tools"], body["chat_template_kwargs"]).as_bytes());
        Some(Chat { body, stable, key, first })
    }

    /// The tokens of the conversation's start as the engine's template makes them, with the whole system prompt and with
    /// the stable part only, each followed by a different first message: where they stop being equal is the prefix's end.
    fn tokens(&self, url: &str) -> Result<(Vec<Value>, Vec<Value>)> {
        let system = self.body["messages"][0]["content"].as_str().unwrap_or_default();
        let render = |system_text: &str, first: &str| -> Result<Vec<Value>> {
            let mut body = self.body.clone();
            body["messages"] = json!([{ "role": "system", "content": system_text }, { "role": "user", "content": first }]);
            tokens_of(url, body)
        };
        Ok((render(system, "a")?, render(&system[..self.stable], "b")?))
    }
}

/// The tokens of a chat request as the engine's template makes them.
fn tokens_of(url: &str, mut request: Value) -> Result<Vec<Value>> {
    let object = request.as_object_mut().context("the request is not an object")?;
    for field in ["stream", "stream_options", "max_tokens", "n_predict"] {
        object.remove(field);
    }
    let prompt = ask(url, "/apply-template", &request, Some(QUICK), None)?["prompt"].as_str().context("the engine gave no prompt")?.to_string();
    let tokens = ask(url, "/tokenize", &json!({ "content": prompt, "add_special": true, "parse_special": true }), Some(QUICK), None)?;
    tokens["tokens"].as_array().cloned().context("the engine gave no tokens")
}

/// How many tokens a chat request has, counted by the engine.
pub(crate) fn count_tokens(url: &str, body: &[u8]) -> Result<u64> {
    Ok(tokens_of(url, serde_json::from_slice(body)?)?.len() as u64)
}

/// Before a conversation request goes to the engine: if it opens a conversation whose system prompt the slot does not
/// start with, the prompt is restored from its file or, the first time, read and saved. Called with the slot's turn
/// taken, which the caller keeps until the reply is over. `client` is the request's connection: if it closes while the
/// prompt is being read (the «Stop» button), the engine is told at once and the answer is `Gone`.
pub(crate) fn prepare(turn: &Turn, m: &EngineManager, url: &str, stable: Option<&str>, body: &[u8], client: &TcpStream) -> Prepared {
    let cache = &turn.slots.cache;
    let chat = stable.and_then(|s| s.trim().parse().ok()).and_then(|n| Chat::read(body, n, &cache.signature));
    // A slot that already holds this conversation starts with its prompt.
    let Some(chat) = chat.filter(|c| c.first && !turn.reused) else {
        return Prepared::Go { read: None };
    };
    let t0 = Instant::now();
    let mut line = json!({ "event": "prefix", "model": cache.model, "slot": turn.id });
    let mut read = None;
    let outcome = keep(turn, m, url, &chat, client, &mut line, &mut read);
    let gone = outcome.as_ref().is_err_and(|e| e.is::<ClientGone>());
    if let Err(e) = outcome {
        line["error"] = format!("{e:#}").into();
    }
    line["ms"] = (t0.elapsed().as_millis() as u64).into();
    m.log(line);
    if gone {
        return Prepared::Gone;
    }
    Prepared::Go { read }
}

/// The slot starts with the chat's prefix: restored from its file, or read and saved, unless it is too short to keep.
/// `read` gets the engine's timings of a prompt read now, also when saving it fails afterwards.
fn keep(turn: &Turn, m: &EngineManager, url: &str, chat: &Chat, client: &TcpStream, line: &mut Value, read: &mut Option<Value>) -> Result<()> {
    let (cache, id) = (&turn.slots.cache, turn.id);
    let file = memory::prefix_file(&cache.model, &chat.key[..16]);
    let path = cache.folder.join(&file);
    if path.is_file() {
        // The size of the prefix is not known from its name: a file the engine refuses twice is taken to be damaged.
        match turn.slots.restore_file(m, url, id, &file, 0) {
            Ok(v) => {
                line["action"] = "restored".into();
                line["token"] = v["n_restored"].clone();
                return Ok(());
            }
            Err(e) => line["restore_error"] = e.into(),
        }
    }
    let (with_all, with_stable) = chat.tokens(url)?;
    let end = with_all.iter().zip(&with_stable).take_while(|(a, b)| a == b).count().saturating_sub(1);
    if end < MIN_PREFIX_TOKENS {
        line["action"] = "too short".into();
        line["token"] = end.into();
        return Ok(());
    }
    // The prompt is read now, as the conversation would read it a moment later, so that the slot can be saved at its end.
    let done = ask(url, "/completion", &json!({ "prompt": &with_all[..end], "n_predict": 0, "cache_prompt": true, "id_slot": id }), None, Some(client))?;
    let timings = &done["timings"];
    if timings["prompt_n"].as_u64().is_some_and(|n| n > 0) {
        *read = Some(json!({ "prompt_n": timings["prompt_n"], "prompt_ms": timings["prompt_ms"] }));
    }
    let saved = ask(url, &format!("/slots/{id}?action=save"), &json!({ "filename": file }), Some(STATE), None);
    let n = saved.as_ref().ok().and_then(|v| v["n_saved"].as_u64()).unwrap_or(0) as usize;
    if saved.is_err() || n + 1 < end || n > end {
        let _ = std::fs::remove_file(&path);
        return Err(saved.err().unwrap_or_else(|| anyhow::anyhow!("the engine saved {n} tokens of {end}")));
    }
    line["action"] = "read".into();
    line["token"] = end.into();
    line["bytes"] = saved.map(|v| v["n_written"].clone()).unwrap_or(Value::Null);
    let removed = memory::trim_slots(&cache.memory, &cache.folder, Some(&path));
    if let Some(n) = removed.as_ref().ok().map(Vec::len).filter(|&n| n > 0) {
        line["removed"] = n.into();
    }
    // The conversations whose files the budget removed no longer have them.
    if let Some(error) = turn.slots.trimmed(removed) {
        line["trim_error"] = error.into();
    }
    Ok(())
}

/// The files too old and those over the space budget go (`memory::trim_slots`): when an engine starts.
pub(crate) fn trim(cache: &SlotCache) -> Option<String> {
    match memory::trim_slots(&cache.memory, &cache.folder, None) {
        Ok(removed) if removed.is_empty() => None,
        Ok(removed) => Some(format!("{} slot files removed", removed.len())),
        Err(e) => Some(format!("{e:#}")),
    }
}


/// A POST of JSON to the engine and its JSON reply; an error status is an error with the engine's words. `cancel`: the
/// connection of the request this serves: if it closes first the engine's is closed too (the engine then stops the work)
/// and the error is `ClientGone`. No `limit`: as long as it takes (a prompt read on a processor).
pub(crate) fn ask(url: &str, path: &str, body: &Value, limit: Option<Duration>, cancel: Option<&TcpStream>) -> Result<Value> {
    let host = url.trim_start_matches("http://");
    let mut engine = TcpStream::connect(host).with_context(|| format!("connection to {host}"))?;
    let body = body.to_string();
    engine.write_all(format!("POST {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes())?;
    // The reply is read on a thread of its own and the client watched on another: whichever ends first is the answer.
    // On Windows closing the engine's connection from another thread does not end a read in progress.
    let (done, ended) = std::sync::mpsc::channel::<Option<std::io::Result<Vec<u8>>>>();
    if let Some(client) = cancel {
        let (client, done) = (client.try_clone()?, done.clone());
        std::thread::Builder::new().name("engine-watchdog".into()).spawn(move || {
            let mut b = [0u8; 1];
            if let Ok(0) | Err(_) = client.peek(&mut b) {
                let _ = done.send(None);
            }
        })?;
    }
    let mut reader = engine.try_clone()?;
    std::thread::Builder::new().name("engine-reply".into()).spawn(move || {
        let mut reply = Vec::new();
        let _ = done.send(Some(reader.read_to_end(&mut reply).map(|_| reply)));
    })?;
    let first = match limit {
        Some(l) => ended.recv_timeout(l).ok(),
        None => ended.recv().ok(),
    };
    let reply = match first {
        Some(Some(read)) => read.with_context(|| format!("{path}: the engine stopped answering"))?,
        Some(None) => {
            // the engine notices the closed connection and stops the work
            let _ = engine.shutdown(std::net::Shutdown::Both);
            return Err(ClientGone.into());
        }
        None => {
            let _ = engine.shutdown(std::net::Shutdown::Both);
            bail!("{path}: the engine did not answer in {} s", limit.map_or(0, |l| l.as_secs()))
        }
    };
    let (head, text) = match reply.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(i) => (String::from_utf8_lossy(&reply[..i]).into_owned(), reply[i + 4..].to_vec()),
        None => bail!("{path}: the engine closed without answering"),
    };
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).context("the engine's reply has no status")?;
    let text = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(&text) } else { text };
    let value: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);
    if status != 200 {
        bail!("{path} answered {status}: {}", value["error"]["message"].as_str().unwrap_or_default());
    }
    Ok(value)
}

/// The body of a reply sent in chunks.
fn dechunk(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = body.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(String::from_utf8_lossy(&body[..i]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        if size == 0 || body.len() < i + 2 + size {
            break;
        }
        out.extend_from_slice(&body[i + 2..i + 2 + size]);
        body = body.get(i + 2 + size + 2..).unwrap_or_default();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn body(system: &str, rest: Vec<Value>) -> Vec<u8> {
        let mut messages = vec![json!({ "role": "system", "content": system })];
        messages.extend(rest);
        json!({ "messages": messages, "tools": [{ "name": "echo" }] }).to_string().into_bytes()
    }

    fn user(text: &str) -> Value {
        json!({ "role": "user", "content": text })
    }

    /// The key is made of what comes before the working folder: the folder, the day and the question are not in it.
    #[test]
    fn the_key_follows_the_stable_text_the_tools_and_the_signature() {
        let key = |system: &str, stable: usize, signature: &str| Chat::read(&body(system, vec![user("q")]), stable, signature).unwrap().key;
        let base = key("rules\n<env>C:/a</env>", 5, "s");
        assert_eq!(base, key("rules\n<env>C:/b, another day</env>", 5, "s"), "the folder and the day are not in it");
        assert_ne!(base, key("other\n<env>C:/a</env>", 5, "s"), "the text is");
        assert_ne!(base, key("rules\n<env>C:/a</env>", 5, "another engine"), "the signature is");
        let with_tools = |tools: Value| {
            let mut v: Value = serde_json::from_slice(&body("rules\n<env>C:/a</env>", vec![user("q")])).unwrap();
            v["tools"] = tools;
            Chat::read(v.to_string().as_bytes(), 5, "s").unwrap().key
        };
        assert_ne!(with_tools(json!([{ "name": "echo" }])), with_tools(json!([{ "name": "read" }])), "the tools are");
    }

    /// What the module does not understand it leaves alone.
    #[test]
    fn what_is_not_a_prompt_with_a_boundary_is_not_read() {
        let read = |b: Vec<u8>, stable: usize| Chat::read(&b, stable, "s").is_some();
        assert!(read(body("rules", vec![user("q")]), 5), "the whole text is stable: no folder");
        assert!(!read(body("rules", vec![user("q")]), 6), "more than the text has");
        assert!(!read(body("àb", vec![user("q")]), 1), "the middle of a character");
        assert!(read(body("àb", vec![user("q")]), 2));
        assert!(!read(b"not json".to_vec(), 1));
        assert!(!read(json!({ "messages": [user("q")] }).to_string().into_bytes(), 1), "no system message");
        assert!(!read(json!({ "messages": [{ "role": "system", "content": [{ "type": "text", "text": "x" }] }] }).to_string().into_bytes(), 1), "not a text");
    }

    /// A conversation opens with one message; one that goes on has the answers and the next questions.
    #[test]
    fn only_the_first_request_of_a_conversation_is_the_first() {
        let first = |rest: Vec<Value>| Chat::read(&body("rules", rest), 5, "s").unwrap().first;
        assert!(first(vec![user("q")]));
        assert!(!first(vec![user("q"), json!({ "role": "assistant", "content": "a" }), user("q2")]));
        assert!(!first(vec![json!({ "role": "assistant", "content": "a" })]));
        assert!(!first(vec![json!({ "role": "system", "content": "more rules" }), user("q")]), "the prompt is one message");
    }

    /// An engine that does not answer is let go when the request that asked for the work is gone: the «Stop» button must
    /// not wait for a prompt to be read to its end.
    #[test]
    fn the_connection_to_the_engine_closes_with_the_clients() {
        let engine = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", engine.local_addr().unwrap());
        let (client_end, other_end) = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
            (l.accept().unwrap().0, c)
        };
        let (read, release) = (std::sync::mpsc::channel::<()>(), std::sync::mpsc::channel::<()>());
        let silent = std::thread::spawn(move || {
            let (mut s, _) = engine.accept().unwrap();
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b);
            let _ = read.0.send(());
            // never answers, and does not notice that the other end is closed, until the test lets it go
            let let_go = release.1.recv_timeout(Duration::from_secs(30));
            drop(s);
            let_go
        });
        // The client goes once the engine has the request.
        let closer = std::thread::spawn(move || {
            read.1.recv().unwrap();
            drop(other_end);
        });
        let r = ask(&url, "/completion", &json!({}), None, Some(&client_end));
        assert!(r.unwrap_err().is::<ClientGone>());
        assert!(!silent.is_finished(), "the request lasted until the engine gave up, it did not end when the client was gone");
        release.0.send(()).unwrap();
        closer.join().unwrap();
        silent.join().unwrap().expect("the engine was let go");
    }

    #[test]
    fn a_reply_in_chunks_is_read() {
        assert_eq!(dechunk(b"5\r\n{\"a\":\r\n3\r\n 1}\r\n0\r\n\r\n"), b"{\"a\": 1}");
    }
}

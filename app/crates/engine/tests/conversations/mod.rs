//! The manager over the fake engine, driven by conversation requests: what the tests of the system prompt (`prefix.rs`) and of the
//! conversations at once (`slots.rs`) share. The fake engine's tokens are words, and what it read, saved, restored, erased and
//! cleared by itself is in the files it writes next to its log.

use super::support::{code_of, json_of, ok, post, serve, Reply};
use anyhow::{bail, Result};
use engine::EngineManager;
use engine_cfg::{EnginePlan, Gpu, Growth, SlotCache, Vendor};
use mango_common::ProcSpec;
use serde_json::{json, Value};
use std::path::PathBuf;

const FAKE: &str = env!("CARGO_BIN_EXE_fake-engine");
/// The words of the stable part of the prompts in these tests: above the minimum a prefix must have to be kept.
pub const STABLE_WORDS: usize = 700;

pub struct Fixture {
    pub m: EngineManager,
    pub port: u16,
    pub dir: tempfile::TempDir,
}

/// How the engine of a test is made.
#[derive(Clone)]
pub struct Engine {
    /// The conversations it takes at once (`-np`): from the start, or, with `grows`, once the manager makes it take them.
    pub parallel: u32,
    /// The engine starts with one slot and takes `parallel` when several conversations work together (`SlotCache::growth`).
    pub grows: bool,
    /// The pool of context the manager counts on (`SlotCache::pool`).
    pub pool: u32,
    /// The pool the fake engine really has, when it is not the one the manager counts on.
    pub really: Option<u32>,
    pub hybrid: bool,
    /// Milliseconds the engine takes to read a token.
    pub read_ms: u64,
    /// Milliseconds it takes to save or restore a slot.
    pub save_ms: u64,
    pub save_fails: bool,
    /// Milliseconds it takes to write a token of an answer.
    pub write_ms: u64,
    /// The steps of its script (`FAKE_ENGINE_SCRIPT`), the same for every request that has no tool result.
    pub script: Option<Value>,
    /// How long the conversations other than the last one to work must have been quiet for the engine to go back to one slot.
    pub back_after: Option<std::time::Duration>,
}

impl Engine {
    /// One slot, and a pool nobody can fill.
    pub fn one() -> Engine {
        Engine { parallel: 1, grows: false, pool: 1_000_000, really: None, hybrid: false, read_ms: 0, save_ms: 0, save_fails: false, write_ms: 0, script: None, back_after: None }
    }

    /// `parallel` slots over a pool of `pool` tokens, from the start.
    pub fn slots(parallel: u32, pool: u32) -> Engine {
        Engine { parallel, pool, ..Engine::one() }
    }

    /// One slot at the start; `parallel` slots over a pool of `pool` tokens once several conversations work together.
    pub fn grows(parallel: u32, pool: u32) -> Engine {
        Engine { grows: true, ..Engine::slots(parallel, pool) }
    }

    /// Every answer is `words` words long, written a token at a time, each taking `write_ms`.
    pub fn answering(self, words: u64, write_ms: u64) -> Engine {
        Engine { script: Some(json!([{ "words": words }])), write_ms, ..self }
    }

    /// Saving or restoring a slot takes `save_ms`.
    pub fn saving(self, save_ms: u64) -> Engine {
        Engine { save_ms, ..self }
    }

    pub fn back_to_one_after(self, quiet: std::time::Duration) -> Engine {
        Engine { back_after: Some(quiet), ..self }
    }

    pub fn reading(self, read_ms: u64) -> Engine {
        Engine { read_ms, ..self }
    }
}

fn planner(dir: PathBuf, e: Engine) -> Box<engine::Planner> {
    Box::new(move |key: &str, port: u16, _: &[u32]| -> Result<EnginePlan> {
        if !["a", "b"].contains(&key) {
            bail!("unknown model {key}");
        }
        let url = format!("http://127.0.0.1:{port}");
        let slots = dir.join("slots");
        std::fs::create_dir_all(&slots)?;
        let args_for = |parallel: u32| {
            let mut args: Vec<String> = vec!["-m".into(), format!(r"C:\fake\{key}.gguf"), "--port".into(), port.to_string(), "--slot-save-path".into(), slots.display().to_string(), "-np".into(), parallel.to_string()];
            if parallel > 1 {
                args.extend(["--kv-unified".into(), "-c".into(), e.really.unwrap_or(e.pool).to_string()]);
            }
            args
        };
        let (now, growth) = if e.grows { (1, Some(Growth { parallel: e.parallel, args: args_for(e.parallel) })) } else { (e.parallel, None) };
        let args = args_for(now);
        let mut env = vec![
            ("FAKE_ENGINE_LOG".to_string(), dir.join("requests.jsonl").display().to_string()),
            ("FAKE_ENGINE_HYBRID".into(), if e.hybrid { "1" } else { "0" }.into()),
            ("FAKE_ENGINE_READ_MS".into(), e.read_ms.to_string()),
            ("FAKE_ENGINE_SAVE_MS".into(), e.save_ms.to_string()),
            ("FAKE_ENGINE_SAVE_FAILS".into(), if e.save_fails { "1" } else { "0" }.into()),
            ("FAKE_ENGINE_WRITE_MS".into(), e.write_ms.to_string()),
            ("FAKE_ENGINE_CHUNK_MS".into(), "1".into()),
        ];
        if let Some(script) = &e.script {
            let file = dir.join("script.json");
            std::fs::write(&file, script.to_string())?;
            env.push(("FAKE_ENGINE_SCRIPT".into(), file.display().to_string()));
        }
        Ok(EnginePlan {
            key: key.into(),
            spec: ProcSpec {
                name: format!("engine-{key}"),
                exe: FAKE.into(),
                args,
                env,
                env_remove: vec![],
                cwd: None,
                health_url: Some(format!("{url}/health")),
                ready_timeout_s: 20,
                shutdown_post: None,
                startup_post: None,
            },
            url,
            label: key.into(),
            ctx: 65536,
            images: false,
            gpus_used: vec![Gpu { index: 0, name: "GPU 0".into(), vendor: Vendor::Nvidia, memory_mib: 8192, shared_mib: 0, cuda_driver: Some((12, 6)), cc: Some((8, 6)), used_mib: None }],
            gguf: format!(r"C:\fake\{key}.gguf").into(),
            slots: Some(SlotCache { folder: slots, memory: dir.join("memory"), model: key.into(), signature: "test".into(), parallel: now, pool: e.pool, growth }),
            fallback: None,
            fit: None,
        })
    })
}

pub fn fixture(e: Engine) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let m = EngineManager::new(planner(dir.path().to_path_buf(), e.clone()), Box::new(Vec::new), dir.path());
    if let Some(quiet) = e.back_after {
        m.set_one_slot_after(quiet);
    }
    let port = serve(&m, None);
    let f = Fixture { m, port, dir };
    // The engine is up before the first request, so that requests sent together reach it in the order they were sent.
    f.control("/engine/model", json!({ "model": "a" }));
    f
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("manager.log:
{}", std::fs::read_to_string(self.dir.path().join("manager.log")).unwrap_or_default());
        }
        self.m.stop();
    }
}

pub fn words(prefix: &str, n: usize) -> String {
    (0..n).map(|i| format!("{prefix}{i}")).collect::<Vec<_>>().join(" ")
}

/// The part of a conversation's request that the tests vary.
#[derive(Clone)]
pub struct Chat {
    pub model: String,
    /// The conversation's id, as the agent names it: the session's.
    pub id: Option<String>,
    /// The text that is the same in every conversation, and the working folder that ends the system prompt.
    pub stable: String,
    pub folder: String,
    pub question: String,
    /// What follows the first question: the answer and the next question, as a conversation that goes on.
    pub later: Vec<Value>,
    pub marker: bool,
    /// What the request itself limits its answer to.
    pub max_tokens: Option<u64>,
    /// An image in the first message, as base64 text of this many bytes.
    pub image: usize,
}

pub fn chat(model: &str, stable: &str, folder: &str, question: &str) -> Chat {
    Chat { model: model.into(), id: None, stable: stable.into(), folder: folder.into(), question: question.into(), later: Vec::new(), marker: true, max_tokens: None, image: 0 }
}

/// A conversation of the app: `id` is the session's, `system` the prompt it starts with.
pub fn conversation(id: &str, system: &str) -> Chat {
    chat("a", system, &format!("C:/{id}"), "first question").id(id)
}

/// A request that belongs to no conversation: no id, and none of the headers the app puts on the conversations.
pub fn anonymous(system: &str, question: &str) -> Chat {
    let mut c = chat("a", system, "C:/one", question);
    c.marker = false;
    c
}

impl Chat {
    /// Whether the request carries the header that says where the stable part of the system prompt ends.
    pub fn marker(mut self, on: bool) -> Chat {
        self.marker = on;
        self
    }

    /// What the request limits its answer to.
    pub fn limit(mut self, max_tokens: u64) -> Chat {
        self.max_tokens = Some(max_tokens);
        self
    }

    pub fn id(mut self, id: &str) -> Chat {
        self.id = Some(id.into());
        self
    }

    /// The conversation goes on `times` more: the engine's answer and a question each time.
    pub fn goes_on(mut self, times: usize) -> Chat {
        for i in 0..times {
            self.later.push(json!({ "role": "assistant", "content": format!("I am the engine {}", self.model) }));
            self.later.push(json!({ "role": "user", "content": format!("another question {i}") }));
        }
        self
    }

    /// The same conversation with `padding` more words in its first question, as a long conversation weighs.
    pub fn long(mut self, padding: usize) -> Chat {
        self.question = format!("{} {}", self.question, words("pad", padding));
        self
    }
}

impl Fixture {
    pub fn url(&self, p: &str) -> String {
        format!("http://127.0.0.1:{}{p}", self.port)
    }

    /// The answer's status. The manager's own accounts of a request are made after the answer has reached the client: the
    /// test goes on when they are done.
    pub fn send(&self, c: &Chat) -> u16 {
        let code = code_of(&self.reply(c));
        self.quiet();
        code
    }

    /// The `X-Mango-Prefix-Read` header of the reply to a conversation request, read as JSON.
    pub fn prefix_read(&self, c: &Chat) -> Option<Value> {
        let reply = self.reply(c);
        let read = reply.headers().get(engine::prefix::PREFIX_READ).map(|v| serde_json::from_str(v.to_str().unwrap()).unwrap());
        self.quiet();
        read
    }

    /// Waits until no request is in the manager's hands.
    pub fn quiet(&self) {
        let t0 = std::time::Instant::now();
        while self.m.state().requests_in_flight > 0 {
            assert!(t0.elapsed() < std::time::Duration::from_secs(30), "a request does not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub fn reply(&self, c: &Chat) -> Reply {
        let question = match c.image {
            0 => json!(c.question),
            n => json!([{ "type": "text", "text": c.question }, { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{}", "A".repeat(n)) } }]),
        };
        let mut messages = vec![
            json!({ "role": "system", "content": format!("{}\n<env> Working directory: {} </env>", c.stable, c.folder) }),
            json!({ "role": "user", "content": question }),
        ];
        messages.extend(c.later.iter().cloned());
        let mut body = json!({
            "model": c.model, "stream": false, "messages": messages,
            "tools": [{ "type": "function", "function": { "name": "echo", "description": "echo back what you give it" } }],
        });
        if let Some(n) = c.max_tokens {
            body["max_tokens"] = n.into();
        }
        let length = c.stable.len().to_string();
        let mut headers = vec![("Content-Type", "application/json")];
        if c.marker {
            headers.push((engine::prefix::STABLE_PROMPT, length.as_str()));
        }
        if let Some(id) = &c.id {
            headers.push((engine::prefix::CONVERSATION, id.as_str()));
        }
        post(&self.url("/v1/chat/completions"), &headers, &body.to_string())
    }

    /// What the engine read, in order: `(route, tokens read, tokens in the prompt)`.
    pub fn reads(&self) -> Vec<(String, u64, u64)> {
        self.read_lines().iter().map(|v| (v["route"].as_str().unwrap().to_string(), v["reread"].as_u64().unwrap(), v["prompt_tokens"].as_u64().unwrap())).collect()
    }

    /// What the engine read, as the lines of its log: `route`, `reread`, `prompt_tokens`, the `slot` and how many requests
    /// were being served at that moment (`concurrent`).
    pub fn read_lines(&self) -> Vec<Value> {
        lines(&self.dir.path().join("requests.jsonl.reads"))
    }

    /// What the slots of the conversations did besides serving, in order: `(what, slot, tokens)` (`save`, `restore`,
    /// `restore refused`, `erase`, and `purge` and `overflow`, which are the engine's own and the failures the manager is
    /// there to prevent). The system prompts kept for the new conversations are not among them.
    pub fn swaps(&self) -> Vec<(String, u64, u64)> {
        let all = lines(&self.dir.path().join("requests.jsonl.swaps"));
        all.iter().filter(|v| !v["route"].as_str().unwrap().contains(" prefix")).map(|v| (v["route"].as_str().unwrap().to_string(), v["slot"].as_u64().unwrap(), v["tokens"].as_u64().unwrap())).collect()
    }

    /// How many times the slots did `what`.
    pub fn swapped(&self, what: &str) -> usize {
        self.swaps().iter().filter(|s| s.0 == what).count()
    }

    /// The most requests the engine served at once.
    pub fn most_at_once(&self) -> u64 {
        self.read_lines().iter().map(|r| r["concurrent"].as_u64().unwrap()).max().unwrap_or(0)
    }

    /// The slots the conversation requests were served in, in the order the engine read them.
    pub fn chat_slots(&self) -> Vec<u64> {
        self.read_lines().iter().filter(|r| r["route"] == "/v1/chat/completions").map(|r| r["slot"].as_u64().unwrap()).collect()
    }

    /// Everything the engine received, as its log has it: `route`, `body` and `headers`.
    pub fn received(&self) -> Vec<Value> {
        lines(&self.dir.path().join("requests.jsonl"))
    }

    /// The bodies of the conversation requests the engine received.
    pub fn chat_bodies(&self) -> Vec<Value> {
        self.received().into_iter().filter(|v| v["route"] == "/v1/chat/completions").map(|v| v["body"].clone()).collect()
    }

    /// The tokens the last conversation request read.
    pub fn last_chat(&self) -> u64 {
        self.reads().into_iter().rev().find(|r| r.0 == "/v1/chat/completions").unwrap().1
    }

    pub fn primed(&self) -> usize {
        self.reads().iter().filter(|r| r.0 == "/completion").count()
    }

    pub fn files(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.dir.path().join("slots")).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    pub fn prefix_files(&self) -> Vec<String> {
        self.files().into_iter().filter(|f| f.contains(".prefix-")).collect()
    }

    /// The files of the conversations that left their slots.
    pub fn chat_files(&self) -> Vec<String> {
        self.files().into_iter().filter(|f| f.contains(".chat-")).collect()
    }

    /// The events of the manager's log with this `event`.
    pub fn events(&self, event: &str) -> Vec<Value> {
        lines(&self.dir.path().join("manager.log")).into_iter().filter(|v| v["event"] == event).collect()
    }

    /// The `swap` events of the manager's log with this `action`.
    pub fn swap_events(&self, action: &str) -> Vec<Value> {
        self.events("swap").into_iter().filter(|v| v["action"] == action).collect()
    }

    /// How many slots the engine that runs has; 0 while no engine runs (it is starting).
    pub fn slots_now(&self) -> usize {
        let reply = super::support::get(&self.url("/slots"), &[]);
        if !reply.status().is_success() {
            return 0;
        }
        json_of(reply).as_array().map_or(0, Vec::len)
    }

    /// How many engines have been started (each one says «restore» in the log when it is ready).
    pub fn starts(&self) -> usize {
        self.events("restore").len()
    }

    /// Waits until `done` is true, at most `seconds`.
    pub fn until(&self, what: &str, seconds: u64, done: impl Fn(&Fixture) -> bool) {
        let t0 = std::time::Instant::now();
        while !done(self) {
            assert!(t0.elapsed() < std::time::Duration::from_secs(seconds), "{what}: not within {seconds} s");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    pub fn control(&self, p: &str, body: Value) -> Value {
        json_of(ok(post(&self.url(p), &[("Content-Type", "application/json")], &body.to_string())))
    }
}

fn lines(file: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(file).unwrap_or_default().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect()
}

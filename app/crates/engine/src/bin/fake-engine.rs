//! A fake `llama-server`, to test the engine manager and the integration without GPUs.
//!
//! Arguments like the real ones (only `-m` and `--port` are used; `--version` says a version and exits, as the check of
//! a downloaded engine wants). Routes:
//! * `GET /health` → 200 `{"status":"ok"}`, or 503 `{"status":"loading"}` for `FAKE_ENGINE_START_MS` after start and, when
//!   `FAKE_ENGINE_LOADED_FILE` names a file, until that file exists (once it was seen, the engine stays loaded, as a real one does): a
//!   test holds a loading for exactly as long as it needs by keeping the file away and says «loaded now» by writing it. The real engine
//!   has no such route or file: it is the test's plumbing, and the app never asks for it;
//! * `GET /props` → `{"model_path": <-m>}`, with `default_generation_settings.n_ctx` when `FAKE_ENGINE_CTX` says it; a chat request
//!   whose prompt has more tokens than that is refused with 400 `exceed_context_size_error`, `n_prompt_tokens` and `n_ctx`, as llama-server does;
//! * `GET /v1/models` → the one model, named after the `-m` file, as an OpenAI-compatible server lists it;
//! * with `FAKE_ENGINE_KEY`, every route but `/health` answers 401 to a request without `Authorization: Bearer <key>`, like a
//!   server that asks for a key;
//! * `POST /v1/chat/completions` → without a script it answers «I am the engine <name of the -m file>»;
//!   with `FAKE_ENGINE_SCRIPT` (JSON file: a list of steps) it answers step number N, where N is the number of tool
//!   results already in the conversation. A step is `{"text": "..."}` (said in pieces, one word per piece) or
//!   `{"tool": "<name>", "arguments": {...}}` (a tool call; `"also": [{"tool": ..., "arguments": ...}]` adds calls made in the
//!   same answer, and the step counts as that many tool results); a text step may end with `"finish": "length"` (an answer
//!   cut by the length limit) instead of `stop`. When streaming (`"stream": true`) one piece every
//!   `FAKE_ENGINE_CHUNK_MS` (default 30). Like the real engine, every reply carries `usage`: the tokens read
//!   (`prompt_tokens`, of which `prompt_tokens_details.cached_tokens` already cached) and written
//!   (`completion_tokens`, of which `reasoning_tokens` of reasoning); a step sets them with `"token": {"prompt": N,
//!   "completion": M, "cache": K, "reasoning": R}`, without it they are all zero;
//!   any step may carry `"reasoning": "..."`, said before the text or the call as `reasoning_content`, like a model that thinks;
//!   two forms of step are outside the numbering: `{"summary": "..."}` answers the requests that offer no tools (the rewrite of a picture's description,
//!   the prompt of a picture), `{"if": "...", "text": "..."}` those in which that text appears (the request for the
//!   summary of a conversation carries its instruction; the requests after it carry the summary); an `if` step may also be a tool
//!   call (`"tool"`, `"arguments"`) and carry `"unless": "..."`, a text that, once in the request, makes it stop answering: the
//!   call is made until its own arguments or its result are in the conversation;
//! * with `FAKE_ENGINE_STRICT=1`, `POST /v1/chat/completions` and `POST /apply-template` answer 500 with a `Jinja Exception`, like
//!   llama-server with the strictest chat template of real models (see `strict_rejection`), to every request such a template would
//!   refuse; without it the engine accepts any conversation;
//! * `POST /test/crash` → the process exits with code 3 (an engine crash);
//! * `POST /tokenize` `{"content": "..."}` → `{"tokens": [...]}` with one token per word (separated by spaces), its
//!   number a hash of the word: the fixed rule used to test token-based measurements;
//! * `POST /detokenize` `{"tokens": [...]}` → `{"content": "..."}`: one word per token;
//! * every `/v1/chat/completions` reply also carries `timings`, like the real engine (a streamed one in its last block, the one with
//!   `usage`, which always takes the first value of the lists below): `prompt_n` = the words of the
//!   messages, `prompt_per_second` 1000, `predicted_n` = `max_tokens`, `predicted_per_second` =
//!   `FAKE_ENGINE_DECODE_TOK_S` (default 10): changing the variable between two starts pretends a faster or slower
//!   tune (the `mango-tune` tests). `prompt_per_second` is `FAKE_ENGINE_PREFILL_TOK_S` (default 1000). Either variable may be a
//!   comma-separated list, one value for each answer in turn, which repeats: `10,30,20` pretends a noisy engine;
//!   `FAKE_ENGINE_EXIT_AFTER=N` makes the process exit (code 3) instead of answering after N answers, 300 ms after it drops the connection;
//! * the slot's memory is a list of tokens, like the real engine's (one token per word; the chat template is a fixed
//!   one, see `render`): a request reads the tokens its prompt has beyond those the slot already holds and then adds
//!   the tokens it writes. With `FAKE_ENGINE_HYBRID=1` the model is a hybrid one: a slot that holds more than the common
//!   start of the new prompt cannot be cut back, and the whole prompt is read again. What each request read goes, as a
//!   JSON line `{route, reread, prompt_tokens, slot, concurrent}`, in `<FAKE_ENGINE_LOG>.reads` (`concurrent`: the requests being
//!   served at that moment, itself included); `FAKE_ENGINE_READ_MS` makes every token
//!   read last that many milliseconds (a slow processor).
//! * `POST /apply-template` → `{"prompt": ...}`: the messages and tools of a chat request as text, and `POST /completion`
//!   with `prompt` (tokens or text) and `n_predict: 0` reads the prompt into the slot and writes nothing.
//! * on-disk memory like the real one, in small (`--cache-disk <folder>`): `POST /slots/0?action=persist` writes the
//!   slot's size to `<folder>/fake.json` (`saved` false if it hasn't changed), at start it's reloaded;
//!   `GET /slots` → `[{"id": 0, "n_cache_tokens": N}, ...]`, one for each slot.
//! * `-np N` makes N slots, like llama-server. A request is served in the slot it names with `id_slot` (wrapped around, and
//!   waiting if that one is busy) or, without it, in the one whose tokens share most with its prompt, else an empty one, else
//!   the least recently used; the slot's tokens are its own. With `--kv-unified` and `-c N` the slots share a pool of N
//!   tokens, as in llama.cpp b12986: when the tokens of all the slots would pass it, the first idle slot by index that holds
//!   anything is cleared (`try_clear_idle_slots`: not the one used longest ago) and, if that is not enough, every slot at
//!   work is answered `Context size has been exceeded.` (500) and cleared, whoever asked for the tokens.
//!
//! * like official llama.cpp, `POST /slots/<id>?action=save`, `?action=restore` and `?action=erase` (the last without a
//!   file) write, reread and clear the slot's tokens in `<--slot-save-path>/x.bin` for `{"filename": "x.bin"}` (`n_saved`,
//!   `n_written`, `n_restored`, `n_erased`), and wait while a request is served in the slot. A restore of a file that isn't
//!   there, isn't one of its own, or whose tokens do not fit what the other slots leave of the pool answers 400 `Unable to
//!   restore slot: No available space in KV cache or invalid slot save file` (the engine cannot tell them apart) and clears
//!   the slot.
//! * what the slots did besides serving, as a JSON line `{route, slot, tokens}` in `<FAKE_ENGINE_LOG>.swaps`: `save`,
//!   `restore`, `restore refused` (with ` prefix` after the first word for the file of a system prompt), `erase`, `purge` (the engine cleared an idle slot by itself) and `overflow` (a slot
//!   at work lost its context to the error above).
//!
//! * a step may be `{"words": N}`: an answer of N words, written one token at a time (`FAKE_ENGINE_WRITE_MS` each) into the slot, so
//!   that the pool fills as a real answer fills it; it stops at the request's `max_tokens`, `max_completion_tokens` or `n_predict`,
//!   the smallest of them, with `finish_reason` `length`. `GET /slots` gives `n_prompt_tokens` only for a slot that has been used,
//!   as llama-server does.
//!
//! `FAKE_ENGINE_SAVE_MS` makes the save (`persist`, `save`) and the `restore` last that long; `FAKE_ENGINE_SAVE_FAILS=1` makes
//! `save` answer 500 `Unable to save slot`.
//!
//! Like ik_llama.cpp at start it creates `llama.log` in its working folder.
//!
//! Every request is appended to `FAKE_ENGINE_LOG` (if set) as a JSON line `{model, model_path, method, route, body, headers}`
//! (`model_path` is the `-m` it was started with). At start it appends `{model, pid, since}` to `<FAKE_ENGINE_LOG>.pids`
//! (`since` is `engine::loan::running_since`): a test knows which engines are alive without asking the system.

use serde_json::{json, Value};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Response, Server};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Like the real one, for the check of a downloaded engine: it starts and says its version.
    if args.iter().any(|a| a == "--version") {
        println!("version: 0 (fake-engine)");
        return;
    }
    let value = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let model = value("-m").unwrap_or_default();
    let port: u16 = value("--port").and_then(|p| p.parse().ok()).expect("--port");
    let name = std::path::Path::new(&model).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ms = |var: &str, def: u64| std::env::var(var).ok().and_then(|v| v.parse().ok()).unwrap_or(def);
    let start = Duration::from_millis(ms("FAKE_ENGINE_START_MS", 0));
    let loaded_file = std::env::var("FAKE_ENGINE_LOADED_FILE").ok().filter(|f| !f.is_empty()).map(std::path::PathBuf::from);
    let loaded = Arc::new(AtomicBool::new(false));
    let chunk = Duration::from_millis(ms("FAKE_ENGINE_CHUNK_MS", 30));
    let save = Duration::from_millis(ms("FAKE_ENGINE_SAVE_MS", 0));
    let write = Duration::from_millis(ms("FAKE_ENGINE_WRITE_MS", 0));
    let save_fails = std::env::var("FAKE_ENGINE_SAVE_FAILS").is_ok_and(|v| v == "1");
    let speeds = |var: &str, default: f64| -> Vec<f64> {
        std::env::var(var).ok().map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect::<Vec<f64>>()).filter(|l| !l.is_empty()).unwrap_or(vec![default])
    };
    let (decode_tok_s, prefill_tok_s) = (speeds("FAKE_ENGINE_DECODE_TOK_S", 10.0), speeds("FAKE_ENGINE_PREFILL_TOK_S", 1000.0));
    let answered = Arc::new(AtomicUsize::new(0));
    let exit_after: Option<usize> = std::env::var("FAKE_ENGINE_EXIT_AFTER").ok().and_then(|v| v.parse().ok());
    let log = std::env::var("FAKE_ENGINE_LOG").ok();
    let script: Option<Vec<Value>> = std::env::var("FAKE_ENGINE_SCRIPT")
        .ok()
        .map(|f| serde_json::from_str(&std::fs::read_to_string(&f).expect("script")).expect("script JSON"));
    let _ = std::fs::write("llama.log", "");
    if let Some(f) = &log {
        let pid = std::process::id();
        write_line(&format!("{f}.pids"), &json!({ "model": name, "pid": pid, "since": engine::loan::running_since(pid) }));
    }
    let strict = std::env::var("FAKE_ENGINE_STRICT").is_ok_and(|v| v == "1");
    let hybrid = std::env::var("FAKE_ENGINE_HYBRID").is_ok_and(|v| v == "1");
    let read_ms: f64 = std::env::var("FAKE_ENGINE_READ_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let key = std::env::var("FAKE_ENGINE_KEY").ok().filter(|k| !k.is_empty());
    let ctx: Option<u64> = std::env::var("FAKE_ENGINE_CTX").ok().and_then(|v| v.parse().ok());
    let memory_file = value("--cache-disk").map(|d| std::path::Path::new(&d).join("fake.json"));
    let slot_save_path = value("--slot-save-path").map(std::path::PathBuf::from);
    let on_disk: u64 = memory_file
        .as_ref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["token"].as_u64())
        .unwrap_or(0);
    // Like `-np N`: N slots, each with its own tokens and busy while a request is served in it.
    let parallel: usize = value("-np").and_then(|n| n.parse().ok()).filter(|&n| n > 0).unwrap_or(1);
    // Like `--kv-unified -c N`: the tokens of all the slots together are at most N.
    let pool: Option<usize> = args.iter().any(|a| a == "--kv-unified").then(|| value("-c").and_then(|n| n.parse().ok())).flatten();
    let slots: Arc<Vec<Mutex<Slot>>> = Arc::new(
        (0..parallel)
            .map(|i| Mutex::new(Slot { tokens: vec![0; if i == 0 { on_disk as usize } else { 0 }], saved: if i == 0 { on_disk as usize } else { 0 }, ..Slot::default() }))
            .collect(),
    );
    let busy: Arc<Vec<Mutex<()>>> = Arc::new((0..parallel).map(|_| Mutex::new(())).collect());
    let clock = Arc::new(AtomicU64::new(1));
    let active = Arc::new(AtomicUsize::new(0));
    let t0 = Instant::now();
    let server = Server::http(("127.0.0.1", port)).expect("port");

    for mut req in server.incoming_requests() {
        let (model, name, log, script) = (model.clone(), name.clone(), log.clone(), script.clone());
        let (slots, busy, clock, active) = (slots.clone(), busy.clone(), clock.clone(), active.clone());
        let (memory_file, slot_save_path, loaded_file, loaded) = (memory_file.clone(), slot_save_path.clone(), loaded_file.clone(), loaded.clone());
        let (answered, prefill_tok_s, decode_tok_s) = (answered.clone(), prefill_tok_s.clone(), decode_tok_s.clone());
        let key = key.clone();
        std::thread::spawn(move || {
            let path = req.url().split('?').next().unwrap_or("").to_string();
            let mut body = Vec::new();
            let _ = req.as_reader().read_to_end(&mut body);
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            if let Some(f) = &log {
                let headers: serde_json::Map<String, Value> =
                    req.headers().iter().map(|h| (h.field.as_str().as_str().to_ascii_lowercase(), json!(h.value.as_str()))).collect();
                let line = json!({ "model": name, "model_path": model, "method": req.method().as_str(), "route": req.url(), "body": v, "headers": headers });
                write_line(f, &line);
            }
            let json_h = Header::from_bytes("Content-Type", "application/json").unwrap();
            let authorized = key.as_ref().is_none_or(|k| {
                req.headers().iter().any(|h| h.field.equiv("Authorization") && h.value.as_str() == format!("Bearer {k}"))
            });
            if !authorized && path != "/health" {
                let _ = req.respond(Response::from_string(r#"{"error":{"message":"Invalid API key"}}"#).with_status_code(401).with_header(json_h));
                return;
            }
            match (req.method(), path.as_str()) {
                (Method::Get, "/health") => {
                    if loaded_file.as_ref().is_some_and(|f| f.exists()) {
                        loaded.store(true, Ordering::SeqCst);
                    }
                    let ready = t0.elapsed() >= start && (loaded_file.is_none() || loaded.load(Ordering::SeqCst));
                    let r = Response::from_string(if ready { r#"{"status":"ok"}"# } else { r#"{"status":"loading"}"# })
                        .with_status_code(if ready { 200 } else { 503 })
                        .with_header(json_h);
                    let _ = req.respond(r);
                }
                (Method::Get, "/props") => {
                    let mut props = json!({ "model_path": model });
                    if let Some(n) = ctx {
                        props["default_generation_settings"] = json!({ "n_ctx": n });
                    }
                    let _ = req.respond(Response::from_string(props.to_string()).with_header(json_h));
                }
                (Method::Get, "/v1/models") => {
                    let list = json!({ "object": "list", "data": [{ "id": name, "object": "model", "owned_by": "fake" }] });
                    let _ = req.respond(Response::from_string(list.to_string()).with_header(json_h));
                }
                (Method::Post, "/test/crash") => std::process::exit(3),
                (Method::Post, "/tokenize") => {
                    let tokens = tokenize(v["content"].as_str().unwrap_or(""));
                    let _ = req.respond(Response::from_string(json!({ "tokens": tokens }).to_string()).with_header(json_h));
                }
                (Method::Post, "/apply-template") => {
                    let r = match (v["messages"].as_array(), strict.then(|| strict_rejection(&v)).flatten()) {
                        (Some(_), Some(message)) => jinja_exception(message).with_header(json_h),
                        (Some(_), None) => Response::from_string(json!({ "prompt": render(&v, true) }).to_string()).with_header(json_h),
                        (None, _) => Response::from_string(r#"{"error":{"message":"messages is required"}}"#).with_status_code(400).with_header(json_h),
                    };
                    let _ = req.respond(r);
                }
                (Method::Post, "/completion" | "/v1/completions") => {
                    let tokens: Vec<u64> = match &v["prompt"] {
                        Value::Array(a) => a.iter().filter_map(Value::as_u64).collect(),
                        Value::String(t) => tokenize(t),
                        _ => Vec::new(),
                    };
                    let _busy_count = Active::enter(&active);
                    let id = pick_slot(&slots, v["id_slot"].as_i64(), &tokens, &clock);
                    let _working = Working::start(&slots[id]);
                    let reread = read_prompt(&mut slots[id].lock().unwrap(), &tokens, hybrid);
                    settle(&slots, pool, &log);
                    std::thread::sleep(Duration::from_secs_f64(reread as f64 * read_ms / 1000.0));
                    if slots[id].lock().unwrap().failed {
                        let _ = req.respond(exceeded().with_header(json_h));
                        return;
                    }
                    note_read(&log, "/completion", reread, tokens.len(), id, active.load(Ordering::SeqCst));
                    let r = json!({ "content": "", "tokens_evaluated": tokens.len(), "timings": { "prompt_n": reread, "prompt_ms": reread as f64 * read_ms, "cache_n": tokens.len() - reread.min(tokens.len()) } });
                    let _ = req.respond(Response::from_string(r.to_string()).with_header(json_h));
                }
                (Method::Post, "/detokenize") => {
                    let words = vec!["word"; v["tokens"].as_array().map_or(0, Vec::len)].join(" ");
                    let _ = req.respond(Response::from_string(json!({ "content": words }).to_string()).with_header(json_h));
                }
                (Method::Get, "/slots") => {
                    let list: Vec<Value> = slots
                        .iter()
                        .enumerate()
                        .map(|(id, s)| {
                            let s = s.lock().unwrap();
                            let mut slot = json!({ "id": id, "n_ctx": pool.unwrap_or(0), "is_processing": s.processing, "n_cache_tokens": s.tokens.len() });
                            if !s.tokens.is_empty() {
                                slot["n_prompt_tokens"] = s.tokens.len().into();
                            }
                            slot
                        })
                        .collect();
                    let _ = req.respond(Response::from_string(Value::Array(list).to_string()).with_header(json_h));
                }
                (Method::Post, p) if slot_of(p).is_some() && ["action=save", "action=restore", "action=erase"].iter().any(|a| req.url().contains(a)) => {
                    let Some(id) = slot_of(p).filter(|&i| i < slots.len()) else {
                        let _ = req.respond(Response::from_string(r#"{"error":{"message":"Invalid slot ID"}}"#).with_status_code(400).with_header(json_h));
                        return;
                    };
                    let action = ["save", "restore", "erase"].into_iter().find(|a| req.url().contains(&format!("action={a}"))).unwrap_or("save");
                    // Like the engine, a slot at work is not touched until it is done.
                    let _idle = busy[id].lock().unwrap();
                    // The slots of a conversation and the system prompt kept for the new ones are told apart in the log.
                    let kind = if v["filename"].as_str().is_some_and(|f| f.contains(".prefix-")) { " prefix" } else { "" };
                    if action == "erase" {
                        let mut m = slots[id].lock().unwrap();
                        let n = m.tokens.len();
                        *m = Slot { used: m.used, ..Slot::default() };
                        note_swap(&log, "erase", id, n);
                        let _ = req.respond(Response::from_string(json!({ "id_slot": id, "n_erased": n }).to_string()).with_header(json_h));
                        return;
                    }
                    let file = match (&slot_save_path, v["filename"].as_str()) {
                        (Some(d), Some(n)) => d.join(n),
                        _ => {
                            let _ = req.respond(Response::from_string(r#"{"error":{"message":"--slot-save-path or filename is missing"}}"#).with_status_code(400).with_header(json_h));
                            return;
                        }
                    };
                    std::thread::sleep(save);
                    if action == "save" && save_fails {
                        let _ = req.respond(Response::from_string(r#"{"error":{"code":500,"message":"Unable to save slot","type":"server_error"}}"#).with_status_code(500).with_header(json_h));
                        return;
                    }
                    let others: usize = slots.iter().enumerate().filter(|(i, _)| *i != id).map(|(_, s)| s.lock().unwrap().tokens.len()).sum();
                    let mut m = slots[id].lock().unwrap();
                    let r = if action == "save" {
                        let _ = std::fs::write(&file, json!({ "tokens": m.tokens }).to_string());
                        note_swap(&log, &format!("save{kind}"), id, m.tokens.len());
                        Some(json!({ "id_slot": id, "filename": v["filename"], "n_saved": m.tokens.len(), "n_written": m.tokens.len() * 10 }))
                    } else {
                        let tokens = std::fs::read_to_string(&file)
                            .ok()
                            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                            .and_then(|j| j["tokens"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<u64>>()));
                        // The engine clears the slot when a restore fails, and cannot tell a file that does not fit from one that is no good.
                        let wanted = tokens.as_ref().map_or(0, Vec::len);
                        match tokens.filter(|t| pool.is_none_or(|p| others + t.len() <= p)) {
                            Some(tokens) => {
                                let n = tokens.len();
                                *m = Slot { saved: n, tokens, used: m.used, ..Slot::default() };
                                note_swap(&log, &format!("restore{kind}"), id, n);
                                Some(json!({ "id_slot": id, "filename": v["filename"], "n_restored": n, "n_read": n * 10 }))
                            }
                            None => {
                                *m = Slot { used: m.used, ..Slot::default() };
                                note_swap(&log, &format!("restore{kind} refused"), id, wanted);
                                None
                            }
                        }
                    };
                    let _ = match r {
                        Some(r) => req.respond(Response::from_string(r.to_string()).with_header(json_h)),
                        None => req.respond(
                            Response::from_string(r#"{"error":{"code":400,"message":"Unable to restore slot: No available space in KV cache or invalid slot save file","type":"invalid_request_error"}}"#)
                                .with_status_code(400)
                                .with_header(json_h),
                        ),
                    };
                }
                (Method::Post, "/slots/0") => {
                    // A slow save: the file appears at the end, like on a busy disk.
                    std::thread::sleep(save);
                    let mut m = slots[0].lock().unwrap();
                    let n = m.tokens.len();
                    let written = n != m.saved;
                    if let (true, Some(f)) = (written, &memory_file) {
                        let _ = std::fs::create_dir_all(f.parent().unwrap());
                        let _ = std::fs::write(f, json!({ "token": n }).to_string());
                    }
                    m.saved = n;
                    let r = json!({ "id_slot": 0, "saved": written, "n_saved": if written { n } else { 0 }, "n_cache_tokens": n,
                                    "n_written": if written { n * 10 } else { 0 }, "timings": { "save_ms": 1.0 } });
                    let _ = req.respond(Response::from_string(r.to_string()).with_header(json_h));
                }
                (Method::Post, "/v1/chat/completions") => {
                    if let Some(message) = strict.then(|| strict_rejection(&v)).flatten() {
                        let _ = req.respond(jinja_exception(message).with_header(json_h));
                        return;
                    }
                    let prompt = tokenize(&render(&v, true));
                    if let Some(n_ctx) = ctx.filter(|n| prompt.len() as u64 > *n) {
                        let body = json!({ "error": { "code": 400, "message": "the request exceeds the available context size, try increasing it", "type": "exceed_context_size_error", "n_prompt_tokens": prompt.len(), "n_ctx": n_ctx } });
                        let _ = req.respond(Response::from_string(body.to_string()).with_status_code(400).with_header(json_h));
                        return;
                    }
                    let _busy_count = Active::enter(&active);
                    let id = pick_slot(&slots, v["id_slot"].as_i64(), &prompt, &clock);
                    let _busy = busy[id].lock().unwrap();
                    let _working = Working::start(&slots[id]);
                    let reread = read_prompt(&mut slots[id].lock().unwrap(), &prompt, hybrid);
                    settle(&slots, pool, &log);
                    std::thread::sleep(Duration::from_secs_f64(reread as f64 * read_ms / 1000.0));
                    if slots[id].lock().unwrap().failed {
                        let _ = req.respond(exceeded().with_header(json_h));
                        return;
                    }
                    note_read(&log, "/v1/chat/completions", reread, prompt.len(), id, active.load(Ordering::SeqCst));
                    let step = match &script {
                        None => json!({ "text": format!("I am the engine {name}") }),
                        Some(c) => {
                            // Two forms of step are outside the numbering: `{"summary": "...", "token": {...}}` answers
                            // the requests that offer no tools (the prompt of a picture);
                            // `{"if": "...", "text": "...", "token": {...}}` answers the requests in which that text appears
                            // (the request for the summary of a conversation, or the ones after it).
                            let (special, steps): (Vec<&Value>, Vec<&Value>) = c.iter().partition(|p| p["summary"].is_string() || p["if"].is_string());
                            let no_tools = v["tools"].as_array().is_none_or(|t| t.is_empty());
                            let messages = v["messages"].to_string();
                            let special = special.into_iter().find(|p| match (p["summary"].as_str(), p["if"].as_str()) {
                                (Some(_), _) => no_tools,
                                (_, Some(cond)) => messages.contains(cond) && p["unless"].as_str().is_none_or(|other| !messages.contains(other)),
                                _ => false,
                            });
                            match special {
                                Some(p) if p["summary"].is_string() => json!({ "text": p["summary"], "token": p["token"] }),
                                Some(p) => p.clone(),
                                None => {
                                    let done = v["messages"].as_array().map(|m| m.iter().filter(|x| x["role"] == "tool").count()).unwrap_or(0);
                                    step_after(&steps, done).cloned().unwrap_or_else(|| json!({ "text": "End of the script." }))
                                }
                            }
                        }
                    };
                    let mut step = step;
                    if let Some(n) = step["words"].as_u64() {
                        let limit = ["max_tokens", "max_completion_tokens", "n_predict"].iter().filter_map(|k| v[*k].as_u64()).min();
                        let cut = limit.is_some_and(|l| l < n);
                        step = json!({ "text": words(limit.map_or(n, |l| l.min(n)) as usize), "finish": if cut { "length" } else { "stop" }, "token": step["token"] });
                    }
                    let written = tokenize(&format!("{} {END}", step["text"].as_str().map_or_else(|| step["tool"].to_string(), str::to_string)));
                    for token in written {
                        slots[id].lock().unwrap().tokens.push(token);
                        settle(&slots, pool, &log);
                        if slots[id].lock().unwrap().failed {
                            break;
                        }
                        std::thread::sleep(write);
                    }
                    if slots[id].lock().unwrap().failed {
                        let _ = req.respond(exceeded().with_header(json_h));
                        return;
                    }
                    let usage = usage(&step);
                    let mut events = events(&step);
                    // Like llama-server: the counts after the last piece, in a block without choices.
                    events.push(json!({ "choices": [], "usage": usage, "timings": timings(&v, prefill_tok_s[0], decode_tok_s[0]) }));
                    if v.get("stream").and_then(Value::as_bool) == Some(true) {
                        // Chunked, like llama-server: the final empty chunk tells the client it's over.
                        let mut w = req.into_writer();
                        let _ = w.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n");
                        let mut send = |s: &str| w.write_all(format!("{:x}\r\n{s}\r\n", s.len()).as_bytes()).and_then(|_| w.flush()).is_ok();
                        for (i, ev) in events.iter().enumerate() {
                            if slots[id].lock().unwrap().failed {
                                send(r#"data: {"error":{"code":500,"message":"Context size has been exceeded.","type":"server_error"}}"#);
                                break;
                            }
                            if !send(&format!("data: {ev}\n\n")) {
                                // The client closed (the «Stop» button): like llama-server, generation stops.
                                if let Some(f) = &log {
                                    let line = json!({ "model": name, "method": "-", "route": "interrupted", "chunks": i, "after_ms": t0.elapsed().as_millis() as u64 });
                                    write_line(f, &line);
                                }
                                break;
                            }
                            std::thread::sleep(chunk);
                        }
                        send("data: [DONE]\n\n");
                        let _ = w.write_all(b"0\r\n\r\n").and_then(|_| w.flush());
                    } else {
                        let mut r = whole_reply(&step, usage);
                        let n = answered.fetch_add(1, Ordering::SeqCst);
                        if exit_after.is_some_and(|after| n + 1 > after) {
                            // as an engine that crashes: the connection drops a while before the process is over
                            drop(req);
                            std::thread::sleep(std::time::Duration::from_millis(300));
                            std::process::exit(3);
                        }
                        r["timings"] = timings(&v, prefill_tok_s[n % prefill_tok_s.len()], decode_tok_s[n % decode_tok_s.len()]);
                        let _ = req.respond(Response::from_string(r.to_string()).with_header(json_h));
                    }
                }
                _ => {
                    let _ = req.respond(Response::from_string(r#"{"error":"route"}"#).with_status_code(404));
                }
            }
        });
    }
}

/// What the strictest chat templates of real models refuse in a conversation, as llama-server reports it: a system message
/// that is not the first (Qwen 3.5 and 3.6), a conversation without a user message and a role they don't know (Qwen 3.5),
/// user and assistant turns that don't alternate once tool calls and results are left out (Mistral Nemo), a result with no
/// call before it and an assistant message that has both text and reasoning next to its calls (gpt-oss).
fn strict_rejection(request: &Value) -> Option<&'static str> {
    let messages = request["messages"].as_array()?;
    let role = |m: &Value| m["role"].as_str().unwrap_or_default().to_string();
    let has_calls = |m: &Value| m["tool_calls"].as_array().is_some_and(|c| !c.is_empty());
    if messages.iter().skip(1).any(|m| role(m) == "system") {
        return Some("System message must be at the beginning.");
    }
    if messages.iter().any(|m| !matches!(role(m).as_str(), "system" | "user" | "assistant" | "tool")) {
        return Some("Unexpected message role.");
    }
    if !messages.iter().any(|m| role(m) == "user") {
        return Some("No user query found in messages.");
    }
    let turns = messages.iter().filter(|m| role(m) != "system" && role(m) != "tool" && !has_calls(m));
    if turns.enumerate().any(|(i, m)| (role(m) == "user") != (i % 2 == 0)) {
        return Some("After the optional system message, conversation roles must alternate user/assistant/user/assistant/...");
    }
    let mut calls_before = false;
    for m in messages {
        match role(m).as_str() {
            "tool" if !calls_before => return Some("Message has tool role, but there was no previous assistant message with a tool call!"),
            "assistant" if has_calls(m) => {
                calls_before = true;
                if !text_of(&m["content"]).is_empty() && m["reasoning_content"].as_str().is_some_and(|r| !r.is_empty()) {
                    return Some("Cannot pass both content and thinking in an assistant message with tool calls!");
                }
            }
            _ => {}
        }
    }
    None
}

/// The reply of llama-server to a request whose template raised an exception.
fn jinja_exception(message: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = json!({ "error": { "code": 500, "message": format!("Error: Jinja Exception: {message}"), "type": "server_error" } });
    Response::from_string(body.to_string()).with_status_code(500)
}

/// The tokens in a slot, how many of them are in the on-disk memory file, and when it was last used (a tick of the engine's
/// clock); whether a request is being served in it and whether the engine ran out of pool while it was.
#[derive(Default)]
struct Slot {
    tokens: Vec<u64>,
    saved: usize,
    used: u64,
    processing: bool,
    failed: bool,
}

/// A request being served in a slot, for as long as it lives.
struct Working<'a>(&'a Mutex<Slot>);

impl<'a> Working<'a> {
    fn start(slot: &'a Mutex<Slot>) -> Self {
        let mut s = slot.lock().unwrap();
        s.processing = true;
        s.failed = false;
        Working(slot)
    }
}

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().processing = false;
    }
}

/// What llama-server does when the tokens of the slots pass the shared pool (`--kv-unified -c N`): it clears the first idle slot
/// by index that holds anything, one by one, and when none is left it answers every slot at work with an error and clears it.
fn settle(slots: &[Mutex<Slot>], pool: Option<usize>, log: &Option<String>) {
    let Some(pool) = pool else { return };
    while slots.iter().map(|s| s.lock().unwrap().tokens.len()).sum::<usize>() > pool {
        let idle = slots.iter().position(|s| {
            let s = s.lock().unwrap();
            !s.processing && !s.tokens.is_empty()
        });
        if let Some(i) = idle {
            let mut s = slots[i].lock().unwrap();
            note_swap(log, "purge", i, s.tokens.len());
            *s = Slot { used: s.used, ..Slot::default() };
            continue;
        }
        for (i, s) in slots.iter().enumerate() {
            let mut s = s.lock().unwrap();
            if s.processing {
                note_swap(log, "overflow", i, s.tokens.len());
                s.failed = true;
                s.tokens.clear();
            }
        }
        return;
    }
}

/// The error of a slot at work when the pool runs out.
fn exceeded() -> Response<std::io::Cursor<Vec<u8>>> {
    let body = json!({ "error": { "code": 500, "message": "Context size has been exceeded.", "type": "server_error" } });
    Response::from_string(body.to_string()).with_status_code(500)
}

/// What a slot did besides serving, for the tests: a line of `<FAKE_ENGINE_LOG>.swaps`.
fn note_swap(log: &Option<String>, route: &str, slot: usize, tokens: usize) {
    if let Some(f) = log {
        write_line(&format!("{f}.swaps"), &json!({ "route": route, "slot": slot, "tokens": tokens }));
    }
}

/// The slot a request is served in, as llama-server picks it: the one the request names (`id_slot`, wrapped around the
/// slots), otherwise the one that shares most of its tokens with the prompt if that is over a tenth of it, otherwise an empty
/// one or the least recently used.
fn pick_slot(slots: &[Mutex<Slot>], named: Option<i64>, prompt: &[u64], clock: &AtomicU64) -> usize {
    let shared = |i: usize| slots[i].lock().unwrap().tokens.iter().zip(prompt).take_while(|(a, b)| a == b).count();
    let id = match named.filter(|&i| i >= 0) {
        Some(i) => i as usize % slots.len(),
        None => (0..slots.len())
            .map(|i| (shared(i), i))
            .filter(|(n, _)| n * 10 > prompt.len())
            .max_by_key(|&(n, i)| (n, std::cmp::Reverse(i)))
            .map(|(_, i)| i)
            .unwrap_or_else(|| (0..slots.len()).min_by_key(|&i| { let s = slots[i].lock().unwrap(); (!s.tokens.is_empty(), s.used) }).unwrap_or(0)),
    };
    slots[id].lock().unwrap().used = clock.fetch_add(1, Ordering::SeqCst);
    id
}

/// The number of requests being served, for the tests that ask whether two were at once.
struct Active<'a>(&'a AtomicUsize);

impl<'a> Active<'a> {
    fn enter(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Active(count)
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The slot a `/slots/<id>` route names.
fn slot_of(path: &str) -> Option<usize> {
    path.strip_prefix("/slots/")?.parse().ok()
}

const END: &str = "<|end|>";

/// An answer of `n` words.
fn words(n: usize) -> String {
    (0..n).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ")
}

/// One token per word, its number a hash of the word (never 0).
fn tokenize(text: &str) -> Vec<u64> {
    text.split_whitespace().map(|w| w.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3)) | 1).collect()
}

/// The text of a message's content, whether it is a string or a list of parts.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(t) => t.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// The chat template of the fake engine: `<|role|> content <|end|>` for every message, the tools right after the system
/// message's text (where Qwen's template puts them) and, with `generation`, the opening of the answer.
fn render(request: &Value, generation: bool) -> String {
    let tools = request["tools"].as_array().filter(|t| !t.is_empty()).map(|t| Value::Array(t.clone()).to_string());
    let mut out = String::new();
    let mut tools_done = tools.is_none();
    for m in request["messages"].as_array().into_iter().flatten() {
        let role = m["role"].as_str().unwrap_or("user");
        let mut text = text_of(&m["content"]);
        if text.is_empty() && m["tool_calls"].is_array() {
            text = m["tool_calls"].to_string();
        }
        out.push_str(&format!("<|{role}|> {text}"));
        if role == "system" && !tools_done {
            out.push_str(&format!(" <|tools|> {}", tools.as_deref().unwrap_or("")));
            tools_done = true;
        }
        out.push_str(&format!(" {END} "));
    }
    if generation {
        out.push_str("<|assistant|>");
    }
    out
}

/// What the slot does with a new prompt: it keeps the start the two have in common and reads the rest (at least the last
/// token); a hybrid model that holds more than that start reads all of it. Returns the tokens read. The slot ends
/// holding the prompt.
fn read_prompt(slot: &mut Slot, prompt: &[u64], hybrid: bool) -> usize {
    let common = slot.tokens.iter().zip(prompt).take_while(|(a, b)| a == b).count();
    let kept = if hybrid && common < slot.tokens.len() { 0 } else { common.min(prompt.len().saturating_sub(1)) };
    let reread = prompt.len() - kept;
    slot.tokens = prompt.to_vec();
    reread
}

/// What a request read, for the tests: a line of `<FAKE_ENGINE_LOG>.reads`.
fn note_read(log: &Option<String>, route: &str, reread: usize, prompt: usize, slot: usize, concurrent: usize) {
    if let Some(f) = log {
        write_line(&format!("{f}.reads"), &json!({ "route": route, "reread": reread, "prompt_tokens": prompt, "slot": slot, "concurrent": concurrent }));
    }
}

/// A line in the log, written with a single call: requests arrive together (a conversation and the token
/// measurements) and lines written in pieces would get mixed up.
fn write_line(file: &str, line: &Value) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// The streaming events (OpenAI format) of a script step.
fn events(step: &Value) -> Vec<Value> {
    let delta = |d: Value, finish: Option<&str>| json!({ "choices": [{ "index": 0, "delta": d, "finish_reason": finish }] });
    let mut v: Vec<Value> = step["reasoning"].as_str().into_iter().flat_map(|r| r.split_inclusive(' ')).map(|p| delta(json!({ "reasoning_content": p }), None)).collect();
    let calls = calls(step);
    if !calls.is_empty() {
        v.extend(calls.iter().enumerate().map(|(i, call)| delta(json!({ "tool_calls": [{ "index": i, "id": call["id"], "type": "function", "function": call["function"] }] }), None)));
        v.push(delta(json!({}), Some("tool_calls")));
        return v;
    }
    let text = step["text"].as_str().unwrap_or("");
    v.extend(text.split_inclusive(' ').map(|p| delta(json!({ "content": p }), None)));
    v.push(delta(json!({}), Some(step["finish"].as_str().unwrap_or("stop"))));
    v
}

/// The tool calls of a step, in the shape of a reply: the step's own and the ones it adds with `also`.
fn calls(step: &Value) -> Vec<Value> {
    let also = step["also"].as_array().into_iter().flatten();
    std::iter::once(step).chain(also).filter_map(|c| c["tool"].as_str().map(|name| (name, &c["arguments"]))).enumerate()
        .map(|(i, (name, arguments))| json!({ "id": if i == 0 { "call_fake".to_string() } else { format!("call_fake_{}", i + 1) }, "type": "function", "function": { "name": name, "arguments": arguments.to_string() } }))
        .collect()
}

/// The step that answers when `done` tool results are in the conversation: a step is answered by as many results as it has calls.
fn step_after<'a>(steps: &[&'a Value], done: usize) -> Option<&'a Value> {
    let mut first = 0;
    steps.iter().copied().find(|step| {
        let found = first == done;
        first += calls(step).len().max(1);
        found
    })
}

/// The tokens of a request, as the step declares them (zero if it says nothing: a context that never fills up).
fn usage(step: &Value) -> Value {
    let t = &step["token"];
    let n = |key: &str| t[key].as_u64().unwrap_or(0);
    json!({ "prompt_tokens": n("prompt"), "completion_tokens": n("completion"), "total_tokens": n("prompt") + n("completion"),
            "prompt_tokens_details": { "cached_tokens": n("cache") },
            "completion_tokens_details": { "reasoning_tokens": n("reasoning") } })
}

/// The `timings` of a request (see the file header).
fn timings(request: &Value, prefill_tok_s: f64, decode_tok_s: f64) -> Value {
    let words: usize = request["messages"].as_array().map_or(0, |m| m.iter().map(|x| x["content"].as_str().map_or(0, |c| c.split_whitespace().count())).sum());
    json!({ "prompt_n": words, "prompt_per_second": prefill_tok_s, "predicted_n": request["max_tokens"].as_u64().unwrap_or(0), "predicted_per_second": decode_tok_s })
}

fn whole_reply(step: &Value, usage: Value) -> Value {
    let calls = calls(step);
    let mut message = match calls.is_empty() {
        false => json!({ "role": "assistant", "content": null, "tool_calls": calls }),
        true => json!({ "role": "assistant", "content": step["text"] }),
    };
    if step["reasoning"].is_string() {
        message["reasoning_content"] = step["reasoning"].clone();
    }
    let finish = if message["tool_calls"].is_array() { "tool_calls" } else { step["finish"].as_str().unwrap_or("stop") };
    json!({ "choices": [{ "index": 0, "message": message, "finish_reason": finish }], "usage": usage })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calls() -> Value {
        json!([{ "id": "call_1", "type": "function", "function": { "name": "read", "arguments": "{}" } }])
    }

    #[test]
    fn a_step_with_several_calls_is_answered_by_all_their_results() {
        let steps = [
            json!({ "tool": "image_generate", "arguments": { "name": "a" }, "also": [{ "tool": "image_generate", "arguments": { "name": "b" } }, { "tool": "image_generate", "arguments": { "name": "c" } }] }),
            json!({ "text": "Done." }),
        ];
        let refs: Vec<&Value> = steps.iter().collect();
        assert_eq!(step_after(&refs, 0), Some(&steps[0]));
        assert_eq!(step_after(&refs, 3), Some(&steps[1]));
        let sent = events(&steps[0]);
        let ids: Vec<&str> = sent.iter().filter_map(|e| e["choices"][0]["delta"]["tool_calls"][0]["id"].as_str()).collect();
        assert_eq!(ids, ["call_fake", "call_fake_2", "call_fake_3"]);
        assert_eq!(whole_reply(&steps[0], json!({}))["choices"][0]["message"]["tool_calls"].as_array().map(Vec::len), Some(3));
    }

    #[test]
    fn a_conversation_with_tools_passes() {
        let request = json!({ "messages": [
            { "role": "system", "content": "Rules." },
            { "role": "user", "content": "Read it." },
            { "role": "assistant", "content": "", "tool_calls": calls(), "reasoning_content": "I will read it." },
            { "role": "tool", "tool_call_id": "call_1", "content": "text" },
            { "role": "assistant", "content": "Done." },
            { "role": "user", "content": "And then?" },
        ] });
        assert_eq!(strict_rejection(&request), None);
    }

    #[test]
    fn what_the_strictest_templates_refuse_is_refused() {
        let user = json!({ "role": "user", "content": "Hi." });
        let system = json!({ "role": "system", "content": "Rules." });
        let assistant = json!({ "role": "assistant", "content": "Hello." });
        let result = json!({ "role": "tool", "tool_call_id": "call_1", "content": "text" });
        let developer = json!({ "role": "developer", "content": "x" });
        let mixed = json!({ "role": "assistant", "content": "Reading.", "reasoning_content": "Thinking.", "tool_calls": calls() });
        let cases = [
            (vec![&system, &system, &user], "System message must be at the beginning."),
            (vec![&system, &user, &system], "System message must be at the beginning."),
            (vec![&system], "No user query found in messages."),
            (vec![&developer, &user], "Unexpected message role."),
            (vec![&system, &user, &user], "After the optional system message, conversation roles must alternate user/assistant/user/assistant/..."),
            (vec![&system, &assistant, &user], "After the optional system message, conversation roles must alternate user/assistant/user/assistant/..."),
            (vec![&user, &result], "Message has tool role, but there was no previous assistant message with a tool call!"),
            (vec![&user, &mixed, &result], "Cannot pass both content and thinking in an assistant message with tool calls!"),
        ];
        for (messages, said) in cases {
            assert_eq!(strict_rejection(&json!({ "messages": messages })), Some(said));
        }
    }
}

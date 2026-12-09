//! The hub against a fake agent server: what Claude is told, when, once, and to whom.

use mango_mcp::agent::Rule;
use mango_mcp::events::{Event, REMINDER};
use mango_mcp::hub::{Delivery, Found, Hub, Route};
use mango_mcp::registry::{Companion, Owner, Registry};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Response, Server};

#[derive(Default)]
struct World {
    messages: BTreeMap<String, Vec<Value>>,
    busy: Vec<String>,
    permissions: Vec<Value>,
    posts: Vec<(String, Value)>,
    state: Value,
    models: Value,
    sessions: u32,
    /// Routes that answer 500 the next so many times.
    failing: BTreeMap<String, u32>,
    /// Routes that answer 200 with something that is not JSON.
    garbage: Vec<String>,
}

struct Fake {
    world: Arc<Mutex<World>>,
    hub: Hub,
    folder: std::path::PathBuf,
    data: tempfile::TempDir,
    _work: tempfile::TempDir,
}

/// A session of Claude Code that is running.
fn running(client: &str) -> Owner {
    Owner { client: client.into(), pid: std::process::id(), started: engine::loan::running_since(std::process::id()).unwrap() }
}

/// One that is not: the number belongs to no process.
fn gone(client: &str) -> Owner {
    Owner { client: client.into(), pid: 4_000_000_000, started: 1 }
}

fn ling() -> Value {
    json!({ "key": "ling", "label": "Ling 3.0", "present": true, "verdict": { "fits": true, "where": { "context": 65536 } }, "choices": { "harness": "mango-harness-2" } })
}

fn start() -> Fake {
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
    let world = Arc::new(Mutex::new(World {
        state: json!({
            "default_model": "ling", "server_model": null,
            "model": { "phase": "ready", "model": "ling", "label": "Ling", "where": { "placement": "gpu", "context": 32768 } }
        }),
        models: json!({ "models": [ling()] }),
        ..World::default()
    }));
    let shared = world.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let path = request.url().split('?').next().unwrap().to_string();
            let method = request.method().clone();
            let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let mut world = shared.lock().unwrap();
            let header = Header::from_bytes("Content-Type", "application/json").unwrap();
            if let Some(left) = world.failing.get_mut(&path).filter(|left| **left > 0) {
                *left -= 1;
                let _ = request.respond(Response::from_string(json!({ "error": "the agent is unwell" }).to_string()).with_status_code(500).with_header(header));
                continue;
            }
            if world.garbage.contains(&path) {
                let _ = request.respond(Response::from_string("<html>not json</html>").with_header(header));
                continue;
            }
            let answer = match (&method, path.as_str()) {
                (Method::Get, "/global/health") => json!({ "healthy": true }),
                (Method::Get, "/session/status") => Value::Object(world.busy.iter().map(|s| (s.clone(), json!({ "type": "busy" }))).collect()),
                (Method::Get, "/permission") => json!(world.permissions),
                (Method::Get, "/mango/state") => world.state.clone(),
                (Method::Get, "/mango/models") => world.models.clone(),
                (Method::Get, "/mango/harness") => json!({ "default": "mango-harness-1", "harnesses": [{ "id": "mango-harness-1", "name": "Mango Harness 1" }, { "id": "mango-harness-2", "name": "Mango Harness 2" }] }),
                (Method::Get, p) if p.ends_with("/message") => json!(world.messages.get(p.split('/').nth(2).unwrap()).cloned().unwrap_or_default()),
                (Method::Get, p) if p.ends_with("/todo") => json!([{ "content": "write the page", "status": "in_progress" }]),
                (Method::Post, "/session") => {
                    world.posts.push((path.clone(), body));
                    world.sessions += 1;
                    json!({ "id": format!("ses_{}", world.sessions) })
                }
                _ => {
                    if path.starts_with("/permission/") {
                        world.permissions.clear();
                    }
                    world.posts.push((path.clone(), body));
                    json!(true)
                }
            };
            let _ = request.respond(Response::from_string(answer.to_string()).with_header(header));
        }
    });
    let data = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join("service.json"), json!({ "version": 1, "pid": std::process::id(), "agent": base }).to_string()).unwrap();
    let work = tempfile::tempdir().unwrap();
    Fake { world, hub: Hub::new(data.path().to_path_buf(), running("claude-a")), folder: work.path().to_path_buf(), data, _work: work }
}

fn user(id: &str, text: &str, synthetic: bool) -> Value {
    json!({ "info": { "id": id, "role": "user" }, "parts": [{ "type": "text", "text": text, "synthetic": synthetic }] })
}

fn assistant(id: &str, text: &str) -> Value {
    json!({ "info": { "id": id, "role": "assistant", "time": { "completed": 1 } }, "parts": [{ "type": "text", "text": text }] })
}

fn call(part: &str, message: &str) -> Value {
    json!({ "info": { "id": format!("m_{part}"), "role": "assistant", "time": { "completed": 1 } },
            "parts": [{ "id": part, "type": "tool", "tool": "ask_manager", "state": { "status": "completed", "input": { "message": message } } }] })
}

fn texts(found: &Found) -> Vec<String> {
    found.deliveries.iter().map(Delivery::text).collect()
}

impl Fake {
    fn open(&self, name: &str) {
        self.hub.open(name, self.folder.to_str().unwrap(), None, &[]).unwrap();
    }
    fn set(&self, messages: Vec<Value>) {
        self.set_for("ses_1", messages);
    }
    fn set_for(&self, session: &str, messages: Vec<Value>) {
        self.world.lock().unwrap().messages.insert(session.into(), messages);
    }
    fn posts(&self, route: &str) -> Vec<Value> {
        self.world.lock().unwrap().posts.iter().filter(|(p, _)| p == route).map(|(_, b)| b.clone()).collect()
    }
    fn fail(&self, route: &str, times: u32) {
        self.world.lock().unwrap().failing.insert(route.into(), times);
    }
    /// Another session of Claude Code on the same data folder.
    fn other(&self, owner: Owner) -> Hub {
        Hub::new(self.data.path().to_path_buf(), owner)
    }
    fn take(&self) -> Found {
        self.hub.collect(&[], None, Route::Take).unwrap()
    }
}

#[test]
fn a_companion_is_opened_and_asked() {
    let fake = start();
    fake.open("web");
    assert_eq!(fake.posts("/session"), vec![json!({ "title": "web" })]);
    let again = fake.hub.open("web", fake.folder.to_str().unwrap(), None, &[]).unwrap_err().to_string();
    assert!(again.contains("already open"), "{again}");
    assert!(fake.hub.open("x", "relative", None, &[]).unwrap_err().to_string().contains("full path"));

    assert!(fake.hub.ask("web", "build the page").unwrap().contains("was idle"));
    fake.world.lock().unwrap().busy.push("ses_1".into());
    assert!(fake.hub.ask("web", "and a footer").unwrap().contains("is working"));
    let sent = fake.posts("/session/ses_1/prompt_async");
    assert_eq!(sent[0], json!({ "agent": "companion", "parts": [{ "type": "text", "text": "build the page" }] }));
    assert_eq!(sent[1]["parts"][0]["text"], "and a footer");
    assert!(fake.hub.ask("web", "  ").is_err());
    assert!(fake.hub.ask("nobody", "hi").unwrap_err().to_string().contains("no companion called nobody"));
}

#[test]
fn the_permissions_of_the_session_are_what_claude_decided() {
    let fake = start();
    let folder = fake.folder.to_str().unwrap();
    let ask_bash = Rule { permission: "bash".into(), pattern: "*".into(), action: "ask".into() };
    let deny_images = Rule { permission: "image".into(), pattern: "*".into(), action: "deny".into() };
    fake.hub.open("a", folder, None, &[ask_bash, deny_images]).unwrap();
    assert_eq!(
        fake.posts("/session"),
        vec![json!({ "title": "a", "permission": [{ "permission": "bash", "pattern": "*", "action": "ask" }, { "permission": "image", "pattern": "*", "action": "deny" }] })]
    );
    let sloppy = Rule { permission: "bash".into(), pattern: "*".into(), action: "sometimes".into() };
    assert!(fake.hub.open("b", folder, None, &[sloppy]).unwrap_err().to_string().contains("allow, deny or ask"));
    let empty = Rule { permission: "".into(), pattern: "*".into(), action: "ask".into() };
    assert!(fake.hub.open("b", folder, None, &[empty]).unwrap_err().to_string().contains("what it is about"));
    assert_eq!(fake.posts("/session").len(), 1, "a rule that is wrong opens nothing");
}

#[test]
fn the_harness_asked_for_is_the_one_in_force() {
    let fake = start();
    let folder = fake.folder.to_str().unwrap();
    let wrong = fake.hub.open("a", folder, Some("mango-harness-1"), &[]).unwrap_err().to_string();
    assert!(wrong.contains("mango-harness-2, not mango-harness-1"), "{wrong}");
    fake.hub.open("a", folder, Some("mango-harness-2"), &[]).unwrap();
}

#[test]
fn a_report_is_delivered_once_by_each_way() {
    let fake = start();
    fake.open("web");
    fake.set(vec![user("u1", "go", false), call("p1", "page done, tests pass")]);

    let pushed = fake.hub.collect(&[], None, Route::Push).unwrap().deliveries;
    assert_eq!(pushed.len(), 1);
    assert_eq!(pushed[0].event, Event::Report { id: "p1".into(), text: "page done, tests pass".into() });
    assert!(fake.hub.collect(&[], None, Route::Push).unwrap().deliveries.is_empty());

    // a channel may not have reached Claude: what was only pushed is given again by the way that always works, and says so
    let taken = fake.hub.collect(&["web".into()], None, Route::Take).unwrap();
    assert_eq!(texts(&taken), ["[web] (a channel message with this text may have reached you already)\npage done, tests pass"]);
    assert!(fake.take().deliveries.is_empty());
    assert!(fake.hub.collect(&[], None, Route::Peek).unwrap().deliveries.is_empty());

    fake.set(vec![user("u1", "go", false), call("p1", "page done, tests pass"), call("p2", "footer done")]);
    assert_eq!(texts(&fake.take()), ["[web]\nfooter done"]);
    assert!(fake.hub.collect(&[], None, Route::Push).unwrap().deliveries.is_empty(), "taken is not pushed afterwards");
}

#[test]
fn a_channel_message_and_a_wait_at_the_same_moment_give_it_once_each_at_most() {
    let fake = start();
    fake.open("web");
    fake.set(vec![user("u1", "go", false), call("p1", "done")]);
    let results: Vec<(Route, Found)> = std::thread::scope(|scope| {
        let hub = &fake.hub;
        let handles: Vec<_> = (0..8)
            .map(|n| {
                let route = if n % 2 == 0 { Route::Push } else { Route::Take };
                scope.spawn(move || (route, hub.collect(&[], None, route).unwrap()))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let by = |wanted: Route| results.iter().filter(|(route, _)| *route == wanted).flat_map(|(_, found)| found.deliveries.iter()).collect::<Vec<_>>();
    let (pushed, taken) = (by(Route::Push), by(Route::Take));
    assert!(pushed.len() <= 1 && taken.len() <= 1 && pushed.len() + taken.len() >= 1, "pushed {} times, taken {} times", pushed.len(), taken.len());
    if let (1, [taken]) = (pushed.len(), taken.as_slice()) {
        assert!(taken.already_pushed, "a message given twice says so the second time");
    }
    assert!(fake.take().deliveries.is_empty());
}

#[test]
fn a_permission_waits_for_claude_and_is_answered() {
    let fake = start();
    fake.open("web");
    fake.set(vec![user("u1", "go", false)]);
    fake.world.lock().unwrap().busy.push("ses_1".into());
    fake.world.lock().unwrap().permissions = vec![json!({ "id": "per_1", "sessionID": "ses_1", "permission": "bash", "patterns": ["npm test"], "metadata": {} }), json!({ "id": "per_9", "sessionID": "ses_other", "permission": "edit", "patterns": [] })];

    let found = fake.take();
    assert_eq!(found.deliveries.len(), 1);
    assert!(found.deliveries[0].text().contains("asks permission for bash on npm test"), "{}", found.deliveries[0].text());
    let status = fake.hub.status(Some("web")).unwrap();
    assert_eq!(status["state"], "waiting_for_permission");
    assert_eq!(status["waiting_for_you"][0]["id"], "per_1");
    assert_eq!(status["todos"][0], json!({ "status": "in_progress", "task": "write the page" }));

    assert!(fake.hub.answer("web", "per_1", "maybe").unwrap_err().to_string().contains("once, always or reject"));
    assert!(fake.hub.answer("web", "per_7", "once").unwrap_err().to_string().contains("waits for nothing"));
    fake.hub.answer("web", "per_1", "reject: use the src folder").unwrap();
    assert_eq!(fake.posts("/permission/per_1/reply"), vec![json!({ "reply": "reject", "message": "use the src folder" })]);
    assert_eq!(fake.hub.status(Some("web")).unwrap()["state"], "working");
}

#[test]
fn a_silent_turn_gets_one_reminder_then_is_told() {
    let fake = start();
    fake.open("web");
    fake.set(vec![user("u1", "go", false), assistant("a1", "I think it is done")]);

    // a look sends nothing
    assert!(fake.hub.collect(&[], None, Route::Peek).unwrap().deliveries.is_empty());
    assert!(fake.posts("/session/ses_1/prompt_async").is_empty());

    assert!(fake.take().deliveries.is_empty());
    assert!(fake.take().deliveries.is_empty());
    let reminders = fake.posts("/session/ses_1/prompt_async");
    assert_eq!(reminders, vec![json!({ "agent": "companion", "parts": [{ "type": "text", "text": REMINDER, "synthetic": true }] })]);

    fake.set(vec![user("u1", "go", false), assistant("a1", "I think it is done"), user("u2", REMINDER, true), assistant("a2", "still thinking")]);
    assert_eq!(texts(&fake.take()), ["[web]\n(automatic: its turn ended without a message to you)\nstill thinking"]);
    assert!(fake.take().deliveries.is_empty());
    assert_eq!(fake.posts("/session/ses_1/prompt_async").len(), 1);

    // a companion that is working is not reminded
    fake.set(vec![user("u3", "more", false), assistant("a3", "on it")]);
    fake.world.lock().unwrap().busy.push("ses_1".into());
    assert!(fake.take().deliveries.is_empty());
    assert_eq!(fake.posts("/session/ses_1/prompt_async").len(), 1);
}

#[test]
fn a_reminder_that_could_not_be_sent_is_sent_again() {
    let fake = start();
    fake.open("web");
    fake.set(vec![user("u1", "go", false), assistant("a1", "I think it is done")]);
    fake.fail("/session/ses_1/prompt_async", 1);

    let failed = fake.take();
    assert!(failed.deliveries.is_empty());
    assert!(failed.problems[0].starts_with("web: the reminder could not be sent"), "{:?}", failed.problems);
    assert!(fake.posts("/session/ses_1/prompt_async").is_empty());

    let again = fake.take();
    assert!(again.problems.is_empty(), "{:?}", again.problems);
    assert_eq!(fake.posts("/session/ses_1/prompt_async").len(), 1, "sent now, and once");
    assert!(fake.take().deliveries.is_empty());
    assert_eq!(fake.posts("/session/ses_1/prompt_async").len(), 1);
}

#[test]
fn nobody_is_reminded_just_after_claude_wrote() {
    let fake = start();
    fake.open("web");
    // the turn before ended without a message; Claude writes before the reminder went out: the agent has not yet recorded the new message
    fake.set(vec![user("u1", "go", false), assistant("a1", "I think it is done")]);
    fake.hub.ask("web", "one more thing").unwrap();
    assert!(fake.take().deliveries.is_empty());
    assert!(fake.take().deliveries.is_empty());
    assert_eq!(fake.posts("/session/ses_1/prompt_async").len(), 1, "only Claude's own message");

    // and the message is there but its answer is not begun: the turn has not ended
    fake.set(vec![user("u1", "go", false), assistant("a1", "I think it is done"), user("u2", "one more thing", false)]);
    assert!(fake.take().deliveries.is_empty());
    assert_eq!(fake.posts("/session/ses_1/prompt_async").len(), 1);
}

#[test]
fn a_problem_with_one_companion_does_not_hide_what_another_says() {
    let fake = start();
    fake.open("a");
    fake.open("b");
    fake.set_for("ses_1", vec![user("u1", "go", false), call("p1", "a is done")]);
    fake.set_for("ses_2", vec![user("u1", "go", false), call("p1", "b is done")]);
    fake.fail("/session/ses_1/message", 1);
    let found = fake.take();
    assert_eq!(texts(&found), ["[b]\nb is done"]);
    assert_eq!(found.problems.len(), 1);
    assert!(found.problems[0].starts_with("a: "), "{:?}", found.problems);
    assert_eq!(texts(&fake.take()), ["[a]\na is done"]);
}

#[test]
fn a_long_session_is_read_whole() {
    let fake = start();
    fake.open("web");
    let long = "x".repeat(11 * 1024 * 1024);
    fake.set(vec![user("u1", "go", false), assistant("a1", &long), call("p1", "done after a very long job")]);
    assert_eq!(texts(&fake.take()), ["[web]
done after a very long job"]);
}

#[test]
fn the_state_of_a_companion_that_could_not_be_read_is_not_idle() {
    let fake = start();
    fake.open("a");
    assert_eq!(fake.hub.list().unwrap()[0]["state"], "idle");
    fake.fail("/session/status", 1);
    let state = fake.hub.list().unwrap()[0]["state"].as_str().unwrap().to_string();
    assert!(state.starts_with("unknown: ") && state.contains("the agent is unwell"), "{state}");
}

#[test]
fn an_answer_that_is_not_json_is_an_error_not_nothing() {
    let fake = start();
    fake.open("a");
    fake.world.lock().unwrap().garbage.push("/permission".into());
    let found = fake.take();
    assert!(found.problems[0].contains("not JSON"), "{:?}", found.problems);
    assert!(fake.hub.answer("a", "per_1", "once").unwrap_err().to_string().contains("not JSON"));
}

#[test]
fn the_model_is_the_one_chosen_and_the_one_running_is_told_apart() {
    let fake = start();
    let config = fake.hub.config().unwrap();
    assert_eq!(config["companion_model"], json!({ "kind": "local", "id": "ling", "label": "Ling 3.0", "context_tokens": 65536, "ready": true }));
    assert_eq!(config["running_now"], json!({ "phase": "ready", "model": "ling", "label": "Ling", "context_tokens": 32768 }));
    assert_eq!(config["working_together"]["count"], "unknown");
    assert_eq!(config["harness_in_force"], "mango-harness-2");
    assert_eq!(config["harnesses"].as_array().unwrap().len(), 2);
    assert_eq!(config["open_companions"], 0);
    let wait = &config["wait_command"];
    assert!(wait["program"].as_str().unwrap().ends_with(".exe"), "{wait}");
    assert_eq!(wait["arguments"], json!(["wait", "--client", "claude-a"]));
    let program = wait["program"].as_str().unwrap();
    assert_eq!(wait["example_powershell"], format!("& \"{program}\" wait --client claude-a <name>"));
    assert_eq!(wait["example_bash"], format!("\"{}\" wait --client claude-a <name>", program.replace('\\', "/")));

    // the user chose another model than the one running now: what is told about the companions' model is the chosen one's
    let chosen = json!({ "key": "other", "label": "Other 9B", "present": false, "verdict": { "fits": false, "where": null }, "choices": { "harness": null } });
    fake.world.lock().unwrap().models = json!({ "models": [ling(), chosen] });
    fake.world.lock().unwrap().state["default_model"] = json!("other");
    let config = fake.hub.config().unwrap();
    assert_eq!(config["companion_model"], json!({ "kind": "local", "id": "other", "label": "Other 9B", "context_tokens": null, "ready": false }));
    assert_eq!(config["running_now"]["model"], "ling");
    assert_eq!(config["harness_in_force"], "mango-harness-1");
}

#[test]
fn a_model_that_is_missing_is_an_error_that_says_so() {
    let fake = start();
    fake.world.lock().unwrap().state["default_model"] = json!("gone");
    let error = fake.hub.config().unwrap_err().to_string();
    assert!(error.contains("lists no model gone"), "{error}");
    let error = fake.hub.open("a", fake.folder.to_str().unwrap(), None, &[]).unwrap_err().to_string();
    assert!(error.contains("lists no model gone"), "{error}");
    fake.world.lock().unwrap().state["default_model"] = Value::Null;
    assert!(fake.hub.config().unwrap_err().to_string().contains("no model is chosen"));
}

#[test]
fn a_server_model_is_read_from_the_servers_and_is_not_said_to_be_ready() {
    let fake = start();
    fake.world.lock().unwrap().state = json!({ "default_model": "ling", "server_model": "server-1/big", "server_label": "Cloud", "model": { "phase": "none" } });
    let error = fake.hub.config().unwrap_err().to_string();
    assert!(error.contains("servers.json"), "{error}");
    std::fs::write(fake.hub.data().join("servers.json"), json!({ "list": [{ "id": "server-1", "models": [{ "id": "big", "ctx": 131072 }] }] }).to_string()).unwrap();
    let config = fake.hub.config().unwrap();
    assert_eq!(config["companion_model"], json!({ "kind": "server", "id": "server-1/big", "label": "Cloud", "context_tokens": 131072, "ready": null }));
    assert_eq!(config["working_together"]["count"], "unknown");
    assert_eq!(config["harness_in_force"], "mango-harness-1");
    fake.world.lock().unwrap().state["server_model"] = json!("server-1/small");
    assert!(fake.hub.config().unwrap_err().to_string().contains("does not list server-1/small"));
}

#[test]
fn a_companion_is_stopped_and_its_name_is_free_again() {
    let fake = start();
    fake.open("web");
    assert!(fake.hub.stop("web").unwrap().contains("stopped."));
    assert_eq!(fake.posts("/session/ses_1/abort").len(), 1);
    assert!(fake.hub.list().unwrap().as_array().unwrap().is_empty());
    fake.open("web");
}

#[test]
fn stopping_gives_first_what_was_not_read_and_reminds_nobody() {
    let fake = start();
    fake.open("web");
    fake.set(vec![user("u1", "go", false), call("p1", "all done, one file changed")]);
    let stopped = fake.hub.stop("web").unwrap();
    assert!(stopped.contains("web stopped") && stopped.contains("Its last message, which you had not read:\n[web]\nall done, one file changed"), "{stopped}");
    assert!(fake.hub.list().unwrap().as_array().unwrap().is_empty());

    fake.open("quiet");
    fake.set_for("ses_2", vec![user("u1", "go", false), assistant("a1", "I think it is done")]);
    let stopped = fake.hub.stop("quiet").unwrap();
    assert!(!stopped.contains("not read"), "{stopped}");
    assert!(fake.posts("/session/ses_2/prompt_async").is_empty(), "a companion that is stopped is not reminded");
}

#[test]
fn a_record_that_is_damaged_is_told_and_can_be_stopped() {
    let fake = start();
    fake.open("a");
    fake.open("b");
    std::fs::write(fake.data.path().join("companions").join("b").join("companion.json"), "{ \"name\": ").unwrap();
    let error = fake.hub.list().unwrap_err().to_string();
    assert!(error.contains("is damaged") && error.contains("mango_stop b"), "{error}");
    assert!(fake.hub.ask("b", "hi").unwrap_err().to_string().contains("is damaged"));
    assert!(fake.hub.stop("b").unwrap().contains("damaged and is removed"));
    assert_eq!(fake.hub.list().unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn two_sessions_of_claude_code_do_not_see_or_take_each_others_companions() {
    let fake = start();
    let second = fake.other(running("claude-b"));
    fake.open("a");
    second.open("b", fake.folder.to_str().unwrap(), None, &[]).unwrap();
    fake.set_for("ses_1", vec![user("u1", "go", false), call("p1", "a is done")]);
    fake.set_for("ses_2", vec![user("u1", "go", false), call("p1", "b is done")]);

    assert_eq!(fake.hub.list().unwrap().as_array().unwrap().iter().map(|c| c["name"].clone()).collect::<Vec<_>>(), [json!("a")]);
    assert_eq!(second.list().unwrap().as_array().unwrap().iter().map(|c| c["name"].clone()).collect::<Vec<_>>(), [json!("b")]);

    // what each is told is its own, by every way, with or without names
    assert_eq!(texts(&second.collect(&[], None, Route::Take).unwrap()), ["[b]\nb is done"]);
    assert!(second.collect(&["a".into()], None, Route::Take).unwrap().deliveries.is_empty());
    assert!(second.collect(&["a".into()], None, Route::Push).unwrap().deliveries.is_empty());
    assert_eq!(texts(&fake.take()), ["[a]\na is done"]);

    // and neither can write to, read, answer or stop the other's
    for error in [
        second.ask("a", "hi").unwrap_err(),
        second.stop("a").unwrap_err(),
        second.status(Some("a")).unwrap_err(),
        second.answer("a", "per_1", "once").unwrap_err(),
    ] {
        assert!(error.to_string().contains("another session of Claude Code"), "{error}");
    }
    assert!(second.open("a", fake.folder.to_str().unwrap(), None, &[]).unwrap_err().to_string().contains("another session of Claude Code"));
    assert_eq!(fake.hub.status(None).unwrap().as_array().unwrap().len(), 1);
    assert_eq!(fake.posts("/session/ses_1/abort").len(), 0);
}

#[test]
fn a_session_of_claude_code_that_starts_again_takes_up_the_companions_of_one_that_is_gone() {
    let fake = start();
    let before = fake.other(gone("claude-old"));
    before.open("web", fake.folder.to_str().unwrap(), None, &[]).unwrap();
    before.open("api", fake.folder.to_str().unwrap(), None, &[]).unwrap();
    fake.set_for("ses_1", vec![user("u1", "go", false), call("p1", "web: page done")]);
    fake.set_for("ses_2", vec![user("u1", "go", false), call("p1", "api: ready")]);
    // the first report went out by the channel before Claude Code was closed; the second never did
    assert_eq!(texts(&before.collect(&["web".into()], None, Route::Push).unwrap()), ["[web]\nweb: page done"]);

    // another session that is running does not take them: they are not its own
    assert!(fake.hub.companions().unwrap().is_empty());
    // the one that starts again does
    let mut taken = fake.hub.adopt().unwrap();
    taken.sort();
    assert_eq!(taken, ["api", "web"]);
    assert!(fake.hub.adopt().unwrap().is_empty());
    assert_eq!(fake.hub.companions().unwrap().len(), 2);

    // nothing already given is given as new, and nothing not given is lost
    assert_eq!(texts(&fake.hub.collect(&[], None, Route::Push).unwrap()), ["[api]
api: ready"]);
    let note = "a channel message with this text may have reached you already";
    assert_eq!(texts(&fake.take()), [format!("[api] ({note})
api: ready"), format!("[web] ({note})
web: page done")]);
    assert!(fake.take().deliveries.is_empty());
    assert!(fake.hub.collect(&[], None, Route::Push).unwrap().deliveries.is_empty());
}

#[test]
fn a_session_that_is_alive_keeps_its_companions_when_another_starts() {
    let fake = start();
    let first = fake.other(running("claude-first"));
    first.open("web", fake.folder.to_str().unwrap(), None, &[]).unwrap();
    assert!(fake.hub.adopt().unwrap().is_empty());
    assert_eq!(first.companions().unwrap().len(), 1);
    // the same number, started at another moment, is a process that has taken the number: the owner is gone
    let registry = Registry::new(fake.data.path());
    let mut record: Companion = registry.get("web").unwrap();
    record.owner.started += 1;
    std::fs::write(fake.data.path().join("companions").join("web").join("companion.json"), serde_json::to_string(&record).unwrap()).unwrap();
    assert_eq!(fake.hub.adopt().unwrap(), ["web"]);
}

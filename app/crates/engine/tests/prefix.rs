//! The system prompt of a new conversation, read once and kept on disk (`engine::prefix`), with the fake engine: what each
//! conversation makes the engine read, in the tokens of the fake engine (one per word). The engine has one slot here; the
//! conversations at once are in `slots.rs`.

use serde_json::json;
use std::time::{Duration, SystemTime};

#[allow(dead_code)] // each test file uses a part of it
mod support;
#[allow(dead_code)] // each test file uses a part of it
mod conversations;
use conversations::{chat, fixture, words, Engine, STABLE_WORDS};
use support::{code_of, post};

/// The first conversation reads the system prompt (the wait the user would have had anyway) and keeps it on disk; the
/// conversations after it, in other folders and on other days, read only what is theirs.
#[test]
fn a_new_conversation_reads_only_what_is_its_own() {
    // A hybrid model cannot cut its slot back to the prompt: a second conversation in the same session needs the file too.
    for hybrid in [false, true] {
        let b = fixture(Engine { hybrid, ..Engine::one() });
        let s = words("rule", STABLE_WORDS);
        assert_eq!(b.send(&chat("a", &s, "C:/one", "first question")), 200);
        let reads = b.reads();
        assert_eq!(reads[0].0, "/completion");
        assert_eq!(reads[0].1, STABLE_WORDS as u64, "the system prompt is read once, as the conversation would have read it");
        assert!(reads[1].1 + (STABLE_WORDS as u64) >= reads[1].2 && reads[1].1 < 60, "the request itself reads the rest only: {reads:?}");
        assert_eq!(b.prefix_files().len(), 1, "{:?}", b.files());

        for (folder, question) in [("C:/two", "second question"), ("C:/two", "third question, same folder")] {
            assert_eq!(b.send(&chat("a", &s, folder, question)), 200);
            assert_eq!(b.primed(), 1, "hybrid {hybrid}: no second reading");
            assert!(b.last_chat() < 60, "hybrid {hybrid}: only the folder, the tools and the question are read: {:?}", b.reads());
        }
        assert_eq!(b.prefix_files().len(), 1, "the same file serves every folder");
    }
}

/// The reply to the conversation whose system prompt was read for it says how many tokens that was and how long it
/// took, so that the line under the answer counts them; a conversation that finds the prompt ready says nothing.
#[test]
fn the_reply_says_the_system_prompt_read_for_it() {
    let b = fixture(Engine::one().reading(1));
    let s = words("rule", STABLE_WORDS);
    let read = b.prefix_read(&chat("a", &s, "C:/one", "first question")).expect("the first conversation read the prompt");
    assert_eq!(read["prompt_n"], STABLE_WORDS as u64, "{read}");
    assert!(read["prompt_ms"].as_f64().is_some_and(|ms| ms > 0.0), "{read}");
    assert_eq!(b.prefix_read(&chat("a", &s, "C:/two", "second question")), None);
}

/// A conversation that goes on does not touch the slot: it has everything it needs there.
#[test]
fn a_conversation_that_goes_on_does_not_touch_the_slot() {
    let b = fixture(Engine::one());
    let s = words("rule", STABLE_WORDS);
    b.send(&chat("a", &s, "C:/one", "first question"));
    let mut next = chat("a", &s, "C:/one", "first question");
    next.later = vec![json!({ "role": "assistant", "content": "I am the engine a" }), json!({ "role": "user", "content": "another question" })];
    assert_eq!(b.send(&next), 200);
    assert_eq!(b.primed(), 1);
    assert!(b.last_chat() < 30, "{:?}", b.reads());
    assert!(b.events("prefix").iter().all(|e| e["action"] != "restored"), "{:?}", b.events("prefix"));
}

/// A restart, a model that goes and comes back, the cards lent and given back: the new engine starts from the file.
#[test]
fn after_a_restart_and_after_another_model_the_prompt_comes_from_the_disk() {
    for hybrid in [false, true] {
        let b = fixture(Engine { hybrid, ..Engine::one() });
        let s = words("rule", STABLE_WORDS);
        b.send(&chat("a", &s, "C:/one", "first question"));
        let file = b.prefix_files();
        assert_eq!(file.len(), 1);

        // Another model takes the engine; the first one comes back.
        let other = words("other", STABLE_WORDS);
        assert_eq!(b.send(&chat("b", &other, "C:/one", "hello")), 200);
        assert_eq!(b.prefix_files().len(), 2, "each model has its own file: {:?}", b.files());
        let primed = b.primed();
        assert_eq!(b.send(&chat("a", &s, "C:/one", "back again")), 200);
        assert_eq!(b.primed(), primed, "hybrid {hybrid}: the prompt was not read again");
        assert!(b.last_chat() < 60, "hybrid {hybrid}: {:?}", b.reads());
        assert!(b.events("prefix").iter().any(|e| e["action"] == "restored" && e["model"] == "a"), "{:?}", b.events("prefix"));

        // The cards lent and given back: the engine restarts.
        b.control("/engine/release", json!({ "pid": 0 }));
        b.control("/engine/resume", json!({}));
        assert_eq!(b.send(&chat("a", &s, "C:/two", "after the loan")), 200);
        assert_eq!(b.primed(), primed, "hybrid {hybrid}");
        assert!(b.last_chat() < 60, "hybrid {hybrid}: {:?}", b.reads());
        assert!(b.prefix_files().contains(&file[0]) && b.prefix_files().len() == 2, "no new file for the same prompt: {:?}", b.files());
    }
}

/// Another system prompt (another instructions file) is another file, and the first is still there.
#[test]
fn another_system_prompt_has_its_own_file() {
    let b = fixture(Engine::one());
    let (s, t) = (words("rule", STABLE_WORDS), words("project", STABLE_WORDS));
    b.send(&chat("a", &s, "C:/one", "q"));
    b.send(&chat("a", &t, "C:/one", "q"));
    assert_eq!(b.prefix_files().len(), 2);
    assert_eq!(b.primed(), 2);
    b.send(&chat("a", &s, "C:/one", "q again"));
    assert_eq!(b.primed(), 2, "the first one came back from its file");
    assert!(b.last_chat() < 60, "{:?}", b.reads());
}

/// Without the header, or with a prompt too short to matter, or with a header that says nothing true, the request goes
/// through as it is and nothing is kept.
#[test]
fn what_is_not_a_conversation_of_the_app_or_is_too_short_is_left_alone() {
    let b = fixture(Engine::one());
    let s = words("rule", STABLE_WORDS);
    let mut c = chat("a", &s, "C:/one", "q");
    c.marker = false;
    assert_eq!(b.send(&c), 200);
    assert_eq!(b.send(&chat("a", &words("short", 100), "C:/one", "q")), 200);
    let r = post(
        &b.url("/v1/chat/completions"),
        &[("Content-Type", "application/json"), (engine::prefix::STABLE_PROMPT, "999999")],
        &json!({ "model": "a", "messages": [{ "role": "system", "content": s }, { "role": "user", "content": "q" }] }).to_string(),
    );
    assert_eq!(code_of(&r), 200);
    assert_eq!((b.prefix_files(), b.primed()), (vec![], 0), "{:?}", b.events("prefix"));
}

/// A request without the header can leave anything in the slot: the next new conversation does not trust what the slot holds.
#[test]
fn a_request_of_another_kind_makes_the_next_conversation_restore_the_prompt() {
    let b = fixture(Engine::one());
    let s = words("rule", STABLE_WORDS);
    b.send(&chat("a", &s, "C:/one", "q"));
    let mut other = chat("a", "You rewrite a description.", "C:/one", "a long description");
    other.marker = false;
    b.send(&other);
    let primed = b.primed();
    b.send(&chat("a", &s, "C:/one", "q2"));
    assert_eq!(b.primed(), primed);
    assert!(b.last_chat() < 60, "{:?}", b.reads());
    assert!(b.events("prefix").iter().any(|e| e["action"] == "restored"), "{:?}", b.events("prefix"));
}

/// A file the engine cannot restore is removed and the prompt is read again, and the conversation is answered all the same.
#[test]
fn a_file_that_cannot_be_restored_is_replaced_and_the_request_answers() {
    let b = fixture(Engine::one());
    let s = words("rule", STABLE_WORDS);
    b.send(&chat("a", &s, "C:/one", "q"));
    let file = b.dir.path().join("slots").join(&b.prefix_files()[0]);
    b.send(&chat("b", &words("other", STABLE_WORDS), "C:/one", "q"));
    std::fs::write(&file, b"not a state").unwrap();
    let primed = b.primed();
    assert_eq!(b.send(&chat("a", &s, "C:/one", "q2")), 200);
    assert_eq!(b.primed(), primed + 1, "read again");
    let events = b.events("prefix");
    assert!(events.iter().any(|e| e["restore_error"].is_string()), "{events:?}");
    assert!(std::fs::read(&file).unwrap().len() > 20, "the file is a state again");
}

/// «Stop» while the system prompt is being read: the manager lets the engine go at once and the next request does not wait
/// for the reading to end.
#[test]
fn the_stop_button_does_not_wait_for_the_prompt_to_be_read() {
    use std::io::Write;
    let b = fixture(Engine::one().reading(20));
    // The engine is up, so that what is slow is the reading.
    b.control("/engine/model", json!({ "model": "a" }));
    let body = json!({
        "model": "a",
        "messages": [{ "role": "system", "content": format!("{}\n<env> Working directory: C:/one </env>", words("rule", STABLE_WORDS)) }, { "role": "user", "content": "q" }],
    })
    .to_string();
    let stable = words("rule", STABLE_WORDS).len();
    let mut s = std::net::TcpStream::connect(("127.0.0.1", b.port)).unwrap();
    write!(s, "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{}: {stable}\r\nContent-Length: {}\r\n\r\n{body}", engine::prefix::STABLE_PROMPT, body.len()).unwrap();
    // The prompt is read for 14 s (20 ms a token): the client leaves once the engine has been asked to read it.
    let asked = || std::fs::read_to_string(b.dir.path().join("requests.jsonl")).unwrap_or_default().contains("\"/completion\"");
    let t0 = std::time::Instant::now();
    while !asked() {
        assert!(t0.elapsed() < Duration::from_secs(10), "the engine was never asked to read the prompt");
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(s);
    let t0 = std::time::Instant::now();
    let mut other = chat("a", "A short instruction.", "C:/two", "hello");
    other.marker = false;
    assert_eq!(b.send(&other), 200);
    assert!(t0.elapsed() < Duration::from_secs(5), "waited {:?} for a reading that nobody wanted", t0.elapsed());
}


/// Two conversations at once, with different prompts, take their turns on the one slot: both are answered and both prompts
/// are kept.
#[test]
fn two_conversations_at_once_take_turns() {
    let b = fixture(Engine::one().reading(1));
    let (s, t) = (words("rule", STABLE_WORDS), words("project", STABLE_WORDS));
    let codes = std::thread::scope(|sc| {
        let one = sc.spawn(|| b.send(&chat("a", &s, "C:/one", "q").id("one")));
        let two = sc.spawn(|| b.send(&chat("a", &t, "C:/two", "q").id("two")));
        (one.join().unwrap(), two.join().unwrap())
    });
    assert_eq!(codes, (200, 200));
    assert_eq!(b.prefix_files().len(), 2, "{:?}", b.events("prefix"));
    assert_eq!(b.most_at_once(), 1, "one slot, one conversation at a time");
    assert!(b.chat_bodies().iter().all(|body| body.get("id_slot").is_none()), "a single slot is not named: {:?}", b.chat_bodies());
}

/// The files that are too old go when an engine starts; those that are not stay.
#[test]
fn an_engine_that_starts_removes_the_slot_files_that_are_too_old() {
    let b = fixture(Engine::one());
    let slots = b.dir.path().join("slots");
    std::fs::create_dir_all(&slots).unwrap();
    let old = slots.join("gone-model.bin");
    std::fs::write(&old, vec![0u8; 100]).unwrap();
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(SystemTime::now() - Duration::from_secs(25 * 3600)).unwrap();
    std::fs::write(slots.join("recent-model.bin"), b"x").unwrap();
    b.send(&chat("a", &words("rule", STABLE_WORDS), "C:/one", "q"));
    assert!(!old.exists() && slots.join("recent-model.bin").exists(), "{:?}", b.files());
}


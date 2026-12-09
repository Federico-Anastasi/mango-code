//! The conversations at once on an engine with several slots (`engine::slots`), with the fake engine, which counts the pool of
//! context the slots share as llama-server does and answers every slot at work with an error when it overflows: what each
//! conversation makes the engine read, where it is served and what the slots do besides serving. Its tokens are words.

use serde_json::json;
use std::time::{Duration, Instant};

#[allow(dead_code)] // each test file uses a part of it
mod support;
#[allow(dead_code)] // each test file uses a part of it
mod conversations;
use conversations::{conversation, fixture, words, Chat, Engine, STABLE_WORDS};
use support::{code_of, post};

/// A request that belongs to no conversation (the rewrite of a picture's description): no id, no header that the app puts on the
/// conversations.
fn small() -> Chat {
    conversations::anonymous("You rewrite a description.", "a long description")
}

/// Two conversations that open with the same words, with different ids, are two conversations: they work together, each in a
/// slot of its own, and each goes back to it; the header that names them is not the engine's.
#[test]
fn two_conversations_with_the_same_start_work_together() {
    let b = fixture(Engine::slots(2, 200_000).reading(3));
    let system = words("rule", STABLE_WORDS);
    let (one, two) = (conversation("ses_one", &system), conversation("ses_two", &system));
    let codes = std::thread::scope(|sc| {
        let first = sc.spawn(|| b.send(&one));
        std::thread::sleep(Duration::from_millis(300));
        let second = sc.spawn(|| b.send(&two));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(codes, (200, 200));
    assert_eq!(b.most_at_once(), 2, "{:?}", b.read_lines());
    let (first, second) = (slots_of(&b, "ses_one"), slots_of(&b, "ses_two"));
    assert!(first.len() == 1 && second.len() == 1 && first != second, "{first:?} {second:?}");
    assert!(b.received().iter().all(|r| r["headers"].get("x-mango-conversation").is_none()), "the header is for the manager");

    let (one, two) = (one.goes_on(1), two.goes_on(1));
    assert_eq!((b.send(&one), b.send(&two)), (200, 200));
    assert_eq!((slots_of(&b, "ses_one"), slots_of(&b, "ses_two")), (first, second), "each went back to its slot");
    assert!(b.last_chat() < 60 && b.swaps().is_empty(), "nothing was read again or swapped: {:?} {:?}", b.reads(), b.swaps());
    let named: Vec<Option<u64>> = b.chat_bodies().iter().map(|body| body["id_slot"].as_u64()).collect();
    assert_eq!(named, b.chat_slots().iter().map(|&i| Some(i)).collect::<Vec<_>>(), "every request names the slot it was served in");
}

/// The slots a conversation's requests were served in, one after the other without repeating: the conversation says whose
/// they are by the folder its system prompt ends with.
fn slots_of(b: &conversations::Fixture, id: &str) -> Vec<u64> {
    let mut slots: Vec<u64> = b
        .chat_bodies()
        .iter()
        .filter(|body| body["messages"][0]["content"].as_str().is_some_and(|s| s.contains(&format!("Working directory: C:/{id} "))))
        .filter_map(|body| body["id_slot"].as_u64())
        .collect();
    slots.dedup();
    slots
}

/// What the app adds to the messages of a conversation, in its first message among them, does not make it another: it stays
/// in its slot.
#[test]
fn a_conversation_whose_first_message_gains_parts_stays_in_its_slot() {
    let b = fixture(Engine::slots(2, 200_000));
    let system = words("rule", STABLE_WORDS);
    let one = conversation("ses_one", &system);
    b.send(&one);
    b.send(&conversation("ses_two", &system));
    let mut next = one.goes_on(1);
    next.question = "first question \n<system-reminder> the rules again </system-reminder>".into();
    assert_eq!(b.send(&next), 200);
    let slots = b.chat_slots();
    assert_eq!(slots[2], slots[0], "{slots:?}");
    assert!(b.swaps().is_empty(), "{:?}", b.swaps());
}

/// Two long conversations that together would pass the pool do not work together: the engine, which answers every slot at work
/// with an error when the pool is full, is never made to; the one idle is saved and cleared for the other.
#[test]
fn two_long_conversations_that_pass_the_pool_together_take_turns() {
    let b = fixture(Engine::slots(2, 3000).reading(1));
    let system = words("rule", STABLE_WORDS);
    let (one, two) = (conversation("ses_one", &system).long(1600), conversation("ses_two", &system).long(1600));
    let codes = std::thread::scope(|sc| {
        let first = sc.spawn(|| b.send(&one));
        // The first is in the manager's hands before the second is sent, however busy the computer is.
        b.until("the first request arrives", 10, |b| b.m.state().requests_in_flight > 0);
        std::thread::sleep(Duration::from_millis(100));
        let second = sc.spawn(|| b.send(&two));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(codes, (200, 200));
    assert_eq!(b.most_at_once(), 1, "{:?}", b.read_lines());
    let swaps = b.swaps();
    assert!(swaps.iter().all(|s| s.0 != "overflow" && s.0 != "purge"), "the engine ran out of pool: {swaps:?}");
    assert!(swaps.iter().any(|s| s.0 == "save") && swaps.iter().any(|s| s.0 == "erase"), "the first was saved and cleared for the second: {swaps:?}");
    // The one that was cleared comes back with what it had.
    let before = b.swapped("restore");
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert_eq!(b.swapped("restore"), before + 1);
    assert!(b.last_chat() < 60, "{:?}", b.reads());
}

/// A conversation too long for the pool, alone, is served: the pool is its, as with one slot.
#[test]
fn a_conversation_alone_may_take_the_whole_pool() {
    let b = fixture(Engine::slots(4, 3000));
    assert_eq!(b.send(&conversation("ses_one", &words("rule", STABLE_WORDS)).long(1500)), 200);
    assert!(b.swaps().is_empty(), "{:?}", b.swaps());
}

/// A fifth conversation on four slots makes the one used longest ago be saved; when that comes back its file is restored into
/// the slot it is given, and it does not read its context again.
#[test]
fn a_fifth_conversation_saves_the_one_used_longest_ago() {
    let b = fixture(Engine::slots(4, 200_000));
    let system = words("rule", STABLE_WORDS);
    let all: Vec<Chat> = (1..=5).map(|i| conversation(&format!("ses_{i}"), &system)).collect();
    for c in &all[..4] {
        assert_eq!(b.send(c), 200);
    }
    assert!(b.swaps().is_empty(), "four conversations, four slots: {:?}", b.swaps());
    let first_slot = b.chat_slots()[0];
    assert_eq!(b.send(&all[4]), 200);
    let swaps = b.swaps();
    assert_eq!(swaps.iter().map(|s| (s.0.as_str(), s.1)).collect::<Vec<_>>(), [("save", first_slot), ("erase", first_slot)], "{swaps:?}");
    assert_eq!(*b.chat_slots().last().unwrap(), first_slot, "the fifth took the slot of the first");
    assert_eq!(b.chat_files().len(), 1);

    let primed = b.primed();
    let (before, reads) = (b.swapped("restore"), b.reads().len());
    assert_eq!(b.send(&all[0].clone().goes_on(1)), 200);
    assert_eq!(b.swapped("restore"), before + 1, "{:?}", b.swaps());
    assert_eq!(b.primed(), primed);
    assert!(b.last_chat() < 40, "its context was restored, not read again: {:?}", &b.reads()[reads..]);
    let restored = &b.swap_events("restore")[0];
    assert!(restored["token"].as_u64().unwrap() > 0 && restored["bytes"].as_u64().unwrap() > 0 && restored["ms"].is_u64(), "{restored}");
    let saved = &b.swap_events("save")[0];
    assert!(saved["token"].as_u64().unwrap() > 0 && saved["bytes"].as_u64().unwrap() > 0 && saved["ms"].is_u64(), "{saved}");
}

/// A restart saves every conversation in a slot, each in a file of its own, and gives them back when their own requests come,
/// each in the slot it is given and not before; a request that is not theirs takes nothing of them.
#[test]
fn after_a_restart_each_conversation_comes_back_when_it_asks() {
    let b = fixture(Engine::slots(2, 200_000));
    let system = words("rule", STABLE_WORDS);
    let (one, two) = (conversation("ses_one", &system), conversation("ses_two", &system));
    b.send(&one);
    b.send(&two);
    b.control("/engine/model", json!({ "model": "b" }));
    assert_eq!(b.chat_files().len(), 2, "{:?}", b.files());
    assert_eq!(b.events("save").iter().filter(|e| e["written"] == true).count(), 2, "{:?}", b.events("save"));
    b.control("/engine/model", json!({ "model": "a" }));
    assert_eq!(b.swapped("restore"), 0, "nothing comes back before it is asked for");
    assert_eq!(b.events("restore").last().map(|e| e["conversations"].clone()), Some(json!(2)), "{:?}", b.events("restore"));

    // Another conversation comes first: it takes no one's context.
    assert_eq!(b.send(&conversation("ses_new", &words("other", STABLE_WORDS))), 200);
    assert_eq!(b.swapped("restore"), 0, "{:?}", b.swaps());
    // The two come back, each with its own.
    for c in [two.goes_on(1), one.goes_on(1)] {
        let before = b.swapped("restore");
        assert_eq!(b.send(&c), 200);
        assert_eq!(b.swapped("restore"), before + 1, "{:?}", b.swaps());
        assert!(b.last_chat() < 40, "{:?}", b.reads());
        let (restored_in, served_in) = (b.swaps().iter().rev().find(|s| s.0 == "restore").unwrap().1, *b.chat_slots().last().unwrap());
        assert_eq!(restored_in, served_in, "it was restored where it is served");
    }
}

/// A request that belongs to no conversation (a small request) takes an empty slot and leaves nothing in it: the slot of a conversation
/// is not touched.
#[test]
fn a_small_request_does_not_touch_the_slot_of_a_conversation() {
    let b = fixture(Engine::slots(2, 200_000));
    let one = conversation("ses_one", &words("rule", STABLE_WORDS));
    b.send(&one);
    let mine = b.chat_slots()[0];
    assert_eq!(b.send(&small()), 200);
    let slots = b.chat_slots();
    assert_ne!(slots[1], mine, "{slots:?}");
    let swaps = b.swaps();
    assert_eq!(swaps.iter().map(|s| (s.0.as_str(), s.1)).collect::<Vec<_>>(), [("erase", slots[1])], "the slot of the small request is cleared, the other left alone: {swaps:?}");
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert_eq!(*b.chat_slots().last().unwrap(), mine);
    assert!(b.last_chat() < 40 && b.swapped("restore") == 0, "{:?}", b.reads());
}

/// With every slot taken a small request takes the one used longest ago, which is saved first: that conversation does not lose its
/// context, and comes back as any other that left its slot.
#[test]
fn a_small_request_with_every_slot_taken_does_not_make_a_conversation_read_again() {
    let b = fixture(Engine::slots(2, 200_000));
    let system = words("rule", STABLE_WORDS);
    let (one, two) = (conversation("ses_one", &system), conversation("ses_two", &system));
    b.send(&one);
    b.send(&two);
    assert_eq!(b.send(&small()), 200);
    assert_eq!(b.swapped("save"), 1, "{:?}", b.swaps());
    let primed = b.primed();
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert_eq!(b.swapped("restore"), 1, "{:?}", b.swaps());
    assert!(b.last_chat() < 40 && b.primed() == primed, "{:?}", b.reads());
}

/// A client that closes while it waits for a slot leaves the line: its request is never sent to the engine, and the ones
/// behind it do not wait for it.
#[test]
fn a_client_that_closes_while_it_waits_does_not_get_a_slot() {
    use std::io::Write;
    let b = fixture(Engine::slots(2, 200_000).reading(4));
    let system = words("rule", STABLE_WORDS);
    let (one, two) = (conversation("ses_one", &system), conversation("ses_two", &system));
    let body = json!({
        "model": "a",
        "messages": [{ "role": "system", "content": "short" }, { "role": "user", "content": "never answer this one" }],
    })
    .to_string();
    std::thread::scope(|sc| {
        let (first, second) = (sc.spawn(|| b.send(&one)), sc.spawn(|| b.send(&two)));
        // The two slots are at work: this one waits, and the client goes away.
        std::thread::sleep(Duration::from_millis(400));
        let mut s = std::net::TcpStream::connect(("127.0.0.1", b.port)).unwrap();
        write!(s, "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{}: ses_gone\r\nContent-Length: {}\r\n\r\n{body}", engine::prefix::CONVERSATION, body.len()).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        drop(s);
        assert_eq!((first.join().unwrap(), second.join().unwrap()), (200, 200));
    });
    let t0 = Instant::now();
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    assert!(b.chat_bodies().iter().all(|body| !body.to_string().contains("never answer this one")), "the request that left was served");
}

/// A model taken off the computer while it answers stops at once: the engine would save the slot only once the answer is over.
#[test]
fn a_model_taken_off_the_computer_does_not_wait_for_its_answer() {
    let b = fixture(Engine::slots(2, 200_000).reading(20));
    let one = conversation("ses_one", "A short instruction.");
    assert_eq!(b.send(&one), 200);
    std::thread::scope(|sc| {
        // About twelve seconds of reading.
        let cut = sc.spawn(|| b.send(&one.goes_on(1).long(600)));
        b.until("the request arrives", 10, |b| b.m.state().requests_in_flight > 0);
        std::thread::sleep(Duration::from_millis(500));
        let t0 = Instant::now();
        b.m.discard();
        assert!(t0.elapsed() < Duration::from_secs(4), "waited {:?} for an answer whose model is gone", t0.elapsed());
        assert_ne!(cut.join().unwrap(), 200);
    });
    assert!(b.chat_files().is_empty(), "{:?}", b.files());
}

/// «Stop» while the system prompt is being read, with several slots: the manager lets the engine go at once and the next
/// request does not wait for the reading to end.
#[test]
fn the_stop_button_does_not_wait_for_the_prompt_to_be_read() {
    use std::io::Write;
    let b = fixture(Engine::slots(2, 200_000).reading(20));
    b.control("/engine/model", json!({ "model": "a" }));
    let stable = words("rule", STABLE_WORDS);
    let body = json!({
        "model": "a",
        "messages": [{ "role": "system", "content": format!("{stable}\n<env> Working directory: C:/one </env>") }, { "role": "user", "content": "q" }],
    })
    .to_string();
    let mut s = std::net::TcpStream::connect(("127.0.0.1", b.port)).unwrap();
    write!(s, "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{}: {}\r\n{}: ses_stopped\r\nContent-Length: {}\r\n\r\n{body}", engine::prefix::STABLE_PROMPT, stable.len(), engine::prefix::CONVERSATION, body.len()).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    drop(s);
    let t0 = Instant::now();
    assert_eq!(b.send(&conversation("ses_other", "A short instruction.")), 200);
    assert!(t0.elapsed() < Duration::from_secs(5), "waited {:?} for a reading that nobody wanted", t0.elapsed());
}

/// Two short conversations are served at the same time.
#[test]
fn two_short_conversations_work_at_the_same_time() {
    let b = fixture(Engine::slots(2, 100_000).reading(5));
    let short = |id: &str| {
        let mut c = conversation(id, "A short instruction.");
        c.marker = false;
        c.long(60)
    };
    let (one, two) = (short("ses_one"), short("ses_two"));
    let codes = std::thread::scope(|sc| {
        let (first, second) = (sc.spawn(|| b.send(&one)), sc.spawn(|| b.send(&two)));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(codes, (200, 200));
    assert_eq!(b.most_at_once(), 2, "{:?}", b.read_lines());
}

/// More conversations than slots: all are answered, the engine has at most as many at once as it has slots and, with enough
/// time, two.
#[test]
fn the_conversations_beyond_the_slots_wait_for_one() {
    let b = fixture(Engine::slots(2, 200_000).reading(1));
    let systems: Vec<String> = ["rule", "project", "habit"].iter().map(|p| words(p, STABLE_WORDS)).collect();
    let codes: Vec<u16> = std::thread::scope(|sc| {
        let b = &b;
        let sent: Vec<_> = systems.iter().enumerate().map(|(i, s)| sc.spawn(move || b.send(&conversation(&format!("ses_{i}"), s)))).collect();
        sent.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(codes, [200, 200, 200]);
    assert_eq!(b.most_at_once(), 2, "{:?}", b.read_lines());
    assert!(b.swaps().iter().all(|s| s.0 != "overflow" && s.0 != "purge"), "{:?}", b.swaps());
}

/// A restore the engine refuses for lack of room (it says so of a file it cannot read as well) does not remove the file: room is
/// made, the slot used longest ago saved and cleared, and the restore is tried again, once.
#[test]
fn a_restore_without_room_makes_room_and_keeps_its_file() {
    // The manager counts on 40,000 tokens, the engine has 5,000: what the engine holds is more than the manager thinks.
    let b = fixture(Engine { really: Some(5000), ..Engine::slots(2, 40_000) });
    let system = words("rule", STABLE_WORDS);
    let (one, two) = (conversation("ses_one", &system).long(2000), conversation("ses_two", &system).long(2000));
    // The first leaves with the engine, in its file, and the second takes the engine.
    b.send(&one);
    b.control("/engine/model", json!({ "model": "b" }));
    b.control("/engine/model", json!({ "model": "a" }));
    b.send(&two);
    let file = b.chat_files()[0].clone();
    let before = b.swaps().len();
    assert_eq!(b.send(&one.goes_on(1)), 200);
    let seen: Vec<String> = b.swaps()[before..].iter().map(|s| s.0.clone()).collect();
    assert_eq!(seen, ["restore refused", "save", "erase", "restore"], "{:?}", b.swaps());
    assert!(b.last_chat() < 60, "the context came back: {:?}", b.reads());
    assert!(b.chat_files().contains(&file), "its file was not removed: {:?}", b.files());
    assert_eq!(b.chat_files().len(), 2, "the second was saved to make room: {:?}", b.files());
    assert!(b.swaps().iter().all(|s| s.0 != "overflow" && s.0 != "purge"), "{:?}", b.swaps());
}
/// A file the engine cannot read, with room for it, is removed: the conversation reads again, and the log says so.
#[test]
fn a_file_that_cannot_be_read_is_removed_and_the_conversation_reads_again() {
    let b = fixture(Engine::slots(2, 200_000));
    let system = words("rule", STABLE_WORDS);
    let one = conversation("ses_one", &system);
    b.send(&one);
    b.control("/engine/model", json!({ "model": "b" }));
    let file = b.dir.path().join("slots").join(&b.chat_files()[0]);
    std::fs::write(&file, b"not a state").unwrap();
    b.control("/engine/model", json!({ "model": "a" }));
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert!(b.last_chat() >= STABLE_WORDS as u64, "it read again: {:?}", b.reads());
    assert!(!file.exists(), "{:?}", b.files());
    let restore = &b.swap_events("restore")[0];
    assert!(restore["error"].as_str().is_some_and(|e| e.contains("No available space")) && restore["rereads"] == true, "{restore}");
}

/// A file that is not there is not an error to fail the request with: it is said and the conversation reads again.
#[test]
fn a_file_that_is_not_there_is_said_and_the_conversation_reads_again() {
    let b = fixture(Engine::slots(2, 200_000));
    let one = conversation("ses_one", &words("rule", STABLE_WORDS));
    b.send(&one);
    b.control("/engine/model", json!({ "model": "b" }));
    std::fs::remove_file(b.dir.path().join("slots").join(&b.chat_files()[0])).unwrap();
    b.control("/engine/model", json!({ "model": "a" }));
    assert_eq!(b.events("restore").last().map(|e| e["conversations"].clone()), Some(json!(0)));
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert!(b.last_chat() >= STABLE_WORDS as u64, "{:?}", b.reads());
}

/// When the save fails the conversation has no file and reads again when it comes back; the log says it.
#[test]
fn when_the_save_fails_the_conversation_reads_again() {
    let b = fixture(Engine { save_fails: true, ..Engine::slots(2, 200_000) });
    let system = words("rule", STABLE_WORDS);
    let (one, two, three) = (conversation("ses_one", &system), conversation("ses_two", &system), conversation("ses_three", &system));
    for c in [&one, &two, &three] {
        assert_eq!(b.send(c), 200);
    }
    let save = &b.swap_events("save")[0];
    assert!(save["error"].as_str().is_some_and(|e| e.contains("Unable to save slot")) && save["rereads"] == true, "{save}");
    assert!(b.chat_files().is_empty() && b.files().iter().all(|f| !f.contains(".next.")), "{:?}", b.files());
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert!(b.last_chat() >= STABLE_WORDS as u64, "{:?}", b.reads());
    assert_eq!(b.swapped("restore"), 0);
}

/// What a restart saves is what the slots hold: an engine that served nothing leaves the files of the last time alone.
#[test]
fn an_engine_that_served_nothing_leaves_the_conversations_files_alone() {
    let b = fixture(Engine::slots(2, 200_000));
    let slots = b.dir.path().join("slots");
    std::fs::create_dir_all(&slots).unwrap();
    let old = slots.join(engine_cfg::memory::chat_file("a", "0123456789abcdef", 3));
    let good = json!({ "tokens": [11, 12, 13] }).to_string();
    std::fs::write(&old, &good).unwrap();
    b.control("/engine/model", json!({ "model": "a" }));
    b.control("/engine/model", json!({ "model": "b" }));
    assert_eq!(std::fs::read_to_string(&old).unwrap(), good, "nothing ran: nothing saved");
    assert_eq!(b.events("save").iter().filter(|e| e["model"] == "a").map(|e| e["written"].clone()).collect::<Vec<_>>(), [json!(false)]);
    b.send(&conversation("ses_one", &words("other", STABLE_WORDS)));
    b.control("/engine/model", json!({ "model": "b" }));
    assert!(b.chat_files().len() == 1 + 1, "something ran, and its file is next to the old one: {:?}", b.files());
    assert!(!b.files().iter().any(|f| f.contains(".next.")), "{:?}", b.files());
}

/// A request that is not a JSON object is not sent to a slot nobody named, and takes none.
#[test]
fn a_request_that_is_not_an_object_is_refused_and_takes_no_slot() {
    let b = fixture(Engine::slots(2, 200_000));
    b.control("/engine/model", json!({ "model": "a" }));
    let r = post(&b.url("/v1/chat/completions"), &[("Content-Type", "application/json"), (engine::prefix::CONVERSATION, "ses_one")], "[\"not\", \"an object\"]");
    assert_eq!(code_of(&r), 400);
    assert!(b.chat_bodies().is_empty(), "{:?}", b.chat_bodies());
    assert_eq!(b.send(&conversation("ses_two", "A short instruction.")), 200);
}

/// The engine clears a slot by itself when the pool is full and the manager's count was too generous: what it cleared is no
/// longer counted as a conversation's, the log says so, and the conversation reads again when it comes back.
#[test]
fn what_the_engine_clears_by_itself_is_noticed() {
    let b = fixture(Engine { really: Some(1500), ..Engine::slots(3, 200_000) });
    let own = |id: &str, system: &str| {
        let mut c = conversation(id, system);
        c.marker = false;
        c
    };
    let (one, two, three) = (own("ses_one", &words("rule", STABLE_WORDS)), own("ses_two", &words("habit", STABLE_WORDS)), own("ses_three", &words("project", STABLE_WORDS)));
    for c in [&one, &two, &three] {
        assert_eq!(b.send(c), 200);
    }
    assert_eq!(b.swaps().iter().map(|s| (s.0.as_str(), s.1)).collect::<Vec<_>>(), [("purge", 0)], "the engine cleared the first slot by itself");
    let lost = &b.swap_events("lost");
    assert_eq!(lost.len(), 1, "{:?}", b.events("swap"));
    assert!(lost[0]["slot"] == 0 && lost[0]["rereads"] == true, "{}", lost[0]);
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert!(b.last_chat() >= STABLE_WORDS as u64, "it read again: {:?}", b.reads());
}
/// What a new conversation asks of the pool is what the engine counts in its request, not what its size suggests: two requests
/// that are long in bytes and short in tokens work together though their sizes alone would not leave room for both.
#[test]
fn a_new_conversation_is_counted_and_not_guessed_from_its_size() {
    let b = fixture(Engine::slots(2, 40_000).reading(50));
    let heavy = |id: &str| {
        let mut c = conversation(id, "A short instruction.");
        c.marker = false;
        c.question = "x".repeat(60_000);
        c
    };
    let (one, two) = (heavy("ses_one"), heavy("ses_two"));
    let codes = std::thread::scope(|sc| {
        let (first, second) = (sc.spawn(|| b.send(&one)), sc.spawn(|| b.send(&two)));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(codes, (200, 200));
    assert_eq!(b.most_at_once(), 2, "{:?} {:?}", b.read_lines(), b.swaps());
    assert!(b.swaps().is_empty(), "{:?}", b.swaps());
}

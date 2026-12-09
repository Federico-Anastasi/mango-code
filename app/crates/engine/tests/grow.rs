//! The slots of the engine that grow and shrink, with the fake engine: the engine starts with one slot, which is its fastest for a
//! conversation alone; when a second conversation has to work together with the first it takes several, after saving what is in
//! its slot, and each conversation goes on where it was; when one is left at work it goes back to one slot, never in the middle
//! of a reply. The answers are told how far they may grow, so that the conversations at work cannot fill the pool. Its tokens
//! are words.

use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[allow(dead_code)] // each test file uses a part of it
mod support;
#[allow(dead_code)] // each test file uses a part of it
mod conversations;
use conversations::{conversation, fixture, words, Chat, Engine, STABLE_WORDS};
use support::{code_of, json_of, post};

fn system() -> String {
    words("rule", STABLE_WORDS)
}

/// Two conversations whose first requests are in the engine together: the second is sent while the first is read (the engine reads
/// a token in a few milliseconds and the first has hundreds).
fn together(b: &conversations::Fixture, first: &Chat, second: &Chat) -> (u16, u16) {
    std::thread::scope(|sc| {
        let one = sc.spawn(|| b.send(first));
        b.until("the first request arrives", 10, |b| b.m.state().requests_in_flight > 0);
        std::thread::sleep(Duration::from_millis(400));
        let two = sc.spawn(|| b.send(second));
        (one.join().unwrap(), two.join().unwrap())
    })
}

/// One conversation, however many requests it makes and whatever small requests come beside them, is served by one slot and the
/// engine is never restarted: nothing is saved, nothing swapped, and each request reads only what is new.
#[test]
fn a_conversation_alone_stays_on_one_slot_and_the_engine_never_restarts() {
    let b = fixture(Engine::grows(4, 200_000).reading(2));
    let one = conversation("ses_one", &system());
    assert_eq!(b.send(&one), 200);
    for i in 1..4 {
        assert_eq!(b.send(&one.clone().goes_on(i)), 200);
        assert!(b.last_chat() < 60, "{:?}", b.reads());
    }
    // A request that belongs to no conversation, while the conversation is at work, waits its turn: it does not make a restart.
    let long = one.clone().goes_on(4).long(400);
    std::thread::scope(|sc| {
        let at_work = sc.spawn(|| b.send(&long));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(b.send(&conversations::anonymous("You rewrite a description.", "a description")), 200);
        assert_eq!(at_work.join().unwrap(), 200);
    });
    assert_eq!((b.starts(), b.slots_now()), (1, 1), "{:?}", b.events("restore"));
    assert!(b.swaps().iter().all(|s| s.0 != "save" && s.0 != "restore"), "{:?}", b.swaps());
    assert!(b.chat_bodies().iter().all(|body| body.get("id_slot").is_none()), "with one slot the engine picks it");
}

/// The second conversation that works while the first is at it makes the engine take slots. The one at work is let finish; the
/// conversations in the slots are saved; neither reads again what it has said when it comes back.
#[test]
fn a_second_conversation_at_work_makes_the_engine_take_slots_and_nobody_reads_again() {
    let b = fixture(Engine::grows(4, 200_000).reading(3));
    let (one, two) = (conversation("ses_one", &system()), conversation("ses_two", &system()));
    let at_first = b.starts();
    assert_eq!(together(&b, &one, &two), (200, 200), "{:?}", b.events("slots"));
    assert_eq!((b.starts(), b.slots_now()), (at_first + 1, 4), "one restart, to four slots");
    let saved = b.events("save").iter().filter(|e| e["written"] == true).count();
    assert_eq!(saved, 1, "the conversation that was in the slot was saved as the engine stopped: {:?}", b.events("save"));
    // The first conversation was let finish before the restart, whole.
    assert_eq!(b.reads().iter().filter(|r| r.0 == "/v1/chat/completions").count(), 2, "{:?}", b.reads());

    let before = b.swapped("restore");
    assert_eq!(b.send(&one.clone().goes_on(1)), 200);
    assert_eq!(b.swapped("restore"), before + 1, "its context came back from its file: {:?}", b.swaps());
    assert!(b.last_chat() < 60, "it did not read again: {:?}", b.reads());
    assert_eq!(b.send(&two.clone().goes_on(1)), 200);
    assert!(b.last_chat() < 60, "it did not read again: {:?}", b.reads());
    assert_eq!(b.starts(), at_first + 1, "no more restarts");

    // Now both work at once, each in a slot of its own.
    let (one, two) = (one.goes_on(2), two.goes_on(2));
    std::thread::scope(|sc| {
        let (a, c) = (sc.spawn(|| b.send(&one.clone().long(300))), sc.spawn(|| b.send(&two.clone().long(300))));
        assert_eq!((a.join().unwrap(), c.join().unwrap()), (200, 200));
    });
    assert_eq!(b.most_at_once(), 2, "{:?}", b.read_lines());
    assert!(b.chat_bodies().iter().rev().take(2).all(|body| body["id_slot"].is_u64()), "every request names its slot");
}

/// A restart never falls in a reply: the conversation that is writing finishes it whole, and the second one waits for the
/// restart.
#[test]
fn the_engine_restarts_only_when_no_reply_is_being_written() {
    let b = fixture(Engine::grows(2, 200_000).answering(300, 8));
    let (one, two) = (conversation("ses_one", "A short instruction.").marker(false), conversation("ses_two", "A short instruction.").marker(false));
    let started = Instant::now();
    let (first, second) = std::thread::scope(|sc| {
        let a = sc.spawn(|| json_of(b.reply(&one)));
        std::thread::sleep(Duration::from_millis(300));
        let c = sc.spawn(|| (json_of(b.reply(&two)), started.elapsed()));
        (a.join().unwrap(), c.join().unwrap())
    });
    let text = |reply: &Value| reply["choices"][0]["message"]["content"].as_str().unwrap_or_default().split_whitespace().count();
    assert_eq!(text(&first), 300, "the reply that was being written is whole: {first}");
    assert_eq!(text(&second.0), 300, "{}", second.0);
    assert!(second.1 > Duration::from_millis(4500), "the second waited for the first to be over, and for the restart: {:?}", second.1);
    assert_eq!(b.starts(), 2);
}

/// The conversations that were at work together go back to one slot when only one is left: after the others have been quiet for
/// a while, never while a reply is being written, and the one that is left goes on without reading again.
#[test]
fn the_engine_goes_back_to_one_slot_when_one_conversation_is_left_at_work() {
    let quiet = Duration::from_millis(1500);
    let b = fixture(Engine::grows(2, 200_000).reading(2).answering(200, 10).back_to_one_after(quiet));
    let short = |id: &str| conversation(id, "A short instruction.").marker(false).limit(10);
    let (one, two) = (short("ses_one").long(600), short("ses_two"));
    assert_eq!(together(&b, &one, &two), (200, 200));
    assert_eq!((b.starts(), b.slots_now()), (2, 2));
    // `two` goes on with a long reply (two seconds): the quiet time of `one` is over while it is written, and the reply is whole.
    let long = Chat { max_tokens: None, ..two.clone().goes_on(1) };
    let reply = json_of(b.reply(&long));
    assert_eq!(reply["choices"][0]["message"]["content"].as_str().map(|t| t.split_whitespace().count()), Some(200), "{reply}");
    b.quiet();
    b.until("the engine goes back to one slot", 20, |b| b.slots_now() == 1 && b.starts() == 3);
    assert_eq!(b.events("save").iter().filter(|e| e["written"] == true).count(), 2, "what was in the slots was saved at each restart: {:?}", b.events("save"));
    // The one at work goes on where it was, from its file.
    let before = b.swapped("restore");
    assert_eq!(b.send(&Chat { max_tokens: Some(10), ..long.goes_on(1) }), 200);
    assert_eq!(b.swapped("restore"), before + 1, "{:?}", b.swaps());
    assert!(b.last_chat() < 60, "it did not read again: {:?}", b.reads());
    assert_eq!(b.starts(), 3, "and it stays at one slot");
}

/// The engine does not go back to one slot while a conversation is writing, however long the others have been quiet, and not
/// while the others are not quiet.
#[test]
fn the_engine_stays_on_its_slots_while_the_conversations_keep_working() {
    // Long enough that a turn of each conversation, however slow the computer is, comes before the quiet time of the other is over.
    let quiet = Duration::from_secs(5);
    let b = fixture(Engine::grows(2, 200_000).reading(2).back_to_one_after(quiet));
    let (one, two) = (conversation("ses_one", "A short instruction.").marker(false).long(600), conversation("ses_two", "A short instruction.").marker(false));
    assert_eq!(together(&b, &one, &two), (200, 200));
    assert_eq!(b.starts(), 2, "{:?}", b.events("slots"));
    let t0 = Instant::now();
    let mut turn = 0;
    while t0.elapsed() < quiet * 2 {
        turn += 1;
        assert_eq!(b.send(&(if turn % 2 == 0 { one.clone() } else { two.clone() }).goes_on(turn)), 200);
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!((b.starts(), b.slots_now()), (2, 2), "both worked all the time: {:?}", b.events("slots"));
}

/// Two conversations whose contexts and answers together would pass the pool never make the engine say that the context is
/// exceeded: the answers are told how far they may grow, and one that wants to go further stops there, with the reason a model
/// that is cut by its length gives, and goes on when the conversation asks again.
#[test]
fn the_answers_are_told_how_far_they_may_grow_and_the_conversations_at_work_are_never_dropped() {
    // A pool of 5,000: the margin is a quarter of it, 1,250 tokens; an answer of 3,000 words does not fit either of them.
    let b = fixture(Engine::slots(2, 5000).answering(3000, 1));
    let short = |id: &str| conversation(id, "A short instruction.").marker(false);
    let (one, two) = (short("ses_one"), short("ses_two"));
    let replies = std::thread::scope(|sc| {
        let (a, c) = (sc.spawn(|| json_of(b.reply(&one))), sc.spawn(|| json_of(b.reply(&two))));
        (a.join().unwrap(), c.join().unwrap())
    });
    b.quiet();
    for reply in [&replies.0, &replies.1] {
        assert_eq!(reply["choices"][0]["finish_reason"], "length", "{reply}");
        assert!(reply["choices"][0]["message"]["content"].as_str().is_some_and(|t| t.split_whitespace().count() == 1250), "{reply}");
    }
    assert!(b.swaps().iter().all(|s| s.0 != "overflow" && s.0 != "purge"), "the engine ran out of pool: {:?}", b.swaps());
    assert_eq!(b.most_at_once(), 2, "they did work together: {:?}", b.read_lines());
    let said: Vec<Option<u64>> = b.chat_bodies().iter().map(|body| body["max_tokens"].as_u64()).collect();
    assert_eq!(said, [Some(1250), Some(1250)], "the request is told how far the answer may go");
    // The conversation goes on after a cut, where it was.
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert!(b.last_chat() < 60, "{:?}", b.reads());
}

/// What the request itself limits its answer to is left as it is when it is less than the margin, and a request that is alone
/// with a pool it cannot fill is not made to stop sooner than the margin says.
#[test]
fn a_limit_of_the_request_that_is_lower_than_the_margin_stays() {
    let b = fixture(Engine::slots(2, 100_000).answering(500, 0));
    let mut c = conversation("ses_one", "A short instruction.").marker(false);
    c.max_tokens = Some(40);
    let reply = json_of(b.reply(&c));
    assert_eq!(reply["choices"][0]["finish_reason"], "length");
    assert_eq!(b.chat_bodies()[0]["max_tokens"], 40);
    let reply = json_of(b.reply(&conversation("ses_two", "A short instruction.").marker(false)));
    assert_eq!(b.chat_bodies()[1]["max_tokens"], 12_500, "an eighth of the pool, as the margin is");
    assert!(reply["choices"][0]["message"]["content"].as_str().is_some_and(|t| t.split_whitespace().count() == 500), "{reply}");
    assert_eq!(reply["choices"][0]["finish_reason"], "stop");
}

/// A request that is alone on one slot is told nothing: the engine with one slot is what it always was.
#[test]
fn with_one_slot_the_answers_are_not_limited() {
    let b = fixture(Engine::grows(2, 20_000).answering(30_000, 0));
    let reply = json_of(b.reply(&conversation("ses_one", "A short instruction.").marker(false)));
    assert!(b.chat_bodies()[0].get("max_tokens").is_none(), "{}", b.chat_bodies()[0]);
    assert_eq!(reply["choices"][0]["finish_reason"], "stop");
}

/// An image is a few hundred or thousand tokens, not what its bytes would be as text: a conversation that adds one to its
/// messages does not make the slots of the others be saved and cleared.
#[test]
fn an_image_is_not_counted_as_text() {
    let b = fixture(Engine::slots(2, 100_000));
    let (one, two) = (conversation("ses_one", "A short instruction.").marker(false), conversation("ses_two", "A short instruction.").marker(false));
    b.send(&one);
    b.send(&two);
    let mut with_image = one.goes_on(1);
    with_image.image = 400_000;
    assert_eq!(b.send(&with_image), 200);
    assert!(b.swaps().is_empty(), "the other conversation was saved for room that the image does not take: {:?}", b.swaps());
    // The same for a conversation that is new: the engine counts its text, and the image is added as an image.
    let mut new = conversation("ses_three", "A short instruction.").marker(false);
    new.image = 400_000;
    assert_eq!(b.send(&new), 200);
    assert!(b.swaps().iter().all(|s| s.0 != "overflow"), "{:?}", b.swaps());
}

/// The routes of the engine that generate are all served in the slots of the manager: a request to one of them that belongs to no
/// conversation does not take the slot of one, and is told how far its answer may go.
#[test]
fn every_route_that_generates_goes_through_the_slots() {
    let b = fixture(Engine::slots(2, 100_000));
    let system = words("rule", STABLE_WORDS);
    let (one, two) = (conversation("ses_one", &system), conversation("ses_two", &system));
    b.send(&one);
    b.send(&two);
    let json = [("Content-Type", "application/json")];
    for (route, body) in [
        ("/completion", json!({ "prompt": "alpha beta gamma delta", "n_predict": 2 })),
        ("/v1/completions", json!({ "prompt": "alpha beta gamma delta", "max_tokens": 2 })),
    ] {
        assert_eq!(code_of(&post(&b.url(route), &json, &body.to_string())), 200, "{route}");
        b.quiet();
    }
    let received = b.received();
    for route in ["/completion", "/v1/completions"] {
        let request = received.iter().find(|r| r["route"] == route).unwrap_or_else(|| panic!("{route}: {received:?}"));
        assert!(request["body"]["id_slot"].is_u64(), "{route} names its slot: {request}");
    }
    // The conversations kept what they had: the requests took their turn in a slot and left it empty.
    let (before, restored) = (b.swapped("restore"), b.reads().len());
    assert_eq!(b.send(&one.clone().goes_on(1)), 200);
    assert_eq!(b.send(&two.clone().goes_on(1)), 200);
    assert!(b.reads()[restored..].iter().all(|r| r.1 < 60), "a conversation read again: {:?}", b.reads());
    assert_eq!(b.swapped("restore"), before + 1, "the one whose slot was taken came back from its file, the other had kept its slot: {:?}", b.swaps());
}

/// A conversation asked for while its slot is being saved (a new one is taking it) waits for the save and comes back with its
/// file, instead of being taken for a new one that reads everything again.
#[test]
fn a_conversation_that_comes_back_while_it_is_being_saved_waits_for_its_file() {
    let b = fixture(Engine::slots(2, 200_000).saving(600));
    let system = system();
    let (one, two) = (conversation("ses_one", &system).marker(false), conversation("ses_two", &system).marker(false));
    let three = conversation("ses_three", &system).marker(false);
    b.send(&one);
    b.send(&two);
    let reads = b.reads().len();
    std::thread::scope(|sc| {
        // The third takes the slot of the first, which is saved for 600 ms; the first asks for its slot in the meantime.
        let newcomer = sc.spawn(|| b.send(&three));
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(b.send(&one.clone().goes_on(1)), 200);
        assert_eq!(newcomer.join().unwrap(), 200);
    });
    let again = b.reads()[reads..].iter().filter(|r| r.0 == "/v1/chat/completions").map(|r| r.1).collect::<Vec<_>>();
    assert!(again.len() == 2 && again.iter().min() < Some(&60) && again.iter().max() >= Some(&(STABLE_WORDS as u64)), "the new one read its prompt, the first came back from its file: {again:?}");
    assert!(b.swapped("restore") >= 1, "{:?}", b.swaps());
    assert!(b.swaps().iter().all(|s| s.0 != "overflow" && s.0 != "purge"), "{:?}", b.swaps());
}

/// A second request of a conversation that is being served waits for it; the requests of the others that come after it do not.
#[test]
fn a_request_that_waits_for_its_own_conversation_does_not_hold_the_others() {
    let b = fixture(Engine::slots(2, 200_000).reading(2));
    let short = |id: &str| conversation(id, "A short instruction.").marker(false);
    let at_work = short("ses_one").long(1000);
    let t0 = Instant::now();
    // (`send` waits for every request in the manager to be over: the time of each is taken from the reply.)
    let done = std::thread::scope(|sc| {
        let first = sc.spawn(|| (code_of(&b.reply(&at_work)), t0.elapsed()));
        std::thread::sleep(Duration::from_millis(150));
        // The same conversation asks again: it must wait for its slot.
        let second = sc.spawn(|| (code_of(&b.reply(&at_work.clone().goes_on(1))), t0.elapsed()));
        std::thread::sleep(Duration::from_millis(150));
        let other = sc.spawn(|| (code_of(&b.reply(&short("ses_two"))), t0.elapsed()));
        (first.join().unwrap(), second.join().unwrap(), other.join().unwrap())
    });
    b.quiet();
    assert_eq!((done.0 .0, done.1 .0, done.2 .0), (200, 200, 200));
    assert!(done.2 .1 < done.0 .1, "the other conversation waited for the first to be over: {:?}", (done.0 .1, done.2 .1));
    assert!(done.1 .1 > done.0 .1, "the second request of the conversation came after the first: {:?}", (done.0 .1, done.1 .1));
}

/// A file that is bigger than the pool whole can never be restored: it is removed and the conversation reads again, instead of
/// the file being kept for room that will never be.
#[test]
fn a_file_that_does_not_fit_the_whole_pool_is_removed() {
    let b = fixture(Engine::slots(2, 3000));
    b.control("/engine/model", json!({ "model": "b" }));
    let id = &mango_common::sha256_hex(b"test\nses_big")[..16];
    let name = engine_cfg::memory::chat_file("a", id, 5000);
    let file = b.dir.path().join("slots").join(&name);
    std::fs::write(&file, json!({ "tokens": (1..=5000).collect::<Vec<u64>>() }).to_string()).unwrap();
    b.control("/engine/model", json!({ "model": "a" }));
    assert_eq!(b.send(&conversation("ses_big", "A short instruction.").marker(false)), 200);
    assert!(!file.exists(), "{:?}", b.files());
    let restore = &b.swap_events("restore")[0];
    assert!(restore["rereads"] == true && restore["error"].is_string(), "{restore}");
}

/// A conversation that is known only by its file (the engine restarted) is counted by the engine when it comes back, like a new
/// one: the manager does not make up its size from the bytes of the request.
#[test]
fn a_conversation_known_by_its_file_is_counted_by_the_engine() {
    let b = fixture(Engine::slots(2, 100_000));
    let one = conversation("ses_one", "A short instruction.").marker(false);
    b.send(&one);
    b.control("/engine/model", json!({ "model": "b" }));
    b.control("/engine/model", json!({ "model": "a" }));
    let counted = || b.received().iter().filter(|r| r["route"] == "/apply-template").count();
    let before = counted();
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert_eq!(counted(), before + 1);
}

/// A request that the client stopped while the answer was written has read a part of what it was to read: what the manager knows of
/// the size of the conversation from it is not to be believed, and the next request of the conversation is counted by the engine again.
#[test]
fn a_request_that_was_stopped_is_counted_again_when_it_is_sent_again() {
    use std::io::{Read, Write};
    let b = fixture(Engine::slots(2, 100_000).answering(2000, 0));
    let one = conversation("ses_one", "A short instruction.").marker(false);
    let body = json!({
        "model": "a", "stream": true,
        "messages": [{ "role": "system", "content": "A short instruction." }, { "role": "user", "content": "say a lot" }],
    })
    .to_string();
    let mut s = std::net::TcpStream::connect(("127.0.0.1", b.port)).unwrap();
    write!(s, "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{}: ses_one\r\nContent-Length: {}\r\n\r\n{body}", engine::prefix::CONVERSATION, body.len()).unwrap();
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    while !String::from_utf8_lossy(&seen).contains("data:") {
        let n = s.read(&mut buf).unwrap();
        assert!(n > 0, "the engine did not answer");
        seen.extend_from_slice(&buf[..n]);
    }
    drop(s);
    b.quiet();
    let counted = || b.received().iter().filter(|r| r["route"] == "/apply-template").count();
    let before = counted();
    assert_eq!(b.send(&one.goes_on(1)), 200);
    assert_eq!(counted(), before + 1, "its size was counted by the engine, not taken from the request that was stopped");
    let before = counted();
    assert_eq!(b.send(&conversation("ses_one", "A short instruction.").marker(false).goes_on(2)), 200);
    assert_eq!(counted(), before, "the one that was served to its end is known");
}

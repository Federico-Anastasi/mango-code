//! A model on dedicated cards starts with the context the engine's own memory fit gives (`engine_cfg::FitContext`), run before
//! the engine with the plan's arguments and environment: a fake `llama-fit-params` (`fake-fit-params`) and the fake engine. No GPUs.

use anyhow::Result;
use engine::{EngineManager, Phase};
use engine_cfg::{EnginePlan, FitContext, Gpu, Vendor};
use mango_common::{tr, ProcSpec};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[allow(dead_code)] // each test file uses a part of it
mod support;

const FAKE: &str = env!("CARGO_BIN_EXE_fake-engine");
const FIT: &str = env!("CARGO_BIN_EXE_fake-fit-params");

const ASKED: u32 = 262_144;

/// What the fake tool of a model does: how much context the cards hold (with the q8_0 cache), how many cards the model takes and
/// which ones the tool sees, and how it behaves. The plan's cache is q8_0 unless `f16`; `images` adds a projector.
#[derive(Clone)]
struct Cards {
    holds: u64,
    holds_q8: u64,
    cards: usize,
    seen: &'static str,
    mode: &'static str,
    f16: bool,
    images: bool,
}

fn cards(holds: u64, cards: usize) -> Cards {
    let seen = if cards > 1 { "0,1" } else { "0" };
    Cards { holds, holds_q8: holds, cards, seen, mode: "", f16: false, images: false }
}

fn gpu() -> Gpu {
    Gpu { index: 0, name: "GPU 0".into(), vendor: Vendor::Nvidia, memory_mib: 4096, shared_mib: 0, cuda_driver: Some((12, 6)), cc: Some((7, 5)), used_mib: None }
}

fn plan_of(key: &str, port: u16, dir: &std::path::Path, tool: PathBuf, cards: &Cards, server_start_ms: u64) -> EnginePlan {
    let url = format!("http://127.0.0.1:{port}");
    let mut args: Vec<String> = ["-m", &format!(r"C:\fake\{key}.gguf"), "-c", &ASKED.to_string(), "--port", &port.to_string(), "-np", "1", "-fit", "off", "-ngl", "all"]
        .map(String::from)
        .to_vec();
    if !cards.f16 {
        args.extend(["-ctk", "q8_0", "-ctv", "q8_0", "-fa", "on"].map(String::from));
    }
    if cards.images {
        args.extend(["--no-mmap", "--mmproj", r"C:\fake\projector.gguf"].map(String::from));
    }
    let devices: Vec<String> = (0..cards.cards).map(|i| format!("CUDA{i}")).collect();
    let margins_mib = (0..cards.cards).map(|i| if i == 0 && cards.images { 1223 } else { 256 }).collect();
    EnginePlan {
        key: key.into(),
        spec: ProcSpec {
            name: format!("engine-{key}"),
            exe: FAKE.into(),
            args,
            env: [
                ("CUDA_DEVICE_ORDER", "PCI_BUS_ID".to_string()),
                ("CUDA_VISIBLE_DEVICES", cards.seen.to_string()),
                ("FAKE_FIT_LOG", dir.join("fit.log").display().to_string()),
                ("FAKE_FIT_HOLDS", cards.holds.to_string()),
                ("FAKE_FIT_HOLDS_Q8", cards.holds_q8.to_string()),
                ("FAKE_FIT_MODE", cards.mode.to_string()),
                ("FAKE_ENGINE_LOG", dir.join("requests.jsonl").display().to_string()),
                ("FAKE_ENGINE_START_MS", server_start_ms.to_string()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            env_remove: vec![],
            cwd: None,
            health_url: Some(format!("{url}/health")),
            ready_timeout_s: 20,
            shutdown_post: None,
            startup_post: None,
        },
        url,
        label: format!("Model {key}"),
        ctx: ASKED,
        images: false,
        gpus_used: (0..cards.cards as u32).map(|index| Gpu { index, name: format!("GPU {index}"), ..gpu() }).collect(),
        gguf: format!(r"C:\fake\{key}.gguf").into(),
        slots: None,
        fallback: None,
        fit: Some(FitContext { exe: tool, target: ASKED, min: 32_768, step: 4096, devices, margins_mib }),
    }
}

struct Fixture {
    m: EngineManager,
    dir: tempfile::TempDir,
    port: u16,
    /// What is in use on the first card before a start: the desktop, or another program.
    used: Arc<AtomicU64>,
}

/// The models of the tests and what their tool does.
fn fixture(server_start_ms: u64) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let planner: Box<engine::Planner> = Box::new(move |key: &str, port: u16, _excluded: &[u32]| -> Result<EnginePlan> {
        let (cards, tool) = match key {
            "roomy" => (cards(400_000, 1), FIT.into()),
            "tight" => (cards(177_152, 1), FIT.into()),
            "several" => (cards(177_152, 2), FIT.into()),
            "several-none" => (cards(20_000, 2), FIT.into()),
            "none" => (cards(20_000, 1), FIT.into()),
            "f16" => (Cards { f16: true, holds_q8: 200_000, ..cards(100_000, 1) }, FIT.into()),
            "f16-roomy" => (Cards { f16: true, holds_q8: 200_000, ..cards(400_000, 1) }, FIT.into()),
            "images" => (Cards { images: true, ..cards(400_000, 1) }, FIT.into()),
            "blind" => (Cards { seen: "-1", ..cards(400_000, 1) }, FIT.into()),
            "no-tool" => (cards(177_152, 1), path.join("not-there").join("llama-fit-params.exe")),
            "crash" => (Cards { mode: "crash", ..cards(177_152, 1) }, FIT.into()),
            "silent" => (Cards { mode: "silent", ..cards(177_152, 1) }, FIT.into()),
            "damaged" => (Cards { mode: "damaged", ..cards(177_152, 1) }, FIT.into()),
            "bare-refusal" => (Cards { mode: "bare-refusal", ..cards(177_152, 2) }, FIT.into()),
            "no-server" => (cards(177_152, 1), FIT.into()),
            k => anyhow::bail!("unknown model «{k}»"),
        };
        let mut plan = plan_of(key, port, &path, tool, &cards, server_start_ms);
        if key == "no-server" {
            plan.spec.exe = r"C:\does\not\exist.exe".into();
        }
        Ok(plan)
    });
    let used = Arc::new(AtomicU64::new(300));
    let in_use = used.clone();
    let m = EngineManager::new(planner, Box::new(move || vec![(0, in_use.load(Ordering::Relaxed), 4096), (1, 300, 4096)]), dir.path());
    let port = support::serve(&m, None);
    Fixture { m, dir, port, used }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.m.stop();
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !done() {
        assert!(t0.elapsed() < Duration::from_secs(20), "{what}: not within 20 s");
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Fixture {
    /// Starts `key` and waits for the state to settle: running, or a failure.
    fn start(&self, key: &str) {
        self.m.choose(key);
        until(&format!("«{key}» settled"), || {
            let s = self.m.state();
            s.model.as_deref() == Some(key) && matches!(s.phase, Phase::Running | Phase::Error) || s.failed.is_some()
        });
    }

    fn manager_log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("manager.log")).unwrap_or_default()
    }

    fn tool_runs(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("fit.log")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn context_in_args(&self) -> Option<String> {
        let plan = self.m.running_plan()?;
        plan.spec.args.windows(2).find(|w| w[0] == "-c").map(|w| w[1].clone())
    }
}

/// The cards hold less than the plan asked: the engine starts with what they hold, rounded down to the step, and everything the
/// user sees says that context, also while it loads; a line says it is less than asked, and why. The tool got the plan's memory
/// arguments and cards, not the server's.
#[test]
fn the_engine_starts_with_the_context_the_cards_hold() {
    let b = fixture(1500);
    b.m.choose("tight");
    until("the load shows the fitted context", || b.m.state().loading.is_some_and(|l| l.context == 176_128));
    until("running", || b.m.state().phase == Phase::Running);
    let s = b.m.state();
    assert_eq!((s.model.as_deref(), s.context), (Some("tight"), Some(176_128)));
    let less = tr!(
        "Model tight parte con 176.128 token di contesto invece di 262.144: la memoria delle schede video non ne tiene di più.",
        "Model tight starts with 176,128 tokens of context instead of 262,144: the memory of the graphics cards holds no more."
    );
    assert!(s.notice.as_deref().is_some_and(|n| n.starts_with(&less)), "{:?}", s.notice);
    assert_eq!(b.context_in_args().as_deref(), Some("176128"), "the engine's own argument");
    let plan = b.m.running_plan().unwrap();
    assert_eq!((plan.ctx, plan.wanted_context()), (176_128, ASKED));
    assert!(plan.spec.args.windows(2).any(|w| w == ["-fit", "off"]), "the engine does not fit again: {:?}", plan.spec.args);
    assert_eq!(
        b.tool_runs(),
        ["-m C:\\fake\\tight.gguf -np 1 -ngl all -ctk q8_0 -ctv q8_0 -fa on -dev CUDA0 -c 0 -fitc 32768 -fitt 256 cards=0"],
        "the plan's cards and options, the context left to the tool"
    );
    assert!(b.manager_log().contains("\"event\":\"fit\"") && b.manager_log().contains("\"ctx\":176128"), "{}", b.manager_log());
}

/// Another program holds memory on the model's card: the line names the card and what is in use there, and what gives more context.
#[test]
fn the_line_names_the_program_that_holds_the_card() {
    let b = fixture(0);
    b.used.store(2300, Ordering::Relaxed);
    b.start("tight");
    let notice = b.m.state().notice.expect("the line");
    assert!(notice.contains(&tr!("sulla GPU 0 un altro programma sta usando 2,2 GB", "on the GPU 0 another program is using 2.2 GB")), "{notice}");
    assert!(notice.contains(&tr!("chiudi quel programma", "close that program")), "{notice}");
}

/// A model that started with less context than it asked starts again at the user's next choice, so that the fit measures the cards
/// again (the program that held them may be closed); one that got what it asked stays as it is.
#[test]
fn a_model_with_less_context_starts_again_at_the_next_choice() {
    let b = fixture(0);
    b.start("tight");
    b.m.reload_if_changed();
    until("started again", || b.tool_runs().len() == 2 && b.m.state().phase == Phase::Running);

    let b = fixture(0);
    b.start("roomy");
    b.m.reload_if_changed();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!((b.tool_runs().len(), b.m.state().phase), (1, Phase::Running));
}

/// The cards hold more than the plan asked: it starts with what it asked, and nothing is said.
#[test]
fn a_plan_the_cards_hold_starts_as_planned() {
    let b = fixture(0);
    b.start("roomy");
    let s = b.m.state();
    assert_eq!((s.context, b.context_in_args(), s.notice), (Some(ASKED), Some(ASKED.to_string()), None));
}

/// With several cards the tool gives up as soon as it had to lower the context: the engine asks about one context at a time and
/// starts with the largest the cards hold, the same as with one card.
#[test]
fn with_several_cards_the_largest_context_that_holds_is_looked_for() {
    let b = fixture(0);
    b.start("several");
    assert_eq!(b.m.state().context, Some(176_128));
    let runs = b.tool_runs();
    assert!(runs[0].contains("-dev CUDA0,CUDA1 -c 0 -fitc 32768"), "{runs:?}");
    assert!(runs[1..].iter().all(|r| r.contains(" -c ") && !r.contains("-fitc")) && runs.len() > 3, "{runs:?}");
}

/// A plan with the f16 cache whose whole target the cards do not hold takes the q8_0 cache, which holds more; where the f16 cache
/// holds the target it is kept and the tool is asked once.
#[test]
fn the_q8_cache_is_taken_when_it_holds_more_context() {
    let b = fixture(0);
    b.start("f16");
    let plan = b.m.running_plan().unwrap();
    assert_eq!((plan.ctx, plan.q8_cache()), (196_608, true), "{:?}", plan.spec.args);
    assert!(b.manager_log().contains("q8_0, more context than f16"), "{}", b.manager_log());

    let b = fixture(0);
    b.start("f16-roomy");
    let plan = b.m.running_plan().unwrap();
    assert_eq!((plan.ctx, plan.q8_cache(), b.tool_runs().len()), (ASKED, false, 1));
}

/// A model that reads images: the tool, which refuses the projector and the server's own options, is not given them.
#[test]
fn a_model_that_reads_images_is_fitted_without_its_projector() {
    let b = fixture(0);
    b.start("images");
    assert_eq!(b.m.state().context, Some(ASKED));
    let runs = b.tool_runs();
    assert!(runs.iter().all(|r| !r.contains("--mmproj") && !r.contains("--no-mmap") && r.contains("-fitt 1223")), "{runs:?}");
}

/// Not even the smallest context fits the cards: the model does not start, and does not move to the processor by itself (the user
/// chooses that); the failure says why and is not asked again. With one card the tool's refusal is final: it is asked once.
#[test]
fn a_model_the_cards_cannot_hold_does_not_start_and_says_why() {
    let sentence = tr!("Il modello non ci sta nella memoria libera delle schede video.", "The model does not fit in the free memory of the graphics cards.");
    for key in ["none", "several-none"] {
        let b = fixture(0);
        b.start(key);
        let s = b.m.state();
        let failed = s.failed.unwrap_or_else(|| panic!("«{key}» did not fail"));
        assert_eq!((s.phase, s.gpus.len(), failed.model.as_str(), failed.taken.as_deref()), (Phase::Error, 0, key, None));
        assert!(failed.reason.contains(&sentence), "{}", failed.reason);
        assert!(!b.manager_log().contains("\"event\":\"fallback\""), "{}", b.manager_log());
        let reply = support::post(&format!("http://127.0.0.1:{}/v1/chat/completions", b.port), &[("Content-Type", "application/json")], &json!({ "model": key, "messages": [] }).to_string());
        assert_eq!(support::code_of(&reply), 422, "it is not asked again");
    }
    let b = fixture(0);
    b.start("none");
    assert_eq!(b.tool_runs().len(), 1, "{:?}", b.tool_runs());

}

/// Another program holds 2.8 GB of the card and the model does not fit it: the failure says it as a card taken, naming the card and
/// what is in use, only when the room check says the model would stay on its cards without that program. When it does not, the
/// model is too big for them, whatever the other program holds, and nobody is blamed.
#[test]
fn another_program_is_blamed_for_a_model_that_does_not_fit_only_if_it_is_the_reason() {
    let sentence = tr!("Il modello non ci sta nella memoria libera delle schede video.", "The model does not fit in the free memory of the graphics cards.");
    let held = || {
        let b = fixture(0);
        b.used.store(2900, Ordering::Relaxed);
        b
    };

    let b = held();
    b.start("none");
    let failed = b.m.state().failed.expect("it did not start");
    assert_eq!(failed.taken, None, "no room check says the other program is the reason");
    assert!(failed.reason.contains(&sentence), "{}", failed.reason);

    let b = held();
    b.m.set_room_check(Box::new(|_, _, _| Ok(None)));
    b.start("none");
    assert_eq!(b.m.state().failed.and_then(|f| f.taken), None, "with that program gone it would not fit either");

    let b = held();
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    // The check before the start finds room; the one after the tool refused the model finds the card taken.
    b.m.set_room_check(Box::new(move |plan, lent, used| {
        let mut asked = seen.lock().unwrap();
        asked.push((plan.key.clone(), lent.to_vec(), used.to_vec()));
        Ok((asked.len() > 1).then(|| engine_cfg::CardsTaken { sentence: "the program is the reason".into(), cards: vec![0] }))
    }));
    b.start("none");
    let failed = b.m.state().failed.expect("it did not start");
    assert_eq!(failed.taken.as_deref(), Some("the program is the reason"));
    assert!(failed.reason.contains("the program is the reason"), "{}", failed.reason);
    let used = vec![(0, 2900, 4096), (1, 300, 4096)];
    assert_eq!(*asked.lock().unwrap(), vec![("none".to_string(), vec![], used.clone()), ("none".to_string(), vec![], used)]);
}

/// A tool that is missing, or that fails, or that says something else, or that does not see the model's cards (it would answer for
/// the RAM), is an error the user is told, and the model does not go to the processor behind it: the old estimate does not stand in
/// for the measure. The start of the engine itself failing is no case for the processor either.
#[test]
fn a_fit_that_cannot_be_had_is_an_error_and_not_a_fallback() {
    for (key, says) in [
        ("no-tool", tr!("Manca un file del motore", "A file of the engine is missing")),
        ("crash", tr!("Non riesco a misurare la memoria delle schede video.", "I can't measure the memory of the graphics cards.")),
        ("blind", tr!("Non riesco a misurare la memoria delle schede video.", "I can't measure the memory of the graphics cards.")),
        ("silent", tr!("Non riesco a leggere quanto contesto", "I can't read how much context")),
        ("no-server", tr!("avvio del motore", "starting the engine")),
    ] {
        let b = fixture(0);
        b.start(key);
        let s = b.m.state();
        let failed = s.failed.unwrap_or_else(|| panic!("«{key}» did not fail"));
        assert!(failed.reason.contains(&says), "«{key}»: {}", failed.reason);
        assert_eq!((s.phase, s.gpus.len()), (Phase::Error, 0), "«{key}»");
        assert!(!b.manager_log().contains("\"event\":\"fallback\""), "«{key}»: {}", b.manager_log());
    }
    let b = fixture(0);
    b.start("crash");
    let log = std::fs::read_to_string(b.dir.path().join("engine-crash.log")).unwrap();
    assert!(log.contains("llama-fit-params") && log.contains("driver version is insufficient"), "the engine's log keeps what the tool said: {log}");
    assert!(b.manager_log().contains("\"event\":\"fit\"") && b.manager_log().contains(&tr!("codice 3", "code 3")), "{}", b.manager_log());
    let b = fixture(0);
    b.start("blind");
    let log = std::fs::read_to_string(b.dir.path().join("engine-blind.log")).unwrap();
    assert!(log.contains("invalid device: CUDA0"), "{log}");
}

/// The tool's refusal that carries only its closing line (`failed to fit CLI arguments to free memory`) is the model not fitting,
/// not a measure that failed: the user reads that the model does not fit, and the card is not asked again.
#[test]
fn a_refusal_in_the_closing_words_alone_is_the_model_not_fitting() {
    let b = fixture(0);
    b.start("bare-refusal");
    let failed = b.m.state().failed.expect("a failed start");
    assert!(failed.reason.contains(&tr!("Il modello non ci sta nella memoria libera", "The model does not fit in the free memory")), "{}", failed.reason);
    assert!(!failed.reason.contains(&tr!("Non riesco a misurare", "I can't measure")), "{}", failed.reason);
}

/// A truncated model file: the user reads that the file is damaged or incomplete, with its name and what to do, not that the
/// memory could not be measured.
#[test]
fn a_damaged_model_file_is_told_with_its_name() {
    let b = fixture(0);
    b.start("damaged");
    let failed = b.m.state().failed.expect("a failed start");
    assert!(failed.reason.contains("damaged.gguf"), "{}", failed.reason);
    assert!(failed.reason.contains(&tr!("danneggiato o incompleto", "damaged or incomplete")), "{}", failed.reason);
    assert!(failed.reason.contains(&tr!("Scaricalo di nuovo", "Download it again")), "{}", failed.reason);
    assert!(!failed.reason.contains(&tr!("Non riesco a misurare", "I can't measure")), "{}", failed.reason);
    let log = std::fs::read_to_string(b.dir.path().join("engine-damaged.log")).unwrap();
    assert!(log.contains("is not within the file bounds"), "the engine's log keeps what the tool said: {log}");
}

/// The engine's projection of a plan on two cards, asked at the smallest context and at the largest, with the q8_0 cache that holds the
/// most: each card's model, context and compute buffer added. The tool is asked to print, with the cards named and the context given,
/// and no margin.
#[test]
fn the_projection_of_a_plan_is_asked_at_two_contexts() {
    let dir = tempfile::tempdir().unwrap();
    let two = Cards { f16: true, ..cards(400_000, 2) };
    let mut plan = plan_of("several", 1, dir.path(), FIT.into(), &two, 0);
    plan.spec.env.push(("FAKE_FIT_PRINT".into(), "10000:640:40000,3000:320:7000".into()));
    let answer = engine::check_fit(&plan, 32_768, 262_144, dir.path());
    let engine_cfg::FitCheck::Projected { margins_mib, tables } = answer else { panic!("{answer:?}") };
    assert_eq!(margins_mib, [256, 256]);
    assert_eq!(tables.len(), 1);
    assert!(tables[0].q8, "the cache that holds the most");
    assert_eq!((tables[0].at_small.clone(), tables[0].at_large.clone()), (vec![50_640, 10_320], vec![55_120, 12_560]));
    let runs = std::fs::read_to_string(dir.path().join("fit.log")).unwrap();
    assert!(runs.lines().all(|l| l.contains("-fitp on") && l.contains("-dev CUDA0,CUDA1") && !l.contains("-fitt")), "{runs}");
    assert_eq!(runs.lines().count(), 2, "{runs}");
    assert!(runs.lines().all(|l| l.contains("-ctk q8_0")), "{runs}");
}

/// A projection that cannot be had says why in the user's words, and is kept as such: a damaged file is named.
#[test]
fn a_projection_of_a_damaged_file_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let plan = plan_of("damaged", 1, dir.path(), FIT.into(), &Cards { mode: "damaged", ..cards(400_000, 2) }, 0);
    let answer = engine::check_fit(&plan, 32_768, 262_144, dir.path());
    let engine_cfg::FitCheck::Unreadable(sentence) = answer else { panic!("{answer:?}") };
    assert!(sentence.contains("damaged.gguf") && sentence.contains(&tr!("danneggiato o incompleto", "damaged or incomplete")), "{sentence}");
}

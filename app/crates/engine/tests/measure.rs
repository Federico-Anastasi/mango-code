//! The computer's measure with the fake engine (`fake-engine`): what is tried, the numbers it reads from the timings, the file, the
//! cancel, the engine that does not start, what it refuses to start beside, and the engine that comes back. No graphics cards and
//! no real model: the computer is a list of jobs.

use anyhow::{bail, Result};
use engine::measure::{Candidate, End, Measurer, State, Status, Step, World};
use engine::{EngineManager, Phase};
use engine_cfg::measure::{Again, Bandwidth, Computer, Conditions, File, Job, Outcome, Row, Store, Summary};
use engine_cfg::{EnginePlan, Gpu, Place, Vendor};
use mango_common::{Paths, ProcSpec};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FAKE: &str = env!("CARGO_BIN_EXE_fake-engine");
/// How long the engine must be quiet before a measure starts by itself, here.
const QUIET: Duration = Duration::from_millis(100);

fn card(i: u32) -> Gpu {
    Gpu { index: i, name: format!("Card {i}"), vendor: Vendor::Nvidia, memory_mib: 8192, shared_mib: 0, cuda_driver: Some((12, 6)), cc: Some((8, 6)), used_mib: None }
}

fn job(model: &str, cards: &[u32], threads: Option<u32>, today: bool) -> Job {
    Job {
        model: model.into(),
        label: model.to_uppercase(),
        place: Place { cards: cards.iter().map(|c| format!("Card {c}")).collect(), threads },
        today,
        skip: None,
        bytes: 1 << 30,
        read_per_token: 1 << 30,
        on_processor: cards.is_empty(),
    }
}

/// The computer of the tests: the jobs it would try, and what each one's engine is told through its environment.
struct Fake {
    log: PathBuf,
    jobs: Vec<Job>,
    env_of: Box<dyn Fn(&Job) -> Vec<(String, String)> + Send + Sync>,
    busy: Arc<Mutex<Option<String>>>,
    sending: Arc<AtomicBool>,
    /// The rows that are to be measured again, as the file says them today.
    stale: Arc<Mutex<Vec<Again>>>,
}

fn plan_of(key: &str, port: u16, log: &PathBuf, cards: &[u32], env: Vec<(String, String)>) -> EnginePlan {
    let url = format!("http://127.0.0.1:{port}");
    let mut all = vec![("FAKE_ENGINE_LOG".to_string(), log.display().to_string()), ("FAKE_ENGINE_CHUNK_MS".into(), "1".into())];
    all.extend(env);
    EnginePlan {
        key: key.into(),
        spec: ProcSpec {
            name: "engine".into(),
            exe: if key == "broken" { r"C:\does\not\exist.exe".into() } else { FAKE.into() },
            args: vec!["-m".into(), format!(r"C:\fake\{key}.gguf"), "--port".into(), port.to_string(), "-c".into(), "16384".into()],
            env: all,
            env_remove: vec![],
            cwd: None,
            health_url: Some(format!("{url}/health")),
            ready_timeout_s: 20,
            shutdown_post: None,
            startup_post: None,
        },
        url,
        label: key.to_uppercase(),
        ctx: 16384,
        images: false,
        gpus_used: cards.iter().map(|c| card(*c)).collect(),
        gguf: format!(r"C:\fake\{key}.gguf").into(),
        slots: None,
        fallback: None,
        fit: None,
    }
}

impl World for Fake {
    fn candidates(&self) -> Result<Vec<Candidate>> {
        Ok(["m1", "m2", "broken"].iter().map(|k| Candidate { key: k.to_string(), label: k.to_uppercase(), bytes: 1 << 30, default: *k == "m1" }).collect())
    }

    fn jobs(&self, models: &[String]) -> Result<Vec<Job>> {
        Ok(self.jobs.iter().filter(|j| models.contains(&j.model)).cloned().collect())
    }

    fn plan(&self, job: &Job, port: u16) -> Result<EnginePlan> {
        let cards: Vec<u32> = job.place.cards.iter().filter_map(|c| c.strip_prefix("Card ")?.parse().ok()).collect();
        Ok(plan_of(&job.model, port, &self.log, &cards, (self.env_of)(job)))
    }

    fn computer(&self) -> Result<Computer> {
        Ok(Computer { app_version: "0.0.0-test".into(), cpu: "Test CPU".into(), cores: 8, performance_cores: 8, ram_mib: 32768, power_plan: None, on_ac_power: None })
    }

    fn summary(&self, _: &File) -> Result<Summary> {
        Ok(Summary { again: self.stale.lock().unwrap().clone(), ..Summary::default() })
    }

    fn sending(&self) -> bool {
        self.sending.load(Ordering::SeqCst)
    }

    fn jobs_again(&self, again: &[Again]) -> Result<Vec<Job>> {
        again.iter().map(|a| self.jobs.iter().find(|j| j.model == a.model && j.place == a.place).cloned().ok_or_else(|| anyhow::anyhow!("no job for {}", a.model))).collect()
    }

    fn busy(&self) -> Option<String> {
        self.busy.lock().unwrap().clone()
    }

    fn bandwidth(&self, cancelled: &dyn Fn() -> bool) -> Option<Bandwidth> {
        (!cancelled()).then_some(Bandwidth { gib_s: 40.0, spread: 0.01 })
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    log: PathBuf,
    manager: EngineManager,
    measurer: Measurer,
    events: Arc<Mutex<Vec<State>>>,
    busy: Arc<Mutex<Option<String>>>,
    sending: Arc<AtomicBool>,
    stale: Arc<Mutex<Vec<Again>>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.measurer.shutdown();
        self.manager.stop();
    }
}

impl Fixture {
    fn new(jobs: Vec<Job>, env_of: impl Fn(&Job) -> Vec<(String, String)> + Send + Sync + 'static) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("engine.log");
        let planned = log.clone();
        let manager = EngineManager::new(
            Box::new(move |key: &str, port: u16, _: &[u32]| -> Result<EnginePlan> {
                match key {
                    "a" => Ok(plan_of("a", port, &planned, &[0], vec![])),
                    k => bail!("no model {k}"),
                }
            }),
            Box::new(Vec::new),
            dir.path(),
        );
        let busy = Arc::new(Mutex::new(None));
        let (sending, stale) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
        let world = Arc::new(Fake { log: log.clone(), jobs, env_of: Box::new(env_of), busy: busy.clone(), sending: sending.clone(), stale: stale.clone() });
        let paths = Paths { dist: dir.path().join("dist"), engines: dir.path().join("engines"), models: dir.path().join("models"), opencode: dir.path().join("o"), data: dir.path().join("data") };
        let events = Arc::new(Mutex::new(Vec::new()));
        let heard = events.clone();
        let measurer = Measurer::new(manager.clone(), world, Store::open(&paths), Box::new(move |s| heard.lock().unwrap().push(s.clone())));
        measurer.set_quiet(QUIET);
        Fixture { dir, log, manager, measurer, events, busy, sending, stale }
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("data").join(engine_cfg::measure::FILE)
    }

    fn run(&self, models: &[&str]) {
        self.measurer.start(models.iter().map(|m| m.to_string()).collect()).unwrap();
        self.wait_idle();
    }

    fn wait_idle(&self) {
        let t0 = Instant::now();
        while self.measurer.state().status != Status::Idle || self.measurer.state().end.is_none() {
            assert!(t0.elapsed() < Duration::from_secs(60), "the measure did not end: {:?}", self.measurer.state());
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn wait_for(&self, what: &str, done: impl Fn(&State) -> bool) {
        let t0 = Instant::now();
        while !done(&self.measurer.state()) {
            assert!(t0.elapsed() < Duration::from_secs(30), "{what}: {:?}", self.measurer.state());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The engines the fake started that are still there: the log of their starts says each one's process and when it began.
    fn alive(&self, prefix: &str) -> Vec<String> {
        let pids = std::fs::read_to_string(self.log.with_file_name("engine.log.pids")).unwrap_or_default();
        pids.lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|v| v["model"].as_str().is_some_and(|m| m.starts_with(prefix)))
            .filter(|v| v["pid"].as_u64().is_some_and(|pid| engine::loan::running_since(pid as u32).is_some() && engine::loan::running_since(pid as u32) == v["since"].as_u64()))
            .map(|v| v["model"].to_string())
            .collect()
    }

    fn started(&self, prefix: &str) -> usize {
        std::fs::read_to_string(self.log.with_file_name("engine.log.pids")).unwrap_or_default().lines().filter(|l| l.contains(&format!("\"model\":\"{prefix}"))).count()
    }

    fn rows(&self) -> Vec<Row> {
        Store::open(&Paths { data: self.dir.path().join("data"), ..empty_paths() }).unwrap().snapshot().rows.clone()
    }
}

fn empty_paths() -> Paths {
    Paths { dist: PathBuf::new(), engines: PathBuf::new(), models: PathBuf::new(), opencode: PathBuf::new(), data: PathBuf::new() }
}

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn write_of(row: &Row) -> (f64, f64) {
    match &row.outcome {
        Outcome::Measured { write, .. } => (write.per_s, write.spread),
        other => panic!("not measured: {other:?}"),
    }
}

// --- what is measured ------------------------------------------------------------------------------------------

#[test]
fn two_models_are_measured_with_the_median_of_the_repeats_and_the_file_says_what_the_state_says() {
    let f = Fixture::new(vec![job("m1", &[0], None, true), job("m2", &[], Some(8), true)], |_| env(&[("FAKE_ENGINE_DECODE_TOK_S", "10,30,20"), ("FAKE_ENGINE_PREFILL_TOK_S", "1000,2000,1500")]));
    f.manager.start("a", &mut |_| {}).unwrap();
    f.run(&["m1", "m2"]);

    let state = f.measurer.state();
    assert_eq!(state.end, Some(End::Finished), "{state:?}");
    assert_eq!((state.status, state.done, state.total), (Status::Idle, 2, 2));
    let rows = f.rows();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        let Outcome::Measured { read_1k, read_8k, write, drifted } = &row.outcome else { panic!("{row:?}") };
        assert_eq!((read_1k.per_s, write.per_s, *drifted), (1500.0, 20.0, false), "the median of three");
        assert_eq!(read_8k.map(|r| r.per_s), Some(1500.0), "the context holds 8k");
        assert!((write.spread - 1.0).abs() < 1e-9, "(30 - 10) / 20: {write:?}");
        assert_eq!(row.conditions.context, 16384);
    }
    assert_eq!(rows[0].place, Place { cards: vec!["Card 0".into()], threads: None });
    assert_eq!(rows[1].conditions.cards, []);
    assert_eq!(state.results, rows, "the state's results are what the file keeps");
    let kept = Store::open(&Paths { data: f.dir.path().join("data"), ..empty_paths() }).unwrap().snapshot();
    assert_eq!(kept.bandwidth.map(|b| b.gib_s), Some(40.0));
    assert_eq!(kept.computer.as_ref().map(|c| c.cpu.as_str()), Some("Test CPU"));
    assert_eq!(*f.measurer.file(), *kept);
}

#[test]
fn a_first_point_that_moved_more_than_the_repeats_is_said() {
    // the first answer is the warm-up, thrown away
    let moved = "100,100,100,100,100,100,100,100,100,100,1000";
    let f = Fixture::new(vec![job("m1", &[0], None, true)], move |_| env(&[("FAKE_ENGINE_PREFILL_TOK_S", moved)]));
    f.run(&["m1"]);
    let Outcome::Measured { read_1k, drifted, .. } = &f.rows()[0].outcome else { panic!() };
    assert_eq!((read_1k.per_s, read_1k.spread, *drifted), (100.0, 0.0, true));
}

#[test]
fn every_place_of_the_default_is_measured_and_a_place_that_does_not_fit_is_skipped_with_its_reason() {
    let mut skipped = job("m1", &[1], None, false);
    skipped.skip = Some("The model does not fit on that card.".into());
    let jobs = vec![job("m1", &[0], None, true), skipped, job("m1", &[0, 1, 2], None, false), job("m1", &[], Some(8), false), job("m1", &[], Some(14), false)];
    let speed = |j: &Job| match (j.place.cards.len(), j.place.threads) {
        (1, _) => "60",
        (3, _) => "90",
        (_, Some(8)) => "9",
        _ => "7",
    };
    let f = Fixture::new(jobs, move |j| env(&[("FAKE_ENGINE_DECODE_TOK_S", speed(j))]));
    f.run(&["m1"]);
    let rows = f.rows();
    assert_eq!(rows.len(), 5);
    let by = |cards: usize, threads: Option<u32>| rows.iter().find(|r| r.place.cards.len() == cards && r.place.threads == threads && matches!(r.outcome, Outcome::Measured { .. })).unwrap();
    assert_eq!(write_of(by(1, None)).0, 60.0);
    assert_eq!(write_of(by(3, None)).0, 90.0);
    assert_eq!(write_of(by(0, Some(8))).0, 9.0);
    assert_eq!(write_of(by(0, Some(14))).0, 7.0);
    let skipped_row = rows.iter().find(|r| matches!(r.outcome, Outcome::Skipped { .. })).unwrap();
    assert!(matches!(&skipped_row.outcome, Outcome::Skipped { reason } if reason == "The model does not fit on that card."));
    assert_eq!(f.started("m1"), 4, "no engine for the place that was skipped");
}

#[test]
fn a_model_whose_engine_does_not_start_is_an_outcome_and_the_others_are_measured() {
    let f = Fixture::new(vec![job("broken", &[0], None, true), job("m1", &[0], None, true)], |_| vec![]);
    f.run(&["broken", "m1"]);
    let rows = f.rows();
    assert!(matches!(&rows[0].outcome, Outcome::Failed { reason } if !reason.is_empty()), "{rows:?}");
    assert!(matches!(rows[1].outcome, Outcome::Measured { .. }));
    assert_eq!(f.measurer.state().end, Some(End::Finished));
}

#[test]
fn an_engine_that_falls_while_it_is_measured_is_an_outcome_of_that_model() {
    let f = Fixture::new(vec![job("m1", &[0], None, true), job("m2", &[0], None, true)], |j| if j.model == "m1" { env(&[("FAKE_ENGINE_EXIT_AFTER", "3")]) } else { vec![] });
    f.run(&["m1", "m2"]);
    let rows = f.rows();
    assert_eq!(rows.len(), 2);
    assert!(matches!(&rows[0].outcome, Outcome::Failed { reason } if reason == &mango_common::tr!("Il motore si è chiuso mentre misurava.", "The engine closed while measuring.")), "{rows:?}");
    assert!(matches!(rows[1].outcome, Outcome::Measured { .. }), "{rows:?}");
    assert_eq!(f.alive("m"), Vec::<String>::new());
}

// --- the engine of the user ------------------------------------------------------------------------------------

#[test]
fn the_engine_of_the_user_comes_back_when_the_measure_ends() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| vec![]);
    f.manager.start("a", &mut |_| {}).unwrap();
    assert_eq!(f.alive("a").len(), 1);
    f.run(&["m1"]);
    let s = f.manager.state();
    assert_eq!((s.phase, s.model.as_deref(), s.loans.len()), (Phase::Running, Some("a"), 0), "{s:?}");
    assert_eq!((f.started("a"), f.alive("m1").len(), f.alive("a").len()), (2, 0, 1), "the model of the user started again and the measure's is gone");
}

#[test]
fn a_request_that_comes_during_the_measure_waits_and_is_served_after() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_START_MS", "800")]));
    f.manager.start("a", &mut |_| {}).unwrap();
    f.measurer.start(vec!["m1".into()]).unwrap();
    f.wait_for("the measure has the cards", |s| s.step.is_some());
    let started = f.started("a");
    let (m, t0) = (f.manager.clone(), Instant::now());
    let asked = std::thread::spawn(move || m.acquire(Some("a")).map(|p| (p.key.clone(), t0.elapsed())));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!asked.is_finished(), "the request waits while the measure has the engine");
    assert_eq!(f.started("a"), started, "no engine of the manager started beside the measure");
    f.wait_idle();
    let (key, _) = asked.join().unwrap().unwrap();
    assert_eq!(key, "a");
}

// --- when it does not start --------------------------------------------------------------------------------------

#[test]
fn it_does_not_start_during_an_answer_a_loan_a_picture_a_move_or_another_measure() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_START_MS", "1500")]));
    f.manager.start("a", &mut |_| {}).unwrap();
    let start = || f.measurer.start(vec!["m1".into()]);

    let answer = f.manager.acquire(Some("a")).unwrap();
    let refused = start().unwrap_err();
    assert!(refused.0.contains(&mango_common::tr!("risposta", "answer")), "{refused}");
    drop(answer);

    *f.busy.lock().unwrap() = Some("The models are being moved.".into());
    assert_eq!(start().unwrap_err().0, "The models are being moved.");
    *f.busy.lock().unwrap() = None;

    let loan = f.manager.lend(Some(&[1]), engine::Requester { pid: None, who: "another program".into() }).unwrap();
    assert!(start().unwrap_err().0.contains(&mango_common::tr!("prestate", "lent")));
    f.manager.give_back(loan, &mut |_| {}).unwrap();

    assert!(f.measurer.start(vec!["unknown".into()]).is_err() && f.measurer.start(vec![]).is_err());
    assert_eq!(f.started("m"), 0, "nothing was started by a refusal");

    start().unwrap();
    assert!(start().unwrap_err().0.contains(&mango_common::tr!("già in corso", "already in progress")));
    f.wait_idle();
}

// --- the cancel ------------------------------------------------------------------------------------------------

/// The measure is cancelled a moment after `step` is reached: it ends within 2 seconds, no engine of the measure is left,
/// the engine of the user is back and the file is as it was.
fn cancelled_at(step: Step, extra_env: Vec<(String, String)>) {
    let f = Fixture::new(vec![job("m1", &[0], None, true), job("m2", &[0], None, true)], {
        let extra = extra_env.clone();
        move |j| if j.model == "m2" { extra.clone() } else { vec![] }
    });
    f.manager.start("a", &mut |_| {}).unwrap();
    f.measurer.start(vec!["m1".into(), "m2".into()]).unwrap();
    f.wait_for("the second model reaches the step", |s| s.model.as_deref() == Some("m2") && s.step == Some(step));
    std::thread::sleep(Duration::from_millis(300));
    let before = std::fs::read_to_string(f.file()).unwrap();
    let t0 = Instant::now();
    f.measurer.cancel();
    f.wait_for("the engine of the measure is gone", |s| s.status != Status::Measuring);
    assert!(t0.elapsed() < Duration::from_secs(2), "the cancel took {:?}", t0.elapsed());
    f.wait_idle();
    assert_eq!(f.measurer.state().end, Some(End::Cancelled));
    assert_eq!(f.alive("m"), Vec::<String>::new(), "no engine of the measure is left");
    assert_eq!(std::fs::read_to_string(f.file()).unwrap(), before, "the file is as it was when the cancel came");
    assert_eq!(f.rows().len(), 1, "the first model was done, the second left nothing");
    let s = f.manager.state();
    assert_eq!((s.phase, s.model.as_deref()), (Phase::Running, Some("a")), "the engine of the user is back: {s:?}");
}

#[test]
fn a_cancel_while_the_model_loads_ends_within_two_seconds_and_leaves_nothing() {
    cancelled_at(Step::Loading, env(&[("FAKE_ENGINE_START_MS", "20000")]));
}

#[test]
fn a_cancel_while_it_reads_ends_within_two_seconds_and_leaves_nothing() {
    cancelled_at(Step::Reading, env(&[("FAKE_ENGINE_READ_MS", "20")]));
}

#[test]
fn a_cancel_while_it_writes_ends_within_two_seconds_and_leaves_nothing() {
    let dir = std::env::temp_dir().join(format!("measure-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("script.json");
    std::fs::write(&script, r#"[{"words": 1000}]"#).unwrap();
    cancelled_at(Step::Writing, env(&[("FAKE_ENGINE_SCRIPT", script.to_str().unwrap()), ("FAKE_ENGINE_WRITE_MS", "40")]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_app_that_closes_during_the_measure_leaves_no_process() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_READ_MS", "20")]));
    f.manager.start("a", &mut |_| {}).unwrap();
    f.measurer.start(vec!["m1".into()]).unwrap();
    f.wait_for("it reads", |s| s.step == Some(Step::Reading));
    f.measurer.shutdown();
    assert_eq!(f.measurer.state().status, Status::Idle);
    assert_eq!(f.alive("m"), Vec::<String>::new(), "the measure's engine is gone");
    assert_eq!(f.alive("a"), Vec::<String>::new(), "the app ends: the user's model is not started again");
}

#[test]
fn two_starts_at_the_same_moment_make_one_measure() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_START_MS", "300")]));
    let outcomes: Vec<bool> = std::thread::scope(|scope| {
        let starts: Vec<_> = (0..4).map(|_| scope.spawn(|| f.measurer.start(vec!["m1".into()]).is_ok())).collect();
        starts.into_iter().map(|s| s.join().unwrap()).collect()
    });
    assert_eq!(outcomes.iter().filter(|ok| **ok).count(), 1, "{outcomes:?}");
    f.wait_idle();
    assert_eq!(f.started("m"), 1, "one engine of the measure");
}

#[test]
fn while_it_measures_no_other_program_borrows_the_cards() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_READ_MS", "20")]));
    f.measurer.start(vec!["m1".into()]).unwrap();
    f.wait_for("it reads", |s| s.step == Some(Step::Reading));
    let refused = f.manager.lend(Some(&[0]), engine::Requester { pid: None, who: "a picture".into() }).unwrap_err();
    assert!(refused.to_string().contains(&mango_common::tr!("misurando", "measured")), "{refused}");
    assert!(f.measurer.busy().is_some(), "a move or an update asks the measure and waits");
    f.measurer.cancel();
    f.wait_idle();
    let loan = f.manager.lend(Some(&[0]), engine::Requester { pid: None, who: "a picture".into() }).expect("after the measure the cards are lent again");
    f.manager.give_back(loan, &mut |_| {}).unwrap();
    assert!(f.measurer.busy().is_none());
}

#[test]
fn a_failed_try_keeps_the_numbers_measured_before() {
    let fall = Arc::new(Mutex::new(false));
    let falls = fall.clone();
    let f = Fixture::new(vec![job("m1", &[0], None, true)], move |_| if *falls.lock().unwrap() { env(&[("FAKE_ENGINE_EXIT_AFTER", "1")]) } else { vec![] });
    f.run(&["m1"]);
    let before = f.rows();
    assert!(matches!(before[0].outcome, Outcome::Measured { .. }) && before[0].read_per_token == Some(1 << 30), "{before:?}");
    *fall.lock().unwrap() = true;
    f.run(&["m1"]);
    assert!(matches!(f.measurer.state().results[0].outcome, Outcome::Failed { .. }), "the measure says the try failed");
    assert_eq!(f.rows(), before, "the file keeps the numbers");
}

#[test]
fn the_models_come_before_the_choice_and_the_measure_tells_its_tries_in_order() {
    let f = Fixture::new(vec![job("m1", &[0], None, true), job("m1", &[], Some(8), false), job("m2", &[0], None, true)], |_| vec![]);
    let candidates = f.measurer.candidates().unwrap();
    let m1 = candidates.iter().find(|c| c.key == "m1").unwrap();
    let m2 = candidates.iter().find(|c| c.key == "m2").unwrap();
    assert!(m1.default && !m2.default);
    f.run(&["m1", "m2"]);
    let first = f.events.lock().unwrap().first().cloned().unwrap();
    let tries: Vec<(&str, &Place)> = first.tries.iter().map(|t| (t.model.as_str(), &t.place)).collect();
    assert_eq!(tries, [("m1", &job("m1", &[0], None, true).place), ("m1", &job("m1", &[], Some(8), false).place), ("m2", &job("m2", &[0], None, true).place)]);
    assert_eq!((first.total, f.measurer.state().total), (3, 3));
}

// --- the events ------------------------------------------------------------------------------------------------

#[test]
fn every_change_is_told_once_in_order_and_the_last_is_the_state() {
    let f = Fixture::new(vec![job("m1", &[0], None, true), job("m2", &[], Some(8), true)], |_| vec![]);
    f.run(&["m1", "m2"]);
    let events = f.events.lock().unwrap().clone();
    assert!(events.len() >= 8, "{} events", events.len());
    assert!(events.windows(2).all(|w| w[1].revision == w[0].revision + 1), "in order and none missing: {:?}", events.iter().map(|e| e.revision).collect::<Vec<_>>());
    assert_eq!(events.last().unwrap(), &f.measurer.state());
    assert_eq!(events.first().unwrap().status, Status::Measuring);
    let statuses: Vec<Status> = events.iter().map(|e| e.status).collect();
    let (restoring, idle) = (statuses.iter().position(|s| *s == Status::Restoring).unwrap(), statuses.iter().rposition(|s| *s == Status::Idle).unwrap());
    assert!(restoring < idle && statuses[..restoring].iter().all(|s| *s == Status::Measuring));
    let done: Vec<u32> = events.iter().map(|e| e.done).collect();
    assert!(done.windows(2).all(|w| w[0] <= w[1]) && *done.last().unwrap() == 2);
    assert_eq!(events.last().unwrap().results, f.rows());
}

#[test]
fn what_it_would_try_comes_with_an_estimate_before_it_starts() {
    let f = Fixture::new(vec![job("m1", &[0], None, true), job("m1", &[], Some(8), false)], |_| vec![]);
    let plan = f.measurer.plan(&["m1".to_string()]).unwrap();
    assert_eq!(plan.jobs.len(), 2);
    assert!(plan.estimated_seconds > 0 && plan.jobs.iter().map(|j| j.estimated_seconds).sum::<u64>() == plan.estimated_seconds);
    assert!(f.measurer.state().status == Status::Idle && f.started("m") == 0, "planning starts nothing");
}

#[test]
fn a_file_that_cannot_be_used_keeps_the_measure_from_starting_and_is_not_touched() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    let file = dir.path().join("data").join(engine_cfg::measure::FILE);
    std::fs::write(&file, r#"{ "version": 99 }"#).unwrap();
    let manager = EngineManager::new(Box::new(|_: &str, _: u16, _: &[u32]| bail!("no model")), Box::new(Vec::new), dir.path());
    let busy = Arc::new(Mutex::new(None));
    let world = Arc::new(Fake { log: dir.path().join("engine.log"), jobs: vec![], env_of: Box::new(|_| vec![]), busy, sending: Arc::new(AtomicBool::new(false)), stale: Arc::new(Mutex::new(Vec::new())) });
    let paths = Paths { data: dir.path().join("data"), ..empty_paths() };
    let measurer = Measurer::new(manager, world, Store::open(&paths), Box::new(|_| {}));
    let refused = measurer.start(vec!["m1".into()]).unwrap_err();
    assert!(refused.0.len() > 20, "{refused}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{ "version": 99 }"#);
}

// --- the measure that starts by itself -------------------------------------------------------------------------------

/// A row of the file to be measured again, which would be taken under a context of `context` tokens today.
fn stale(model: &str, cards: &[u32], threads: Option<u32>, context: u32) -> Again {
    let place = job(model, cards, threads, true).place;
    Again { model: model.into(), place, today: true, now: Conditions { cards: Vec::new(), engine: "engine".into(), context, args: Vec::new() } }
}

impl Fixture {
    /// The file's rows were worked out again: what `refresh` does when the file or the choices change.
    fn changed(&self, rows: Vec<Again>) {
        *self.stale.lock().unwrap() = rows;
        self.measurer.refresh();
    }

    fn wait_started(&self, prefix: &str, engines: usize) {
        let t0 = Instant::now();
        while self.started(prefix) < engines {
            assert!(t0.elapsed() < Duration::from_secs(30), "{prefix}: {} engines of {engines}: {:?}", self.started(prefix), self.measurer.state());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Long enough for a measure that was going to start by itself to have started.
    fn quiet_for_a_while(&self) {
        std::thread::sleep(QUIET * 8);
    }
}

#[test]
fn with_the_sending_on_the_rows_to_measure_again_are_measured_by_themselves_and_only_those() {
    let f = Fixture::new(vec![job("m1", &[0], None, true), job("m1", &[], Some(8), false), job("m2", &[], Some(8), true)], |_| vec![]);
    f.manager.start("a", &mut |_| {}).unwrap();
    f.sending.store(true, Ordering::SeqCst);
    f.changed(vec![stale("m1", &[], Some(8), 4096)]);
    f.wait_started("m1", 1);
    f.wait_idle();

    let state = f.measurer.state();
    assert_eq!((state.end.clone(), state.automatic, state.total), (Some(End::Finished), true, 1), "{state:?}");
    assert!(f.events.lock().unwrap().iter().all(|e| e.automatic), "it says that it started by itself from the first change");
    let rows = f.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!((rows[0].model.as_str(), &rows[0].place), ("m1", &job("m1", &[], Some(8), false).place));
    assert_eq!((f.started("m1"), f.started("m2")), (1, 0), "the other places and models were not tried");
    let manager = f.manager.state();
    assert_eq!((manager.phase, manager.model.as_deref()), (Phase::Running, Some("a")), "the model of the user is back: {manager:?}");
}

#[test]
fn a_measure_the_user_starts_is_not_automatic() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| vec![]);
    f.run(&["m1"]);
    assert!(!f.measurer.state().automatic);
}

#[test]
fn without_the_sending_nothing_starts_and_turning_it_on_starts_it() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| vec![]);
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.quiet_for_a_while();
    assert_eq!((f.started("m"), f.measurer.state().end), (0, None), "the row waits and the user decides");
    f.sending.store(true, Ordering::SeqCst);
    f.measurer.consider_again();
    f.wait_started("m1", 1);
    f.wait_idle();
}

#[test]
fn without_rows_to_measure_again_nothing_starts() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| vec![]);
    f.sending.store(true, Ordering::SeqCst);
    f.changed(vec![]);
    f.quiet_for_a_while();
    assert_eq!((f.started("m"), f.measurer.state().end), (0, None));
}

#[test]
fn it_waits_for_the_engine_to_be_free_and_then_starts_without_being_asked() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| vec![]);
    f.manager.start("a", &mut |_| {}).unwrap();
    f.sending.store(true, Ordering::SeqCst);
    let answer = f.manager.acquire(Some("a")).unwrap();
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.quiet_for_a_while();
    assert_eq!(f.started("m"), 0, "an answer is being written");
    drop(answer);
    f.wait_started("m1", 1);
    f.wait_idle();
    assert_eq!(f.measurer.state().end, Some(End::Finished));
}

#[test]
fn a_change_is_tried_once_and_the_next_change_is_tried_again() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| vec![]);
    f.sending.store(true, Ordering::SeqCst);
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.wait_started("m1", 1);
    f.wait_idle();
    // the row stays to be measured again (as when the conditions of the try differ from today's): it is not tried in a loop
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.quiet_for_a_while();
    assert_eq!(f.started("m1"), 1);
    f.changed(vec![stale("m1", &[0], None, 8192)]);
    f.wait_started("m1", 2);
    f.wait_idle();
}

#[test]
fn a_try_that_failed_is_not_tried_again_for_the_same_change() {
    let f = Fixture::new(vec![job("broken", &[0], None, true)], |_| vec![]);
    f.sending.store(true, Ordering::SeqCst);
    f.changed(vec![stale("broken", &[0], None, 4096)]);
    f.wait_idle();
    assert!(matches!(f.measurer.state().results[0].outcome, Outcome::Failed { .. }));
    let ended = f.measurer.state().revision;
    f.changed(vec![stale("broken", &[0], None, 4096)]);
    f.quiet_for_a_while();
    assert_eq!(f.measurer.state().revision, ended, "nothing started again");
}

#[test]
fn the_user_cancelling_it_is_not_asked_again_for_the_same_change() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_READ_MS", "20")]));
    f.sending.store(true, Ordering::SeqCst);
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.wait_for("it reads", |s| s.step == Some(Step::Reading));
    f.measurer.cancel();
    f.wait_idle();
    assert_eq!(f.measurer.state().end, Some(End::Cancelled));
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.quiet_for_a_while();
    assert_eq!(f.started("m1"), 1);
}

#[test]
fn a_request_that_comes_while_it_measures_by_itself_is_served_and_the_measure_gives_way_and_tries_later() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_READ_MS", "20")]));
    f.manager.start("a", &mut |_| {}).unwrap();
    f.sending.store(true, Ordering::SeqCst);
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.wait_for("it reads", |s| s.step == Some(Step::Reading));

    let t0 = Instant::now();
    let answer = std::thread::scope(|scope| scope.spawn(|| f.manager.acquire(Some("a")).map(|permit| (permit, t0.elapsed()))).join().unwrap());
    let (permit, waited) = answer.expect("the request is served");
    assert!(waited < Duration::from_secs(10), "it waited {waited:?} for a measure that gives way");
    f.wait_idle();
    assert_eq!(f.measurer.state().end, Some(End::Yielded), "{:?}", f.measurer.state());
    assert_eq!(f.alive("m"), Vec::<String>::new(), "no engine of the measure is left");
    let manager = f.manager.state();
    assert_eq!((manager.phase, manager.model.as_deref()), (Phase::Running, Some("a")));

    drop(permit);
    std::thread::sleep(QUIET * 4);
    assert_eq!(f.started("m1"), 1, "not at once: the quiet after giving way is longer");
    f.wait_started("m1", 2);
    f.measurer.cancel();
    f.wait_idle();
}

#[test]
fn a_loan_of_the_cards_asked_meanwhile_is_told_to_try_again_and_the_measure_gives_way() {
    let f = Fixture::new(vec![job("m1", &[0], None, true)], |_| env(&[("FAKE_ENGINE_READ_MS", "20")]));
    f.sending.store(true, Ordering::SeqCst);
    f.changed(vec![stale("m1", &[0], None, 4096)]);
    f.wait_for("it reads", |s| s.step == Some(Step::Reading));
    let refused = f.manager.lend(Some(&[0]), engine::Requester { pid: None, who: "a picture".into() }).unwrap_err();
    assert!(refused.to_string().contains(&mango_common::tr!("riprova", "try again")), "{refused}");
    f.wait_idle();
    assert_eq!(f.measurer.state().end, Some(End::Yielded));
    let loan = f.manager.lend(Some(&[0]), engine::Requester { pid: None, who: "a picture".into() }).expect("the cards are free after it gave way");
    f.manager.give_back(loan, &mut |_| {}).unwrap();
}

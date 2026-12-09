//! The measure of the computer: on request, each chosen model is started the way the app starts it, at each place worth trying,
//! and timed with a fixed text (`bench`): tokens read and written each second, from the engine's own `timings`, each point
//! repeated and the median kept. Meanwhile the manager is not in use: the cards are lent to the measure (`lend`), the requests wait,
//! and when the measure ends, is cancelled or fails the model that was running starts again (`give_back`).
//!
//! A measure also starts by itself (`again`): when the user turned the sending of the measures on and rows of the file are to be
//! measured again, it measures only those once the engine has been free for a while, and it gives the cards back to whoever asks for
//! them.
//!
//! The state changes in steps and every change is announced (`on_change`): who changes it says so, nobody asks. The numbers go
//! in `measure.json` (`engine_cfg::measure`) as each model at each place is done, so a cancel keeps what was done and writes
//! nothing of the try in progress.

mod again;
mod bandwidth;

use crate::{bench, EngineManager, LoadStopped, PublicState, Requester, Running};
use anyhow::Result;
use engine_cfg::measure::{self, estimate, Advice, Again, Bandwidth, Conditions, File, Job, Outcome, Rate, Row, RowView, Store, Summary, NOISE_FLOOR, REPEATS};
use engine_cfg::{EnginePlan, Place};
use mango_common::{tr, user_phrase};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The text every model reads: fixed, so that two measures read the same words. It is repeated to reach the tokens a point asks for.
const TEXT: &str = include_str!("measure/text.txt");
/// How often a request in progress looks at the cancel. A cancel takes effect within this and the time the engine takes to die.
const POLL: Duration = Duration::from_millis(50);
/// The tokens of the prompt of the point that measures writing: it only has to be short.
const WRITE_PROMPT_TOKENS: usize = 100;
/// What the context must leave free after the answer, for the question and the conversation format (`bench::tokens_for_point`).
const MARGIN_TOKENS: u32 = 512;
/// How long a request that failed waits for the engine's process to end, to tell a crash from a wrong answer. Arbitrary:
/// a process that is dying is gone well within it.
const EXIT_WAIT: Duration = Duration::from_secs(2);
/// How long the end of the app waits for a measure to stop.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(30);
/// The tokens of the request made before the points and thrown away: it pays for what only the first request costs (the
/// weights read from the disk, the kernels set up the first time).
const WARM_UP_TOKENS: usize = 64;
/// The longest a single request of the measure may take before the try is given up: a place so slow is not worth measuring.
/// Arbitrary: far above what any model that runs here takes for 8,000 tokens.
const REQUEST_LIMIT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Idle,
    Measuring,
    /// The measure is over and the model that was running starts again.
    Restoring,
}

/// What the measure is doing in the model at the place now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Memory,
    Loading,
    Reading,
    ReadingLong,
    Writing,
}

/// How the last measure ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum End {
    Finished,
    Cancelled,
    /// A measure that started by itself stopped because someone asked for the engine or the cards.
    Yielded,
    /// `reason`: the sentence for the user.
    Failed { reason: String },
}

/// The measure as the interface shows it (`computer.measureState`, and the event `mango-measure` at every change).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct State {
    /// Grows with every change: the events arrive in order and the state after the last is the state asked.
    pub revision: u64,
    pub status: Status,
    /// What is measured now, and where.
    pub model: Option<String>,
    pub label: Option<String>,
    pub place: Option<Place>,
    pub step: Option<Step>,
    /// The tries done and the tries to make, of this measure.
    pub done: u32,
    pub total: u32,
    /// An estimate of the seconds left, from the bytes to load and the tokens to read and write (`estimate`).
    pub estimated_seconds_left: Option<u64>,
    /// The rows that arrived in this measure (the ones in `measure.json` that were taken now), the last measure's after it ended.
    pub results: Vec<Row>,
    /// The tries of this measure, in order (more than one for the default model): the one at `done` is under way while
    /// `model` is set, those after it wait.
    pub tries: Vec<Try>,
    /// Every row of `measure.json` with whether it holds today (`Summary::rows`): the measures made before, also after a
    /// restart of the app.
    pub rows: Vec<RowView>,
    /// How the last measure ended; `None` while one is under way and before the first.
    pub end: Option<End>,
    /// The measure under way, or the last one, started by itself (`again`) and not by the user.
    pub automatic: bool,
}

impl State {
    fn idle() -> State {
        State { revision: 0, status: Status::Idle, model: None, label: None, place: None, step: None, done: 0, total: 0, estimated_seconds_left: None, results: Vec::new(), tries: Vec::new(), rows: Vec::new(), end: None, automatic: false }
    }
}

/// A model at a place, as a measure will try it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Try {
    pub model: String,
    pub label: String,
    pub place: Place,
}

/// A model of the computer the measure can try: present, local, and one that runs here.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    pub key: String,
    pub label: String,
    /// What loading it reads, in bytes.
    pub bytes: u64,
    /// The model the app starts first: it is also tried at the other places.
    pub default: bool,
}

/// What a measure would try, with the estimate for each, before it starts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub jobs: Vec<Planned>,
    /// An estimate, in seconds, of the whole measure.
    pub estimated_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Planned {
    #[serde(flatten)]
    pub job: Job,
    pub estimated_seconds: u64,
}

/// The sentence for the user when the measure does not start.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// What the measure asks of the app around it.
pub trait World: Send + Sync {
    /// The models that can be measured on this computer.
    fn candidates(&self) -> Result<Vec<Candidate>>;
    /// What to try for `models`: each where the choices put it, the default model also at the other places.
    fn jobs(&self, models: &[String]) -> Result<Vec<Job>>;
    /// The plan to start for `job` on `port`: the user's own when `job.today`, otherwise the model at `job.place`.
    fn plan(&self, job: &Job, port: u16) -> Result<EnginePlan>;
    /// The computer as the file keeps it.
    fn computer(&self) -> Result<measure::Computer>;
    /// What the rows of `file` say today: which hold, the speeds the views show, the advice (`engine_cfg::measure::summary`).
    fn summary(&self, file: &File) -> Result<Summary>;
    /// Whether the user turned the sending of the measures on: only then does a measure start by itself.
    fn sending(&self) -> bool;
    /// What to try to measure again the rows `again` names (`engine_cfg::measure::jobs_again`).
    fn jobs_again(&self, again: &[Again]) -> Result<Vec<Job>>;
    /// A sentence for the user if something else keeps the measure from starting: a picture being made, the models being moved,
    /// the engine of another computer in use.
    fn busy(&self) -> Option<String>;
    /// The bandwidth of the memory, `None` if `cancelled` said so.
    fn bandwidth(&self, cancelled: &dyn Fn() -> bool) -> Option<Bandwidth> {
        bandwidth::measure(bandwidth::BUFFER, cancelled)
    }
}

/// Why a try stopped before it had numbers.
enum Interrupt {
    Cancelled,
    /// The sentence for the user.
    Failed(String),
}

struct Inner {
    manager: EngineManager,
    world: Arc<dyn World>,
    /// The file, or the sentence that says why it cannot be used.
    store: Result<Store, String>,
    state: Mutex<State>,
    /// Told at every change of the state.
    changed: Condvar,
    /// One change at a time is announced: the events go out in the order of the revisions.
    announcing: Mutex<()>,
    on_change: Box<dyn Fn(&State) + Send + Sync>,
    cancel: AtomicBool,
    /// The app is ending: the model that was running is not started again.
    quitting: AtomicBool,
    /// What the file says today, worked out again in the background (`refresh`); the last one asked is the one kept.
    summary: Mutex<Arc<Summary>>,
    generation: AtomicU64,
    /// One `start` at a time: the checks and the loan are taken together.
    starting: Mutex<()>,
    /// The measure under way started by itself, and how many asks the manager had counted (`EngineManager::demands`) when it began:
    /// one more is somebody who wants the engine.
    automatic: AtomicBool,
    demands_at_start: AtomicU64,
    /// Tells the thread that starts measures by itself that something changed.
    wake: mpsc::Sender<()>,
    /// How long the engine must be quiet before a measure starts by itself, and what that thread remembers (`again`).
    quiet_ms: AtomicU64,
    remembered: Mutex<again::Memory>,
}

#[derive(Clone)]
pub struct Measurer(Arc<Inner>);

impl Measurer {
    /// `store`: the file, read once; an error is the sentence that says why the measure does not start. `on_change`: told after
    /// every change of the state, in order.
    pub fn new(manager: EngineManager, world: Arc<dyn World>, store: Result<Store>, on_change: Box<dyn Fn(&State) + Send + Sync>) -> Measurer {
        let (wake, woken) = mpsc::channel();
        let told = wake.clone();
        // Whatever changes in the manager restarts the wait of a measure that starts by itself: the engine is free when nothing
        // has changed for a while.
        manager.add_change_observer(Box::new(move || {
            let _ = told.send(());
        }));
        let m = Measurer(Arc::new(Inner {
            manager,
            world,
            store: store.map_err(|e| user_phrase(&e)),
            state: Mutex::new(State::idle()),
            changed: Condvar::new(),
            announcing: Mutex::new(()),
            on_change,
            cancel: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
            summary: Mutex::new(Arc::new(Summary::default())),
            generation: AtomicU64::new(0),
            starting: Mutex::new(()),
            automatic: AtomicBool::new(false),
            demands_at_start: AtomicU64::new(0),
            wake,
            quiet_ms: AtomicU64::new(again::QUIET.as_millis() as u64),
            remembered: Mutex::new(again::Memory::default()),
        }));
        again::spawn(Arc::downgrade(&m.0), woken);
        m.refresh();
        m
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn state(&self) -> State {
        self.lock().clone()
    }

    /// Changes the state and announces the change.
    fn set(&self, change: impl FnOnce(&mut State)) {
        let _one_at_a_time = self.0.announcing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = {
            let mut s = self.lock();
            change(&mut s);
            s.revision += 1;
            s.clone()
        };
        self.0.changed.notify_all();
        (self.0.on_change)(&state);
    }

    /// What `measure.json` says now; empty when the file cannot be used.
    pub fn file(&self) -> Arc<File> {
        self.0.store.as_ref().map_or_else(|_| Arc::new(File::default()), Store::snapshot)
    }

    /// The file itself, to take or remove advice (`engine_cfg::measure::apply`), or the sentence that says why there is none.
    pub fn store(&self) -> Result<&Store, Refused> {
        self.0.store.as_ref().map_err(|reason| Refused(reason.clone()))
    }

    /// What the file says today, as the last `refresh` worked it out.
    pub fn summary(&self) -> Arc<Summary> {
        self.0.summary.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn advice(&self) -> Vec<Advice> {
        self.summary().advice.clone()
    }

    /// The file or the choices changed: what the file says is worked out again in the background (the plans it needs read the
    /// disk), and the rows of the state follow when it is done. Called by whoever changed them, never by a read.
    pub fn refresh(&self) {
        let generation = self.0.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.clone();
        if let Err(e) = std::thread::Builder::new().name("measure summary".into()).spawn(move || me.summarize(generation)) {
            self.0.manager.log(serde_json::json!({ "event": "measure summary", "error": e.to_string() }));
        }
    }

    fn summarize(&self, generation: u64) {
        let summary = match &self.0.store {
            Ok(store) => self.0.world.summary(&store.snapshot()).unwrap_or_else(|e| {
                self.0.manager.log(serde_json::json!({ "event": "measure summary", "error": format!("{e:#}") }));
                Summary::default()
            }),
            Err(_) => Summary::default(),
        };
        if self.0.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let rows = summary.rows.clone();
        *self.0.summary.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(summary);
        if self.lock().rows != rows {
            self.set(|s| s.rows = rows);
        }
        let _ = self.0.wake.send(());
    }

    /// The models that can be measured.
    pub fn candidates(&self) -> Result<Vec<Candidate>> {
        self.0.world.candidates()
    }

    /// What measuring `models` would try and how long it would take, as an estimate. Nothing starts.
    pub fn plan(&self, models: &[String]) -> Result<Plan> {
        let file = self.file();
        let jobs: Vec<Planned> = self.0.world.jobs(models)?.into_iter().map(|job| Planned { estimated_seconds: estimate::seconds(&job, &file), job }).collect();
        Ok(Plan { estimated_seconds: jobs.iter().map(|j| j.estimated_seconds).sum(), jobs })
    }

    /// Starts measuring `models` and answers at once; the measure goes on in a thread of its own and tells every step.
    pub fn start(&self, models: Vec<String>) -> Result<(), Refused> {
        let _one_at_a_time = self.0.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let store = self.store()?;
        self.refuse_if_not_free()?;
        let known = self.0.world.candidates().map_err(|e| Refused(user_phrase(&e)))?;
        if models.is_empty() {
            return Err(Refused(tr!("Scegli almeno un modello da misurare.", "Choose at least one model to measure.")));
        }
        if let Some(unknown) = models.iter().find(|m| !known.iter().any(|k| k.key == **m)) {
            return Err(Refused(tr!("Il modello «{unknown}» non si può misurare qui.", "The model «{unknown}» cannot be measured here.")));
        }
        let jobs = self.0.world.jobs(&models).map_err(|e| Refused(user_phrase(&e)))?;
        self.launch(store, jobs, false)
    }

    /// Starts measuring again the rows `again` names, as a measure that started by itself.
    fn start_again(&self, again: &[Again]) -> Result<(), Refused> {
        let _one_at_a_time = self.0.starting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let store = self.store()?;
        self.refuse_if_not_free()?;
        let jobs = self.0.world.jobs_again(again).map_err(|e| Refused(user_phrase(&e)))?;
        self.launch(store, jobs, true)
    }

    /// What keeps a measure from starting now, whoever starts it.
    fn refuse_if_not_free(&self) -> Result<(), Refused> {
        if self.lock().status != Status::Idle {
            return Err(Refused(tr!("Una misura è già in corso.", "A measure is already in progress.")));
        }
        if let Some(busy) = self.0.world.busy() {
            return Err(Refused(busy));
        }
        self.refuse_if_the_engine_is_in_use(&self.0.manager.state())
    }

    /// Takes the cards and starts the thread that tries `jobs`. `automatic`: nobody asked for it, so it gives the cards back to
    /// whoever does.
    fn launch(&self, store: &Store, jobs: Vec<Job>, automatic: bool) -> Result<(), Refused> {
        match self.0.world.computer() {
            Ok(computer) => store.update(|f| f.computer = Some(computer)).map(|_| ()).map_err(|e| Refused(user_phrase(&e)))?,
            Err(e) => self.0.manager.log(serde_json::json!({ "event": "measure computer", "error": format!("{e:#}") })),
        }
        // Read before the loan: whoever asks for the cards after it is counted.
        self.0.demands_at_start.store(self.0.manager.demands(), Ordering::SeqCst);
        // The loan is taken here, before answering: an answer or a model chosen after the checks above waits for the measure.
        let who = Requester { pid: None, who: tr!("la misura del computer", "the computer's measure") };
        let loan = self.0.manager.lend(None, who).map_err(|e| Refused(user_phrase(&e)))?;
        self.0.manager.alone(Some(if automatic {
            tr!("Mango Code sta misurando di nuovo il computer da solo: riprova tra un momento.", "Mango Code is measuring the computer again by itself: try again in a moment.")
        } else {
            tr!("Si sta misurando il computer: aspetta che finisca.", "The computer is being measured: wait for it to end.")
        }));
        self.0.cancel.store(false, Ordering::SeqCst);
        self.0.automatic.store(automatic, Ordering::SeqCst);
        let total = jobs.len() as u32;
        let tries = jobs.iter().map(|j| Try { model: j.model.clone(), label: j.label.clone(), place: j.place.clone() }).collect();
        let left = self.estimated_left(&jobs, 0, Duration::ZERO);
        self.set(|s| {
            *s = State { revision: s.revision, status: Status::Measuring, total, tries, estimated_seconds_left: Some(left), rows: std::mem::take(&mut s.rows), automatic, ..State::idle() };
        });
        let me = self.clone();
        if let Err(e) = std::thread::Builder::new().name("measure".into()).spawn(move || me.run(jobs, loan)) {
            self.0.manager.alone(None);
            let _ = self.0.manager.give_back(loan, &mut |_| {});
            self.set(|s| s.status = Status::Idle);
            return Err(Refused(user_phrase(&anyhow::Error::new(e))));
        }
        Ok(())
    }

    /// Whether a measure holds the cards now: the operations that would change what it measures (a model removed or moved, an
    /// engine updated) wait for it.
    pub fn busy(&self) -> Option<String> {
        (self.lock().status != Status::Idle).then(|| tr!("Si sta misurando il computer: aspetta che finisca, o annulla la misura.", "The computer is being measured: wait for it to end, or cancel the measure."))
    }

    fn refuse_if_the_engine_is_in_use(&self, m: &PublicState) -> Result<(), Refused> {
        let refuse = |it: String| Err(Refused(it));
        if m.requests_in_flight > 0 {
            return refuse(tr!("Una risposta è in corso: aspetta che finisca, poi misura.", "An answer is being written: wait for it to end, then measure."));
        }
        if !m.loans.is_empty() || m.all_released || !m.released.is_empty() {
            return refuse(tr!("Le schede video sono prestate a un altro programma: aspetta che le restituisca.", "The graphics cards are lent to another program: wait for it to give them back."));
        }
        if m.loading.is_some() || m.chosen.is_some() || matches!(m.phase, crate::Phase::Starting | crate::Phase::Releasing | crate::Phase::Released) {
            return refuse(tr!("Un modello si sta caricando: aspetta che sia pronto, poi misura.", "A model is loading: wait for it to be ready, then measure."));
        }
        Ok(())
    }

    /// Stops the measure under way; it takes effect at once, whatever the measure is doing, and the engine of the measure is
    /// gone within a moment. Nothing if there is none.
    pub fn cancel(&self) {
        if self.lock().status == Status::Measuring {
            self.0.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// The app ends: a measure under way is stopped, and this waits for it to be over (for a while at most).
    pub fn shutdown(&self) {
        self.0.quitting.store(true, Ordering::SeqCst);
        self.0.cancel.store(true, Ordering::SeqCst);
        let state = self.lock();
        drop(self.0.changed.wait_timeout_while(state, SHUTDOWN_WAIT, |s| s.status != Status::Idle).unwrap_or_else(std::sync::PoisonError::into_inner));
    }

    fn cancelled(&self) -> bool {
        self.0.cancel.load(Ordering::SeqCst) || self.yielding()
    }

    /// A measure that started by itself and that someone has asked for the engine or the cards since.
    fn yielding(&self) -> bool {
        self.0.automatic.load(Ordering::SeqCst) && self.0.manager.demands() > self.0.demands_at_start.load(Ordering::SeqCst)
    }

    /// The seconds the tries from `from` on take, less what the one in progress has already taken.
    fn estimated_left(&self, jobs: &[Job], from: usize, elapsed: Duration) -> u64 {
        let file = self.file();
        let mut left: Vec<u64> = jobs[from.min(jobs.len())..].iter().map(|j| estimate::seconds(j, &file)).collect();
        if let Some(first) = left.first_mut() {
            *first = first.saturating_sub(elapsed.as_secs());
        }
        left.iter().sum()
    }

    fn run(&self, jobs: Vec<Job>, loan: u64) {
        let manager = &self.0.manager;
        let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.measure_all(&jobs))).unwrap_or_else(|panic| {
            let what = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            manager.log(serde_json::json!({ "event": "measure panic", "error": what }));
            End::Failed { reason: tr!("La misura si è fermata per un errore di Mango Code.", "The measure stopped on an error of Mango Code.") }
        });
        let end = if matches!(end, End::Cancelled) && !self.0.cancel.load(Ordering::SeqCst) && self.yielding() { End::Yielded } else { end };
        self.set(|s| {
            s.status = Status::Restoring;
            s.model = None;
            s.label = None;
            s.place = None;
            s.step = None;
            s.estimated_seconds_left = None;
        });
        manager.alone(None);
        let back = if self.0.quitting.load(Ordering::SeqCst) { Ok(()) } else { manager.give_back(loan, &mut |_| {}).map(|_| ()) };
        if let Err(e) = back {
            manager.log(serde_json::json!({ "event": "measure restore", "error": format!("{e:#}") }));
        }
        // Before the refresh, which wakes the thread that decides: it must find the memory of this end.
        self.again_ended(&end);
        self.refresh();
        self.set(|s| {
            s.status = Status::Idle;
            s.end = Some(end);
        });
    }

    fn measure_all(&self, jobs: &[Job]) -> End {
        let Ok(store) = self.0.store.as_ref() else { return End::Failed { reason: tr!("Le misure non si possono salvare.", "The measures cannot be saved.") } };
        // A measure that started by itself measures only its rows: the memory's bandwidth is read again only if the file has none.
        if !(self.0.automatic.load(Ordering::SeqCst) && store.snapshot().bandwidth.is_some()) {
            self.set(|s| s.step = Some(Step::Memory));
            let Some(bandwidth) = self.0.world.bandwidth(&|| self.cancelled()) else { return End::Cancelled };
            if let Err(e) = store.update(|f| f.bandwidth = Some(bandwidth)) {
                return End::Failed { reason: user_phrase(&e) };
            }
        }
        for (i, job) in jobs.iter().enumerate() {
            if self.cancelled() {
                return End::Cancelled;
            }
            let began = Instant::now();
            let left = self.estimated_left(jobs, i, Duration::ZERO);
            self.set(|s| {
                s.model = Some(job.model.clone());
                s.label = Some(job.label.clone());
                s.place = Some(job.place.clone());
                s.step = Some(Step::Loading);
                s.done = i as u32;
                s.estimated_seconds_left = Some(left);
            });
            let row = match &job.skip {
                Some(reason) => Row { model: job.model.clone(), place: job.place.clone(), conditions: no_conditions(), outcome: Outcome::Skipped { reason: reason.clone() }, at: now(), read_per_token: None },
                None => match self.try_job(jobs, i, job, began) {
                    Ok(row) => row,
                    Err(Interrupt::Cancelled) => return End::Cancelled,
                    Err(Interrupt::Failed(reason)) => {
                        Row { model: job.model.clone(), place: job.place.clone(), conditions: no_conditions(), outcome: Outcome::Failed { reason }, at: now(), read_per_token: None }
                    }
                },
            };
            if let Err(e) = store.update(|f| f.put(row.clone())) {
                return End::Failed { reason: user_phrase(&e) };
            }
            let left = self.estimated_left(jobs, i + 1, Duration::ZERO);
            self.set(|s| {
                s.results.push(row);
                s.done = i as u32 + 1;
                s.estimated_seconds_left = Some(left);
            });
        }
        End::Finished
    }

    /// One model at one place: its engine started as the app starts it, then the points. The engine is gone when this returns.
    fn try_job(&self, jobs: &[Job], index: usize, job: &Job, began: Instant) -> Result<Row, Interrupt> {
        let failed = |reason: String| Interrupt::Failed(reason);
        let port = mango_common::random_port().map_err(|e| failed(user_phrase(&anyhow::Error::new(e))))?;
        let mut plan = self.0.world.plan(job, port).map_err(|e| {
            self.log_failure(job, "plan", &e);
            failed(user_phrase(&e))
        })?;
        // The measure is not a conversation and has a log of its own; it starts once, where it was asked to.
        plan.spec.name = "measure".into();
        plan.not_a_conversation();
        plan.fallback = None;
        // The memory of the engine closed before (the user's, or the try before this one) goes back to the cards with a delay.
        if !plan.gpus_used.is_empty() && !self.0.manager.wait_until_freed(&|| self.cancelled()) {
            return Err(Interrupt::Cancelled);
        }
        let mut running = match self.0.manager.start_process(plan, &[], &mut |_| {}, &|| self.cancelled()) {
            Ok(running) => running,
            Err(e) if e.is::<LoadStopped>() => return Err(Interrupt::Cancelled),
            Err(e) => {
                self.log_failure(job, "start", &e);
                return Err(failed(user_phrase(&e)));
            }
        };
        // After the start: on dedicated cards the engine's memory fit may have given the plan less context.
        let conditions = Conditions::of(&running.plan);
        let outcome = self.points(jobs, index, &mut running, began);
        self.0.manager.close(running);
        Ok(Row { model: job.model.clone(), place: job.place.clone(), conditions, outcome: outcome?, at: now(), read_per_token: Some(job.read_per_token) })
    }

    /// The technical reason a try failed, in the manager's log: the row keeps only the sentence for the user.
    fn log_failure(&self, job: &Job, what: &str, e: &anyhow::Error) {
        self.0.manager.log(serde_json::json!({ "event": "measure failed", "step": what, "model": job.model, "place": job.place, "error": format!("{e:#}") }));
    }

    fn points(&self, jobs: &[Job], index: usize, running: &mut Running, began: Instant) -> Result<Outcome, Interrupt> {
        let (url, key, ctx) = (running.plan.url.clone(), running.plan.key.clone(), running.plan.ctx);
        let in_step = |step: Step| {
            let left = self.estimated_left(jobs, index, began.elapsed());
            self.set(|s| {
                s.step = Some(step);
                s.estimated_seconds_left = Some(left);
            });
        };
        in_step(Step::Reading);
        let tokens = self.call(running, || bench::tokenize(&url, TEXT))?;
        self.call(running, || bench::measure_point(&url, &key, &tokens, "measure", WARM_UP_TOKENS, 1))?;
        let sample = |running: &mut Running, n: usize, token: u32, field: &str, times: usize| -> Result<Rate, Interrupt> {
            let mut values = Vec::new();
            for _ in 0..times {
                let point = self.call(running, || bench::measure_point(&url, &key, &tokens, "measure", n, token))?;
                let value = point[field].as_f64().filter(|v| *v > 0.0);
                values.push(value.ok_or_else(|| Interrupt::Failed(tr!("Il motore non ha detto quanto è veloce.", "The engine did not say how fast it is.")))?);
            }
            Rate::of(&values).ok_or_else(|| Interrupt::Failed(tr!("Il motore non ha risposto.", "The engine did not answer.")))
        };
        let read_1k = sample(running, estimate::READ_TOKENS as usize, 1, "prefill_tok_s", REPEATS)?;
        let holds_long = ctx >= (estimate::LONG_READ_TOKENS + estimate::WRITE_TOKENS) as u32 + MARGIN_TOKENS;
        let read_8k = if holds_long {
            in_step(Step::ReadingLong);
            Some(sample(running, estimate::LONG_READ_TOKENS as usize, 1, "prefill_tok_s", REPEATS)?)
        } else {
            None
        };
        in_step(Step::Writing);
        let write = sample(running, WRITE_PROMPT_TOKENS, estimate::WRITE_TOKENS as u32, "decode_tok_s", REPEATS)?;
        // The first point once more, at the end: a computer that warmed up, throttled or got busy moved it.
        in_step(Step::Reading);
        let again = sample(running, estimate::READ_TOKENS as usize, 1, "prefill_tok_s", 1)?.per_s;
        let drifted = (again - read_1k.per_s).abs() / read_1k.per_s > read_1k.spread.max(NOISE_FLOOR);
        Ok(Outcome::Measured { read_1k, read_8k, write, drifted })
    }

    /// `work` on a thread of its own while this one looks at the cancel and the time: a cancel, or a request longer than
    /// `REQUEST_LIMIT`, kills the engine, which ends the request.
    fn call<T: Send>(&self, running: &mut Running, work: impl FnOnce() -> Result<T> + Send) -> Result<T, Interrupt> {
        enum Reply<T> {
            Done(Result<T>),
            Cancelled,
            TooLong,
        }
        let began = Instant::now();
        let reply = std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let _ = tx.send(work());
            });
            loop {
                let stop = match rx.recv_timeout(POLL) {
                    Ok(reply) => return Reply::Done(reply),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Reply::Cancelled,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if self.cancelled() => Reply::Cancelled,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if began.elapsed() > REQUEST_LIMIT => Reply::TooLong,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                };
                let _ = running.child.kill();
                let _ = rx.recv();
                return stop;
            }
        });
        match reply {
            Reply::Cancelled => Err(Interrupt::Cancelled),
            Reply::TooLong => Err(Interrupt::Failed(tr!("Il motore ci ha messo troppo a rispondere: qui questo modello è troppo lento.", "The engine took too long to answer: this model is too slow here."))),
            Reply::Done(Ok(value)) => Ok(value),
            Reply::Done(Err(e)) => {
                self.0.manager.log(serde_json::json!({ "event": "measure request", "model": running.plan.key, "error": format!("{e:#}") }));
                // An engine that dies drops the connection before its process is over: it is given a moment to end.
                let deadline = Instant::now() + EXIT_WAIT;
                let exited = loop {
                    if matches!(running.child.try_wait(), Ok(Some(_))) {
                        break true;
                    }
                    if Instant::now() >= deadline {
                        break false;
                    }
                    std::thread::sleep(POLL);
                };
                Err(Interrupt::Failed(if exited {
                    tr!("Il motore si è chiuso mentre misurava.", "The engine closed while measuring.")
                } else {
                    tr!("Il motore non ha risposto come doveva mentre misurava.", "The engine did not answer as it should while measuring.")
                }))
            }
        }
    }
}

/// A try that was not made, or did not start, has no plan to take the conditions from.
fn no_conditions() -> Conditions {
    Conditions { cards: Vec::new(), engine: String::new(), context: 0, args: Vec::new() }
}

fn now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

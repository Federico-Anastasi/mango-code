//! What the computer's measure keeps and what it gives back: `<data>\measure.json`, which places a model is tried at, how long
//! that takes, and the advice the numbers justify. The measure itself (starting the engine, timing it) is the engine crate's.
//!
//! The file says under which conditions each number was taken (the cards and their driver, the engine, the context). A number
//! is good while the conditions are those of today (`Row::current`): when a card, a driver, the engine or the context of the
//! model changes, that row is «to measure again» and what the plan and the views read of it is nothing, while the other rows
//! stay. A file that cannot be read, or that a later version wrote, is an error with a sentence for the user and is not
//! overwritten.

use crate::catalog::{load_models, model_cfg, setup_for, ModelCfg, ModelsFile};
use crate::choices::{self, Choices, SmallModels, WhereChoice};
use crate::hardware::{Gpu, Hardware, Vendor};
use crate::{plan_at, plan_for, EnginePlan, Place};
use anyhow::{Context, Result};
use mango_common::{tr, Paths};
use serde::{Deserialize, Serialize};

pub const FILE: &str = "measure.json";
/// The version of the file's shape: it changes with every change of a field's name, meaning or unit.
pub const VERSION: u32 = 1;

/// A rate: what the median of the repeats gives and how far the repeats were from each other, as a fraction of the median.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    pub per_s: f64,
    pub spread: f64,
}

impl Rate {
    /// The median of `values` and their spread, `(largest - smallest) / median`; `None` without values.
    pub fn of(values: &[f64]) -> Option<Rate> {
        let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
        sorted.sort_by(f64::total_cmp);
        let (first, last) = (*sorted.first()?, *sorted.last()?);
        let middle = sorted.len() / 2;
        let per_s = if sorted.len() % 2 == 1 { sorted[middle] } else { (sorted[middle - 1] + sorted[middle]) / 2.0 };
        Some(Rate { per_s, spread: if per_s > 0.0 { (last - first) / per_s } else { 0.0 } })
    }
}

/// How a try of a model at a place ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Outcome {
    /// Tokens read per second at about 1,000 tokens of prompt and, if the context holds it, at about 8,000; tokens written per
    /// second. `drifted`: the first point, taken again at the end, moved by more than the repeats differ among themselves.
    Measured { read_1k: Rate, read_8k: Option<Rate>, write: Rate, drifted: bool },
    /// Not tried: the model does not run there. `reason` is the sentence for the user.
    Skipped { reason: String },
    /// Tried and the engine did not start or fell. `reason` is the sentence for the user.
    Failed { reason: String },
}

/// A card as a try saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardCondition {
    pub name: String,
    pub memory_mib: u64,
    /// The CUDA version the driver supports (`12.6`); `None` for a card that is not NVIDIA's.
    pub driver: Option<String>,
}

/// What a number depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conditions {
    /// The cards the model ran on; none on the processor.
    pub cards: Vec<CardCondition>,
    /// The engine's folder, which names its version and build.
    pub engine: String,
    pub context: u32,
    /// The engine's arguments that shape the speed: all but the paths and the port.
    pub args: Vec<String>,
}

/// The arguments that name a file or a port: they differ from one start to the next without changing the speed.
const PER_START_ARGS: [&str; 9] =
    ["-m", "--port", "--host", "--slot-save-path", "--cache-disk", "--cache-disk-mib", "--cache-disk-hours", "--mmproj", "--chat-template-file"];

impl Conditions {
    pub fn new(gpus: &[Gpu], engine: String, context: u32, args: &[String]) -> Conditions {
        let kept = run_args(args);
        Conditions {
            cards: gpus
                .iter()
                .map(|g| CardCondition { name: g.name.clone(), memory_mib: g.memory_mib, driver: g.cuda_driver.map(|(major, minor)| format!("{major}.{minor}")) })
                .collect(),
            engine,
            context,
            args: kept,
        }
    }

    pub fn of(plan: &EnginePlan) -> Conditions {
        let engine = plan.spec.exe.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Conditions::new(&plan.gpus_used, engine, plan.ctx, &plan.spec.args)
    }

    /// The same cards with the same driver, the same engine, the same context and the same arguments that shape the speed. The
    /// power plan and the version of the app are kept in the file to be read: the speed of a computer on the battery is still
    /// its speed, and a new app with the same engine and arguments runs the same.
    pub fn same_as(&self, other: &Conditions) -> bool {
        (&self.cards, &self.engine, self.context, &self.args) == (&other.cards, &other.engine, other.context, &other.args)
    }
}

/// The arguments of a start that shape the run: all but those naming a file or a port, which differ from one start to the next.
pub fn run_args(args: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        if PER_START_ARGS.contains(&a.as_str()) {
            rest.next();
        } else {
            kept.push(a.clone());
        }
    }
    kept
}

/// One model at one place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub model: String,
    pub place: Place,
    pub conditions: Conditions,
    pub outcome: Outcome,
    /// When it was taken, RFC 3339.
    pub at: String,
    /// What each token written read, in bytes (`ModelCfg::read_per_token`): with the speed of writing on the processor it gives
    /// the bandwidth of the memory that a model reaches there (`File::processor_bandwidth_mib_s`).
    #[serde(default)]
    pub read_per_token: Option<u64>,
}

/// The memory's bandwidth of the computer, read with no model.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bandwidth {
    pub gib_s: f64,
    pub spread: f64,
}

/// What the computer was when the numbers were taken, for whoever reads the file later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    pub app_version: String,
    pub cpu: String,
    pub cores: u32,
    pub performance_cores: u32,
    pub ram_mib: u64,
    /// The Windows power plan (`balanced`, `high_performance`...) and whether the computer ran on the mains, when Windows says.
    pub power_plan: Option<String>,
    pub on_ac_power: Option<bool>,
}

/// What a piece of advice changed, so that taking the advice away puts it back as it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Applied {
    pub id: String,
    pub before: Before,
    /// The value the advice wrote: if the user changed the choice since, the advice no longer holds.
    pub after: Before,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "choice", rename_all = "snake_case")]
pub enum Before {
    Threads { threads: Option<u32> },
    SmallModels { small_models: SmallModels },
    /// A place on the processor also sets the threads: they are kept with the model's choices.
    Model {
        model: String,
        choices: Choices,
        #[serde(default)]
        threads: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub version: u32,
    pub computer: Option<Computer>,
    pub bandwidth: Option<Bandwidth>,
    pub rows: Vec<Row>,
    pub applied: Vec<Applied>,
}

impl Default for File {
    fn default() -> File {
        File { version: VERSION, computer: None, bandwidth: None, rows: Vec::new(), applied: Vec::new() }
    }
}

impl File {
    /// The row of `model` at `place` if it was taken under `now`.
    pub fn row(&self, model: &str, place: &Place, now: &Conditions) -> Option<&Row> {
        self.rows.iter().find(|r| r.model == model && &r.place == place && r.conditions.same_as(now))
    }

    /// The row replaces the one of the same model and place, or is added. A try that gave no numbers does not take the place of
    /// one that did: the numbers stay, and the measure says what happened to the try.
    pub fn put(&mut self, row: Row) {
        let measured = |r: &Row| matches!(r.outcome, Outcome::Measured { .. });
        match self.rows.iter_mut().find(|r| r.model == row.model && r.place == row.place) {
            Some(old) if measured(old) && !measured(&row) => {}
            Some(old) => *old = row,
            None => self.rows.push(row),
        }
    }

    /// The bandwidth of the memory a model reaches when it writes on the processor with `threads`, in MiB/s: the speed of
    /// writing of the rows measured there times what each token reads, the best of them. It is what the speed of the models not
    /// measured on the processor is counted with (`Hardware::cpu_bandwidth_mib_s`); the raw bandwidth (`bandwidth`) is higher
    /// than what a model reaches and is kept only to be read.
    pub fn processor_bandwidth_mib_s(&self, threads: u32) -> Option<u64> {
        self.rows
            .iter()
            .filter(|r| r.place.cards.is_empty() && r.place.threads == Some(threads))
            .filter_map(|r| match (&r.outcome, r.read_per_token) {
                (Outcome::Measured { write, .. }, Some(bytes)) => Some(write.per_s * bytes as f64 / (1024.0 * 1024.0)),
                _ => None,
            })
            .max_by(f64::total_cmp)
            .map(|mib_s| mib_s.round() as u64)
    }
}

/// `processor_bandwidth_mib_s` of the measure saved in `paths`, with the threads the plans use today; `None` when nothing was
/// measured there or the file cannot be read (the measure itself says why).
pub fn processor_bandwidth_mib_s(paths: &Paths, hw_cores: u32, threads: Option<u32>) -> Option<u64> {
    let text = std::fs::read_to_string(paths.data.join(FILE)).ok()?;
    let file: File = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    (file.version <= VERSION).then_some(())?;
    file.processor_bandwidth_mib_s(threads.unwrap_or(hw_cores))
}

/// What a model measured at its place shows instead of a band: the numbers of its row.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct MeasuredSpeed {
    pub read_1k_tok_s: f64,
    pub read_8k_tok_s: Option<f64>,
    pub write_tok_s: f64,
}

impl MeasuredSpeed {
    pub fn of(row: &Row) -> Option<MeasuredSpeed> {
        match &row.outcome {
            Outcome::Measured { read_1k, read_8k, write, .. } => {
                Some(MeasuredSpeed { read_1k_tok_s: read_1k.per_s, read_8k_tok_s: read_8k.map(|r| r.per_s), write_tok_s: write.per_s })
            }
            _ => None,
        }
    }
}

/// `measure.json` in memory, read once, written whole at every change: the one owner of the file.
pub type Store = crate::json_file::JsonFile<File>;

impl crate::json_file::Kept for File {
    const FILE: &'static str = FILE;
    const VERSION: u32 = VERSION;
    fn newer() -> String {
        tr!(
            "Le misure di questo computer sono state scritte da una versione più nuova di Mango Code. Aggiorna l'app: il file non è stato toccato.",
            "The measures of this computer were written by a newer version of Mango Code. Update the app: the file was not touched."
        )
    }
    fn unreadable() -> String {
        tr!(
            "Le misure di questo computer non si leggono. Il file non è stato toccato: toglilo per rifarle.",
            "The measures of this computer cannot be read. The file was not touched: remove it to measure again."
        )
    }
    fn not_read() -> String {
        tr!("Non riesco a leggere le misure di questo computer.", "I can't read the measures of this computer.")
    }
    fn not_saved() -> String {
        tr!("Non riesco a salvare le misure.", "I can't save the measures.")
    }
}

/// A try to make: a model at a place. `skip`: the sentence that says why the model does not run there, when it does not.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Job {
    pub model: String,
    pub label: String,
    pub place: Place,
    /// The place the user's choices put the model at: the plan is the user's own, not one made for the measure.
    pub today: bool,
    pub skip: Option<String>,
    /// The model's files, in bytes: what loading it reads.
    pub bytes: u64,
    /// What each token written reads (`ModelCfg::read_per_token`).
    pub read_per_token: u64,
    /// Whether it runs on the processor.
    pub on_processor: bool,
}

/// The model the app starts first: the user's default, or the catalog's.
pub fn default_key(paths: &Paths) -> Result<String> {
    Ok(match choices::read(paths)?.default {
        Some(key) => key,
        None => load_models(paths)?.default,
    })
}

/// The place of a plan: its cards, and the threads of the processor when it has no card.
pub fn place_of(hw: &Hardware, plan: &EnginePlan, threads: Option<u32>) -> Place {
    let cards: Vec<String> = plan.gpus_used.iter().map(|g| hw.card_id(g)).collect();
    let threads = cards.is_empty().then(|| threads.unwrap_or(hw.cpu.cores));
    Place { cards, threads }
}

/// The threads worth trying on the processor: those of the cores of performance, of all the physical cores and the ones in use
/// today. A processor whose cores are alike has the second only.
pub fn thread_counts(hw: &Hardware, today: u32) -> Vec<u32> {
    let performance = if hw.cpu.performance_cores == 0 { hw.cpu.cores } else { hw.cpu.performance_cores };
    let mut counts = vec![performance, hw.cpu.cores, today];
    counts.sort_unstable();
    counts.dedup();
    counts
}

/// The model's catalog entry, what loading it reads and what each token written reads, with the engine the user's choices give it.
fn sizes(paths: &Paths, hw: &Hardware, file: &ModelsFile, saved: &choices::ChoicesFile, key: &str) -> Result<(ModelCfg, u64, u64)> {
    let cfg = model_cfg(file, key)?;
    let setup = setup_for(paths, key, &cfg, hw, &saved.scope(key).choices);
    let engine = cfg.engine_with(&setup).to_string();
    let (bytes, read_per_token) = (cfg.files_for(&engine).map(|f| f.size).sum(), cfg.read_per_token(&engine));
    Ok((cfg, bytes, read_per_token))
}

/// The tries that measure again the rows `again` names: each model at the place its row was taken, nothing else.
pub fn jobs_again(paths: &Paths, hw: &Hardware, again: &[Again]) -> Result<Vec<Job>> {
    let (file, saved) = (load_models(paths)?, choices::read(paths)?);
    again
        .iter()
        .map(|a| {
            let (cfg, bytes, read_per_token) = sizes(paths, hw, &file, &saved, &a.model)?;
            Ok(Job { model: a.model.clone(), label: cfg.label.clone(), place: a.place.clone(), today: a.today, skip: None, bytes, read_per_token, on_processor: a.place.cards.is_empty() })
        })
        .collect()
}

/// What `models` need measuring: each at the place the user's choices put it, and the default model, if it is among them (otherwise
/// the smallest), also on each card that counts alone, on all together and on the processor with the threads that make sense.
/// A model that does not run at a place is a job with the reason in `skip`.
pub fn jobs(paths: &Paths, hw: &Hardware, models: &[String]) -> Result<Vec<Job>> {
    let (file, saved) = (load_models(paths)?, choices::read(paths)?);
    let build = crate::choose_build(hw);
    let mut jobs = Vec::new();
    let mut sized = Vec::new();
    for key in models {
        let (cfg, bytes, read_per_token) = sizes(paths, hw, &file, &saved, key)?;
        let today = plan_for(paths, Some(key), 0, hw, &[]);
        let (place, skip, on_processor) = match &today {
            Ok(plan) => (place_of(hw, plan, saved.computer.threads), None, plan.gpus_used.is_empty()),
            Err(e) => (Place { cards: Vec::new(), threads: None }, Some(mango_common::user_phrase(&e)), false),
        };
        sized.push((key.clone(), bytes));
        jobs.push(Job { model: key.clone(), label: cfg.label.clone(), place, today: true, skip, bytes, read_per_token, on_processor });
    }
    let default = default_key(paths)?;
    let extra = models.iter().find(|m| **m == default).or_else(|| sized.iter().min_by_key(|(_, bytes)| *bytes).map(|(key, _)| key));
    let Some(key) = extra else { return Ok(jobs) };
    let (cfg, bytes, read_per_token) = sizes(paths, hw, &file, &saved, key)?;
    let usable: Vec<&Gpu> = hw.usable().filter(|g| build != mango_common::Build::Vulkan || g.vendor != Vendor::Other).collect();
    let id = |g: &Gpu| hw.card_id(g);
    let mut places: Vec<Place> = Vec::new();
    if usable.len() > 1 {
        places.extend(usable.iter().map(|g| Place { cards: vec![id(g)], threads: None }));
    }
    if usable.len() > 1 {
        places.push(Place { cards: usable.iter().map(|g| id(g)).collect(), threads: None });
    }
    places.extend(thread_counts(hw, saved.computer.threads.unwrap_or(hw.cpu.cores)).into_iter().map(|n| Place { cards: Vec::new(), threads: Some(n) }));
    for place in places {
        if jobs.iter().any(|j| j.model == *key && j.place == place) {
            continue;
        }
        let skip = plan_at(paths, key, 0, hw, &place).err().map(|e| mango_common::user_phrase(&e));
        jobs.push(Job { model: key.clone(), label: cfg.label.clone(), on_processor: place.cards.is_empty(), place, today: false, skip, bytes, read_per_token });
    }
    Ok(jobs)
}

/// How long the numbers below say a try takes: a rough estimate, from the bytes to load and the tokens to read and write, not a
/// promise. The speeds are those a computer of average speed has on the cards and on the processor; on the processor, the
/// bandwidth a measure already found there (`File::processor_bandwidth_mib_s`) takes the place of the average one.
pub mod estimate {
    use super::{File, Job, REPEATS};

    /// What loading reads from the disk, in MiB each second.
    const LOAD_MIB_S: f64 = 400.0;
    /// Tokens read and written each second when nothing is known of the place, on the cards and on the processor.
    const CARDS_READ: f64 = 600.0;
    const CARDS_WRITE: f64 = 30.0;
    const PROCESSOR_READ: f64 = 40.0;
    const MIB: f64 = 1024.0 * 1024.0;

    /// The tokens of the prompts and of the answer of a try, which the engine crate's text and the constants here agree on.
    pub const READ_TOKENS: u64 = 1_000;
    pub const LONG_READ_TOKENS: u64 = 8_000;
    pub const WRITE_TOKENS: u64 = 128;

    /// The seconds a try of `job` takes, with what `file` already measured.
    pub fn seconds(job: &Job, file: &File) -> u64 {
        if job.skip.is_some() {
            return 0;
        }
        let load = job.bytes as f64 / (LOAD_MIB_S * MIB);
        let (read, write) = if job.on_processor {
            let measured = job.place.threads.and_then(|t| file.processor_bandwidth_mib_s(t)).map(|m| m as f64 / 1024.0);
            (PROCESSOR_READ, measured.unwrap_or(crate::speed::BANDWIDTH_GIB_S) * 1024.0 * MIB / job.read_per_token.max(1) as f64)
        } else {
            (CARDS_READ, CARDS_WRITE)
        };
        // each point is made REPEATS times and the first once more; the long read counts as a try when the context holds it
        let reads = (READ_TOKENS + LONG_READ_TOKENS) as f64 / read;
        let writes = WRITE_TOKENS as f64 / write.max(0.1);
        let points = (reads + writes) * (REPEATS + 1) as f64;
        (load + points).ceil() as u64
    }
}

/// How many times each point is taken. Three is the least that gives a median and a spread; it is arbitrary, a compromise between
/// the noise of a single number and the minutes the measure takes.
pub const REPEATS: usize = 3;

/// The least noise a piece of advice has to pass, as a fraction. The repeats of a point are taken in one start of the engine, and
/// two starts differ by more than the repeats of one: a few percent, arbitrary, so that no gain smaller than what a new start
/// moves is ever proposed.
pub const NOISE_FLOOR: f64 = 0.03;

/// What a piece of advice proposes, with the numbers that justify it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Advice {
    /// What it changes: `threads`, `small_models`, or `place:<model>`.
    pub id: String,
    pub kind: AdviceKind,
    /// The speed of what is there today, and of what the advice proposes, in tokens written each second.
    pub today_tok_s: f64,
    pub proposed_tok_s: f64,
    /// The same in tokens read each second, at about 1,000 tokens of prompt: a proposal never reads slower beyond the noise.
    pub today_read_tok_s: f64,
    pub proposed_read_tok_s: f64,
    /// How much more the proposal writes, as a fraction of today's, and the noise it has to pass (`NOISE_FLOOR` at least).
    pub gain: f64,
    pub noise: f64,
    /// What is there today is already the proposal: nothing to apply.
    pub already: bool,
    /// The advice was taken and the choice is still what it wrote: removing it puts the choice back as it was.
    pub applied: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AdviceKind {
    /// The threads of the processor.
    Threads { today: u32, proposed: u32 },
    /// One card or all of them for the models that fit one. `card`: the card that was fastest alone, with the default model.
    SmallModels { proposed: SmallModels, card: String },
    /// A place faster than today's, with the same context, for one model.
    Place { model: String, place: Place },
}

/// The speed of writing and of reading (about 1,000 tokens) of a row that has numbers.
#[derive(Debug, Clone, Copy)]
struct Speeds {
    write: Rate,
    read: Rate,
}

fn speeds(row: &Row) -> Option<Speeds> {
    match &row.outcome {
        Outcome::Measured { write, read_1k, .. } => Some(Speeds { write: *write, read: *read_1k }),
        _ => None,
    }
}

/// How much more `better` writes than `worse`, and the noise that gain has to pass; `None` when `better` reads slower than
/// `worse` by more than the noise of reading.
fn gain_over(better: Speeds, worse: Speeds) -> Option<(f64, f64)> {
    let noise = better.write.spread.max(worse.write.spread).max(NOISE_FLOOR);
    let read_noise = better.read.spread.max(worse.read.spread).max(NOISE_FLOOR);
    (1.0 - better.read.per_s / worse.read.per_s <= read_noise).then_some((better.write.per_s / worse.write.per_s - 1.0, noise))
}

fn advice_of(id: String, kind: AdviceKind, today: Speeds, proposed: Speeds, gain: f64, noise: f64, already: bool, applied: bool) -> Advice {
    Advice {
        id,
        kind,
        today_tok_s: today.write.per_s,
        proposed_tok_s: proposed.write.per_s,
        today_read_tok_s: today.read.per_s,
        proposed_read_tok_s: proposed.read.per_s,
        gain,
        noise,
        already,
        applied,
    }
}

/// A row of the file as the settings show it: whether it was taken under the conditions the plan has today (`current`; when
/// not, it is «to measure again») and whether its place is the one the user's choices give the model today (`today`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RowView {
    #[serde(flatten)]
    pub row: Row,
    pub current: bool,
    pub today: bool,
}

/// A measured row that is to be measured again (`RowView::current` is false) and can be: its place still runs the model. `now`: what
/// it would be taken under today; a row taken again under other conditions than the ones tried before is another change.
#[derive(Debug, Clone, PartialEq)]
pub struct Again {
    pub model: String,
    pub place: Place,
    /// Whether the place is the one the user's choices give the model today.
    pub today: bool,
    pub now: Conditions,
}

/// What the file says today, worked out again each time the file or the choices change, never on a read: the rows with whether
/// each holds, the speed of each model at the place it runs at today, the advice.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Summary {
    pub rows: Vec<RowView>,
    pub advice: Vec<Advice>,
    /// The measured rows that are to be measured again.
    #[serde(skip)]
    pub again: Vec<Again>,
    /// The speed of each model measured at the place it runs at today, under today's conditions: what the views show instead of
    /// a band.
    #[serde(skip)]
    pub today: std::collections::BTreeMap<String, MeasuredSpeed>,
}

/// The `Summary` of `file`. Every plan it needs is made once (they read the disk and the models' headers).
pub fn summary(paths: &Paths, hw: &Hardware, file: &File) -> Result<Summary> {
    let saved = choices::read(paths)?;
    let mut plans: std::collections::HashMap<(String, Place), Option<EnginePlan>> = std::collections::HashMap::new();
    let mut today_places: std::collections::HashMap<String, Option<Place>> = std::collections::HashMap::new();
    let mut rows = Vec::new();
    let mut again = Vec::new();
    for row in &file.rows {
        let today_place = today_places
            .entry(row.model.clone())
            .or_insert_with(|| {
                let plan = plan_for(paths, Some(&row.model), 0, hw, &[]).ok()?;
                let place = place_of(hw, &plan, saved.computer.threads);
                plans.insert((row.model.clone(), place.clone()), Some(plan));
                Some(place)
            })
            .clone();
        let plan = plans.entry((row.model.clone(), row.place.clone())).or_insert_with(|| plan_at(paths, &row.model, 0, hw, &row.place).ok());
        let current = plan.as_ref().is_some_and(|p| row.conditions.same_as(&Conditions::of(p)));
        let today = today_place.as_ref() == Some(&row.place);
        if let (false, Outcome::Measured { .. }, Some(p)) = (current, &row.outcome, plan.as_ref()) {
            again.push(Again { model: row.model.clone(), place: row.place.clone(), today, now: Conditions::of(p) });
        }
        rows.push(RowView { row: row.clone(), current, today });
    }
    let today = rows.iter().filter(|r| r.current && r.today).filter_map(|r| Some((r.row.model.clone(), MeasuredSpeed::of(&r.row)?))).collect();
    let advice = advice_from(paths, hw, &saved, file, &rows);
    Ok(Summary { rows, advice, again, today })
}

/// The advice the rows give (`summary`), to take or remove one.
pub fn advice(paths: &Paths, hw: &Hardware, file: &File) -> Result<Vec<Advice>> {
    Ok(summary(paths, hw, file)?.advice)
}

/// Whether the choice an advice wrote is still the choice saved.
fn still_applied(a: &Applied, saved: &choices::ChoicesFile) -> bool {
    match &a.after {
        Before::Threads { threads } => saved.computer.threads == *threads,
        Before::SmallModels { small_models } => saved.computer.small_models == *small_models,
        Before::Model { model, choices, threads } => saved.models.get(model).cloned().unwrap_or_default() == *choices && saved.computer.threads == *threads,
    }
}

/// A piece of advice exists only if its gain is more than its noise and its proposal does not read slower beyond the noise, or
/// if what it proposes is what the user has already (`already`). Only the rows that hold today count.
fn advice_from(paths: &Paths, hw: &Hardware, saved: &choices::ChoicesFile, file: &File, rows: &[RowView]) -> Vec<Advice> {
    let mut out = Vec::new();
    let applied = |id: &str| file.applied.iter().any(|a| a.id == id && still_applied(a, saved));
    let held: Vec<(&Row, Speeds, bool)> = rows.iter().filter(|r| r.current).filter_map(|r| Some((&r.row, speeds(&r.row)?, r.today))).collect();
    let on_cpu = |r: &Row| r.place.cards.is_empty();
    let models: std::collections::BTreeSet<&str> = held.iter().map(|(r, ..)| r.model.as_str()).collect();
    for model in models {
        let mine: Vec<&(&Row, Speeds, bool)> = held.iter().filter(|(r, ..)| r.model == model).collect();
        let Some(&&(today_row, today, _)) = mine.iter().find(|(.., t)| *t) else { continue };

        // the threads of the processor: the best of those tried against the threads in use
        if let Some(today_threads) = today_row.place.threads.filter(|_| on_cpu(today_row)) {
            let tried: Vec<&&(&Row, Speeds, bool)> = mine.iter().filter(|(r, ..)| on_cpu(r)).collect();
            let best = tried.iter().max_by(|a, b| a.1.write.per_s.total_cmp(&b.1.write.per_s));
            if let Some(&&&(best_row, best, _)) = best {
                let proposed = best_row.place.threads.unwrap_or(today_threads);
                let id = "threads".to_string();
                let kind = AdviceKind::Threads { today: today_threads, proposed };
                match gain_over(best, today) {
                    Some((gain, noise)) if proposed != today_threads && gain > noise => out.push(advice_of(id.clone(), kind, today, best, gain, noise, false, applied(&id))),
                    _ if proposed == today_threads && tried.iter().any(|(r, s, _)| r.place != today_row.place && gain_over(today, *s).is_some_and(|(g, n)| g > n)) => {
                        out.push(advice_of(id.clone(), kind, today, today, 0.0, NOISE_FLOOR.max(today.write.spread), true, applied(&id)))
                    }
                    _ => {}
                }
            }
        }

        // a place faster than today's, with the context the model has today
        let faster = mine
            .iter()
            .filter(|(r, ..)| r.place != today_row.place && r.conditions.context == today_row.conditions.context && !(on_cpu(r) && on_cpu(today_row)))
            .filter_map(|(r, s, _)| Some((*r, *s, gain_over(*s, today)?)))
            .filter(|(_, _, (gain, noise))| gain > noise)
            .max_by(|a, b| a.2 .0.total_cmp(&b.2 .0));
        if let Some((row, proposed, (gain, noise))) = faster {
            let id = format!("place:{model}");
            let kind = AdviceKind::Place { model: model.to_string(), place: row.place.clone() };
            out.push(advice_of(id.clone(), kind, today, proposed, gain, noise, false, applied(&id)));
        }
    }

    // one card or all of them for the models that fit one: the best card alone against all together, for the default model,
    // with the same context
    let default = default_key(paths).ok();
    let cards: Vec<String> = hw.usable().map(|g| hw.card_id(g)).collect();
    if let (Some(model), true) = (default, cards.len() > 1) {
        let at = |place: Vec<String>| held.iter().find(|(r, ..)| r.model == model && r.place.cards == place && r.place.threads.is_none()).map(|(r, s, _)| (*r, *s));
        let best_one = cards.iter().filter_map(|c| at(vec![c.clone()]).map(|found| (c.clone(), found))).max_by(|a, b| a.1 .1.write.per_s.total_cmp(&b.1 .1.write.per_s));
        if let (Some((card, (one_row, one))), Some((all_row, all))) = (best_one, at(cards.clone())) {
            if one_row.conditions.context == all_row.conditions.context {
                let proposed = if all.write.per_s > one.write.per_s { SmallModels::All } else { SmallModels::One };
                let (better, worse) = if proposed == SmallModels::All { (all, one) } else { (one, all) };
                if let Some((gain, noise)) = gain_over(better, worse).filter(|(g, n)| g > n) {
                    let already = saved.computer.small_models == proposed;
                    let id = "small_models".to_string();
                    let today = if already { better } else { worse };
                    out.push(advice_of(id.clone(), AdviceKind::SmallModels { proposed, card }, today, better, gain, noise, already, applied(&id)));
                }
            }
        }
    }
    out
}

/// Takes the advice `id` as a choice, like the user would (`choices.json`), and records what was there before. The advice is the
/// one `advice` gives now.
pub fn apply(paths: &Paths, hw: &Hardware, store: &Store, id: &str) -> Result<()> {
    let found = advice(paths, hw, &store.snapshot())?.into_iter().find(|a| a.id == id && !a.already && !a.applied);
    let Some(found) = found else {
        anyhow::bail!("{}", tr!("Questo consiglio non c'è più: rifai la misura.", "This advice is not there any more: measure again."));
    };
    let saved = choices::read(paths)?;
    let (before, after) = match &found.kind {
        AdviceKind::Threads { proposed, .. } => {
            choices::set_threads(paths, Some(*proposed))?;
            (Before::Threads { threads: saved.computer.threads }, Before::Threads { threads: Some(*proposed) })
        }
        AdviceKind::SmallModels { proposed, .. } => {
            choices::set_small_models(paths, *proposed)?;
            (Before::SmallModels { small_models: saved.computer.small_models }, Before::SmallModels { small_models: *proposed })
        }
        AdviceKind::Place { model, place } => {
            let previous = saved.models.get(model).cloned().unwrap_or_default();
            let chosen = Choices {
                place: if place.cards.is_empty() { WhereChoice::Cpu } else if place.cards.len() >= hw.usable().count() { WhereChoice::All } else { WhereChoice::Pick },
                gpus: place.cards.clone(),
                ..previous.clone()
            };
            choices::set_model(paths, model, chosen.clone())?;
            let threads = if place.cards.is_empty() && place.threads.is_some() {
                choices::set_threads(paths, place.threads)?;
                place.threads
            } else {
                saved.computer.threads
            };
            (
                Before::Model { model: model.clone(), choices: previous, threads: saved.computer.threads },
                Before::Model { model: model.clone(), choices: chosen, threads },
            )
        }
    };
    store.update(|f| {
        f.applied.retain(|a| a.id != id);
        f.applied.push(Applied { id: id.to_string(), before, after });
    })?;
    Ok(())
}

/// Takes the advice `id` away: the choice goes back to what it was before `apply`, if it is still what the advice wrote; a choice
/// the user changed since stays theirs.
pub fn remove(paths: &Paths, store: &Store, id: &str) -> Result<()> {
    let Some(applied) = store.snapshot().applied.iter().find(|a| a.id == id).cloned() else { return Ok(()) };
    let saved = choices::read(paths)?;
    match (&applied.before, &applied.after) {
        (Before::Threads { threads }, Before::Threads { threads: after }) if saved.computer.threads == *after => choices::set_threads(paths, *threads)?,
        (Before::SmallModels { small_models }, Before::SmallModels { small_models: after }) if saved.computer.small_models == *after => {
            choices::set_small_models(paths, *small_models)?
        }
        (Before::Model { model, choices: before, threads }, Before::Model { choices: after, threads: threads_after, .. }) => {
            if saved.models.get(model).cloned().unwrap_or_default() == *after {
                choices::set_model(paths, model, before.clone())?;
            }
            if saved.computer.threads == *threads_after && threads != threads_after {
                choices::set_threads(paths, *threads)?;
            }
        }
        _ => {}
    }
    store.update(|f| f.applied.retain(|a| a.id != id)).map(|_| ()).with_context(|| tr!("Non riesco a salvare le misure.", "I can't save the measures."))
}

/// What the view of the computer says of the measure.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MeasureView {
    /// The raw bandwidth of the memory, read with no model.
    pub bandwidth_gib_s: Option<f64>,
    pub advice: Vec<Advice>,
}

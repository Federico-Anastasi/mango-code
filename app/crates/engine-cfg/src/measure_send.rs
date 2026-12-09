//! What leaves the computer when the user turns sending on (Settings › Computer): one object for each speed measured, built here
//! from a list of the fields allowed, never from a copy of a larger structure with some fields taken out. A field that is not in
//! `Item` and the types under it cannot be sent, whatever the computer holds.
//!
//! An object says what the computer is (system, processor, memory, cards), which model ran, with which engine, where (which cards,
//! or the processor and its threads), with how much context, and the speeds. No name of a person, of the computer or of a file, no
//! path, no text, no number that tells one computer from another with the same parts. The model's name goes out only for a model of
//! the catalog; any other goes out as its architecture, its quantization and the size of its files. The format is a contract:
//! `docs/INTEGRATION.md`, «What we send», and the server that receives it check it field by field.
//!
//! Two kinds of object (`Origin`): `measure`, a row of the computer's measure with the repeats it was made of; `conversation`, one
//! reply of a conversation, from the `timings` the engine gives with it, the first time a combination of cards, model, engine and
//! context is seen.

use crate::catalog::{self, load_models, model_cfg, ModelCfg, ModelsFile};
use crate::hardware::{Gpu, Hardware, Vendor};
use crate::inspect::Inspection;
use crate::measure::{estimate, File, Outcome, Rate, Row, REPEATS};
use crate::EnginePlan;
use anyhow::Result;
use mango_common::{Build, Paths};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA: u32 = 1;

/// Fewest tokens read and written for a reply's speeds to say something: a prompt that the cache nearly covered, or an answer of
/// a few words, are mostly the time the engine takes to start. The numbers are a guess made before any real use.
pub const MIN_READ_TOKENS: u64 = 128;
pub const MIN_WRITE_TOKENS: u64 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Measure,
    Conversation,
}

/// The object that is sent. The server reads exactly these fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub schema: u32,
    /// The version of the app.
    pub app: String,
    pub origin: Origin,
    /// The day, `YYYY-MM-DD`.
    pub date: String,
    pub system: SystemItem,
    pub cpu: CpuItem,
    pub ram: RamItem,
    /// Every card of the computer; `place` says which ones the model used.
    pub gpus: Vec<GpuItem>,
    pub model: ModelItem,
    pub engine: EngineItem,
    pub place: PlaceItem,
    /// The context the model ran with, in tokens.
    pub context: u32,
    pub speed: SpeedItem,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemItem {
    /// `Windows 11`.
    pub name: String,
    pub build: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuItem {
    pub name: String,
    pub performance_cores: u32,
    pub efficiency_cores: u32,
    /// What the processor runs at once.
    pub threads: u32,
    pub avx2: bool,
    pub avx512: bool,
    /// VNNI, in either of its two encodings.
    pub vnni: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RamItem {
    /// The memory in GiB, to the nearest: Windows counts a little less than is installed.
    pub gib: u32,
    /// The memory's own bandwidth as the measure reads it with all the cores and no model, in GiB each second; none if it was not
    /// measured. A model reaches less.
    pub raw_bandwidth_gib_s: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuItem {
    pub name: String,
    pub vendor: Vendor,
    pub memory_mib: u64,
    /// The driver's version as Windows (or NVIDIA's library) gives it.
    pub driver: Option<String>,
    pub integrated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ModelItem {
    /// A model of the catalog: its key and its quantization as the catalog names them.
    Catalog { key: String, quant: Option<String> },
    /// Any other: what it is, not what it is called.
    Other { architecture: Option<String>, quant: Option<String>, size_mib: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineItem {
    /// `llamacpp`, or the name of one of our forks.
    pub name: String,
    /// `b12986`.
    pub version: String,
    /// `cuda-12`, `vulkan`, `cpu`...
    pub build: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaceItem {
    /// The positions in `gpus` of the cards the model ran on; none: the processor.
    pub gpus: Vec<usize>,
    /// The threads of the processor, when the model ran on it.
    pub threads: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedItem {
    /// Tokens read each second, at one or more lengths of prompt.
    pub read: Vec<PointItem>,
    pub write: PointItem,
    /// How many times each point was taken, when it was taken more than once.
    pub repeats: Option<u32>,
    /// The first point, taken again at the end, moved more than the repeats differ.
    pub drifted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PointItem {
    /// The tokens read or written.
    pub tokens: u64,
    pub tok_s: f64,
    /// How far apart the repeats were, as a fraction of their median; none when there is one number only.
    pub noise: Option<f64>,
}

impl Item {
    /// What says that two objects are the same combination: the computer, the model, the engine, the place and the context. Not
    /// the day, the app's version, nor the memory's bandwidth (it belongs to the computer and a measure of one model renews it
    /// for all); and for a conversation not the speeds either, which differ from one reply to the next. A combination
    /// sent is not sent again.
    pub fn key(&self) -> String {
        let speed = (self.origin == Origin::Measure).then_some(&self.speed);
        let identity = serde_json::json!([self.origin, self.system, self.cpu, self.ram.gib, self.gpus, self.model, self.engine, self.place, self.context, speed]);
        mango_common::sha256_hex(identity.to_string().as_bytes())[..32].to_string()
    }
}

/// What the engine says of a reply it wrote (`timings` of llama-server), when it says enough.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timings {
    pub prompt_n: u64,
    pub prompt_per_second: f64,
    pub predicted_n: u64,
    pub predicted_per_second: f64,
}

impl Timings {
    /// `None` unless the reply read and wrote enough for its speeds to mean something (`MIN_READ_TOKENS`, `MIN_WRITE_TOKENS`).
    pub fn of(timings: &Value) -> Option<Timings> {
        let seen = Timings {
            prompt_n: timings["prompt_n"].as_u64()?,
            prompt_per_second: timings["prompt_per_second"].as_f64()?,
            predicted_n: timings["predicted_n"].as_u64()?,
            predicted_per_second: timings["predicted_per_second"].as_f64()?,
        };
        let fast = |n: f64| n.is_finite() && n > 0.0;
        (seen.prompt_n >= MIN_READ_TOKENS && seen.predicted_n >= MIN_WRITE_TOKENS && fast(seen.prompt_per_second) && fast(seen.predicted_per_second)).then_some(seen)
    }
}

/// The computer as it goes out, read once.
#[derive(Debug, Clone)]
pub struct Machine {
    system: SystemItem,
    cpu: CpuItem,
    ram_gib: u32,
    gpus: Vec<GpuItem>,
}

/// The characters a name may keep: letters, digits and the few marks the names of processors and cards use. What a driver or
/// the system writes beyond them (a path, a symbol) does not go out.
const NAME_MARKS: &str = " ._+()#,'-";

fn clean(text: &str, longest: usize) -> Option<String> {
    let kept: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || NAME_MARKS.contains(*c)).collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let kept: String = kept.chars().take(longest).collect::<String>().trim().to_string();
    (!kept.is_empty()).then_some(kept)
}

/// A word that names something (a driver, a version): no space.
fn token(text: &str, longest: usize) -> Option<String> {
    let kept: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || "._+-".contains(*c)).take(longest).collect();
    (!kept.is_empty()).then_some(kept)
}

/// A quantization as the catalog or a model's file names it: `Q4_K_M`, `IQ3_XXS`, `UD-Q5_K_XL`, `Q8_0`, `BF16`. The grammar is
/// closed, so that no other word of a name can pass as one: `I`, `Q` and one digit, then at most two parts of one to three capital
/// letters or digits; or one of the plain types. Anything else is not sent.
pub(crate) fn quantization(text: &str) -> Option<String> {
    const PLAIN: [&str; 6] = ["F16", "BF16", "F32", "MXFP4", "TQ1_0", "TQ2_0"];
    let word = text.trim();
    let bare = word.strip_prefix("UD-").unwrap_or(word);
    let mut parts = bare.split('_');
    let head = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    let quantized = head.strip_prefix('I').unwrap_or(head).strip_prefix('Q').is_some_and(|d| d.len() == 1 && d.chars().all(|c| matches!(c, '1'..='8')))
        && rest.len() <= 2
        && rest.iter().all(|p| (1..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
    (PLAIN.contains(&bare) || quantized).then(|| word.to_string())
}

fn rounded(n: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (n * scale).round() / scale
}

impl Machine {
    /// `inspection`: the computer as `inspect::read` describes it; `hw`: the same computer as the plans read it, in the order the
    /// plans number the cards. `None` when a name of the computer has nothing left after `clean`: nothing is sent of such a computer.
    pub fn of(inspection: &Inspection, hw: &Hardware) -> Option<Machine> {
        let version = &inspection.system.windows.value;
        let features = &inspection.processor.features.value;
        let driver_of = |g: &Gpu| -> Option<String> {
            let version = match g.vendor {
                Vendor::Nvidia => inspection.graphics.nvidia.get(g.index as usize).filter(|c| c.name.value == g.name).and_then(|c| c.driver_version.as_ref()),
                _ => inspection.graphics.adapters.iter().find(|a| a.name.value == g.name && a.vendor.value == g.vendor).and_then(|a| a.driver_version.as_ref()),
            };
            version.and_then(|v| token(&v.value, 32))
        };
        Some(Machine {
            system: SystemItem { name: if version.major == 10 && version.build >= 22000 { "Windows 11".into() } else { format!("Windows {}", version.major) }, build: version.build },
            cpu: CpuItem {
                name: clean(&inspection.processor.name.value, 80)?,
                performance_cores: inspection.processor.performance_cores.value,
                efficiency_cores: inspection.processor.efficiency_cores.value,
                threads: inspection.processor.logical_processors.value,
                avx2: features.avx2,
                avx512: features.avx512f,
                vnni: features.avx512_vnni || features.avx_vnni,
            },
            ram_gib: ((inspection.memory.total_mib.value + 512) / 1024) as u32,
            gpus: hw
                .gpus
                .iter()
                .map(|g| Some(GpuItem { name: clean(&g.name, 80)?, vendor: g.vendor, memory_mib: g.memory_mib, driver: driver_of(g), integrated: g.is_integrated() }))
                .collect::<Option<_>>()?,
        })
    }
}

/// What describes an object, for the rows of the measure and for the replies of a conversation.
pub struct Describer<'a> {
    pub paths: &'a Paths,
    pub hw: &'a Hardware,
    pub machine: &'a Machine,
    /// The version of the app.
    pub app: &'a str,
}

/// What differs from one object to the next; the rest is the computer's.
struct Parts {
    origin: Origin,
    date: String,
    bandwidth: Option<f64>,
    model: ModelItem,
    engine: EngineItem,
    place: PlaceItem,
    context: u32,
    speed: SpeedItem,
}

/// The engine of a folder `<version>-<build>`, in the folder of an engine (`<engines>\<engine>`): none if no folder of an engine has
/// that name or the name has no build.
fn engine_item(paths: &Paths, folder: &str) -> Option<EngineItem> {
    let build = Build::ALL.into_iter().filter(|b| folder.ends_with(&format!("-{}", b.as_str()))).max_by_key(|b| b.as_str().len())?;
    let version = folder.strip_suffix(&format!("-{}", build.as_str()))?;
    let name = std::fs::read_dir(&paths.engines).ok()?.flatten().find(|e| e.path().join(folder).is_dir())?.file_name().to_string_lossy().into_owned();
    Some(EngineItem { name: token(&name, 32)?, version: token(version, 32)?, build: build.as_str().to_string() })
}

impl Describer<'_> {
    fn model(&self, file: &ModelsFile, key: &str, cfg: &ModelCfg, engine: &str) -> Option<ModelItem> {
        let declared = file.models.get(key).and_then(|m| m["quant"].as_str());
        if file.origin(key) == catalog::Origin::Recommended {
            return Some(ModelItem::Catalog { key: token(key, 64)?, quant: declared.and_then(|q| clean(q, 32)) });
        }
        let architecture = cfg.gguf_for(engine).and_then(|rel| crate::gguf::read_header(&self.paths.models.join(rel)).ok()).and_then(|h| token(&h.arch, 32));
        Some(ModelItem::Other { architecture, quant: declared.and_then(quantization), size_mib: (cfg.weights_bytes(engine) >> 20).max(1) })
    }

    fn item(&self, parts: Parts) -> Option<Item> {
        let m = self.machine;
        Some(Item {
            schema: SCHEMA,
            app: token(self.app, 32)?,
            origin: parts.origin,
            date: parts.date,
            system: m.system.clone(),
            cpu: m.cpu.clone(),
            ram: RamItem { gib: m.ram_gib.max(1), raw_bandwidth_gib_s: parts.bandwidth.map(|b| rounded(b, 1)) },
            gpus: m.gpus.clone(),
            model: parts.model,
            engine: parts.engine,
            place: parts.place,
            context: parts.context,
            speed: parts.speed,
        })
    }

    /// The objects of the rows of `file` that are a measure (not a try that was skipped or failed) taken under the conditions of today
    /// (`measure::summary`): the numbers of a card, a driver, an engine or a context that are not here any more do not describe this
    /// computer.
    pub fn rows(&self, file: &File) -> Result<Vec<Item>> {
        let models = load_models(self.paths)?;
        let held = crate::measure::summary(self.paths, self.hw, file)?;
        Ok(held.rows.iter().filter(|r| r.current).filter_map(|r| self.row(&models, file, &r.row)).collect())
    }

    fn row(&self, models: &ModelsFile, file: &File, row: &Row) -> Option<Item> {
        let Outcome::Measured { read_1k, read_8k, write, drifted } = &row.outcome else { return None };
        let hw = self.hw;
        let positions: Vec<usize> = row.place.cards.iter().map(|id| hw.gpus.iter().position(|g| hw.card_id(g) == *id)).collect::<Option<_>>()?;
        let cfg = model_cfg(models, &row.model).ok()?;
        let engine = engine_item(self.paths, &row.conditions.engine)?;
        let point = |tokens: u64, rate: &Rate| PointItem { tokens, tok_s: rounded(rate.per_s, 2), noise: Some(rounded(rate.spread, 3)) };
        let read = [Some(point(estimate::READ_TOKENS, read_1k)), read_8k.as_ref().map(|r| point(estimate::LONG_READ_TOKENS, r))].into_iter().flatten().collect();
        self.item(Parts {
            origin: Origin::Measure,
            date: row.at.get(..10)?.to_string(),
            bandwidth: file.bandwidth.map(|b| b.gib_s),
            model: self.model(models, &row.model, &cfg, &engine.name)?,
            place: PlaceItem { gpus: positions, threads: row.place.threads },
            engine,
            context: row.conditions.context,
            speed: SpeedItem { read, write: point(estimate::WRITE_TOKENS, write), repeats: Some(REPEATS as u32), drifted: Some(*drifted) },
        })
    }

    /// The object of a reply of a conversation: the model the engine of `plan` runs, where it runs, and the speeds of `timings`.
    /// `bandwidth`: the memory's, if the measure read it; `today`: the day, `YYYY-MM-DD`. `None` when the plan is not one of this
    /// computer (a card or an engine that its lists do not have).
    pub fn reply(&self, plan: &EnginePlan, timings: &Timings, bandwidth: Option<f64>, today: &str) -> Result<Option<Item>> {
        let hw = self.hw;
        let models = load_models(self.paths)?;
        let cfg = model_cfg(&models, &plan.key)?;
        let Some(positions) = plan.gpus_used.iter().map(|used| hw.gpus.iter().position(|g| g.index == used.index && g.name == used.name)).collect::<Option<Vec<usize>>>() else {
            return Ok(None);
        };
        let folder = plan.spec.exe.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(engine) = engine_item(self.paths, &folder) else { return Ok(None) };
        let threads = positions.is_empty().then(|| plan.spec.args.windows(2).find(|w| w[0] == "-t").and_then(|w| w[1].parse().ok()).unwrap_or(hw.cpu.cores));
        let point = |tokens: u64, per_second: f64| PointItem { tokens, tok_s: rounded(per_second, 2), noise: None };
        let Some(model) = self.model(&models, &plan.key, &cfg, &engine.name) else { return Ok(None) };
        Ok(self.item(Parts {
            origin: Origin::Conversation,
            date: today.to_string(),
            bandwidth,
            model,
            place: PlaceItem { gpus: positions, threads },
            engine,
            context: plan.ctx,
            speed: SpeedItem { read: vec![point(timings.prompt_n, timings.prompt_per_second)], write: point(timings.predicted_n, timings.predicted_per_second), repeats: None, drifted: None },
        }))
    }
}

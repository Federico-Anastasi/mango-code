//! Engine (llama-server) configuration: given a model and the PC's hardware, produces the `ProcSpec` the supervisor
//! starts. It starts nothing.
//!
//! Two levels:
//! - a **profile** (`profiles.rs`) if the PC's GPUs are those it was measured for, or if it is a profile for the
//!   PC's build (the models official llama.cpp doesn't read): its engine, its arguments, the split of the layers and
//!   of the image encoder across the GPUs (`split.rs`);
//! - otherwise the **general plan** (`general.rs`): official llama.cpp with the arguments computed from the
//!   hardware.
//!
//! A model that makes images has a plan of its own (`image.rs`), with the image engine.

pub mod chat_template;
pub mod other_models;
pub mod choices;
mod catalog;
mod fit;
mod fit_check;
mod general;
mod gguf;
pub mod hardware;
pub mod inspect;
pub mod json_file;
pub mod measure;
pub mod measure_send;
pub mod measure_send_file;
mod image;
pub mod memory;
mod profiles;
mod reasoning;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod template_texts;
mod speed;
mod split;
mod view;

pub use catalog::{catalog, catalog_for, default_to_save, download_of, model_to_load, shown_default, startup_model, DownloadPlan, EngineNow, Load, Origin, ModelEntry, Situation};
pub use fit::FitContext;
pub use fit_check::{answered as fit_answered, cards_of, forget_unreadable as forget_unreadable_fits, record as record_fit_check, FitCheck, FitWanted, Table as FitTable};
pub use general::Placement;
pub use image::{image_models, image_plan, image_plan_for, image_views, Draws, ImageCatalog, ImageEntry, ImagePlan, ImageView, ImageViews};
pub use view::{after_failure, less_context_sentence, on_the_processor, taken_before_start, taken_since_plan, CardsTaken, computer_view, computer_view_with, models_view_with, engine_label, engine_updates, models_view, recommended, AfterFailure, ComputerView, EngineUpdate, Limits, ModelView, Recommendation, Verdict, Where};
pub use speed::{cpu_speed, cpu_speed_at, Speed};
pub use hardware::{gpu_memory, detect, detect_bare, choose_build, Cpu, Hardware, Vendor, Gpu};
pub use profiles::{profile_for, ProfileHardware, Measurements, Profile};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use catalog::{load_models, model_cfg, require, setup_for, ModelsFile, Setup, GENERAL_ENGINE};
use mango_common::download::{has_disk_memory, installed_engine, no_mmap_args};
use mango_common::{tr, Build, PostCall, Paths, ProcSpec};
use std::path::{Path, PathBuf};

/// The engine to start and what is needed downstream.
#[derive(Debug, Clone)]
pub struct EnginePlan {
    /// Model key in mango-models.json (e.g. "toq").
    pub key: String,
    pub spec: ProcSpec,
    /// E.g. "http://127.0.0.1:47080".
    pub url: String,
    /// Model name for the interface (e.g. "TOQ-v1").
    pub label: String,
    /// Effective context in tokens.
    pub ctx: u32,
    /// The model accepts images (it has the mmproj).
    pub images: bool,
    /// The GPUs it runs on (empty on the CPU).
    pub gpus_used: Vec<Gpu>,
    /// Path of the loaded GGUF (to recognize an engine already running the same model).
    pub gguf: PathBuf,
    /// The slot files the manager keeps for an engine without its own on-disk memory (official llama.cpp, also under a
    /// profile); `None` for the engines that have it (`disk_memory`).
    pub slots: Option<SlotCache>,
    /// For a model on the integrated graphics that borrows the PC's memory: the same model on the processor, started once
    /// in its place when that start does not hold (`Hardware::borrows_ram`). `None` for any other plan, and when the model
    /// does not fit on the processor.
    pub fallback: Option<Box<EnginePlan>>,
    /// For a model whole on dedicated cards with official llama.cpp: the engine's own memory fit, run at every start to know
    /// how much of the context fits the cards now (`FitContext`). `None` for the other plans: a profile counts the memory by
    /// its own measures, and the processor and the integrated graphics have no card to look at.
    pub fit: Option<FitContext>,
}

/// Where and for whom the manager keeps the official engine's slot files (`memory.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotCache {
    /// The folder the engine saves into and restores from (`--slot-save-path`).
    pub folder: PathBuf,
    /// The profiles' memory, which shares the space budget with the slot files.
    pub memory: PathBuf,
    /// The model's key: the start of the names of its files.
    pub model: String,
    /// What a saved state depends on besides the text it was made from: the model file, the engine and the arguments that
    /// shape the cache. A state saved under another signature is of no use.
    pub signature: String,
    /// How many conversations the engine takes at once (`-np`): each one has a slot of its own.
    pub parallel: u32,
    /// The tokens of context the slots share (`-c`, with `--kv-unified`): what the contexts of the conversations in the
    /// slots must add up to at most.
    pub pool: u32,
    /// How the same engine is started when several conversations must work at once: the plan starts with one slot, which is
    /// the fastest for a conversation alone, and `EnginePlan::with_more_slots` gives this one. `None` when the engine cannot take
    /// more (the memory leaves room for one slot only).
    pub growth: Option<Growth>,
}

/// The engine of a plan started with several slots (`SlotCache::growth`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Growth {
    pub parallel: u32,
    /// All the arguments of the start, `-np` and the flags the slots need among them.
    pub args: Vec<String>,
}

/// The arguments (each with its value) that change what a saved state holds: the type of the cache and how attention and
/// positions are computed. Any other argument (where the engine listens and keeps files, its context, its threads, how
/// it places the layers) leaves a state usable.
const STATE_ARGS: [&str; 12] = [
    "-ctk", "--cache-type-k", "-ctv", "--cache-type-v", "-fa", "--flash-attn", "--rope-scaling", "--rope-scale", "--rope-freq-base",
    "--rope-freq-scale", "--yarn-orig-ctx", "--override-kv",
];
/// The same, without a value.
const STATE_FLAGS: [&str; 2] = ["--swa-full", "--jinja"];

/// What a saved state of the slot depends on besides the prompt's text: the engine program (its folder names version and
/// build), the model file, the chat template file (it decides the tokens) and `STATE_ARGS`.
fn slot_signature(exe: &Path, gguf: &Path, args: &[String]) -> String {
    let stamp = |file: &Path| {
        mango_common::model_files::listed(file).map_or((0, 0), |m| {
            (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos()))
        })
    };
    let mut kept: Vec<String> = Vec::new();
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        if STATE_ARGS.contains(&a.as_str()) {
            kept.push(format!("{a} {}", rest.next().map_or("", String::as_str)));
        } else if STATE_FLAGS.contains(&a.as_str()) {
            kept.push(a.clone());
        } else if a == "--chat-template-file" {
            let (len, modified) = rest.next().map_or((0, 0), |t| stamp(Path::new(t)));
            kept.push(format!("template {len} {modified}"));
        }
    }
    let (len, modified) = stamp(gguf);
    mango_common::sha256_hex(format!("{}\n{len}\n{modified}\n{}", exe.display(), kept.join("\n")).as_bytes())[..16].to_string()
}

impl EnginePlan {
    /// The plan of a start that is not a conversation (the computer's measure, `mango-bench`): it restores and saves no
    /// conversation, and it writes nothing in the on-disk memory of the user's conversations.
    pub fn not_a_conversation(&mut self) {
        const MEMORY_ARGS: [&str; 4] = ["--cache-disk", "--cache-disk-mib", "--cache-disk-hours", "--slot-save-path"];
        self.spec.startup_post = None;
        self.spec.shutdown_post = None;
        self.slots = None;
        let mut kept = Vec::new();
        let mut rest = std::mem::take(&mut self.spec.args).into_iter();
        while let Some(a) = rest.next() {
            if MEMORY_ARGS.contains(&a.as_str()) {
                rest.next();
            } else {
                kept.push(a);
            }
        }
        self.spec.args = kept;
    }

    /// The same engine started with several slots (`SlotCache::growth`): the files its conversations are saved in are the same, so
    /// the conversations of one start go on in the other. `None` for a plan that has no more slots to give, and for one that is
    /// that already; the plan that stands in for it on the processor (`fallback`) is changed the same way if it can.
    pub fn with_more_slots(&self) -> Option<EnginePlan> {
        let cache = self.slots.as_ref()?;
        let growth = cache.growth.as_ref()?;
        let mut plan = self.clone();
        plan.spec.args = growth.args.clone();
        plan.slots = Some(SlotCache { parallel: growth.parallel, growth: None, ..cache.clone() });
        plan.fallback = self.fallback.as_ref().map(|f| Box::new(f.with_more_slots().unwrap_or_else(|| (**f).clone())));
        Some(plan)
    }

    /// Where it runs: all on the GPUs it uses, or all on the CPU if it uses none.
    pub fn placement(&self) -> Placement {
        if self.gpus_used.is_empty() {
            Placement::Cpu
        } else {
            Placement::Gpu
        }
    }
}

/// Loading the 27B takes 20-60 s on an RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER; the rest is margin for slow disks.
const READY_TIMEOUT_S: u64 = 300;

/// Before stopping, the profiles' engines save the open conversation: a couple of seconds for 100 thousand tokens, the rest is
/// margin for slow disks.
const MEMORY_SAVE_S: u64 = 60;

pub(crate) use mango_common::user_error as user;

/// The model is not on this computer: it is not in the list, or files of it are not on the disk. Its text is the sentence
/// for the user, with the technical detail.
#[derive(Debug)]
pub struct NotHere(pub String);

impl std::fmt::Display for NotHere {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotHere {}

/// Value that follows one of the options `names` in the engine arguments.
fn arg_value<'a>(args: &'a [String], names: &[&str]) -> Option<&'a str> {
    args.windows(2).find(|w| names.contains(&w[0].as_str())).map(|w| w[1].as_str())
}

fn set_env(env: &mut Vec<(String, String)>, k: &str, v: String) {
    match env.iter_mut().find(|e| e.0 == k) {
        Some(e) => e.1 = v,
        None => env.push((k.to_string(), v)),
    }
}

/// `model_key`: key in mango-models.json; `None` = the file's default.
pub fn plan(paths: &Paths, model_key: Option<&str>, port: u16) -> Result<EnginePlan> {
    plan_excluding(paths, model_key, port, &[])
}

/// Like `plan`, without the `excluded` GPUs (GPU indexes): they have been released for another job.
/// A model that needs one doesn't start (error with the reason).
pub fn plan_excluding(paths: &Paths, model_key: Option<&str>, port: u16, excluded: &[u32]) -> Result<EnginePlan> {
    plan_for(paths, model_key, port, &detect(paths)?, excluded)
}

/// Like `plan_excluding`, on given hardware instead of this PC's.
pub fn plan_for(paths: &Paths, model_key: Option<&str>, port: u16, hw: &Hardware, excluded: &[u32]) -> Result<EnginePlan> {
    let file = load_models(paths)?;
    build_plan(paths, &file, model_key, port, hw, excluded, gguf::read_shape)
}

/// Where a model is started for a measure instead of where the user's choices put it: the cards by id (`Hardware::card_id`),
/// none for the processor, and its threads (`None` = one for each physical core). The choices are not changed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Place {
    pub cards: Vec<String>,
    pub threads: Option<u32>,
}

/// Like `plan_for`, with the model at `place` instead of where the choices put it. A model that does not run there says why.
pub fn plan_at(paths: &Paths, key: &str, port: u16, hw: &Hardware, place: &Place) -> Result<EnginePlan> {
    let file = load_models(paths)?;
    build_plan_with(paths, &file, Some(key), port, hw, &[], gguf::read_shape, Some(place))
}

/// The choices of `key` as the plan reads them: the user's, or `place` over them.
fn scope_of(paths: &Paths, key: &str, hw: &Hardware, place: Option<&Place>) -> Result<choices::Scope> {
    let scope = choices::read(paths)?.scope(key);
    Ok(match place {
        Some(place) => scope.at(place, hw),
        None => scope,
    })
}

/// How the start is composed: the engine, the context, the GPUs, the environment, the setup's own arguments, and
/// whether the engine can save the conversation before stopping.
struct Parts {
    ctx: u32,
    gpus_used: Vec<Gpu>,
    env: Vec<(String, String)>,
    /// The arguments after those common to all (the `-m`, the port...) and before mmproj and template.
    args: Vec<String>,
    /// Arguments after mmproj and template (`-ub`, `-ts`: the order is the measured one).
    args_after: Vec<String>,
    disk_memory: bool,
    /// The most conversations the engine can take at once (`SlotCache::growth`).
    parallel: u32,
    /// Every weight goes to dedicated cards: the engine reads the model instead of mapping it (`no_mmap_args`).
    on_cards: bool,
}

/// The body of `plan` with hardware and GGUF reading passed in from outside, to test it without a GPU.
fn build_plan(
    paths: &Paths,
    file: &ModelsFile,
    model_key: Option<&str>,
    port: u16,
    hw: &Hardware,
    excluded: &[u32],
    read_shape: impl FnOnce(&Path, &str, &str) -> Result<split::ModelShape>,
) -> Result<EnginePlan> {
    build_plan_with(paths, file, model_key, port, hw, excluded, read_shape, None)
}

/// `build_plan`, with the model at `place` if one is given.
#[allow(clippy::too_many_arguments)]
fn build_plan_with(
    paths: &Paths,
    file: &ModelsFile,
    model_key: Option<&str>,
    port: u16,
    hw: &Hardware,
    excluded: &[u32],
    read_shape: impl FnOnce(&Path, &str, &str) -> Result<split::ModelShape>,
    place: Option<&Place>,
) -> Result<EnginePlan> {
    let processor = Hardware { integrated: false, ..hw.clone() };
    let key = model_key.unwrap_or(&file.default);
    if setup_for(paths, key, &model_cfg(file, key)?, hw, &scope_of(paths, key, hw, place)?.choices).is_ok_and(|s| s.for_integrated(paths, hw)) {
        return plan_on(paths, file, model_key, port, &processor, excluded, read_shape, None, place);
    }
    let mut plan = plan_on(paths, file, model_key, port, hw, excluded, read_shape, None, place)?;
    if plan.gpus_used.iter().any(|g| hw.borrows_ram(g)) {
        // Without the integrated graphics no card counts, and no profile is measured for such a PC: no GGUF is read.
        let build = Some(choose_build(hw));
        plan.fallback = plan_on(paths, file, model_key, port, &processor, excluded, |_, _, _| bail!("no profile without cards"), build, place)
            .map_err(|e| mango_common::startup_log(paths, &format!("no plan on the processor for {key} if the integrated graphics fails: {e:#}")))
            .ok()
            .map(Box::new);
    }
    Ok(plan)
}

/// `build_plan` without the fallback. `stands_in_for`: the build of the plan this one stands in for on the processor
/// (`EnginePlan::fallback`): its program runs the model with no card (`-dev none`), so the processor's own build need not
/// be on the disk.
#[allow(clippy::too_many_arguments)]
fn plan_on(
    paths: &Paths,
    file: &ModelsFile,
    model_key: Option<&str>,
    port: u16,
    hw: &Hardware,
    excluded: &[u32],
    read_shape: impl FnOnce(&Path, &str, &str) -> Result<split::ModelShape>,
    stands_in_for: Option<Build>,
    place: Option<&Place>,
) -> Result<EnginePlan> {
    let key = model_key.unwrap_or(&file.default);
    let cfg = model_cfg(file, key)?;
    if cfg.cloud.is_some() {
        bail!("{}", tr!("Il modello «{key}» è un modello online, non si avvia in locale.", "The model «{key}» is an online model, it doesn't start locally."));
    }
    if cfg.image.is_some() {
        bail!("{}", tr!("Il modello «{key}» fa immagini: non si avvia come un modello che scrive.", "The model «{key}» makes images: it doesn't start as a model that writes."));
    }
    let scope = scope_of(paths, key, hw, place)?;

    let mut setup = setup_for(paths, key, &cfg, hw, &scope.choices)?;
    let gguf_rel = cfg.gguf_for(setup.engine()).ok_or_else(|| {
        user(
            &tr!("La configurazione del modello è incompleta. Reinstalla l'applicazione.", "The model configuration is incomplete. Reinstall the application."),
            format!("model «{key}» without gguf"),
        )
    })?;
    let gguf = paths.models.join(gguf_rel);
    let remedy = tr!(
        "Scaricalo da Impostazioni › Modelli.",
        "Download it from Settings › Models."
    );
    let not_on_disk = tr!("Il modello «{}» non è sul disco.", "The model «{}» is not on disk.", cfg.label);
    let of_the_model = |p: &Path, what: &str| require(p, what, &remedy).map_err(|e| anyhow::Error::new(NotHere(e.to_string())));
    of_the_model(&gguf, &not_on_disk)?;
    for piece in cfg.files_needed(setup.engine()).into_iter().filter(|rel| *rel != gguf_rel && cfg.mmproj.as_deref() != Some(*rel)) {
        of_the_model(&paths.models.join(piece), &not_on_disk)?;
    }
    let mmproj = match &cfg.mmproj {
        Some(rel) => {
            let p = paths.models.join(rel);
            of_the_model(&p, &tr!("Manca la parte del modello che legge le immagini.", "The part of the model that reads images is missing."))?;
            Some(p)
        }
        None => None,
    };
    let template = match &cfg.chat_template {
        Some(name) => {
            let p = paths.dist.join("chat-templates").join(name);
            require(
                &p,
                &tr!("Manca un file di Mango Code (il formato della conversazione).", "A Mango Code file is missing (the conversation format)."),
                &tr!("Reinstalla l'applicazione.", "Reinstall the application."),
            )?;
            Some(p)
        }
        None => None,
    };

    // The cards the plan leaves out: those lent to another job and those the user doesn't use.
    let unused = general::unused_indexes(hw, &scope);
    let parts = match &setup {
        Setup::Profile(p) => {
            let left: Vec<u32> = excluded.iter().chain(&unused).copied().collect();
            let parts = profile_parts(p, &gguf, cfg.encoder_bytes(), hw, &left, scope.choices.context, read_shape)?;
            Parts { disk_memory: has_disk_memory(paths, &p.engine), ..parts }
        }
        Setup::General { .. } => {
            let g = general::plan(file, &cfg, hw, excluded, &scope)?;
            Parts { ctx: g.ctx, gpus_used: g.gpus, env: g.env, args: g.args, args_after: vec![], disk_memory: false, parallel: g.parallel, on_cards: g.on_cards }
        }
    };
    let Parts { ctx, gpus_used, env, args: setup_args, args_after, disk_memory, parallel, on_cards } = parts;
    check_left(&cfg.label, &gpus_used, excluded, &unused)?;
    if matches!(setup, Setup::General { .. }) && gpus_used.is_empty() {
        match (stands_in_for, &mut setup) {
            (Some(build), Setup::General { build: b, .. }) => *b = build,
            _ => setup.on_processor(),
        }
    }
    let dir = installed_engine(paths, setup.engine(), setup.build()).ok_or_else(|| {
        user(
            &tr!("Manca il motore che esegue il modello. Reinstalla l'applicazione.", "The engine that runs the model is missing. Reinstall the application."),
            format!("no llama-server.exe for «{}» ({}) in {}", setup.engine(), setup.build().as_str(), paths.engines.join(setup.engine()).display()),
        )
    })?;
    let exe = dir.join("llama-server.exe");
    // Official llama.cpp brings the tool of the fit with it; the profiles' engines and the forks keep the memory their measures
    // count (a fork is not asked to carry the tool).
    let fit = (on_cards && !gpus_used.is_empty() && matches!(&setup, Setup::General { engine, .. } if engine == GENERAL_ENGINE))
        .then(|| {
            let devices = match setup.build().cuda_major() {
                Some(_) => (0..gpus_used.len()).map(|i| format!("CUDA{i}")).collect(),
                None => Vec::new(),
            };
            // The projector's own size: a model added by the user has no size of it in the catalog.
            let encoder_mib = mmproj.as_ref().map_or(0, |p| (std::fs::metadata(p).map_or(0, |m| m.len()) + cfg.encoder_compute_bytes()).div_ceil(split::MIB));
            let margins_mib = (0..gpus_used.len()).map(|i| fit::MARGIN_MIB + if i == 0 { encoder_mib } else { 0 }).collect();
            FitContext { exe: dir.join("llama-fit-params.exe"), target: ctx, min: split::MIN_CTX.min(ctx), step: general::CTX_STEP, devices, margins_mib }
        });

    let slots = paths.data.join("slots");
    std::fs::create_dir_all(&slots).map_err(|e| {
        user(&tr!("Non riesco a preparare la cartella di lavoro di Mango Code.", "I can't prepare Mango Code's working folder."), format!("{}: {e}", slots.display()))
    })?;
    let mut args: Vec<String> = vec![
        "-m".into(),
        mango_common::engine_path(&gguf),
        "-c".into(),
        ctx.to_string(),
        "--jinja".into(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--slot-save-path".into(),
        mango_common::engine_path(&slots),
        "-np".into(),
        "1".into(),
        "--no-warmup".into(),
        "--metrics".into(),
    ];
    let slot_flags_at = args.len();
    // On-disk memory (the engines that have it, `disk_memory`): conversations and system prompts stay ready between one stop and the
    // next (GPUs lent, model switch, shutdown) and when moving from one conversation to another.
    if disk_memory {
        let (dir, mib) = memory::prepare(&paths.data.join("memory"), &slots, key).map_err(|e| {
            user(&tr!("Non riesco a preparare la cartella di lavoro di Mango Code.", "I can't prepare Mango Code's working folder."), format!("{e:#}"))
        })?;
        args.extend([
            "--cache-disk".into(),
            mango_common::engine_path(&dir),
            "--cache-disk-mib".into(),
            mib.to_string(),
            "--cache-disk-hours".into(),
            memory::MEMORY_HOURS.to_string(),
        ]);
    }
    args.extend(setup_args);
    if on_cards {
        args.extend(no_mmap_args(paths, setup.engine()));
    }
    if let Some(p) = &mmproj {
        args.extend(["--mmproj".into(), mango_common::engine_path(p)]);
    }
    if let Some(p) = &template {
        args.extend(["--chat-template-file".into(), mango_common::engine_path(p)]);
    }
    args.extend(args_after);
    // With several slots the engine's RAM cache of prompts is off (the manager keeps the idle conversations on disk) and, with
    // it, the clearing of idle slots into it; the pool is shared by all the slots.
    let growth = (!disk_memory && parallel > 1).then(|| {
        let mut more = args.clone();
        if let Some(np) = more.iter().position(|a| a == "-np") {
            more[np + 1] = parallel.to_string();
        }
        let flags = ["--kv-unified", "--no-cache-idle-slots", "--cache-ram", "0", "--ctx-checkpoints", &general::CHECKPOINTS_PER_SLOT.to_string()].map(String::from);
        more.splice(slot_flags_at..slot_flags_at, flags);
        Growth { parallel, args: more }
    });

    let url = format!("http://127.0.0.1:{port}");
    // The engines with their own on-disk memory save the open conversation before stopping (it restores itself). For the
    // others (official llama.cpp) the manager keeps the slot files itself (`slots`): the conversations that leave a slot and
    // the system prompt of the new ones.
    let shutdown_post = disk_memory.then(|| PostCall { url: format!("{url}/slots/0?action=persist"), body: String::new(), timeout_s: MEMORY_SAVE_S });
    let slot_cache = (!disk_memory).then(|| SlotCache {
        folder: slots.clone(),
        memory: paths.data.join("memory"),
        model: key.to_string(),
        signature: slot_signature(&exe, &gguf, &args),
        pool: ctx,
        parallel: 1,
        growth,
    });
    Ok(EnginePlan {
        key: key.to_string(),
        spec: ProcSpec {
            name: "engine".into(),
            exe,
            args,
            env,
            env_remove: vec![],
            cwd: None,
            health_url: Some(format!("{url}/health")),
            ready_timeout_s: READY_TIMEOUT_S,
            shutdown_post,
            startup_post: None,
        },
        url,
        label: cfg.label,
        ctx,
        images: mmproj.is_some(),
        gpus_used,
        gguf,
        slots: slot_cache,
        fallback: None,
        fit,
    })
}

/// The profile splits the layers across the GPUs by itself. If it declares the GPUs or the layer map by hand, it
/// wins (explicit override) and the automatic plan touches neither the GPUs nor the context; a profile without
/// `split` uses all the GPUs, with its own `-ts`.
pub(crate) fn auto_split(p: &Profile) -> bool {
    p.split && !p.env.contains_key("CUDA_VISIBLE_DEVICES") && !p.env.contains_key("LLAMA_LAYER_DEVICES")
}

/// The K and V cache types in the profile's arguments (`f16` if it doesn't say).
fn cache_types(p: &Profile) -> (&str, &str) {
    (arg_value(&p.args, &["-ctk", "--cache-type-k"]).unwrap_or("f16"), arg_value(&p.args, &["-ctv", "--cache-type-v"]).unwrap_or("f16"))
}

/// A profile's context and cards on `hw` before starting, when the model may not be on disk yet: with the automatic
/// split what the model's shape in the catalog leaves on the cards (error if it doesn't fit), otherwise the profile's.
/// Without the shape in the catalog the profile's context holds, on all the cards that are left: the plan confirms
/// it, reading the GGUF. `excluded`: the cards lent or left out; `chosen`: the context the user chose, if any.
pub(crate) fn profile_fit(cfg: &catalog::ModelCfg, p: &Profile, hw: &Hardware, excluded: &[u32], chosen: Option<u32>) -> Result<(u32, Vec<Gpu>)> {
    let gpus: Vec<Gpu> = hw.usable().cloned().collect();
    let want = chosen.map_or(p.ctx, |c| c.min(p.ctx));
    if !auto_split(p) {
        return Ok((want, manual_gpus(p, gpus)?));
    }
    let available: Vec<Gpu> = gpus.into_iter().filter(|g| !excluded.contains(&g.index)).collect();
    if available.is_empty() {
        bail!(
            "{}",
            tr!(
                "Per il modello «{}» non c'è nessuna scheda video da usare: mancano, hanno troppa poca memoria o sono segnate come non usate.",
                "There is no graphics card to use for the model «{}»: there are none, they have too little memory or they are marked as not used.",
                cfg.label
            )
        );
    }
    let (ctk, ctv) = cache_types(p);
    let Some(shape) = cfg.shape(ctk, ctv)? else { return Ok((want, available)) };
    let placement = split::partition(&available, &shape, want, p.mtp.is_some(), cfg.encoder_bytes())?;
    let used = placement_cards(&placement);
    Ok((placement.ctx, used.into_iter().map(|i| available[i].clone()).collect()))
}

/// The cards a profile that declares them by hand uses: those of its `CUDA_VISIBLE_DEVICES`, or all.
pub(crate) fn manual_gpus(p: &Profile, gpus: Vec<Gpu>) -> Result<Vec<Gpu>> {
    let Some(list) = p.env.get("CUDA_VISIBLE_DEVICES") else { return Ok(gpus) };
    list.split(',')
        .map(|s| {
            let i: u32 = s.trim().parse().map_err(|_| {
                user(&tr!("La configurazione delle schede video è errata.", "The graphics card configuration is wrong."), format!("CUDA_VISIBLE_DEVICES={list}"))
            })?;
            gpus.iter().find(|g| g.index == i).cloned().ok_or_else(|| {
                user(
                    &tr!("La configurazione indica una scheda video che non c'è.", "The configuration names a graphics card that isn't there."),
                    format!("CUDA_VISIBLE_DEVICES={list}, GPUs found: {}", gpus.len()),
                )
            })
        })
        .collect()
}

/// The model's cards in order (the main one is CUDA0), then the image encoder's if the model doesn't use it.
fn placement_cards(placement: &split::Placement) -> Vec<usize> {
    let mut used = placement.gpus.clone();
    used.extend(placement.encoder.filter(|e| !used.contains(e)));
    used
}

/// A plan that needs a card lent to another job or left out by the user doesn't start, and says which of the two.
pub(crate) fn check_left(label: &str, used: &[Gpu], lent: &[u32], unused: &[u32]) -> Result<()> {
    let Some(g) = used.iter().find(|g| lent.contains(&g.index) || unused.contains(&g.index)) else { return Ok(()) };
    if unused.contains(&g.index) {
        bail!(
            "{}",
            tr!(
                "Il modello «{}» ha bisogno della scheda {} ({}), che hai segnato come non usata.",
                "The model «{}» needs graphics card {} ({}), which you marked as not used.",
                label,
                g.index,
                g.name
            )
        );
    }
    bail!(
        "{}",
        tr!(
            "Il modello «{}» ha bisogno della scheda {} ({}), che è stata liberata per un altro lavoro.",
            "The model «{}» needs graphics card {} ({}), which has been released for another job.",
            label,
            g.index,
            g.name
        )
    )
}

/// A profile's setup: its GPUs, its context (the profile's, or the user's if smaller), its environment and its
/// arguments. `encoder`: bytes of the image encoder, 0 if the model doesn't read images.
fn profile_parts(
    p: &Profile,
    gguf: &Path,
    encoder: u64,
    hw: &Hardware,
    excluded: &[u32],
    chosen: Option<u32>,
    read_shape: impl FnOnce(&Path, &str, &str) -> Result<split::ModelShape>,
) -> Result<Parts> {
    let manual = !auto_split(p);
    let gpus: Vec<Gpu> = hw.usable().cloned().collect();
    let available: Vec<Gpu> = gpus.iter().filter(|g| !excluded.contains(&g.index)).cloned().collect();
    let mut ctx = chosen.map_or(p.ctx, |c| c.min(p.ctx));
    // The engines (patched forks) turn on CUDA graphs even on Pascal/Turing with this variable.
    let mut env: Vec<(String, String)> =
        vec![("CUDA_DEVICE_ORDER".into(), "PCI_BUS_ID".into()), ("GGML_CUDA_GRAPHS_ANY_ARCH".into(), "1".into())];
    let gpus_used = if manual {
        manual_gpus(p, gpus)?
    } else {
        let (ctk, ctv) = cache_types(p);
        let shape = read_shape(gguf, ctk, ctv)
            .map_err(|e| user(&tr!("Non riesco a leggere il modello.", "I can't read the model."), format!("{}: {e:#}", gguf.display())))?;
        let placement = split::partition(&available, &shape, ctx, p.mtp.is_some(), encoder)?;
        ctx = placement.ctx;
        let used = placement_cards(&placement);
        let visible: Vec<String> = used.iter().map(|&i| available[i].index.to_string()).collect();
        env.push(("CUDA_VISIBLE_DEVICES".into(), visible.join(",")));
        // With a single GPU visible the map isn't needed: the engine puts everything on the only GPU. With the
        // encoder's GPU added it is, so that no layer goes there.
        if used.len() > 1 {
            let map: Vec<String> = placement.layer_devices.iter().map(|d| d.to_string()).collect();
            env.push(("LLAMA_LAYER_DEVICES".into(), map.join(",")));
        }
        if let Some(e) = placement.encoder {
            let pos = used.iter().position(|&i| i == e).expect("the encoder's GPU is among the visible ones");
            env.push(("MTMD_BACKEND_DEVICE".into(), format!("CUDA{pos}")));
        }
        used.into_iter().map(|i| available[i].clone()).collect()
    };
    for (k, v) in &p.env {
        set_env(&mut env, k, v.clone());
    }

    let mut args = p.args.clone();
    if let Some(n) = p.mtp {
        args.extend(["--spec-type".into(), format!("mtp:n_max={n},p_min=0.0")]);
    }
    let mut args_after = Vec::new();
    if let Some(ub) = p.ub {
        args_after.extend(["-ub".into(), ub.to_string()]);
    }
    if let Some(ts) = &p.ts {
        args_after.extend(["-ts".into(), ts.clone()]);
    }
    Ok(Parts { ctx, gpus_used, env, args, args_after, disk_memory: false, parallel: 1, on_cards: true })
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod choice_tests;
#[cfg(test)]
mod real_memory_tests;
#[cfg(test)]
mod measure_tests;
#[cfg(test)]
mod measure_send_tests;

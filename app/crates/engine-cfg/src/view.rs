//! What the app tells about the models and the computer, with the user's choices (`choices.rs`) taken into account:
//! the verdict «fits / doesn't fit», where it runs and with what context are those the plan would use at start.
//!
//! - `recommended`: the catalog's local models with the verdict, for the first start.
//! - `models_view`: for each model the verdict, the choices offered here (`Limits`), the saved choices and the
//!   catalog's line and sampling values.
//! - `computer_view`: the cards (used or not, and why one can't be), the cores, the RAM, the models' folder.

use crate::catalog::{load_models, model_cfg, setup_for, ModelCfg, ModelsFile, Origin, Setup};
use crate::choices::{self, Choices, ChoicesFile, SmallModels, WhereChoice};
use crate::fit_check::{self, FitWanted};
use crate::general::{self, Fit, Located, Placement};
use crate::hardware::{choose_build, Gpu, Hardware, Vendor};
use crate::profiles::Profile;
use crate::reasoning;
use crate::measure::{self, MeasuredSpeed};
use crate::speed::{cpu_speed_at, Speed};
use crate::split::MIN_CTX;
use anyhow::Result;
use mango_common::catalog::Sampling;
use mango_common::{free_space, tr, Build, Paths};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// The model, the setup it would run with and where: what every verdict is made of.
pub(crate) struct Assessed {
    pub setup: Result<Setup>,
    pub located: Located,
    /// The engine's answer about this plan is still to come (`fit_check`): what the app must ask it.
    pub wanted: Option<FitWanted>,
}

/// The engine `setup` runs with is on the disk. A program that holds the cards may send the model to the processor, whose engine
/// is not: the model is still on the computer with the engine of its place with the cards free, and its start says the cards are
/// taken (`taken_since_plan`).
pub(crate) fn engine_on_disk(paths: &Paths, file: &ModelsFile, key: &str, cfg: &ModelCfg, hw: &Hardware, choices: &ChoicesFile, setup: &Setup) -> bool {
    use mango_common::download::installed_engine;
    if installed_engine(paths, setup.engine(), setup.build()).is_some() {
        return true;
    }
    let free = Hardware {
        gpus: hw.gpus.iter().map(|g| Gpu { used_mib: g.used_mib.map(|u| if g.programs_mib() > 0 { 0 } else { u }), ..g.clone() }).collect(),
        ..hw.clone()
    };
    free.gpus != hw.gpus && assess(paths, file, key, cfg, &free, choices, &[]).setup.as_ref().is_ok_and(|s| installed_engine(paths, s.engine(), s.build()).is_some())
}

/// Where `cfg` runs on `hw` with the choices saved for `key`, and why: the profile if the choice is «auto» and there is
/// one, otherwise the general plan; what the plan itself would do at start, with the cards in `lent` lent to another job.
pub(crate) fn assess(paths: &Paths, file: &ModelsFile, key: &str, cfg: &ModelCfg, hw: &Hardware, choices: &ChoicesFile, lent: &[u32]) -> Assessed {
    let scope = choices.scope(key);
    let mut setup = setup_for(paths, key, cfg, hw, &scope.choices);
    let mut located = match &setup {
        Err(e) => Located { fit: None, reason: format!("{e:#}") },
        Ok(Setup::General { build, .. }) => general::evaluate(file, cfg, hw, *build, &scope, lent),
        Ok(Setup::Profile(p)) => profile_located(cfg, p, hw, &scope, lent),
    };
    if let (Ok(setup), Some(Fit { placement: Placement::Cpu, .. })) = (&mut setup, &located.fit) {
        setup.on_processor();
    }
    // The reason is shown to the user: the detail of an error is for the log.
    located.reason = mango_common::without_detail(&located.reason);
    // only Automatic takes a tailored setup; an error reading it is already the setup's above
    let tailored_off = if scope.choices.place == WhereChoice::Auto { crate::profiles::tailored_left_out(paths, key, hw).ok().flatten() } else { None };
    if let Some(g) = tailored_off {
        located.reason = tr!(
            "L'assetto su misura per questo PC usa la scheda {} ({}), che hai segnato come non usata. {}",
            "The setup tailored to this PC uses graphics card {} ({}), which you marked as not used. {}",
            g.index,
            g.name,
            located.reason
        );
    }
    let (located, wanted) = match &setup {
        Ok(s) => fit_check::judged(paths, file, key, cfg, hw, &scope, lent, s, located),
        Err(_) => (located, None),
    };
    Assessed { setup, located, wanted }
}

pub(crate) fn profile_located(cfg: &ModelCfg, p: &Profile, hw: &Hardware, scope: &choices::Scope, lent: &[u32]) -> Located {
    let unused = general::unused_indexes(hw, scope);
    let left: Vec<u32> = unused.iter().chain(lent).copied().collect();
    let fit = crate::profile_fit(cfg, p, hw, &left, scope.choices.context).and_then(|(ctx, gpus)| {
        crate::check_left(&cfg.label, &gpus, lent, &unused)?;
        Ok((ctx, gpus))
    });
    let (ctx, gpus) = match fit {
        Ok(f) => f,
        Err(e) => return Located { fit: None, reason: format!("{e:#}") },
    };
    let reason = if p.tailored() {
        let measured = match &p.measurements.date {
            Some(d) => {
                let d = mango_common::i18n::long_date(d);
                tr!("misurato il {d}", "measured on {d}")
            }
            None => tr!("non ancora misurato", "not measured yet"),
        };
        tr!("Ha un assetto su misura per questo PC, {measured}.", "It has a setup tailored to this PC, {measured}.")
    } else {
        let k = crate::split::context_label(ctx);
        tr!("Ci sta col suo motore, con {k} di contesto.", "It fits with its own engine, with {k} of context.")
    };
    Located { fit: Some(Fit { placement: p.placement(), ctx, gpus }), reason }
}

/// A catalog model and whether it fits this hardware.
#[derive(Debug, Clone, PartialEq)]
pub struct Recommendation {
    pub model: String,
    /// Where it runs; `None` if it doesn't fit.
    pub placement: Option<Placement>,
    /// Context it runs with; 0 if it doesn't fit.
    pub context: u32,
    pub reason: String,
    /// How much the model's files needed by its engine on this PC weigh (weights and image encoder).
    pub bytes: u64,
    /// It has a profile optimized for this PC.
    pub profile: bool,
    pub origin: Origin,
    /// Among the recommended ones that fit, probably the fastest (`mark_fastest`).
    pub fastest: bool,
    /// A model for small graphics cards (catalog `fallback`): proposed only when no other one fits on the cards.
    pub fallback: bool,
    /// Only on request (catalog `on_request`): never preselected nor the fastest.
    pub on_request: bool,
    /// How fast it writes, when it runs on the processor (`speed.rs`).
    pub speed: Option<Speed>,
    /// Its measured speed at the place it runs at today, when it was measured under today's conditions.
    pub measured: Option<MeasuredSpeed>,
    /// Its memory is estimated (a model of the user's that the count doesn't know): the verdict may be wrong.
    pub estimated: bool,
}

/// A local model of the catalog assessed on a PC.
struct Ranked {
    cfg: ModelCfg,
    assessed: Assessed,
    recommendation: Recommendation,
}

/// The catalog's local models, in its order, each with the verdict for `hw` and the user's choices: with the profile
/// if the choice is «auto» and there is one, otherwise with the general plan.
fn rank(paths: &Paths, file: &ModelsFile, choices: &ChoicesFile, hw: &Hardware, measured: &measure::Summary) -> Result<Vec<Ranked>> {
    let mut assessed = Vec::new();
    let mut recommendations = Vec::new();
    // The bytes of weights read for every token, next to each recommendation: they only serve to find the fastest.
    let mut read = Vec::new();
    for key in file.local() {
        let cfg = model_cfg(file, key)?;
        let a = assess(paths, file, key, &cfg, hw, choices, &[]);
        let engine = cfg.engine_with(&a.setup);
        let placement = a.located.fit.as_ref().map(|f| f.placement);
        let read_per_token = cfg.read_per_token(engine);
        read.push(read_per_token);
        recommendations.push(Recommendation {
            model: key.to_string(),
            placement,
            context: a.located.fit.as_ref().map_or(0, |f| f.ctx),
            reason: a.located.reason.clone(),
            bytes: cfg.files_for(engine).map(|f| f.size).sum(),
            profile: matches!(&a.setup, Ok(Setup::Profile(p)) if p.tailored()),
            origin: file.origin(key),
            fastest: false,
            fallback: cfg.fallback,
            on_request: cfg.on_request,
            speed: (placement == Some(Placement::Cpu)).then(|| cpu_speed_at(read_per_token, hw.cpu_bandwidth_mib_s)),
            measured: measured.today.get(key).copied(),
            estimated: cfg.memory_estimated(),
        });
        assessed.push((cfg, a));
    }
    mark_fastest(&mut recommendations, &read);
    Ok(assessed.into_iter().zip(recommendations).map(|((cfg, assessed), recommendation)| Ranked { cfg, assessed, recommendation }).collect())
}

/// The catalog's local models, in its order, each with the verdict for `hw`.
pub fn recommended(paths: &Paths, hw: &Hardware) -> Result<Vec<Recommendation>> {
    let (file, choices) = (load_models(paths)?, choices::read(paths)?);
    Ok(rank(paths, &file, &choices, hw, &measure::Summary::default())?.into_iter().map(|r| r.recommendation).collect())
}

/// Among the recommended ones that fit, the probably fastest to write: on the cards beats the processor; at equal
/// place, whoever reads fewer weights for each token wins (a MoE reads only the chosen experts). On a tie, the first.
/// A `fallback` model takes part only if no other one fits on the cards; an `on_request` one never.
fn mark_fastest(v: &mut [Recommendation], read: &[u64]) {
    let recommended = |c: &Recommendation| c.origin == Origin::Recommended && !c.on_request;
    let others_on_cards = v.iter().any(|c| !c.fallback && recommended(c) && c.placement == Some(Placement::Gpu));
    let best = v
        .iter()
        .zip(read)
        .enumerate()
        .filter(|(_, (c, _))| recommended(c) && !(c.fallback && others_on_cards))
        .filter_map(|(i, (c, &l))| Some((c.placement? == Placement::Cpu, l, i)))
        .min();
    if let Some((_, _, i)) = best {
        v[i].fastest = true;
    }
}

/// Where a model runs and with what context: the cards by name, none on the processor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Where {
    pub placement: Placement,
    pub gpus: Vec<String>,
    pub context: u32,
}

/// Whether a model fits this computer with the user's choices, and where.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Verdict {
    pub fits: bool,
    /// `None` if it doesn't fit.
    #[serde(rename = "where")]
    pub place: Option<Where>,
    /// One sentence: why it fits like this, or why it doesn't.
    pub reason: String,
    /// Only on the processor.
    pub speed: Option<Speed>,
    /// What was measured at the place the model runs at, instead of the band.
    pub measured: Option<MeasuredSpeed>,
    pub fastest: bool,
    /// The engine has not yet answered whether the plan fits (`fit_check`): the app asks it, and announces the answer.
    #[serde(skip)]
    pub check: Option<FitWanted>,
    /// The memory the model asks is estimated from the size of its files (a model of the user's that Mango Code doesn't
    /// know yet): the verdict may be wrong.
    pub estimated: bool,
}

/// What can be chosen for a model here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Limits {
    /// The «where it runs» choices that work on this computer: a model that needs its own engine only has «auto»,
    /// and with Vulkan and a card that can't be left out only the processor is left.
    #[serde(rename = "where")]
    pub places: Vec<WhereChoice>,
    /// The contexts offered with the current choice of where: 32K, 64K, 128K... up to the largest that fits, which is
    /// the last one. Empty if the model doesn't fit.
    pub context: Vec<u32>,
    /// What the model's chat template lets the user choose about its reasoning: "off" and "on", or "low", "medium" and
    /// "high"; empty when it offers nothing (also while the model is not on the computer: its template is in its file).
    pub reasoning: Vec<String>,
    /// The level of `reasoning` the model takes when the user chose none.
    pub reasoning_default: Option<String>,
}

/// A local model of the catalog for the app: what the plan says about it here, what can be chosen and what is chosen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelView {
    pub key: String,
    pub label: String,
    /// The catalog's line in the app's language; empty if the model has none.
    pub about: String,
    pub images: bool,
    /// Added by the user («Another model»).
    pub user: bool,
    /// Its files that Mango Code never downloaded (a GGUF the user chose on the computer), where they are: «Remove» takes
    /// the model off the list and leaves them. Empty for a model whose files Mango Code downloads.
    pub own_files: Vec<String>,
    /// The folder where Mango Code's own files of the model are when the user put them outside the models folder
    /// (`mango_common::model_files`); `None` when they are in the models folder.
    pub placed_in: Option<String>,
    /// Weights, image encoder and engine are on disk: it can be used.
    pub present: bool,
    /// The harness the catalog gives the model: it is that one and the user cannot choose another. `None`: the user's choice.
    pub harness: Option<String>,
    /// Its files are on the disk, so a download brings only its engine (`bytes` then counts the engine alone).
    pub weights_on_disk: bool,
    /// Its files are on the disk and it waits for the new version of its engine, whose old version is on the disk: the
    /// update of the engine brings it (`engine_updates`). It stays with the models on the computer.
    pub waits_engine: bool,
    /// What a download brings here: its files for its engine that are not on the disk yet, and the engine if it is
    /// missing. For a model that is there, or that waits for its engine, what its files weigh.
    pub bytes: u64,
    /// What its files weigh, wherever they are.
    pub files_bytes: u64,
    /// The values a request to the model gets: the model's own, with the style and the values the user chose.
    pub sampling: Option<Sampling>,
    pub verdict: Verdict,
    /// «Recommended»: the best of ours for this computer, on disk or not (`mark_recommended`).
    pub recommended: bool,
    /// Only on request: never proposed.
    pub on_request: bool,
    pub limits: Limits,
    /// There is a setup tailored to this computer for the model (it counts when the choice is «auto»).
    pub tailored: bool,
    pub choices: Choices,
}

impl ModelView {
    /// The engine runs this model with `plan`: the row says what the engine does, not what the plan of the verdict would do now. It
    /// fits where it runs, on the cards named and with the context it started with (also a start the user asked for beside other
    /// programs, which the verdict does not foresee), and a context can be chosen up to it. When the engine's memory fit gave it less
    /// than the plan asked, the row says what it got and the choice stays as the verdict made it: after another program is closed, a
    /// larger context starts the model again and the fit measures again.
    pub fn running_on(&mut self, hw: &Hardware, plan: &crate::EnginePlan) {
        let gpus: Vec<String> = plan.gpus_used.iter().map(|g| hw.card_id(g)).collect();
        let k = crate::split::context_label(plan.ctx);
        self.verdict.reason = match gpus.is_empty() {
            true => tr!("In uso: gira sul processore, con {k} di contesto.", "In use: it runs on the processor, with {k} of context."),
            false => {
                let cards = gpus.join(" + ");
                tr!("In uso: gira su {cards}, con {k} di contesto.", "In use: it runs on {cards}, with {k} of context.")
            }
        };
        self.verdict.fits = true;
        self.verdict.place = Some(Where { placement: plan.placement(), gpus, context: plan.ctx });
        if self.limits.context.is_empty() {
            self.limits.context = offered_contexts(plan.ctx);
        }
    }
}

/// The local models of the catalog in its order, the user's last, each with its `ModelView` on `hw`, as if nothing was measured.
pub fn models_view(paths: &Paths, hw: &Hardware) -> Result<Vec<ModelView>> {
    models_view_with(paths, hw, &measure::Summary::default())
}

/// `models_view` with what the computer's measure kept (`measure.rs`): a model measured at its place shows its speed.
pub fn models_view_with(paths: &Paths, hw: &Hardware, measured: &measure::Summary) -> Result<Vec<ModelView>> {
    let (file, choices) = (load_models(paths)?, choices::read(paths)?);
    let build = choose_build(hw);
    let mut views = Vec::new();
    let mut fallback = Vec::new();
    for r in rank(paths, &file, &choices, hw, measured)? {
        let key = r.recommendation.model.as_str();
        let scope = choices.scope(key);
        let fit = r.assessed.located.fit.as_ref();
        // The largest context is the one without the user's own limit on it.
        let largest = match scope.choices.context {
            None => fit.map(|f| f.ctx),
            Some(_) => {
                let mut open = choices.clone();
                open.models.entry(key.to_string()).or_default().context = None;
                assess(paths, &file, key, &r.cfg, hw, &open, &[]).located.fit.map(|f| f.ctx)
            }
        };
        let offered = if r.cfg.only_automatic(paths) { vec![WhereChoice::Auto] } else { general::places(hw, build, &scope) };
        // A choice saved before a change in Computer that no longer offers it stays shown as chosen: the verdict says why
        // it does not run, and the user picks another.
        let places: Vec<WhereChoice> = [WhereChoice::Auto, WhereChoice::One, WhereChoice::All, WhereChoice::Cpu, WhereChoice::Pick]
            .into_iter()
            .filter(|p| offered.contains(p) || *p == scope.choices.place)
            .collect();
        let weights_on_disk = r.cfg.weights_on_disk(paths, r.cfg.engine_with(&r.assessed.setup));
        let (present, waits_engine, bytes) = match &r.assessed.setup {
            Ok(setup) => {
                // An engine catalog that cannot be read counts nothing here: the download itself says why it can't start.
                let engine = mango_common::download::engine_size(paths, setup.engine(), setup.build()).unwrap_or(0);
                let installed = engine_on_disk(paths, &file, key, &r.cfg, hw, &choices, setup);
                let present = weights_on_disk && installed;
                let waits = weights_on_disk && !installed && setup.arrives(paths, hw);
                let bytes = if present || waits { r.recommendation.bytes } else { engine + if weights_on_disk { 0 } else { r.recommendation.bytes } };
                (present, waits, bytes)
            }
            Err(_) => (false, false, r.recommendation.bytes),
        };
        fallback.push(r.recommendation.fallback);
        let reasoning = reasoning::of_model(paths, &r.cfg);
        views.push(ModelView {
            key: key.to_string(),
            label: r.cfg.label.clone(),
            about: r.cfg.about.as_ref().map_or_else(String::new, |a| a.text().to_string()),
            images: r.cfg.mmproj.is_some(),
            user: r.recommendation.origin == Origin::User,
            own_files: r
                .cfg
                .files_for(r.cfg.engine_with(&r.assessed.setup))
                .filter_map(|f| mango_common::download::users_file(paths, &f.path, &f.sha256, f.relocated))
                .map(|p| p.display().to_string())
                .collect(),
            placed_in: r
                .cfg
                .files_for(r.cfg.engine_with(&r.assessed.setup))
                .find(|f| f.relocated)
                .and_then(|f| Path::new(&f.path).parent())
                .map(|p| p.display().to_string()),
            present,
            harness: r.cfg.harness.clone(),
            weights_on_disk,
            waits_engine,
            bytes,
            files_bytes: r.recommendation.bytes,
            recommended: false,
            on_request: r.recommendation.on_request,
            sampling: Some(choices::effective_sampling(r.cfg.sampling, &scope.choices)).filter(|s| *s != Sampling::default()),
            verdict: Verdict {
                fits: fit.is_some(),
                place: fit.map(|f| Where { placement: f.placement, gpus: f.gpus.iter().map(|g| hw.card_id(g)).collect(), context: f.ctx }),
                reason: r.assessed.located.reason.clone(),
                speed: r.recommendation.speed,
                measured: r.recommendation.measured,
                fastest: r.recommendation.fastest,
                check: r.assessed.wanted.clone(),
                estimated: r.recommendation.estimated,
            },
            limits: Limits { places, context: largest.map_or_else(Vec::new, offered_contexts), reasoning: reasoning.levels(), reasoning_default: reasoning::default_of_model(paths, &r.cfg).map(String::from) },
            tailored: crate::profiles::lookup(paths, key, hw)?.is_some_and(|p| p.tailored()),
            choices: Choices { reasoning: scope.choices.reasoning.as_deref().and_then(|c| reasoning.resolve(c)).map(String::from), ..scope.choices },
        });
    }
    mark_recommended(&mut views, &fallback);
    Ok(views)
}

/// A start that failed, seen from now.
#[derive(Debug, Clone, PartialEq)]
pub struct AfterFailure {
    /// A model on the disk that fits now: not the failed one, not the one in use, never one only on request or for small
    /// cards (`fallback`). The default if it fits, otherwise the first in the catalog.
    pub proposal: Option<ModelView>,
    /// When the failed model fits this computer but does not fit at all in the memory the other programs leave on its
    /// cards: which cards and how much is in use there, in the sentence of a start refused for that (`taken_before_start`).
    pub taken: Option<String>,
}

/// What to say after the start of `failed` did not work. `used` is `(card index, used MiB, total MiB)` of the cards
/// (`gpu_memory`), read while no model of Mango Code is on them (empty otherwise): `now` is this computer without what the
/// other programs hold. `in_use`: the model of Mango Code that runs meanwhile, if any.
pub fn after_failure(paths: &Paths, hw: &Hardware, used: &[(u32, u64, u64)], failed: &str, default: Option<&str>, in_use: Option<&str>) -> Result<AfterFailure> {
    let (now, free) = (with_used(hw, used), left_free(hw, used));
    let (file, choices) = (load_models(paths)?, choices::read(paths)?);
    let fallback = |key: &str| model_cfg(&file, key).is_ok_and(|c| c.fallback);
    // A model that fits the memory the others leave only in the verdict (a setup measured with its cards free) would be
    // refused at its start: it is not proposed.
    let beside_others = |key: &str| model_cfg(&file, key).is_ok_and(|cfg| crowded(paths, &file, &choices, key, &cfg, hw, used, &[], &[]).is_empty());
    let views = models_view(paths, &now)?;
    let proposable = |v: &&ModelView| {
        v.key != failed && Some(v.key.as_str()) != in_use && v.present && v.verdict.fits && !v.on_request && !fallback(&v.key) && beside_others(&v.key)
    };
    let proposal = views.iter().filter(proposable).find(|v| Some(v.key.as_str()) == default).or_else(|| views.iter().find(proposable)).cloned();

    // Only a model that does not fit at all now: one that still fits, with less context or on another card, failed for
    // another reason, and the manager's sentence says which.
    let fits_now = views.iter().find(|v| v.key == failed).is_some_and(|v| v.verdict.fits);
    let full = models_view(paths, &free)?.into_iter().find(|v| v.key == failed);
    let taken = match full.as_ref().and_then(|v| v.verdict.place.as_ref().map(|p| (v, p))) {
        Some((_, before)) if !fits_now => {
            let cards: Vec<Gpu> = hw.gpus.iter().filter(|g| before.gpus.iter().any(|id| hw.names(id, g)) && held_by_others(g, used) > 0).cloned().collect();
            (!cards.is_empty()).then(|| in_use_sentence(&cards, used))
        }
        _ => None,
    };
    Ok(AfterFailure { proposal, taken })
}

/// Other programs hold memory that a model about to start counts on (`taken_before_start`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardsTaken {
    /// For the user: which cards, and how much memory is in use on each.
    pub sentence: String,
    /// The cards (indexes).
    pub cards: Vec<u32>,
}

/// Before `key` starts: whether it fits beside what the other programs hold on its cards now.
/// `used` as `gpu_memory` gives it, read while no model of Mango Code is on the cards; the cards in `lent` are lent to
/// another job, which holds them: the plan leaves them out, and what is used there is not looked at. On the integrated
/// graphics that borrows the PC's memory, the RAM the other programs leave free (`free_ram_mib`) is what counts. `None`
/// when it fits, and when nothing is known of the cards (an empty `used`, a model on the processor).
pub fn taken_before_start(paths: &Paths, hw: &Hardware, used: &[(u32, u64, u64)], free_ram_mib: u64, key: &str, lent: &[u32]) -> Result<Option<CardsTaken>> {
    taken(paths, hw, used, free_ram_mib, key, lent, &[])
}

/// `taken_before_start` for the start of `plan`: what other programs held when the plan was made (`plan.gpus_used` carry it) is
/// counted in it already and does not refuse it; only memory taken since, which the plan no longer fits, does.
pub fn taken_since_plan(paths: &Paths, hw: &Hardware, used: &[(u32, u64, u64)], free_ram_mib: u64, plan: &crate::EnginePlan, lent: &[u32]) -> Result<Option<CardsTaken>> {
    taken(paths, hw, used, free_ram_mib, &plan.key, lent, &plan.gpus_used)
}

/// `planned`: the cards of the plan about to start as they were when it was made; none = the plan of the cards without what the
/// programs hold.
#[allow(clippy::too_many_arguments)]
fn taken(paths: &Paths, hw: &Hardware, used: &[(u32, u64, u64)], free_ram_mib: u64, key: &str, lent: &[u32], planned: &[Gpu]) -> Result<Option<CardsTaken>> {
    let used: Vec<(u32, u64, u64)> = used.iter().filter(|u| !lent.contains(&u.0)).copied().collect();
    let borrows = hw.gpus.iter().any(|g| hw.borrows_ram(g));
    if !borrows && hw.gpus.iter().all(|g| held_by_others(g, &used) == 0) {
        return Ok(None);
    }
    let (file, choices) = (load_models(paths)?, choices::read(paths)?);
    let cfg = model_cfg(&file, key)?;
    if borrows {
        return Ok(ram_short(paths, &file, &choices, key, &cfg, hw, free_ram_mib, lent));
    }
    let held = crowded(paths, &file, &choices, key, &cfg, hw, &used, lent, planned);
    if held.is_empty() {
        return Ok(None);
    }
    Ok(Some(CardsTaken { sentence: in_use_sentence(&held, &used), cards: held.iter().map(|g| g.index).collect() }))
}

/// The integrated graphics that borrows the PC's memory, when the RAM the other programs leave free does not give `key` the
/// plan it has on `hw`: the same card, the same context. `None` when it does, and for a model on the processor.
#[allow(clippy::too_many_arguments)]
fn ram_short(paths: &Paths, file: &ModelsFile, choices: &ChoicesFile, key: &str, cfg: &ModelCfg, hw: &Hardware, free_ram_mib: u64, lent: &[u32]) -> Option<CardsTaken> {
    let fit = assess(paths, file, key, cfg, hw, choices, lent).located.fit?;
    let cards: Vec<u32> = fit.gpus.iter().filter(|g| hw.borrows_ram(g)).map(|g| g.index).collect();
    if cards.is_empty() {
        return None;
    }
    let now = Hardware { ram_mib: hw.ram_mib.min(free_ram_mib + crate::hardware::RAM_RESERVE_MIB), ..hw.clone() };
    let same = |f: &Fit| (f.placement, f.ctx, f.gpus.iter().map(|g| g.index).collect::<Vec<_>>()) == (fit.placement, fit.ctx, fit.gpus.iter().map(|g| g.index).collect());
    if assess(paths, file, key, cfg, &now, choices, lent).located.fit.as_ref().is_some_and(same) {
        return None;
    }
    let sentence = tr!(
        "Gli altri programmi lasciano liberi solo {} GB di RAM: per questo modello sulla grafica integrata non bastano.",
        "The other programs leave only {} GB of RAM free: it is not enough for this model on the integrated graphics.",
        general::gb(free_ram_mib)
    );
    Some(CardsTaken { sentence, cards })
}

/// For the user: the memory in use on each of `cards` (at least one), held by another program.
fn in_use_sentence(cards: &[Gpu], used: &[(u32, u64, u64)]) -> String {
    let in_use = |g: &Gpu| general::gb(used.iter().find(|u| u.0 == g.index).map_or(0, |u| u.1));
    let more: String = cards[1..].iter().map(|g| tr!(", sulla {} {} GB", ", on the {} {} GB", g.name, in_use(g))).collect();
    tr!(
        "Sulla {} un altro programma sta usando {} GB{more}: per questo modello non resta abbastanza memoria.",
        "On the {} another program is using {} GB{more}: there is not enough memory left for this model.",
        cards[0].name,
        in_use(&cards[0])
    )
}

/// The end of a sentence that tells the user how to move a model off the cards: «…, or run it on the processor from …».
pub fn on_the_processor() -> String {
    tr!("fallo girare sul processore da Impostazioni › Modelli › «Dove gira»", "run it on the processor from Settings › Models › «Where it runs»")
}

/// The line for the user when the engine's memory fit gave `plan` less context than it asked for: how much it starts with, why (the
/// other programs on its cards, `used`, or the cards themselves), and what gives it more.
pub fn less_context_sentence(plan: &crate::EnginePlan, used: &[(u32, u64, u64)]) -> String {
    let tokens = |n: u32| {
        let digits = n.to_string();
        let groups: Vec<&str> = digits.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).expect("digits")).collect();
        groups.join(&tr!(".", ","))
    };
    let starts = tr!(
        "{} parte con {} token di contesto invece di {}",
        "{} starts with {} tokens of context instead of {}",
        plan.label,
        tokens(plan.ctx),
        tokens(plan.wanted_context())
    );
    let held: Vec<Gpu> = plan.gpus_used.iter().filter(|g| held_by_others(g, used) > 0).cloned().collect();
    let processor = on_the_processor();
    if held.is_empty() {
        return tr!(
            "{starts}: la memoria delle schede video non ne tiene di più. Per averne di più scegli un modello più piccolo o {processor}.",
            "{starts}: the memory of the graphics cards holds no more. For more, choose a smaller model or {processor}."
        );
    }
    let in_use = |g: &Gpu| general::gb(held_by_others(g, used));
    let more: String = held[1..].iter().map(|g| tr!(", sulla {} {} GB", ", on the {} {} GB", g.name, in_use(g))).collect();
    tr!(
        "{starts}: sulla {} un altro programma sta usando {} GB{more}. Per averne di più chiudi quel programma e scegli il contesto in Impostazioni › Modelli (il modello riparte e la memoria si rimisura), oppure scegli un modello più piccolo o {processor}.",
        "{starts}: on the {} another program is using {} GB{more}. For more, close that program and choose the context in Settings › Models (the model starts again and the memory is measured again), or choose a smaller model or {processor}.",
        held[0].name,
        in_use(&held[0])
    )
}

/// What the other programs hold on `g`, in MiB: what `used` says is in use, from `OTHER_PROGRAM_MIB` up; 0 below it, and for a card
/// `used` does not tell.
fn held_by_others(g: &Gpu, used: &[(u32, u64, u64)]) -> u64 {
    let held = used.iter().find(|(i, _, _)| *i == g.index).map_or(0, |(_, u, _)| *u);
    if held >= crate::hardware::OTHER_PROGRAM_MIB { held } else { 0 }
}

/// `hw` with the memory in use that `used` reads: the plans see the cards as they are.
fn with_used(hw: &Hardware, used: &[(u32, u64, u64)]) -> Hardware {
    let mut now = hw.clone();
    for g in now.gpus.iter_mut() {
        if let Some((_, u, _)) = used.iter().find(|(i, _, _)| *i == g.index) {
            g.used_mib = Some(*u);
        }
    }
    now
}

/// `with_used` without what the other programs hold on the cards (`held_by_others`): the cards as a plan made before they came
/// would count on them.
fn left_free(hw: &Hardware, used: &[(u32, u64, u64)]) -> Hardware {
    let mut now = with_used(hw, used);
    for g in now.gpus.iter_mut().filter(|g| held_by_others(g, used) > 0) {
        g.used_mib = Some(0);
    }
    now
}

/// The cards of `key` where other programs hold memory its plan on `hw` counts on; empty when it fits beside them. A plan
/// computed from the memory fits when the memory the others hold gives the same plan as the plan before: the same cards, the same
/// context. The plan before is `planned` (the cards as they were when it was made) or, without it, the cards without what the
/// programs hold. A setup measured with its cards free (a profile that names its cards, or splits the model with its own
/// proportions) counts on all their memory: whatever another program holds there beyond `OTHER_PROGRAM_MIB` is too much. `lent`:
/// the cards lent to another job, which the plan leaves out.
#[allow(clippy::too_many_arguments)]
fn crowded(paths: &Paths, file: &ModelsFile, choices: &ChoicesFile, key: &str, cfg: &ModelCfg, hw: &Hardware, used: &[(u32, u64, u64)], lent: &[u32], planned: &[Gpu]) -> Vec<Gpu> {
    let before = match planned.is_empty() {
        true => left_free(hw, used),
        false => {
            let mut at_plan = hw.clone();
            at_plan.gpus.iter_mut().for_each(|g| g.used_mib = planned.iter().find(|p| p.index == g.index).map_or(g.used_mib, |p| p.used_mib));
            at_plan
        }
    };
    let planned = assess(paths, file, key, cfg, &before, choices, lent);
    let Some(fit) = planned.located.fit else { return Vec::new() };
    let held: Vec<Gpu> = fit.gpus.iter().filter(|g| held_by_others(g, used) > 0).cloned().collect();
    if held.is_empty() {
        return held;
    }
    let measured = matches!(&planned.setup, Ok(Setup::Profile(p)) if !crate::auto_split(p));
    // The context of official llama.cpp on dedicated cards is the engine's memory fit at the start (`FitContext`), which takes what
    // the other programs leave: they take the model's cards only when it no longer stays on them.
    let fitted = matches!(&planned.setup, Ok(Setup::General { engine, .. }) if engine == crate::catalog::GENERAL_ENGINE);
    let ctx = |f: &Fit| (!fitted).then_some(f.ctx);
    let same = |f: &Fit| (f.placement, ctx(f), f.gpus.iter().map(|g| g.index).collect::<Vec<_>>()) == (fit.placement, ctx(&fit), fit.gpus.iter().map(|g| g.index).collect());
    if !measured && assess(paths, file, key, cfg, &with_used(hw, used), choices, lent).located.fit.as_ref().is_some_and(same) {
        return Vec::new();
    }
    held
}

/// The recommended model, on disk or not: the first of Mango Code's own that fits, on the cards if one fits there,
/// otherwise the first that writes on the processor at the speed of reading or faster (`Speed::Fair`), or the fastest
/// if none does. Never one that is only on request; a model for small cards (`fallback`, one flag per view) only if no
/// other fits on the cards.
pub(crate) fn mark_recommended(views: &mut [ModelView], fallback: &[bool]) {
    let ours = |v: &ModelView| !v.user && !v.on_request;
    let on_cards = |v: &ModelView| v.verdict.place.as_ref().is_some_and(|w| w.placement == Placement::Gpu);
    let others_on_cards = views.iter().zip(fallback).any(|(v, small)| ours(v) && !small && on_cards(v));
    let candidates: Vec<usize> = (0..views.len()).filter(|&i| ours(&views[i]) && views[i].verdict.fits && !(fallback[i] && others_on_cards)).collect();
    let speed = |i: usize| views[i].verdict.speed;
    let on_processor = || candidates.iter().copied().find(|&i| speed(i) >= Some(Speed::Fair)).or_else(|| candidates.iter().copied().reduce(|best, i| if speed(i) > speed(best) { i } else { best }));
    if let Some(i) = candidates.iter().copied().find(|&i| on_cards(&views[i])).or_else(on_processor) {
        views[i].recommended = true;
    }
}

/// 32K, 64K, 128K... below `largest`, and `largest` as the last.
fn offered_contexts(largest: u32) -> Vec<u32> {
    let mut v: Vec<u32> = std::iter::successors(Some(MIN_CTX), |c| c.checked_mul(2)).take_while(|&c| c < largest).collect();
    v.push(largest);
    v
}

/// A graphics card of the computer, for the list where the user chooses which ones the models use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GpuView {
    pub name: String,
    /// The memory a model can count on, for the integrated graphics that borrows the PC's memory (`shared`); otherwise
    /// the card's own.
    pub memory_mib: u64,
    /// The memory is the PC's, shared with the RAM.
    pub shared: bool,
    /// The models use it.
    pub used: bool,
    /// Empty if the card can be used or left out as the user wants; otherwise why it can't, in a sentence.
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiskView {
    pub path: PathBuf,
    /// What the models take, partial downloads included.
    pub used_bytes: u64,
    /// Free on the disk of the models' folder.
    pub free_bytes: u64,
    /// The real files of the models by drive, the largest first, those behind links in the folder included.
    pub drives: Vec<mango_common::models_dir::space::Drive>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TailoredView {
    pub models: usize,
}

/// The engine that runs the models here when none has one of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EngineView {
    /// For the user: «llama.cpp for the graphics cards».
    pub label: String,
    pub installed: bool,
    /// The app came with a new version of an engine whose old one is on the disk, and a model on the disk waits for it
    /// (`engine_updates`): `label` is that engine.
    pub update: bool,
}

/// An engine's name for the user, with what it runs on: the build's name says nothing the user can act on.
pub fn engine_label(engine: &str, build: Build) -> String {
    let program = match engine {
        crate::catalog::GENERAL_ENGINE => "llama.cpp",
        crate::catalog::IMAGE_ENGINE => "stable-diffusion.cpp",
        other => other,
    };
    let target = match build {
        Build::Cpu => tr!("il processore", "the processor"),
        Build::Vulkan | Build::Cuda12 | Build::Cuda12Gtx16 | Build::Cuda13 => tr!("le schede video", "the graphics cards"),
    };
    tr!("{program} per {target}", "{program} for {target}")
}

/// The computer, for the user.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ComputerView {
    pub gpus: Vec<GpuView>,
    pub small_models: SmallModels,
    pub cpu: String,
    pub cores: u32,
    pub ram_mib: u64,
    pub disk: DiskView,
    pub engine: EngineView,
    /// How many models have a setup tailored to this computer; `None` if none.
    pub tailored: Option<TailoredView>,
    /// Cards left out by their number among identical cards (`name #2`) that are not here while one card of that name
    /// is: that card has the plain name now and is in use.
    pub gone: Vec<String>,
    /// What the measure of the computer says: the memory's bandwidth and the advice.
    pub measure: measure::MeasureView,
}

/// The computer, as if nothing was measured.
pub fn computer_view(paths: &Paths, hw: &Hardware) -> Result<ComputerView> {
    computer_view_with(paths, hw, measure::MeasureView::default())
}

pub fn computer_view_with(paths: &Paths, hw: &Hardware, measure: measure::MeasureView) -> Result<ComputerView> {
    let (file, choices) = (load_models(paths)?, choices::read(paths)?);
    let build = choose_build(hw);
    let mut tailored = 0;
    for key in file.local() {
        tailored += usize::from(crate::profiles::lookup(paths, key, hw)?.is_some_and(|p| p.tailored()));
    }
    let update = engine_updates(paths, hw)?.into_iter().find(|u| u.version);
    Ok(ComputerView {
        gpus: hw.gpus.iter().map(|g| gpu_view(g, hw, build, &choices)).collect(),
        gone: choices
            .computer
            .unused_gpus
            .iter()
            .filter(|entry| !hw.gpus.iter().any(|g| hw.names(entry, g)))
            .filter(|entry| entry.rsplit_once(" #").is_some_and(|(name, _)| hw.gpus.iter().any(|g| g.name == name)))
            .cloned()
            .collect(),
        small_models: choices.computer.small_models,
        cpu: hw.cpu.name.clone(),
        cores: hw.cpu.cores,
        ram_mib: hw.ram_mib,
        disk: disk_view(paths)?,
        engine: EngineView {
            label: update.as_ref().map_or_else(|| engine_label(crate::catalog::GENERAL_ENGINE, build), |u| u.label.clone()),
            installed: mango_common::download::installed_engine(paths, crate::catalog::GENERAL_ENGINE, build).is_some(),
            update: update.is_some(),
        },
        tailored: (tailored > 0).then_some(TailoredView { models: tailored }),
        measure,
    })
}

/// An engine to update: the app came with a new version of it, its old version is on the disk, and a model on the disk
/// that fits here waits for it. The download of `model`, the first of them in the catalog's order, brings it; `label` is
/// the engine for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineUpdate {
    pub model: String,
    pub label: String,
    /// A new version of an engine on the disk; not, the build the integrated graphics needs (`Setup::for_integrated`).
    pub version: bool,
}

/// The engines to update, one for each engine and build. An engine never installed is not among them (the download of a
/// model brings it), except the build of the pictures' engine that a change of cards asks for when a picture model's
/// files are on the disk. One without an engine for this computer (`download_of` refuses it) waits for nothing. None while the
/// engine in use is another PC's: this PC's is updated once the user is back to it.
pub fn engine_updates(paths: &Paths, hw: &Hardware) -> Result<Vec<EngineUpdate>> {
    if paths.remote_engine().is_file() {
        return Ok(Vec::new());
    }
    let mut seen = Vec::new();
    let mut updates = Vec::new();
    for m in models_view(paths, hw)?.into_iter().filter(|m| m.waits_engine) {
        let Ok(plan) = crate::download_of(paths, &m.key, hw) else { continue };
        if plan.fits.is_err() || seen.contains(&(plan.engine.clone(), plan.build)) {
            continue;
        }
        let version = mango_common::download::older_engine(paths, &plan.engine, plan.build);
        updates.push(EngineUpdate { model: m.key, label: engine_label(&plan.engine, plan.build), version });
        seen.push((plan.engine, plan.build));
    }
    // The pictures' engine follows the cards the models use (`image_build`): a model whose files are on the disk waits
    // for the build it needs as one that writes does.
    for v in crate::image::image_views(paths, hw)?.models.into_iter().filter(|v| !v.present) {
        let Ok(plan) = crate::download_of(paths, &v.key, hw) else { continue };
        if !plan.weights || seen.contains(&(plan.engine.clone(), plan.build)) {
            continue;
        }
        let version = mango_common::download::older_engine(paths, &plan.engine, plan.build);
        updates.push(EngineUpdate { model: v.key, label: engine_label(&plan.engine, plan.build), version });
        seen.push((plan.engine, plan.build));
    }
    Ok(updates)
}

fn gpu_view(g: &crate::hardware::Gpu, hw: &Hardware, build: Build, choices: &ChoicesFile) -> GpuView {
    let name = hw.card_id(g);
    let shared = g.needs_ram();
    let memory_mib = if shared { hw.borrowable_mib(g) } else { g.memory_mib };
    let off = |note: String| GpuView { name: name.clone(), memory_mib, shared, used: false, note };
    // Only the memory the models can use is shown: beside a dedicated card that counts, the integrated graphics has none.
    let left_out = |card: &crate::hardware::Gpu| choices.computer.unused_gpus.iter().any(|n| hw.names(n, card));
    if g.is_integrated() && hw.dedicated_counts() {
        let dedicated_used = hw.gpus.iter().any(|d| !d.is_integrated() && d.holds_a_model() && !left_out(d));
        return GpuView { memory_mib: 0, ..off(if dedicated_used {
            tr!(
                "I modelli usano la scheda video dedicata: la grafica integrata non si somma a quella.",
                "The models use the dedicated graphics card: the integrated graphics is not added to it."
            )
        } else {
            tr!(
                "La grafica integrata non si usa accanto a una scheda video dedicata, anche quando la scheda è esclusa.",
                "The integrated graphics is not used beside a dedicated graphics card, also when the card is left out."
            )
        }) };
    }
    if shared {
        if memory_mib == 0 {
            return off(tr!("Il computer ha troppa poca RAM da prestare alla grafica integrata.", "The computer has too little RAM to lend to the integrated graphics."));
        }
        return GpuView { name, memory_mib, shared, used: hw.integrated, note: String::new() };
    }
    if !hw.counts(g) {
        return off(tr!("Ha troppa poca memoria per far girare un modello.", "It has too little memory to run a model."));
    }
    if build != Build::Vulkan && g.vendor != Vendor::Nvidia {
        return off(tr!("Il motore di questo computer usa solo le schede NVIDIA.", "This computer's engine only uses NVIDIA cards."));
    }
    // A card already left out (before the engine became this one) can come back, and the others can follow it: the
    // verdict asks for one of the two.
    let note = if build == Build::Vulkan && hw.usable().count() > 1 && !hw.usable().any(left_out) {
        tr!("Con il motore di questo computer non si può escludere una scheda sola.", "With this computer's engine a single card can't be left out.")
    } else {
        String::new()
    };
    GpuView { name: name.clone(), memory_mib, shared, used: !left_out(g), note }
}

fn disk_view(paths: &Paths) -> Result<DiskView> {
    // What the models really take, by drive: the files behind links and the models moved elsewhere count where they are.
    let drives = mango_common::models_dir::space::used(paths)?;
    Ok(DiskView { path: paths.models.clone(), used_bytes: drives.iter().map(|d| d.bytes).sum(), free_bytes: free_space(&paths.models)?, drives })
}

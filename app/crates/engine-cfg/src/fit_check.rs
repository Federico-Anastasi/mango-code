//! The engine's own answer for the plans the estimate of `general.rs` cannot judge: a model split over several cards by official
//! llama.cpp. The estimate adds up weights, cache and a constant for the engine's compute buffers, measured on ordinary models;
//! a model that repeats layers gets compute buffers of tens of GB on the first card when it is split, and the start refuses it. So
//! where the user pinned several cards, and for every model that repeats layers (`ModelCfg::looped`), the row waits for the engine's
//! projection of what the plan takes on each card (`FitContext::print_args`), asked once for each plan in the background (the app's
//! `ask_fits`) and kept here under the plan's fingerprint; whoever records it announces it, and the interface reads the models
//! again. The projection does not depend on what the cards have free: it is compared here with the room the cards have now, so what
//! other programs hold changes the verdict without asking the engine again. The start asks the tool for real at its own moment
//! (`engine::fit`).

use crate::catalog::{ModelCfg, ModelsFile, Setup, GENERAL_ENGINE};
use crate::choices::{Scope, WhereChoice};
use crate::general::{self, gb, Located, Placement, CTX_STEP};
use crate::hardware::{Gpu, Hardware};
use crate::split::context_label;
use mango_common::{tr, Paths};
use std::collections::HashMap;
use std::sync::Mutex;

/// What the engine projects a plan takes on each card, in MiB, at the smallest context and at the largest it was asked about: model,
/// context and compute buffer added. The weights stay the same and the rest grows with the context, so what lies between and beyond is
/// read on the line through the two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// The cache is q8_0 (otherwise f16).
    pub q8: bool,
    pub small: u32,
    pub large: u32,
    pub at_small: Vec<u64>,
    pub at_large: Vec<u64>,
}

impl Table {
    /// What card `i` takes at `ctx` tokens.
    fn need_mib(&self, i: usize, ctx: u32) -> u64 {
        if self.large <= self.small {
            return self.at_small[i];
        }
        let (a, b) = (self.at_small[i] as f64, self.at_large[i] as f64);
        let along = f64::from(ctx) - f64::from(self.small);
        (a + (b - a) * along / f64::from(self.large - self.small)).ceil().max(0.0) as u64
    }

    /// The largest context up to `most`, in steps of `CTX_STEP`, that no card is over `rooms` at; `None` when not even the smaller of
    /// `small` and `most` fits.
    fn largest(&self, rooms: &[u64], most: u32) -> Option<u32> {
        let fits = |ctx: u32| rooms.iter().enumerate().all(|(i, room)| self.need_mib(i, ctx) <= *room);
        let least = most.min(self.small);
        if !fits(least) {
            return None;
        }
        if fits(most) {
            return Some(most);
        }
        let (mut holds, mut over) = (least, most);
        while over - holds > CTX_STEP {
            let middle = (holds + (over - holds) / 2) / CTX_STEP * CTX_STEP;
            if middle <= holds {
                break;
            }
            if fits(middle) { holds = middle } else { over = middle }
        }
        Some(holds)
    }
}

/// What the engine said of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FitCheck {
    /// Its projection, for the cards the plan takes, with the q8_0 cache, which holds the most (the start takes f16 only when the whole
    /// target holds with it). `margins_mib`: what must be left free on each card.
    Projected { margins_mib: Vec<u64>, tables: Vec<Table> },
    /// The engine could not answer; the sentence for the user says why (the file is damaged, the tool is missing).
    Unreadable(String),
}

/// The larger of the two contexts the engine is asked about: the model's own if lower. Beyond it the projection is read on the line.
pub const LARGE_PROBE: u32 = 262_144;

/// A plan that waits for the engine's answer: the key it will be kept under and the contexts to ask about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FitWanted {
    pub fingerprint: String,
    /// The cards the plan takes (`cards_of`): the plan asked about must still take them when the answer is recorded.
    pub cards: String,
    /// The two contexts the engine is asked about.
    pub small: u32,
    pub large: u32,
}

static ANSWERS: Mutex<Option<HashMap<String, FitCheck>>> = Mutex::new(None);

/// The engine's answer for the plan named by `fingerprint` is `answer`.
pub fn record(fingerprint: &str, answer: FitCheck) {
    ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(fingerprint.to_string(), answer);
}

fn recorded(fingerprint: &str) -> Option<FitCheck> {
    ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(fingerprint).cloned())
}

/// Whether the engine already answered for `fingerprint`.
pub fn answered(fingerprint: &str) -> bool {
    recorded(fingerprint).is_some()
}

/// The answers the engine could not give are forgotten: the next read asks again, in the language of the moment. For a choice
/// the user makes or a language change, never on a timer.
pub fn forget_unreadable() {
    if let Some(answers) = ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        answers.retain(|_, answer| !matches!(answer, FitCheck::Unreadable(_)));
    }
}

/// The cards a plan takes, as the fingerprint names them.
pub fn cards_of(gpus: &[Gpu]) -> String {
    gpus.iter().map(|g| format!("{}:{}:{}", g.index, g.name, g.memory_mib)).collect::<Vec<_>>().join(",")
}

/// The room card `g` gives the plan: what it has beyond the programs that hold it, the driver's reserve and the margin the plan leaves.
fn room_mib(g: &Gpu, margin_mib: u64) -> u64 {
    g.memory_mib.saturating_sub(g.others_mib() + crate::hardware::DRIVER_RESERVED_MIB + margin_mib)
}

/// `located`, the estimate's verdict for `setup`, as the engine's answer makes it: unchanged for a plan the estimate judges and for
/// one the engine says holds what the estimate counted; waiting (not fitting, with a sentence that says it is being asked), lowered or
/// refused for the others. The second value is what the app must ask the engine, while there is no answer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn judged(paths: &Paths, file: &ModelsFile, key: &str, cfg: &ModelCfg, hw: &Hardware, scope: &Scope, lent: &[u32], setup: &Setup, located: Located) -> (Located, Option<FitWanted>) {
    let Setup::General { engine, build } = setup else { return (located, None) };
    let Some(fit) = &located.fit else { return (located, None) };
    let pinned = matches!(scope.choices.place, WhereChoice::All | WhereChoice::Pick);
    let several = fit.placement == Placement::Gpu && fit.gpus.len() >= 2 && !fit.gpus.iter().any(|g| hw.borrows_ram(g));
    // Only a CUDA build names the cards it is asked about (`-dev`), so only its lines can be matched to the plan's cards.
    if engine != GENERAL_ENGINE || build.cuda_major().is_none() || !several || !(pinned || cfg.looped()) || !cfg.weights_on_disk(paths, engine) {
        return (located, None);
    }
    let Some(dir) = mango_common::download::installed_engine(paths, engine, *build) else { return (located, None) };
    let stamp = cfg.gguf_for(engine).and_then(|g| std::fs::metadata(paths.models.join(g)).ok()).map_or((0, 0), |m| {
        (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()))
    });
    let cards = cards_of(&fit.gpus);
    let fingerprint = format!("{key}|{cards}|{}|{}:{}", dir.display(), stamp.0, stamp.1);
    let names = || fit.gpus.iter().map(|g| hw.card_id(g)).collect::<Vec<_>>().join(", ");
    let label = &cfg.label;
    let (margins_mib, tables) = match recorded(&fingerprint) {
        None => {
            let reason = tr!(
                "Chiedo al motore se «{label}» ci sta su queste schede ({}): ci vuole un momento.",
                "Asking the engine whether «{label}» fits on these cards ({}): it takes a moment.",
                names()
            );
            let large = cfg.max_context(file).min(LARGE_PROBE);
            return (Located { fit: None, reason }, Some(FitWanted { fingerprint, cards, small: crate::split::MIN_CTX.min(large), large }));
        }
        Some(FitCheck::Unreadable(reason)) => return (Located { fit: None, reason }, None),
        Some(FitCheck::Projected { margins_mib, tables }) => (margins_mib, tables),
    };
    // A projection that does not name each card of the plan once cannot be read against them: the estimate stands.
    let one_each = |v: &Vec<u64>| v.len() == fit.gpus.len();
    if tables.is_empty() || !one_each(&margins_mib) || !tables.iter().all(|t| one_each(&t.at_small) && one_each(&t.at_large)) {
        return (located, None);
    }
    let rooms: Vec<u64> = fit.gpus.iter().zip(&margins_mib).map(|(g, m)| room_mib(g, *m)).collect();
    let held = tables.iter().filter_map(|t| t.largest(&rooms, fit.ctx)).max();
    match held {
        Some(ctx) if ctx >= fit.ctx => (located, None),
        Some(ctx) => {
            let mut lowered = scope.clone();
            lowered.choices.context = Some(ctx);
            (general::evaluate(file, cfg, hw, *build, &lowered, lent), None)
        }
        None => {
            // The tightest card, with the cache that asks the least, at the smallest context.
            let at = fit.ctx.min(tables[0].small);
            let tightest = |t: &Table| (0..rooms.len()).map(|i| (i, t.need_mib(i, at))).max_by_key(|(i, n)| n.saturating_sub(rooms[*i])).expect("a plan has cards");
            let (i, needs) = tables.iter().map(tightest).min_by_key(|(i, n)| n.saturating_sub(rooms[*i])).expect("a plan has a table");
            let card = hw.card_id(&fit.gpus[i]);
            let places = general::places(hw, *build, scope);
            let works = |choice: WhereChoice| {
                places.contains(&choice) && {
                    let mut other = scope.clone();
                    other.choices.place = choice;
                    other.choices.gpus.clear();
                    general::evaluate(file, cfg, hw, *build, &other, lent).fit.is_some()
                }
            };
            // «Automatic» runs the model's own setup when it has one: the engine's refusal is of this plan only.
            let automatic = scope.choices.place != WhereChoice::Auto && {
                let mut auto = scope.clone();
                auto.choices.place = WhereChoice::Auto;
                auto.choices.gpus.clear();
                matches!(crate::catalog::setup_for(paths, key, cfg, hw, &auto.choices), Ok(Setup::Profile(p)) if crate::view::profile_located(cfg, &p, hw, &auto, lent).fit.is_some())
            };
            let mut ways: Vec<String> = Vec::new();
            if works(WhereChoice::One) {
                ways.push(tr!("una scheda sola", "one card alone"));
            }
            if works(WhereChoice::Cpu) {
                ways.push(tr!("il processore", "the processor"));
            }
            let instead = match (ways.is_empty(), automatic) {
                (true, false) => tr!(" Scegli un modello più piccolo.", " Choose a smaller model."),
                (true, true) => String::new(),
                (false, _) => tr!(" Ci sta con {}.", " It fits with {}.", ways.join(&tr!(" oppure ", " or "))),
            };
            // the same cards, a different answer: «Automatic» runs the setup tailored to this PC, not the general engine
            let instead = if automatic {
                instead + &tr!(" «Automatico» lo fa girare con l'assetto su misura di questo PC.", " «Automatic» runs it with the setup tailored to this PC.")
            } else {
                instead
            };
            let reason = tr!(
                "Su queste schede ({}) il motore non fa girare «{label}»: sulla {card} calcola che servano {} GB (pesi, cache e calcolo per {} token) e ne restano {}.{instead}",
                "On these cards ({}) the engine does not run «{label}»: on the {card} it works out that {} GB are needed (weights, cache and compute for {} tokens) and {} are left.{instead}",
                names(),
                gb(needs),
                context_label(at),
                gb(rooms[i])
            );
            (Located { fit: None, reason }, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        // 10 GB of weights that stay, and 1 GB more for every 32K tokens
        Table { q8: false, small: 32_768, large: 262_144, at_small: vec![11_000, 3_000], at_large: vec![18_000, 10_000] }
    }

    /// Between the two probes and beyond them the need follows the line through them, rounded up; at the probes it is theirs.
    #[test]
    fn the_need_follows_the_line_through_the_two_projections() {
        let t = table();
        assert_eq!((t.need_mib(0, 32_768), t.need_mib(0, 262_144), t.need_mib(1, 262_144)), (11_000, 18_000, 10_000));
        let middle = t.need_mib(0, 147_456);
        assert_eq!(middle, 14_500);
        let single = Table { large: 32_768, ..table() };
        assert_eq!(single.need_mib(0, 100_000), 11_000);
    }

    /// The largest context is the one the tightest card holds, in steps; none when the smallest is already over.
    #[test]
    fn the_largest_context_is_the_tightest_cards() {
        let t = table();
        assert_eq!(t.largest(&[20_000, 20_000], 262_144), Some(262_144));
        let held = t.largest(&[14_500, 20_000], 262_144).unwrap();
        assert!(held <= 147_456 && held > 147_456 - CTX_STEP, "{held}");
        assert_eq!(t.largest(&[10_999, 20_000], 262_144), None);
        assert_eq!(t.largest(&[20_000, 2_999], 262_144), None);
        assert_eq!(t.largest(&[11_000, 3_000], 32_768), Some(32_768));
    }
}

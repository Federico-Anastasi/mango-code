//! What a model gets on a card follows the memory the card really has: the memory in use by other programs (read, not
//! assumed) and what the engine itself takes beyond the weights and the cache. Where the count is close, the model is offered and
//! the engine's start decides.

use super::*;
use crate::choices::{Choices, WhereChoice};
use crate::fixtures::Fake;
use crate::hardware::fixture::*;
use crate::split::context_label;
use crate::view::models_view;
use mango_common::i18n::{lang, Lang};
use mango_common::tr;

const CARD: &str = "NVIDIA GeForce RTX 3060 Ti";

/// The one model of the test catalog (`Fake::small`): a cache of 17 KiB for each token at q8_0 (544 MiB for 32,768 tokens) and a
/// state of 53 MiB, with weights that make it ask `need_mib` for weights, state and cache at 32,768 tokens.
fn catalog_needing(need_mib: u64) -> Fake {
    let mut t = Fake::small();
    t.catalog["models"]["4b"]["files"][0]["size"] = ((need_mib - 53 - 544) << 20).into();
    t.save();
    t
}

fn view_on(t: &Fake, hw: &Hardware) -> crate::view::ModelView {
    models_view(&t.paths, hw).unwrap().into_iter().next().unwrap()
}

fn choose(t: &Fake, place: WhereChoice, gpus: &[&str]) {
    choices::set_model(&t.paths, "4b", Choices { place, gpus: gpus.iter().map(|g| g.to_string()).collect(), ..Choices::default() }).unwrap();
}

fn card(memory_mib: u64, used_mib: Option<u64>) -> Hardware {
    let mut gpu = nvidia(0, CARD, memory_mib, (8, 6), (12, 6));
    gpu.used_mib = used_mib;
    pc(vec![gpu], 32_768)
}

fn on_the_close_side() -> String {
    tr!("per poco", "by a small margin")
}

/// Mango Fusion 0.1 as it was measured on an empty RTX 3060 Ti with the app's engine arguments (default f16 cache): weights
/// 4,823,897,920 bytes, projector 856,801,344, a cache of 7 KiB a token, a state of 20 MiB. Ready it held 5785 MiB at 32,768
/// tokens and 6529 at 131,072, and 136 MiB more after a request with a picture: the card has about 1.5 GB left at 128K.
fn fusion() -> Fake {
    let mut t = Fake::small();
    t.catalog["models"]["4b"] = serde_json::json!({
        "label": "Mango Fusion 0.1", "gguf": "fusion.gguf", "mmproj": "fusion-mmproj.gguf", "ctx": 131_072,
        "files": [ { "path": "fusion.gguf", "size": 4_823_897_920u64 }, { "path": "fusion-mmproj.gguf", "size": 856_801_344u64 } ],
        "memory": { "kv_kib_token": 7, "state_mib": 20 } });
    t.save();
    for f in ["fusion.gguf", "fusion-mmproj.gguf"] {
        std::fs::write(t.paths.models.join(f), b"").unwrap();
    }
    t
}

/// Fusion on the 3060 Ti alone, which it was refused on («servono almeno 6,1 GB, ne hanno 5,9», with 2.1 GB taken off every card):
/// it is offered at its whole context of 131,072 tokens with the f16 cache, with room to spare, in every way the user can ask for
/// the card, also with the desktop on it and with the 8176 MiB Windows declares.
#[test]
fn fusion_is_offered_on_the_3060_ti_alone_at_its_whole_context() {
    let t = fusion();
    for (memory_mib, used_mib) in [(8192, Some(0)), (8192, Some(345)), (8192, None), (8176, Some(0))] {
        let hw = card(memory_mib, used_mib);
        for place in [WhereChoice::Pick, WhereChoice::All, WhereChoice::Auto] {
            choose(&t, place, &[CARD]);
            let v = view_on(&t, &hw);
            let at = v.verdict.place.as_ref().unwrap_or_else(|| panic!("{memory_mib} {used_mib:?} {place:?}: {}", v.verdict.reason));
            assert_eq!((at.placement, at.gpus.clone(), at.context), (Placement::Gpu, vec![CARD.to_string()], 131_072), "{memory_mib} {used_mib:?} {place:?}");
            assert!(!v.verdict.reason.contains(&on_the_close_side()), "{}", v.verdict.reason);
            assert_eq!(v.limits.context.last(), Some(&131_072));
            let p = plan_for(&t.paths, None, 8080, &hw, &[]).unwrap_or_else(|e| panic!("{place:?}: {e:#}"));
            assert_eq!((p.gpus_used.len(), p.ctx), (1, 131_072));
            assert!(!p.spec.args.iter().any(|a| a == "-ctk"), "the f16 cache: {:?}", p.spec.args);
        }
    }
}

/// A model that needs 6.1 GB at 32K tokens on the card Windows declares with 8176 MiB, nothing else on it: it was refused for
/// a count of 5.9 GB. It is offered at more than the smallest context, with room to spare.
#[test]
fn a_model_that_needs_6_1_gb_is_offered_on_an_8_gb_card_with_nothing_else_on_it() {
    let t = catalog_needing(6246);
    let hw = card(8176, Some(0));
    for place in [WhereChoice::Pick, WhereChoice::All, WhereChoice::Auto] {
        choose(&t, place, &[CARD]);
        let v = view_on(&t, &hw);
        let at = v.verdict.place.as_ref().unwrap_or_else(|| panic!("{place:?}: {}", v.verdict.reason));
        assert_eq!((at.placement, at.gpus.clone()), (Placement::Gpu, vec![CARD.to_string()]), "{place:?}");
        assert!(at.context > 32_768 && !v.verdict.reason.contains(&on_the_close_side()), "{place:?}: {:?}", v.verdict);
    }
}

/// What the card gives with room to spare is its memory less what is in use, the driver's reserve and the engine's overhead; a model
/// short of that by up to what the engine needs before a request is close.
fn room_to_spare(memory_mib: u64, used_mib: u64) -> u64 {
    memory_mib - used_mib - crate::hardware::GPU_RESERVE_MIB
}

/// A model that fits with room to spare says nothing about the margin; the card that drives the screen counts what the screen really
/// holds (it is in the memory in use): the same model that was comfortable becomes close, and with enough in use it is out.
#[test]
fn what_the_screen_holds_is_read_not_assumed() {
    let t = catalog_needing(room_to_spare(8192, 0) - 300);
    choose(&t, WhereChoice::Pick, &[CARD]);
    let roomy = view_on(&t, &card(8192, Some(0)));
    assert!(roomy.verdict.fits && !roomy.verdict.reason.contains(&on_the_close_side()), "{}", roomy.verdict.reason);
    let with_the_desktop = view_on(&t, &card(8192, Some(345)));
    assert!(with_the_desktop.verdict.fits && with_the_desktop.verdict.reason.contains(&on_the_close_side()), "{}", with_the_desktop.verdict.reason);
    assert_eq!(with_the_desktop.verdict.place.map(|p| p.context), Some(32_768), "close: the smallest context");
    let with_a_big_screen = view_on(&t, &card(8192, Some(1400)));
    assert!(!with_a_big_screen.verdict.fits && with_a_big_screen.limits.context.is_empty(), "{}", with_a_big_screen.verdict.reason);
}

/// Another program holds most of the card: the model that would have fitted does not, the sentence says how much the card has
/// left, and Automatic runs it on the processor as before. The same card with the program gone fits it.
#[test]
fn a_card_another_program_holds_has_less_to_give() {
    let t = Fake::small();
    t.save();
    choose(&t, WhereChoice::Pick, &[CARD]);
    let busy = view_on(&t, &card(8192, Some(7000)));
    assert!(!busy.verdict.fits, "{}", busy.verdict.reason);
    // 8192 - 7000 in use - 180 the driver keeps - 200 the engine needs before a request = 812 MiB: 0.8 GB.
    let left = if lang() == Lang::It { "0,8" } else { "0.8" };
    assert!(busy.verdict.reason.contains(&tr!("ne hanno {left}.", "they have {left}.")) && busy.verdict.reason.contains(CARD), "{}", busy.verdict.reason);
    assert!(view_on(&t, &card(8192, Some(500))).verdict.fits);

    choose(&t, WhereChoice::Auto, &[]);
    let auto = view_on(&t, &card(8192, Some(7000))).verdict;
    assert_eq!(auto.place.map(|p| p.placement), Some(Placement::Cpu), "{}", auto.reason);
}

/// A card that cannot hold the model whatever is on it, or one with no reading, which counts as nothing else on it.
#[test]
fn a_card_too_small_stays_out_and_a_card_without_a_reading_counts_as_empty() {
    let t = catalog_needing(6246);
    choose(&t, WhereChoice::Pick, &[CARD]);
    let small = view_on(&t, &card(4096, Some(0)));
    assert!(!small.verdict.fits, "{}", small.verdict.reason);
    assert_eq!(view_on(&t, &card(8176, None)).verdict, view_on(&t, &card(8176, Some(0))).verdict);
}

/// Automatic puts a model that is close on the cards instead of sending it to the processor: the start says whether it fits.
#[test]
fn automatic_tries_the_cards_before_the_processor_when_the_fit_is_close() {
    let t = catalog_needing(room_to_spare(8176, 0) + 50);
    choose(&t, WhereChoice::Auto, &[]);
    let v = view_on(&t, &card(8176, Some(0)));
    assert_eq!(v.verdict.place.as_ref().map(|p| p.placement), Some(Placement::Gpu), "{}", v.verdict.reason);
    assert!(v.verdict.reason.contains(&on_the_close_side()), "{}", v.verdict.reason);
}

/// Two cards, a game on one: the model that needs a whole card is on the free one, and is refused on the busy one.
#[test]
fn a_game_on_one_card_sends_the_model_to_the_other() {
    let t = catalog_needing(5000);
    let mut busy = nvidia(0, "NVIDIA GeForce RTX 3060", 8192, (8, 6), (12, 6));
    busy.used_mib = Some(6500);
    let mut free = nvidia(1, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6), (12, 6));
    free.used_mib = Some(0);
    let hw = pc(vec![busy, free], 32_768);
    choose(&t, WhereChoice::Auto, &[]);
    let p = plan_for(&t.paths, None, 8080, &hw, &[]).unwrap();
    assert_eq!(p.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(), [1]);
    choose(&t, WhereChoice::Pick, &["NVIDIA GeForce RTX 3060"]);
    assert!(plan_for(&t.paths, None, 8080, &hw, &[]).is_err());
}

/// What the detection reads: the memory in use on each card less what Mango Code's own engine holds there (it will make room
/// for the model that replaces it); a card without a reading has none, and a program that gave memory back does not make it
/// negative.
#[test]
fn the_memory_in_use_is_the_cards_less_what_our_own_engine_holds() {
    let mut hw = pc(vec![nvidia(0, CARD, 8192, (8, 6), (12, 6)), nvidia(1, "NVIDIA GeForce GTX 1080", 8192, (6, 1), (12, 6)), nvidia(2, "NVIDIA GeForce GTX 1660 SUPER", 6144, (7, 5), (12, 6))], 32_768);
    hw.read_memory(&[(0, 6000, 8192), (1, 100, 8192)], &[(0, 5400), (1, 300)]);
    assert_eq!(hw.gpus.iter().map(|g| g.used_mib).collect::<Vec<_>>(), [Some(600), Some(0), None]);
    assert_eq!(hw.gpus.iter().map(|g| g.others_mib()).collect::<Vec<_>>(), [600, 0, 0]);
}

/// The split of a measured setup counts the same memory: what another program holds on the card is taken from the context.
#[test]
fn the_split_of_a_profile_counts_what_other_programs_hold() {
    use crate::split::{fixture::*, partition};
    let mut card = gpu(0, "RTX 3060", 12_288, (8, 6));
    let free = partition(&[card.clone()], &qwen38_27b(), 122_880, false, 0).unwrap().ctx;
    card.used_mib = Some(0);
    assert_eq!(partition(&[card.clone()], &qwen38_27b(), 122_880, false, 0).unwrap().ctx, free, "no program: as before");
    card.used_mib = Some(1500);
    let shared = partition(&[card], &qwen38_27b(), 122_880, false, 0).unwrap().ctx;
    assert!(shared < free, "{shared} against {free}");
}

/// The row of the model the engine runs says what the engine does: it fits where it runs, on the cards it runs on and with the
/// context it started with, whatever the plan of the verdict says (a start that the user asked for beside other programs, a
/// verdict made before the memory was read). The others keep the verdict of the plan.
#[test]
fn the_model_that_runs_says_where_it_runs() {
    let t = catalog_needing(room_to_spare(8192, 0) - 300);
    choose(&t, WhereChoice::Pick, &[CARD]);
    // The card is held by another program: the verdict says no, and the model started anyway (Retry).
    let held = card(8192, Some(5000));
    let mut view = view_on(&t, &held);
    assert!(!view.verdict.fits);
    let running = plan_for(&t.paths, None, 8080, &card(8192, Some(0)), &[]).unwrap();
    view.running_on(&held, &running);
    let at = view.verdict.place.as_ref().expect("it runs");
    assert!(view.verdict.fits && (at.placement, at.gpus.clone(), at.context) == (Placement::Gpu, vec![CARD.to_string()], running.ctx), "{:?}", view.verdict);
    assert!(view.verdict.reason.contains(CARD) && view.verdict.reason.contains(&context_label(running.ctx)), "{}", view.verdict.reason);
    assert_eq!(view.limits.context.last(), Some(&running.ctx), "a context to choose from");

    // On the processor, the same: no card named.
    let mut on_cpu = view_on(&t, &held);
    let mut plan = running.clone();
    plan.gpus_used.clear();
    on_cpu.running_on(&held, &plan);
    assert_eq!(on_cpu.verdict.place.map(|p| (p.placement, p.gpus)), Some((Placement::Cpu, vec![])));
}

/// The engine's memory fit gave a model less context than the plan asked for: its row says what it started with, and the contexts
/// offered stay the verdict's, so that once another program is closed a larger one can be asked (the next start measures again).
#[test]
fn the_running_model_says_the_context_the_fit_gave_and_more_can_be_asked() {
    let t = Fake::small();
    t.save();
    let hw = card(8192, Some(0));
    let mut running = plan_for(&t.paths, None, 8080, &hw, &[]).unwrap();
    let asked = running.ctx;
    assert!(asked > 98_304, "{asked}");
    let mut full = view_on(&t, &hw);
    let estimate = full.limits.context.clone();
    full.running_on(&hw, &running);
    assert_eq!((full.limits.context, full.verdict.place.map(|p| p.context)), (estimate.clone(), Some(asked)), "it got what it asked");

    running.with_context(98_304);
    let mut cut = view_on(&t, &hw);
    cut.running_on(&hw, &running);
    assert_eq!(cut.limits.context, estimate);
    assert_eq!(cut.verdict.place.map(|p| p.context), Some(98_304));
    assert!(cut.verdict.reason.contains(&context_label(98_304)), "{}", cut.verdict.reason);
}

/// What the measure says: on the empty 3060 Ti Fusion held 6665 MiB at 131,072 tokens after a request with a picture (6529 ready),
/// and the driver keeps 167 more. The count sits above that, with the encoder counted once: the f16 cache of the whole context
/// fits while other programs hold up to 1228 MiB of the card, and with 1229 the q8_0 cache is taken.
#[test]
fn the_count_for_fusion_covers_the_measure_once() {
    const MEASURED_AFTER_A_REQUEST_MIB: u64 = 6665;
    const DRIVER_KEEPS_MIB: u64 = 167;
    assert!(8192 - 1228 >= MEASURED_AFTER_A_REQUEST_MIB + DRIVER_KEEPS_MIB);
    let t = fusion();
    choose(&t, WhereChoice::Pick, &[CARD]);
    let args = |used| plan_for(&t.paths, None, 8080, &card(8192, Some(used)), &[]).unwrap().spec.args;
    let with_f16 = args(1228);
    assert!(!with_f16.iter().any(|a| a == "-ctk"), "{with_f16:?}");
    let with_q8 = args(1229);
    assert!(with_q8.windows(2).any(|w| w == ["-ctk", "q8_0"]), "{with_q8:?}");
}

/// The measure covers NVIDIA cards with CUDA; the cards of other brands, and an NVIDIA card whose driver does not answer, keep the
/// count from before it.
#[test]
fn only_the_cards_the_measure_covers_get_its_count() {
    use crate::hardware::{GPU_MOST_RESERVE_MIB, GPU_RESERVE_MIB, UNMEASURED_RESERVE_MIB};
    let cuda = card(8192, Some(0));
    assert_eq!((cuda.model_memory_mib(&cuda.gpus[0]), cuda.most_memory_mib(&cuda.gpus[0])), (8192 - GPU_RESERVE_MIB, 8192 - GPU_MOST_RESERVE_MIB));
    let radeon = pc(vec![other(0, "AMD Radeon RX 7800 XT", Vendor::Amd, 16_368)], 32_768);
    assert_eq!((radeon.model_memory_mib(&radeon.gpus[0]), radeon.most_memory_mib(&radeon.gpus[0])), (16_368 - UNMEASURED_RESERVE_MIB, 16_368 - UNMEASURED_RESERVE_MIB));
    let mute = pc(vec![other(0, "NVIDIA GeForce GTX 1060", Vendor::Nvidia, 6144)], 16_384);
    assert_eq!(mute.model_memory_mib(&mute.gpus[0]), 6144 - UNMEASURED_RESERVE_MIB);
}

/// A start is refused for what other programs took after the plan was made, not for what they held when it was made: a 4K
/// desktop and a browser (1.5 GB) are in the plan the card gave, and the same plan starts. A program that leaves the model no room
/// on its card refuses it; one that leaves it less context does not (the engine's memory fit takes what is left).
#[test]
fn what_was_held_when_the_plan_was_made_does_not_refuse_its_start() {
    let w = crate::choice_tests::world(false);
    let mut hw = three_gpus();
    hw.gpus[0].used_mib = Some(1500);
    let plan = plan_for(&w.paths, Some("3.5-4b"), 8080, &hw, &[]).unwrap();
    let used = |mib: u64| vec![(0, mib, 8192), (1, 0, 8192), (2, 0, 6144)];
    let at = |mib: u64| crate::taken_since_plan(&w.paths, &hw, &used(mib), 48_000, &plan, &[]).unwrap();
    assert_eq!(at(1500), None, "the plan counted them");
    let refused = at(7000).expect("the program that came after the plan takes the card");
    assert_eq!(refused.cards, [0]);
    assert_eq!(crate::taken_before_start(&w.paths, &hw, &used(1500), 48_000, "3.5-4b", &[]).unwrap(), None, "without the plan, the same card");
}

/// Another program holds 5 GB of the card: it is blamed for a model that stays out of the card because of it, and not for one the
/// card could not hold with nothing else on it, whether the user asked for the card or «automatic» sent it to the processor.
#[test]
fn a_program_is_blamed_only_for_a_model_that_would_fit_without_it() {
    let held = card(8192, Some(5000));
    let used = [(0, 5000, 8192)];
    for place in [WhereChoice::Pick, WhereChoice::Auto] {
        let fits_alone = catalog_needing(room_to_spare(8192, 0) - 1000);
        choose(&fits_alone, place, &[CARD]);
        let refused = crate::taken_before_start(&fits_alone.paths, &held, &used, 48_000, "4b", &[]).unwrap();
        assert_eq!(refused.expect("the program takes the card").cards, [0], "{place:?}");
        // What a failed start says: where the model still fits (the processor, in «automatic») the failure has another cause.
        let after = view::after_failure(&fits_alone.paths, &held, &used, "4b", None, None).unwrap();
        assert_eq!(after.taken.is_some_and(|sentence| sentence.contains(CARD)), place == WhereChoice::Pick, "{place:?}");

        let too_big = catalog_needing(room_to_spare(8192, 0) + 1000);
        choose(&too_big, place, &[CARD]);
        assert_eq!(crate::taken_before_start(&too_big.paths, &held, &used, 48_000, "4b", &[]).unwrap(), None, "{place:?}: too big for the card with nothing else on it");
        assert_eq!(view::after_failure(&too_big.paths, &held, &used, "4b", None, None).unwrap().taken, None, "{place:?}");
    }
}

/// In «automatic» a program that holds the card sends a model that belongs there to the processor: its start is refused as a card
/// taken, so the user chooses, and the model does not move by itself. A model the user put on the processor starts there.
#[test]
fn a_model_sent_to_the_processor_by_another_program_is_refused() {
    let w = crate::choice_tests::world(false);
    let mut hw = card(8192, Some(7600));
    let plan = plan_for(&w.paths, Some("3.5-4b"), 8080, &hw, &[]).unwrap();
    assert!(plan.gpus_used.is_empty(), "the program pushed it off the card: {:?}", plan.gpus_used);
    let used = [(0, 7600, 8192)];
    let refused = crate::taken_since_plan(&w.paths, &hw, &used, 48_000, &plan, &[]).unwrap().expect("the card is taken");
    assert_eq!(refused.cards, [0]);

    crate::choices::set_model(&w.paths, "3.5-4b", crate::choices::Choices { place: crate::choices::WhereChoice::Cpu, ..crate::choices::Choices::default() }).unwrap();
    hw.gpus[0].used_mib = Some(7600);
    let chosen = plan_for(&w.paths, Some("3.5-4b"), 8080, &hw, &[]).unwrap();
    assert_eq!(crate::taken_since_plan(&w.paths, &hw, &used, 48_000, &chosen, &[]).unwrap(), None);
}

/// A program that holds the card sends the model to the processor, whose engine is not on the disk: the model is still on the
/// computer (its menus, its conversations, its row, the catalog), since its files and the engine of its place are there.
#[test]
fn a_model_pushed_off_its_card_by_another_program_stays_on_the_computer() {
    let w = crate::choice_tests::world(false);
    std::fs::remove_dir_all(w.paths.engines.join("llamacpp").join("b12986-cpu")).unwrap();
    let view = |hw: &Hardware| models_view(&w.paths, hw).unwrap().into_iter().find(|v| v.key == "3.5-4b").unwrap();
    let busy = view(&card(8192, Some(7600)));
    assert_eq!(busy.verdict.place.as_ref().map(|p| p.placement), Some(Placement::Cpu), "{}", busy.verdict.reason);
    assert!(busy.present && busy.weights_on_disk);
    assert!(view(&card(8192, Some(300))).present);
    // the catalog the menus, the start and the shared engine read says the same
    let entry = crate::catalog_for(&w.paths, &card(8192, Some(7600))).unwrap().0.into_iter().find(|e| e.key == "3.5-4b").unwrap();
    assert_eq!(entry.missing, None);
}

/// The setups measured with the profiles' engines contain the desktop: an idle one leaves their split unchanged, a program
/// from 1 GiB on takes its memory.
#[test]
fn an_idle_desktop_leaves_a_measured_profile_unchanged() {
    use crate::split::{fixture::*, partition};
    let ctx = |used: Option<u64>| {
        let mut card = gpu(0, "RTX 3060", 12_288, (8, 6));
        card.used_mib = used;
        partition(&[card], &qwen38_27b(), 122_880, false, 0).unwrap().ctx
    };
    assert_eq!(ctx(Some(345)), ctx(None));
    assert_eq!(ctx(Some(1023)), ctx(None));
    assert!(ctx(Some(2500)) < ctx(None));
}

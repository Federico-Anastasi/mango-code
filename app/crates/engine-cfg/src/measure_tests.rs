//! The computer's measure: where a model is tried, the threads of the processor, the file and the advice.

use crate::choice_tests::world;
use crate::choices;
use crate::hardware::fixture::*;
use crate::*;

fn has(args: &[String], pair: [&str; 2]) -> bool {
    args.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1])
}

/// A processor of 14 cores, 8 of them of performance, and no card that counts.
fn cpu_only() -> Hardware {
    let mut hw = pc(vec![], 32_768);
    hw.cpu = Cpu { name: "Test CPU".into(), cores: 14, performance_cores: 8, avx2: true, avx512: false };
    hw
}

#[test]
fn the_threads_the_user_chose_are_what_the_processor_is_started_with() {
    let w = world(false);
    let hw = cpu_only();
    let threads = |w: &crate::choice_tests::World| plan_for(&w.paths, Some("ling"), 8080, &hw, &[]).unwrap().spec.args;
    assert!(has(&threads(&w), ["-t", "14"]));

    choices::set_threads(&w.paths, Some(8)).unwrap();
    assert!(has(&threads(&w), ["-t", "8"]));

    choices::set_threads(&w.paths, None).unwrap();
    assert!(has(&threads(&w), ["-t", "14"]));
    assert!(!std::fs::read_to_string(w.paths.data.join(choices::FILE)).unwrap().contains("threads"), "no choice, no field");
    assert!(choices::set_threads(&w.paths, Some(0)).is_err());
}

#[test]
fn a_place_overrides_where_a_model_runs_without_touching_the_choices() {
    let w = world(false);
    let hw = three_gpus();
    let key = "3.5-2b";
    let names = |p: &EnginePlan| p.gpus_used.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
    let id = |n: usize| hw.card_id(&hw.gpus[n]);

    let one = plan_at(&w.paths, key, 8081, &hw, &Place { cards: vec![id(1)], threads: None }).unwrap();
    assert_eq!(names(&one), [hw.gpus[1].name.clone()]);
    let all = plan_at(&w.paths, key, 8081, &hw, &Place { cards: (0..3).map(id).collect(), threads: None }).unwrap();
    assert_eq!(all.gpus_used.len(), 3);
    let cpu = plan_at(&w.paths, key, 8081, &hw, &Place { cards: vec![], threads: Some(6) }).unwrap();
    assert!(cpu.gpus_used.is_empty() && has(&cpu.spec.args, ["-dev", "none"]) && has(&cpu.spec.args, ["-t", "6"]), "{:?}", cpu.spec.args);
    assert!(plan_at(&w.paths, key, 8081, &hw, &Place { cards: vec!["No such card".into()], threads: None }).is_err());

    assert!(!w.paths.data.join(choices::FILE).exists(), "the choices were not written");
    assert_eq!(plan_for(&w.paths, Some(key), 8081, &hw, &[]).unwrap().gpus_used.len(), 1, "the user's plan is as it was");
}

// --- the file ----------------------------------------------------------------------------------------------

use crate::choices::SmallModels;
use crate::measure::{self, AdviceKind, Bandwidth, Conditions, Job, Outcome, Rate, Row, Store};

fn row_of(plan: &EnginePlan, hw: &Hardware, model: &str, threads: Option<u32>, write: f64, spread: f64) -> Row {
    Row {
        model: model.into(),
        place: measure::place_of(hw, plan, threads),
        conditions: Conditions::of(plan),
        outcome: Outcome::Measured {
            read_1k: Rate { per_s: 500.0, spread: 0.01 },
            read_8k: None,
            write: Rate { per_s: write, spread },
            drifted: false,
        },
        read_per_token: None,
        at: "2026-11-29T10:00:00+01:00".into(),
    }
}

#[test]
fn the_median_and_the_spread_of_the_repeats() {
    let r = Rate::of(&[10.0, 30.0, 20.0]).unwrap();
    assert_eq!((r.per_s, r.spread), (20.0, 1.0));
    assert_eq!(Rate::of(&[10.0, 20.0]).unwrap().per_s, 15.0);
    assert_eq!(Rate::of(&[]), None);
}

#[test]
fn the_file_is_written_whole_and_read_back_the_same() {
    let w = world(false);
    let hw = three_gpus();
    let plan = plan_for(&w.paths, Some("3.5-2b"), 1, &hw, &[]).unwrap();
    let store = Store::open(&w.paths).unwrap();
    assert!(store.snapshot().rows.is_empty() && !w.paths.data.join(measure::FILE).exists(), "a read does not write");
    let kept = store
        .update(|f| {
            f.bandwidth = Some(Bandwidth { gib_s: 41.5, spread: 0.02 });
            f.put(row_of(&plan, &hw, "3.5-2b", None, 80.0, 0.02));
        })
        .unwrap();
    let again = Store::open(&w.paths).unwrap().snapshot();
    assert_eq!(*again, *kept);
    assert_eq!(again.version, measure::VERSION);
}

#[test]
fn a_broken_file_and_a_file_of_a_newer_version_are_not_overwritten() {
    let w = world(false);
    std::fs::create_dir_all(&w.paths.data).unwrap();
    let file = w.paths.data.join(measure::FILE);
    for text in ["{ not json", r#"{ "version": 99, "rows": [], "something": "new" }"#] {
        std::fs::write(&file, text).unwrap();
        let e = Store::open(&w.paths).err().expect("the file is refused");
        assert!(mango_common::user_phrase(&e).len() > 20, "{e:#}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "the file was not touched");
    }
    assert!(Store::open(&w.paths).is_err());
}

#[test]
fn only_the_rows_whose_conditions_changed_are_to_measure_again() {
    let w = world(false);
    let hw = three_gpus();
    let (a, b) = (plan_for(&w.paths, Some("3.5-2b"), 1, &hw, &[]).unwrap(), plan_for(&w.paths, Some("ling"), 1, &hw, &[]).unwrap());
    let mut file = measure::File::default();
    file.put(row_of(&a, &hw, "3.5-2b", None, 80.0, 0.02));
    file.put(row_of(&b, &hw, "ling", None, 50.0, 0.02));
    let (place_a, place_b) = (measure::place_of(&hw, &a, None), measure::place_of(&hw, &b, None));
    let now = |plan: &EnginePlan| Conditions::of(plan);
    assert!(file.row("3.5-2b", &place_a, &now(&a)).is_some() && file.row("ling", &place_b, &now(&b)).is_some());

    let mut driver = now(&a);
    driver.cards[0].driver = Some("13.9".into());
    let mut engine = now(&b);
    engine.engine = "llama-b99999-cuda12".into();
    let mut context = now(&b);
    context.context /= 2;
    assert!(file.row("3.5-2b", &place_a, &driver).is_none(), "another driver");
    assert!(file.row("ling", &place_b, &engine).is_none(), "another engine");
    assert!(file.row("ling", &place_b, &context).is_none(), "another context");
    assert!(file.row("ling", &place_b, &now(&b)).is_some(), "the other model's row is not touched");

    let mut again = row_of(&a, &hw, "3.5-2b", None, 90.0, 0.02);
    again.at = "2026-11-30T10:00:00+01:00".into();
    file.put(again);
    assert_eq!(file.rows.len(), 2, "measuring one model again changes only its row");
}

// --- what is tried -----------------------------------------------------------------------------------------

#[test]
fn the_default_is_tried_on_each_card_on_all_and_on_the_processor_and_the_others_where_they_run() {
    let w = world(false);
    let hw = three_gpus();
    let default = load_models(&w.paths).unwrap().default;
    let other = if default == "3.5-2b" { "ling" } else { "3.5-2b" };
    let jobs = measure::jobs(&w.paths, &hw, &[default.clone(), other.to_string()]).unwrap();
    let places = |model: &str| jobs.iter().filter(|j| j.model == model).map(|j| (j.place.cards.len(), j.place.threads, j.today)).collect::<Vec<_>>();
    assert_eq!(jobs.iter().filter(|j| j.model == other).count(), 1, "the others only where Mango Code runs them: {jobs:#?}");
    assert!(jobs.iter().find(|j| j.model == other).unwrap().today);
    let default_places = places(&default);
    assert!(default_places.iter().filter(|(cards, _, _)| *cards == 1).count() >= 1 || hw.usable().count() == 1, "{default_places:?}");
    assert!(default_places.contains(&(3, None, false)) || default_places.iter().any(|p| p.2), "all the cards together: {default_places:?}");
    assert!(default_places.iter().any(|p| (p.0, p.1) == (0, Some(8))), "the processor with its threads: {default_places:?}");
    assert_eq!(default_places.iter().filter(|p| p.2).count(), 1);
    for (i, j) in jobs.iter().enumerate() {
        assert!(!jobs[..i].iter().any(|o| o.model == j.model && o.place == j.place), "no place twice: {j:?}");
    }
}

#[test]
fn without_the_default_the_smallest_is_tried_everywhere_and_a_place_that_does_not_fit_says_why() {
    let w = world(false);
    let hw = three_gpus();
    let default = load_models(&w.paths).unwrap().default;
    let others: Vec<String> = ["3.5-2b", "ling"].iter().filter(|k| **k != default).map(|k| k.to_string()).collect();
    let jobs = measure::jobs(&w.paths, &hw, &others).unwrap();
    assert_eq!(jobs.iter().filter(|j| j.today).count(), others.len());
    let extra: Vec<&Job> = jobs.iter().filter(|j| !j.today).collect();
    let smallest = jobs.iter().filter(|j| j.today).min_by_key(|j| j.bytes).unwrap();
    assert!(!extra.is_empty() && extra.iter().all(|j| j.model == smallest.model), "{extra:#?}");

    let jobs = measure::jobs(&w.paths, &hw, &[default.clone()]).unwrap();
    let on_one_card = jobs.iter().find(|j| !j.today && j.place.cards.len() == 1).expect("a card alone");
    assert!(on_one_card.skip.as_deref().is_some_and(|s| s.contains(&tr!("non ci sta", "doesn't fit"))), "{on_one_card:?}");
    let reasons: Vec<&str> = jobs.iter().filter_map(|j| j.skip.as_deref()).collect();
    assert!(reasons.iter().all(|r| !r.contains("technical detail") && !r.contains("dettaglio tecnico") && !r.contains(":\\")), "a sentence for the user, without paths: {reasons:?}");
}

#[test]
fn threads_that_make_sense_for_the_processor() {
    let hw = cpu_only();
    assert_eq!(measure::thread_counts(&hw, 14), [8, 14]);
    assert_eq!(measure::thread_counts(&hw, 10), [8, 10, 14]);
    let mut alike = hw.clone();
    alike.cpu.performance_cores = alike.cpu.cores;
    assert_eq!(measure::thread_counts(&alike, 14), [14]);
    alike.cpu.performance_cores = 0;
    assert_eq!(measure::thread_counts(&alike, 14), [14], "not known: the cores");
}

#[test]
fn the_estimate_grows_with_the_bytes_and_says_nothing_for_a_skipped_place() {
    let job = |bytes: u64, on_processor: bool, skip: Option<&str>| Job {
        model: "m".into(),
        label: "M".into(),
        place: Place { cards: vec![], threads: None },
        today: true,
        skip: skip.map(str::to_string),
        bytes,
        read_per_token: bytes,
        on_processor,
    };
    let nothing = measure::File::default();
    let (small, big) = (measure::estimate::seconds(&job(1 << 30, false, None), &nothing), measure::estimate::seconds(&job(8 << 30, false, None), &nothing));
    assert!(big > small && small > 0, "{small} {big}");
    assert_eq!(measure::estimate::seconds(&job(8 << 30, false, Some("no room")), &nothing), 0);
    // a model measured on the processor with the same threads gives the bandwidth: 1 GiB read per token at 5 or 50 tokens/s
    let measured_at = |write: f64| measure::File {
        rows: vec![Row {
            model: "other".into(),
            place: Place { cards: vec![], threads: Some(8) },
            conditions: Conditions { cards: vec![], engine: "e".into(), context: 4096, args: vec![] },
            outcome: Outcome::Measured { read_1k: Rate { per_s: 50.0, spread: 0.01 }, read_8k: None, write: Rate { per_s: write, spread: 0.01 }, drifted: false },
            at: "2026-12-05T10:00:00+01:00".into(),
            read_per_token: Some(1 << 30),
        }],
        ..measure::File::default()
    };
    let on_eight = |j: Job| Job { place: Place { cards: vec![], threads: Some(8) }, ..j };
    let slow = measure::estimate::seconds(&on_eight(job(8 << 30, true, None)), &measured_at(5.0));
    let quick = measure::estimate::seconds(&on_eight(job(8 << 30, true, None)), &measured_at(50.0));
    assert!(slow > quick, "a slower memory takes longer to write: {slow} {quick}");
    assert_eq!(measured_at(5.0).processor_bandwidth_mib_s(8), Some(5 * 1024));
    assert_eq!(measured_at(5.0).processor_bandwidth_mib_s(4), None, "another number of threads is another measure");
}

// --- the advice --------------------------------------------------------------------------------------------

/// Rows of `ling` on the processor at 14 threads (today's) and 8, written at the speeds given with the spread of the repeats.
fn threads_file(w: &crate::choice_tests::World, hw: &Hardware, at_14: (f64, f64), at_8: (f64, f64)) -> Store {
    let store = Store::open(&w.paths).unwrap();
    let place = |n: u32| Place { cards: vec![], threads: Some(n) };
    let (p14, p8) = (plan_at(&w.paths, "ling", 1, hw, &place(14)).unwrap(), plan_at(&w.paths, "ling", 1, hw, &place(8)).unwrap());
    store
        .update(|f| {
            f.put(row_of(&p14, hw, "ling", Some(14), at_14.0, at_14.1));
            f.put(row_of(&p8, hw, "ling", Some(8), at_8.0, at_8.1));
        })
        .unwrap();
    store
}

fn threads_advice(w: &crate::choice_tests::World, hw: &Hardware, store: &Store) -> Option<measure::Advice> {
    measure::advice(&w.paths, hw, &store.snapshot()).unwrap().into_iter().find(|a| a.id == "threads")
}

#[test]
fn a_gain_over_the_noise_is_advice_and_one_under_it_is_nothing() {
    let (w, hw) = (world(false), cpu_only());
    let store = threads_file(&w, &hw, (10.0, 0.02), (12.0, 0.03));
    let a = threads_advice(&w, &hw, &store).expect("8 threads write 20% more, over 3% of noise");
    assert_eq!(a.kind, AdviceKind::Threads { today: 14, proposed: 8 });
    assert!((a.gain - 0.2).abs() < 1e-9 && a.noise == 0.03 && (a.today_tok_s, a.proposed_tok_s) == (10.0, 12.0) && !a.already, "{a:?}");

    let store = threads_file(&w, &hw, (10.0, 0.05), (10.4, 0.05));
    assert!(threads_advice(&w, &hw, &store).is_none(), "4% is inside 5% of noise: no advice");
}

#[test]
fn advice_that_is_already_so_says_so() {
    let (w, hw) = (world(false), cpu_only());
    let store = threads_file(&w, &hw, (12.0, 0.02), (10.0, 0.02));
    let a = threads_advice(&w, &hw, &store).expect("today's threads are the best, and the others are worse");
    assert!(a.already && a.kind == AdviceKind::Threads { today: 14, proposed: 14 }, "{a:?}");
}

#[test]
fn advice_taken_changes_the_plan_and_taken_away_puts_it_back() {
    let (w, hw) = (world(false), cpu_only());
    let store = threads_file(&w, &hw, (10.0, 0.02), (12.0, 0.02));
    let args = || plan_for(&w.paths, Some("ling"), 1, &hw, &[]).unwrap().spec.args;
    assert!(has(&args(), ["-t", "14"]));

    measure::apply(&w.paths, &hw, &store, "threads").unwrap();
    assert!(has(&args(), ["-t", "8"]), "the plan has the advice's threads");
    let a = threads_advice(&w, &hw, &store).unwrap();
    assert!(a.applied && a.already, "{a:?}");
    assert!(measure::apply(&w.paths, &hw, &store, "threads").is_err(), "taken once");

    measure::remove(&w.paths, &store, "threads").unwrap();
    assert!(has(&args(), ["-t", "14"]), "taken away, as before");
    assert_eq!(choices::read(&w.paths).unwrap().computer.threads, None);
    assert!(store.snapshot().applied.is_empty());
}

#[test]
fn a_choice_the_user_made_after_the_advice_is_not_undone() {
    let (w, hw) = (world(false), cpu_only());
    let store = threads_file(&w, &hw, (10.0, 0.02), (12.0, 0.02));
    measure::apply(&w.paths, &hw, &store, "threads").unwrap();
    assert_eq!(choices::read(&w.paths).unwrap().computer.threads, Some(8));
    choices::set_threads(&w.paths, Some(10)).unwrap();
    measure::remove(&w.paths, &store, "threads").unwrap();
    assert_eq!(choices::read(&w.paths).unwrap().computer.threads, Some(10), "the user's own number stays");
}

#[test]
fn rows_taken_under_other_conditions_give_no_advice() {
    let (w, hw) = (world(false), cpu_only());
    let store = threads_file(&w, &hw, (10.0, 0.02), (12.0, 0.02));
    store.update(|f| f.rows.iter_mut().for_each(|r| r.conditions.engine = "llama-b1-cpu".into())).unwrap();
    assert!(measure::advice(&w.paths, &hw, &store.snapshot()).unwrap().is_empty());
}

#[test]
fn one_card_or_all_for_the_small_models() {
    let (w, hw) = (world(false), three_gpus());
    let key = "3.5-2b";
    choices::set_default(&w.paths, Some(key)).unwrap();
    let store = Store::open(&w.paths).unwrap();
    let on = |cards: Vec<String>| Place { cards, threads: None };
    let ids: Vec<String> = hw.gpus.iter().map(|g| hw.card_id(g)).collect();
    let rows: Vec<Row> = [(vec![ids[0].clone()], 100.0), (vec![ids[1].clone()], 60.0), (vec![ids[2].clone()], 40.0), (ids.clone(), 90.0)]
        .into_iter()
        .map(|(cards, write)| row_of(&plan_at(&w.paths, key, 1, &hw, &on(cards)).unwrap(), &hw, key, None, write, 0.02))
        .collect();
    store.update(|f| rows.into_iter().for_each(|r| f.put(r))).unwrap();
    let advice = |store: &Store| measure::advice(&w.paths, &hw, &store.snapshot()).unwrap().into_iter().find(|a| a.id == "small_models");
    let a = advice(&store).expect("one card writes 100 against 90 on all: the standard, so already so");
    assert!(a.already && a.kind == AdviceKind::SmallModels { proposed: SmallModels::One, card: ids[0].clone() }, "{a:?}");

    let all_writes = |read: f64| {
        store.update(|f| f.rows.iter_mut().filter(|r| r.place.cards.len() == 3).for_each(|r| r.outcome = Outcome::Measured { read_1k: Rate { per_s: read, spread: 0.01 }, read_8k: None, write: Rate { per_s: 130.0, spread: 0.02 }, drifted: false })).unwrap();
    };
    all_writes(100.0);
    assert!(advice(&store).is_none(), "all the cards write faster but read five times slower: no advice");
    all_writes(500.0);
    let a = advice(&store).unwrap();
    assert!(!a.already && a.kind == AdviceKind::SmallModels { proposed: SmallModels::All, card: ids[0].clone() } && a.proposed_tok_s == 130.0 && a.today_tok_s == 100.0, "{a:?}");
    measure::apply(&w.paths, &hw, &store, "small_models").unwrap();
    assert_eq!(choices::read(&w.paths).unwrap().computer.small_models, SmallModels::All);
    measure::remove(&w.paths, &store, "small_models").unwrap();
    assert_eq!(choices::read(&w.paths).unwrap().computer.small_models, SmallModels::One);
}

// --- what the views read -----------------------------------------------------------------------------------

#[test]
fn a_measured_model_shows_its_numbers_and_the_bandwidth_changes_the_band_of_the_others() {
    let (w, hw) = (world(false), cpu_only());
    let store = Store::open(&w.paths).unwrap();
    let plan = plan_for(&w.paths, Some("ling"), 1, &hw, &[]).unwrap();
    store.update(|f| f.put(row_of(&plan, &hw, "ling", None, 33.0, 0.02))).unwrap();
    let view = |key: &str, file: &measure::File| {
        let summary = measure::summary(&w.paths, &hw, file).unwrap();
        crate::view::models_view_with(&w.paths, &hw, &summary).unwrap().into_iter().find(|v| v.key == key).unwrap()
    };

    let ling = view("ling", &store.snapshot());
    let measured = ling.verdict.measured.expect("measured at the place it runs at today");
    assert_eq!((measured.write_tok_s, measured.read_1k_tok_s, measured.read_8k_tok_s), (33.0, 500.0, None));
    assert!(view("3.5-2b", &store.snapshot()).verdict.measured.is_none(), "another model was not measured");
    assert!(view("ling", &measure::File::default()).verdict.measured.is_none());

    store.update(|f| f.rows[0].conditions.engine = "another".into()).unwrap();
    assert!(view("ling", &store.snapshot()).verdict.measured.is_none(), "another engine: to measure again");

    let unmeasured = view("3.5-2b", &store.snapshot()).verdict.speed;
    store.update(|f| f.bandwidth = Some(Bandwidth { gib_s: 0.5, spread: 0.0 })).unwrap();
    assert_eq!(view("3.5-2b", &store.snapshot()).verdict.speed, unmeasured, "the raw bandwidth is read, it does not move the bands");
    // ling written at 2 tokens/s on the processor, each token reading 1 GiB: the memory gives 2 GiB/s to a model here
    store.update(|f| f.rows.iter_mut().for_each(|r| {
        r.conditions.engine = Conditions::of(&plan).engine;
        r.outcome = Outcome::Measured { read_1k: Rate { per_s: 20.0, spread: 0.01 }, read_8k: None, write: Rate { per_s: 2.0, spread: 0.01 }, drifted: false };
        r.read_per_token = Some(1 << 30);
    }))
    .unwrap();
    let bandwidth = measure::processor_bandwidth_mib_s(&w.paths, hw.cpu.cores, None);
    assert_eq!(bandwidth, Some(2 * 1024));
    let slow_hw = Hardware { cpu_bandwidth_mib_s: bandwidth, ..hw.clone() };
    let summary = measure::summary(&w.paths, &slow_hw, &store.snapshot()).unwrap();
    let slow = crate::view::models_view_with(&w.paths, &slow_hw, &summary).unwrap().into_iter().find(|v| v.key == "3.5-2b").unwrap().verdict.speed;
    assert!(slow < unmeasured, "{slow:?} {unmeasured:?}: a slow memory moves the band down");
}

#[test]
fn a_try_without_numbers_does_not_wipe_a_measured_row() {
    let (w, hw) = (world(false), cpu_only());
    let plan = plan_for(&w.paths, Some("ling"), 1, &hw, &[]).unwrap();
    let good = row_of(&plan, &hw, "ling", None, 30.0, 0.02);
    let mut file = measure::File::default();
    file.put(good.clone());
    file.put(Row { outcome: Outcome::Failed { reason: "it fell".into() }, ..good.clone() });
    file.put(Row { outcome: Outcome::Skipped { reason: "it does not fit".into() }, ..good.clone() });
    assert_eq!(file.rows, vec![good.clone()], "the numbers stay");
    let newer = row_of(&plan, &hw, "ling", None, 31.0, 0.02);
    file.put(newer.clone());
    assert_eq!(file.rows, vec![newer], "new numbers take the place of the old");
}

#[test]
fn a_choice_changed_after_the_advice_is_no_longer_applied() {
    let (w, hw) = (world(false), cpu_only());
    let store = threads_file(&w, &hw, (10.0, 0.02), (12.0, 0.02));
    measure::apply(&w.paths, &hw, &store, "threads").unwrap();
    choices::set_threads(&w.paths, Some(14)).unwrap();
    let a = threads_advice(&w, &hw, &store).expect("14 threads again: the advice is there to take");
    assert!(!a.applied && !a.already, "{a:?}");
}

#[test]
fn a_place_on_the_processor_taken_and_taken_away_puts_the_threads_back() {
    let (w, hw) = (world(false), three_gpus());
    let key = "3.5-2b";
    let today = plan_for(&w.paths, Some(key), 1, &hw, &[]).unwrap();
    assert!(!today.gpus_used.is_empty(), "the model runs on the cards today");
    let cpu = Place { cards: vec![], threads: Some(8) };
    let on_cpu = plan_at(&w.paths, key, 1, &hw, &cpu).unwrap();
    let store = Store::open(&w.paths).unwrap();
    store
        .update(|f| {
            f.put(row_of(&today, &hw, key, None, 10.0, 0.01));
            f.put(row_of(&on_cpu, &hw, key, Some(8), 20.0, 0.01));
        })
        .unwrap();
    let advice = measure::advice(&w.paths, &hw, &store.snapshot()).unwrap();
    let place = advice.iter().find(|a| a.id == format!("place:{key}"));
    assert_eq!(on_cpu.ctx, today.ctx, "the same context on the cards and on the processor");
    let place = place.expect("the processor writes twice as fast with the same context");
    assert_eq!(place.kind, AdviceKind::Place { model: key.into(), place: cpu.clone() });
    measure::apply(&w.paths, &hw, &store, &place.id).unwrap();
    assert_eq!(choices::read(&w.paths).unwrap().computer.threads, Some(8));
    measure::remove(&w.paths, &store, &place.id).unwrap();
    let saved = choices::read(&w.paths).unwrap();
    assert_eq!(saved.computer.threads, None, "the threads went back with the place");
    assert_eq!(saved.models.get(key).cloned().unwrap_or_default(), choices::Choices::default());
}

#[test]
fn only_the_measured_rows_that_a_change_made_stale_are_to_measure_again_and_they_are_tried_where_they_were() {
    let (w, hw) = (world(false), three_gpus());
    let (a, b) = (plan_for(&w.paths, Some("3.5-2b"), 1, &hw, &[]).unwrap(), plan_for(&w.paths, Some("ling"), 1, &hw, &[]).unwrap());
    let mut file = measure::File::default();
    file.put(row_of(&a, &hw, "3.5-2b", None, 80.0, 0.02));
    file.put(row_of(&b, &hw, "ling", None, 50.0, 0.02));
    let again = |file: &measure::File| measure::summary(&w.paths, &hw, file).unwrap().again;
    assert!(again(&file).is_empty(), "every row holds");

    file.rows[0].conditions.cards[0].driver = Some("13.9".into());
    let stale = again(&file);
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert_eq!((stale[0].model.as_str(), &stale[0].place), ("3.5-2b", &file.rows[0].place));
    assert_eq!(stale[0].now, Conditions::of(&a), "what it would be taken under today");
    assert!(stale[0].today);

    let jobs = measure::jobs_again(&w.paths, &hw, &stale).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!((jobs[0].model.as_str(), &jobs[0].place, jobs[0].today, jobs[0].skip.as_deref()), ("3.5-2b", &file.rows[0].place, true, None));
    assert!(jobs[0].bytes > 0 && jobs[0].read_per_token > 0 && !jobs[0].label.is_empty());

    file.rows[1].outcome = Outcome::Failed { reason: "it fell".into() };
    file.rows[1].conditions = Conditions { cards: vec![], engine: String::new(), context: 0, args: vec![] };
    assert_eq!(again(&file).len(), 1, "a try that did not give numbers has no conditions to compare: the user decides");
    file.rows[1].outcome = Outcome::Skipped { reason: "it does not fit".into() };
    assert_eq!(again(&file).len(), 1, "a place the model does not run at is not tried again");
}

#[test]
fn the_arguments_that_shape_the_run_are_part_of_the_conditions() {
    let at = |args: &[&str]| Conditions { cards: vec![], engine: "e".into(), context: 4096, args: measure::run_args(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>()) };
    assert!(at(&["-t", "8", "--port", "1", "-m", "a.gguf"]).same_as(&at(&["-t", "8", "--port", "2", "-m", "b.gguf"])), "a port or a file is not a condition");
    assert!(!at(&["-t", "8"]).same_as(&at(&["-t", "6"])), "the threads are");
}

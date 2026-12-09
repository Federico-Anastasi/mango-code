//! What leaves the computer: the objects and their allowed fields, the key of a combination, and the file of what was sent.

use crate::choice_tests::world;
use crate::choices;
use crate::hardware::Hardware;
use crate::inspect::tests::an_inspection;
use crate::inspect::{Inspection, Sourced};
use crate::measure::{self, Bandwidth, Conditions, File, Outcome, Rate, Row};
use crate::measure_send::{Describer, Item, Machine, Origin, Timings};
use crate::measure_send_file::{self, Pending, SendStore};
use crate::*;
use serde_json::{json, Value};

fn computer() -> (Inspection, Hardware, Machine) {
    let mut inspection = an_inspection();
    inspection.memory.total_mib = Sourced::read(32_600);
    let hw = Hardware::from(&inspection);
    let machine = Machine::of(&inspection, &hw).unwrap();
    (inspection, hw, machine)
}

/// A processor-only plan of `key`: the engine of that build has a folder of its own (`b12986-cpu`), which names its version and build.
fn cpu_plan(w: &crate::choice_tests::World, hw: &Hardware, key: &str) -> EnginePlan {
    plan_at(&w.paths, key, 1, hw, &Place { cards: vec![], threads: Some(6) }).unwrap()
}

fn measured(plan: &EnginePlan, hw: &Hardware, model: &str) -> Row {
    Row {
        model: model.into(),
        place: measure::place_of(hw, plan, Some(6)),
        conditions: Conditions::of(plan),
        outcome: Outcome::Measured {
            read_1k: Rate { per_s: 1210.449, spread: 0.0213 },
            read_8k: Some(Rate { per_s: 1020.9, spread: 0.034 }),
            write: Rate { per_s: 88.2512, spread: 0.012 },
            drifted: false,
        },
        at: "2026-12-05T10:00:00+01:00".into(),
        read_per_token: None,
    }
}

fn describer<'a>(w: &'a crate::choice_tests::World, hw: &'a Hardware, machine: &'a Machine) -> Describer<'a> {
    Describer { paths: &w.paths, hw, machine, app: "0.2.1" }
}

/// Every key of the object at every level, as a path (`gpus[].name`).
fn key_paths(v: &Value, prefix: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                let path = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                out.push(path.clone());
                key_paths(v, &path, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| key_paths(v, &format!("{prefix}[]"), out)),
        _ => {}
    }
}

/// The list of the fields that may leave, written out: the contract of `docs/INTEGRATION.md`. A field added to the types without
/// being added here, and there, fails this test.
const ALLOWED: &[&str] = &[
    "schema", "app", "origin", "date",
    "system", "system.name", "system.build",
    "cpu", "cpu.name", "cpu.performance_cores", "cpu.efficiency_cores", "cpu.threads", "cpu.avx2", "cpu.avx512", "cpu.vnni",
    "ram", "ram.gib", "ram.raw_bandwidth_gib_s",
    "gpus", "gpus[].name", "gpus[].vendor", "gpus[].memory_mib", "gpus[].driver", "gpus[].integrated",
    "model", "model.key", "model.quant",
    "engine", "engine.name", "engine.version", "engine.build",
    "place", "place.gpus", "place.threads",
    "context",
    "speed", "speed.read", "speed.read[].tokens", "speed.read[].tok_s", "speed.read[].noise", "speed.write", "speed.write.tokens", "speed.write.tok_s",
    "speed.write.noise", "speed.repeats", "speed.drifted",
];

#[test]
fn a_measured_row_becomes_an_object_with_the_fields_allowed_and_no_other() {
    let w = world(false);
    let (_, hw, machine) = computer();
    let plan = cpu_plan(&w, &hw, "3.5-2b");
    let mut file = File { bandwidth: Some(Bandwidth { gib_s: 38.24, spread: 0.01 }), ..File::default() };
    file.put(measured(&plan, &hw, "3.5-2b"));
    let items = describer(&w, &hw, &machine).rows(&file).unwrap();
    assert_eq!(items.len(), 1);

    let sent = serde_json::to_value(&items[0]).unwrap();
    let mut found = Vec::new();
    key_paths(&sent, "", &mut found);
    found.sort();
    found.dedup();
    let mut allowed: Vec<String> = ALLOWED.iter().map(|s| s.to_string()).collect();
    allowed.sort();
    assert_eq!(found, allowed);

    assert_eq!((sent["schema"].clone(), sent["origin"].clone(), sent["date"].clone(), sent["app"].clone()), (json!(1), json!("measure"), json!("2026-12-05"), json!("0.2.1")));
    assert_eq!(sent["system"], json!({ "name": "Windows 11", "build": 26200 }));
    assert_eq!(sent["cpu"], json!({ "name": "Fake CPU", "performance_cores": 6, "efficiency_cores": 8, "threads": 20, "avx2": true, "avx512": false, "vnni": false }));
    assert_eq!(sent["ram"], json!({ "gib": 32, "raw_bandwidth_gib_s": 38.2 }));
    assert_eq!(sent["gpus"], json!([{ "name": "NVIDIA GeForce RTX 3060 Ti", "vendor": "nvidia", "memory_mib": 8192, "driver": "560.94", "integrated": false }]));
    assert_eq!(sent["model"]["key"], json!("3.5-2b"));
    assert_eq!((sent["engine"]["name"].clone(), sent["engine"]["version"].clone(), sent["engine"]["build"].clone()), (json!("llamacpp"), json!("b12986"), json!("cpu")));
    assert_eq!(sent["place"], json!({ "gpus": [], "threads": 6 }));
    assert_eq!(sent["speed"]["read"], json!([{ "tokens": 1000, "tok_s": 1210.45, "noise": 0.021 }, { "tokens": 8000, "tok_s": 1020.9, "noise": 0.034 }]));
    assert_eq!(sent["speed"]["write"], json!({ "tokens": 128, "tok_s": 88.25, "noise": 0.012 }));
    assert_eq!((sent["speed"]["repeats"].clone(), sent["speed"]["drifted"].clone()), (json!(3), json!(false)));

    let back: Item = serde_json::from_value(sent).unwrap();
    assert_eq!(back, items[0], "the file of what waits reads back what was built");
}

#[test]
fn only_a_row_taken_under_the_conditions_of_today_is_sent() {
    let w = world(false);
    let (_, hw, machine) = computer();
    let plan = cpu_plan(&w, &hw, "3.5-2b");
    let rows = |change: &dyn Fn(&mut Row)| {
        let mut row = measured(&plan, &hw, "3.5-2b");
        change(&mut row);
        let mut file = File::default();
        file.rows.push(row);
        describer(&w, &hw, &machine).rows(&file).unwrap().len()
    };
    assert_eq!(rows(&|_| {}), 1);
    assert_eq!(rows(&|r| r.outcome = Outcome::Skipped { reason: "does not fit".into() }), 0);
    assert_eq!(rows(&|r| r.outcome = Outcome::Failed { reason: "closed".into() }), 0);
    assert_eq!(rows(&|r| r.place.cards = vec!["A card that was taken out".into()]), 0, "a card this computer has not");
    assert_eq!(rows(&|r| r.conditions.engine = "b1-cpu".into()), 0, "an engine that is not on the disk");
    assert_eq!(rows(&|r| r.conditions.engine = "llamacpp".into()), 0, "an engine folder with no build in its name");
    assert_eq!(rows(&|r| r.model = "gone".into()), 0, "a model that is not in the catalog any more");
    let on_card = {
        let mut row = measured(&plan, &hw, "3.5-2b");
        row.place.cards = vec!["NVIDIA GeForce RTX 3060 Ti".into()];
        row.conditions.cards = vec![measure::CardCondition { name: "NVIDIA GeForce RTX 3060 Ti".into(), memory_mib: 8192, driver: Some("12.4".into()) }];
        row
    };
    let mut file = File::default();
    file.rows.push(on_card);
    assert_eq!(describer(&w, &hw, &machine).rows(&file).unwrap().len(), 0, "the card's driver is not the one the row was taken with");
}

#[test]
fn a_model_outside_the_catalog_goes_as_what_it_is_and_not_as_what_it_is_called() {
    let w = world(false);
    let (_, hw, machine) = computer();
    let file_name = "MARKER-secret-finetune-Q4_K_M.gguf";
    std::fs::create_dir_all(&w.paths.data).unwrap();
    std::fs::write(
        w.paths.data.join(mango_common::catalog::USER_FILE),
        json!({ "models": { "MARKER-KEY": {
            "label": "MARKER-LABEL my private model", "quant": "Q4_K_M", "kind": "Hugging Face", "gguf": file_name, "ctx": 8192,
            "files": [{ "path": file_name, "size": 4_194_304_000u64 }], "memory": { "kv_kib_token": 16, "state_mib": 10 },
            "shape": { "layers": 64, "attention_every": 4, "attention_bytes": 60_000_000u64, "recurrent_bytes": 60_000_000u64, "output_bytes": 400_000_000u64 } } } })
        .to_string(),
    )
    .unwrap();
    crate::gguf::test_util::write_with(&w.paths.models.join(file_name), "llama", &[], &[], &[], &[]);

    let plan = cpu_plan(&w, &hw, "MARKER-KEY");
    let mut file = File::default();
    file.put(measured(&plan, &hw, "MARKER-KEY"));
    let items = describer(&w, &hw, &machine).rows(&file).unwrap();
    let sent = serde_json::to_value(&items[0]).unwrap();
    assert_eq!(sent["model"], json!({ "architecture": "llama", "quant": "Q4_K_M", "size_mib": 4000 }));
    assert!(!sent.to_string().contains("MARKER"), "{sent}");

    // a quantization that is a name and not a quantization is not sent either
    let user = std::fs::read_to_string(w.paths.data.join(mango_common::catalog::USER_FILE)).unwrap().replace("\"Q4_K_M\"", "\"MARKER-mine\"");
    std::fs::write(w.paths.data.join(mango_common::catalog::USER_FILE), user).unwrap();
    let items = describer(&w, &hw, &machine).rows(&file).unwrap();
    assert_eq!(serde_json::to_value(&items[0]).unwrap()["model"], json!({ "architecture": "llama", "quant": null, "size_mib": 4000 }));
}

#[test]
fn nothing_of_the_computer_but_the_allowed_fields_is_in_what_goes_out() {
    let w = world(false);
    let (mut inspection, _, _) = computer();
    // What the computer holds and the objects do not: names, strings and numbers of every kind, all with a marker.
    inspection.system.npus = Sourced::read(vec!["MARKER-NPU".into()]);
    inspection.system.windows = Sourced::read(crate::inspect::WindowsVersion { major: 10, minor: 0, build: 26200, revision: Some(777_777), release: Some("MARKER-RELEASE".into()) });
    inspection.graphics.nvml_error = Some("MARKER-NVML-ERROR C:\\Users\\MARKER-USER\\x".into());
    inspection.graphics.adapters[0].luid = 424_242_424;
    inspection.engine_devices = None;
    let hw = Hardware::from(&inspection);
    let machine = Machine::of(&inspection, &hw).unwrap();
    let plan = cpu_plan(&w, &hw, "3.5-2b");
    let mut file = File::default();
    file.put(measured(&plan, &hw, "3.5-2b"));
    let mut bodies = describer(&w, &hw, &machine).rows(&file).unwrap();
    let timings = Timings::of(&json!({ "prompt_n": 2310, "prompt_per_second": 1190.0, "predicted_n": 212, "predicted_per_second": 85.0 })).unwrap();
    bodies.extend(describer(&w, &hw, &machine).reply(&plan, &timings, None, "2026-12-05").unwrap());
    assert_eq!(bodies.len(), 2);
    let body = serde_json::to_string(&bodies).unwrap();
    let here = [w.paths.data.display().to_string(), w.paths.models.display().to_string(), w.paths.engines.display().to_string(), "MARKER".into(), "424242424".into(), "777777".into(), "C:\\".into(), "\\\\".into()];
    for marker in here.iter().chain(["USERNAME", "COMPUTERNAME", "USERPROFILE"].iter().filter_map(|v| std::env::var(v).ok()).collect::<Vec<_>>().iter()) {
        assert!(!body.contains(marker.as_str()), "{marker} is in {body}");
    }
}

#[test]
fn a_reply_gives_an_object_with_the_speeds_of_its_timings() {
    let w = world(false);
    let (_, hw, machine) = computer();
    let plan = cpu_plan(&w, &hw, "3.5-2b");
    let timings = Timings::of(&json!({ "prompt_n": 2310, "prompt_per_second": 1190.456, "predicted_n": 212, "predicted_per_second": 85.0, "cache_n": 9000 })).unwrap();
    let item = describer(&w, &hw, &machine).reply(&plan, &timings, Some(38.24), "2026-12-05").unwrap().unwrap();
    assert_eq!(item.origin, Origin::Conversation);
    let sent = serde_json::to_value(&item).unwrap();
    assert_eq!(sent["speed"], json!({ "read": [{ "tokens": 2310, "tok_s": 1190.46, "noise": null }], "write": { "tokens": 212, "tok_s": 85.0, "noise": null }, "repeats": null, "drifted": null }));
    assert_eq!((sent["place"].clone(), sent["context"].clone()), (json!({ "gpus": [], "threads": 6 }), json!(plan.ctx)));
    assert_eq!(sent["ram"]["raw_bandwidth_gib_s"], json!(38.2));
    let mut found = Vec::new();
    key_paths(&sent, "", &mut found);
    assert!(found.iter().all(|k| ALLOWED.contains(&k.as_str())), "{found:?}");

    // a plan on cards this computer does not have is not one of this computer
    let mut elsewhere = plan.clone();
    elsewhere.gpus_used = vec![crate::hardware::fixture::nvidia(7, "A card of another computer", 8192, (8, 6), (12, 6))];
    assert!(describer(&w, &hw, &machine).reply(&elsewhere, &timings, None, "2026-12-05").unwrap().is_none());
}

#[test]
fn a_reply_that_read_or_wrote_too_little_says_nothing() {
    let timings = |read: u64, write: u64| Timings::of(&json!({ "prompt_n": read, "prompt_per_second": 900.0, "predicted_n": write, "predicted_per_second": 50.0 }));
    assert!(timings(128, 16).is_some());
    assert!(timings(127, 200).is_none() && timings(2000, 15).is_none());
    assert!(Timings::of(&json!({ "prompt_n": 2000, "predicted_n": 200 })).is_none(), "without the speeds the engine gives");
    assert!(Timings::of(&json!({ "prompt_n": 2000, "prompt_per_second": 0.0, "predicted_n": 200, "predicted_per_second": 50.0 })).is_none());
    assert!(Timings::of(&json!(null)).is_none());
}

#[test]
fn a_combination_is_one_key_whatever_the_day_the_app_or_the_numbers_of_a_reply() {
    let w = world(false);
    let (_, hw, machine) = computer();
    let plan = cpu_plan(&w, &hw, "3.5-2b");
    let a = |t: &Timings| describer(&w, &hw, &machine).reply(&plan, t, None, "2026-12-05").unwrap().unwrap();
    let first = Timings::of(&json!({ "prompt_n": 2310, "prompt_per_second": 1190.0, "predicted_n": 212, "predicted_per_second": 85.0 })).unwrap();
    let second = Timings::of(&json!({ "prompt_n": 900, "prompt_per_second": 800.0, "predicted_n": 40, "predicted_per_second": 60.0 })).unwrap();
    assert_eq!(a(&first).key(), a(&second).key(), "a reply is a sample of its combination");
    let mut later = a(&first);
    later.date = "2027-01-01".into();
    later.app = "0.9.0".into();
    later.ram.raw_bandwidth_gib_s = Some(50.0);
    assert_eq!(a(&first).key(), later.key());
    let mut other = a(&first);
    other.context += 1;
    assert_ne!(a(&first).key(), other.key(), "another context is another combination");
    let mut other = a(&first);
    other.place.threads = Some(4);
    assert_ne!(a(&first).key(), other.key());

    // a row of the measure is its numbers: measured again with other numbers it is sent again
    let mut file = File::default();
    file.put(measured(&plan, &hw, "3.5-2b"));
    let row = describer(&w, &hw, &machine).rows(&file).unwrap().remove(0);
    let mut again = row.clone();
    again.speed.write.tok_s += 1.0;
    assert_ne!(row.key(), again.key());
    assert_ne!(row.key(), a(&first).key(), "a measure and a conversation are not the same sample");
    assert_eq!(row.key().len(), 32);
}

#[test]
fn the_choice_is_off_until_the_file_says_so_and_what_is_not_a_choice_is_refused() {
    let w = world(false);
    assert!(!choices::read(&w.paths).unwrap().computer.measure_send);
    choices::set_measure_send(&w.paths, true).unwrap();
    assert!(choices::read(&w.paths).unwrap().computer.measure_send);
    choices::set_measure_send(&w.paths, false).unwrap();
    assert!(!choices::read(&w.paths).unwrap().computer.measure_send);

    let file = w.paths.data.join(choices::FILE);
    std::fs::write(&file, r#"{ "computer": { "small_models": "one" } }"#).unwrap();
    assert!(!choices::read(&w.paths).unwrap().computer.measure_send, "a field that is not there is off");
    let broken = r#"{ "computer": { "measure_send": "yes" } }"#;
    std::fs::write(&file, broken).unwrap();
    let e = choices::read(&w.paths).expect_err("a text is not a choice");
    assert!(mango_common::user_phrase(&e).len() > 20);
    assert!(choices::set_measure_send(&w.paths, true).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), broken, "the file was not touched");
}

#[test]
fn the_file_of_what_was_sent_is_written_whole_and_read_back_and_a_read_does_not_write() {
    let w = world(false);
    let (_, hw, machine) = computer();
    let plan = cpu_plan(&w, &hw, "3.5-2b");
    let mut file = File::default();
    file.put(measured(&plan, &hw, "3.5-2b"));
    let item = describer(&w, &hw, &machine).rows(&file).unwrap().remove(0);

    let store = SendStore::open(&w.paths).unwrap();
    assert!(store.snapshot().sent.is_empty() && !w.paths.data.join(measure_send_file::FILE).exists());
    let kept = store
        .update(|f| {
            f.sent.push("aaaa".into());
            f.pending.push(Pending { key: item.key(), item: item.clone() });
            f.last = Some("2026-12-05T10:00:00+01:00".into());
        })
        .unwrap();
    let again = SendStore::open(&w.paths).unwrap().snapshot();
    assert_eq!(*again, *kept);
    assert!(again.knows("aaaa") && again.knows(&item.key()) && !again.knows("bbbb"));
    assert_eq!(again.version, measure_send_file::VERSION);
}

#[test]
fn a_broken_file_and_a_file_of_a_newer_version_are_not_overwritten() {
    let w = world(false);
    std::fs::create_dir_all(&w.paths.data).unwrap();
    let file = w.paths.data.join(measure_send_file::FILE);
    for text in ["{ not json", r#"{ "version": 99, "sent": [], "pending": [], "something": "new" }"#, r#"{ "version": 1, "sent": "no" }"#] {
        std::fs::write(&file, text).unwrap();
        let e = SendStore::open(&w.paths).err().expect("the file is refused");
        assert!(mango_common::user_phrase(&e).len() > 20, "{e:#}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "the file was not touched");
    }
}

#[test]
fn only_a_quantization_passes_as_one() {
    for good in ["Q4_K_M", "IQ3_XXS", "UD-Q5_K_XL", "Q8_0", "BF16", "IQ4_XS", "Q2_K"] {
        assert_eq!(crate::measure_send::quantization(good).as_deref(), Some(good), "{good}");
    }
    for bad in ["Q4_secret", "Q4_MarioRossi", "Q4_SECRET", "Q4_K_M_X_Y", "Q12_K", "q4_k_m", "Q4 K M", "Q4_K-M"] {
        assert_eq!(crate::measure_send::quantization(bad), None, "{bad}");
    }
}

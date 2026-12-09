use super::*;
use crate::hardware::fixture::*;
use crate::fixtures::Fake;
use crate::general::CHECKPOINTS_PER_SLOT;
use crate::split::fixture::*;
use crate::choices::{Choices, Scope};
use mango_common::Build;
use std::collections::BTreeMap;

/// The command line of a measured, working run of the engine on the three cards, with neutral paths (`C:\Test\...`): in the
/// app the engine, models, template change, and so do the slots, which live in `paths.data`.
const PS_COMMAND_LINE: &str = r#""C:\Test\dist\engine\toq\llama-server.exe" -m C:\Test\models\Qwen3.8-27B-TOQ-v1.gguf -c 122880 --jinja --host 127.0.0.1 --port 8080 --slot-save-path C:\Test\dist\runtime\slots -np 1 --no-warmup --metrics --cache-ram 1024 -ngl 999 -fa 1 -wgt 1 -sm layer -ctk q8_0 -ctv q8_0 --chat-template-file C:\Test\dist\chat-templates\qwen3.8-mango.jinja -ub 512"#;

fn make_plan(t: &Fake, hw: &Hardware) -> Result<EnginePlan> {
    let f = t.save();
    build_plan(&t.paths, &f, None, 8080, hw, &[], |_, _, _| Ok(qwen38_27b()))
}

fn env_of(p: &EnginePlan) -> BTreeMap<&str, &str> {
    p.spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

/// The command line the app builds is that one, argument by argument.
#[test]
fn command_line_identical_to_the_measured_run() {
    // Both with the explicit override and with the automatic split.
    for without_env in [false, true] {
        let t = if without_env { Fake::new().without_gpu_env() } else { Fake::new() };
        let paths = &t.paths;
        let expected = PS_COMMAND_LINE
            .replace(r"C:\Test\dist\runtime\slots", &paths.data.join("slots").display().to_string())
            .replace(r"C:\Test\dist\engine", &paths.engines.display().to_string())
            .replace(r"C:\Test\models", &paths.models.display().to_string())
            .replace(r"C:\Test\dist\chat-templates", &paths.dist.join("chat-templates").display().to_string())
            // the app keeps each model's on-disk memory, instead of that run's RAM cache
            .replace(
                "--cache-ram 1024",
                &format!("--cache-disk {} --cache-disk-mib 6144 --cache-disk-hours 24", paths.data.join("memory").join("toq").display()),
            )
            .replace('"', "");
        let expected: Vec<&str> = expected.split_whitespace().collect();
        let plan = make_plan(&t, &three_gpus()).unwrap();
        assert_eq!(plan.spec.exe.display().to_string(), expected[0]);
        assert_eq!(plan.spec.args, expected[1..], "without_env={without_env}");
        assert_eq!(plan.ctx, 122_880);
        assert_eq!(plan.gguf, t.paths.models.join("Qwen3.8-27B-TOQ-v1.gguf"));
    }
}

/// The engines (forks included) read their command line in the ANSI code page: with a user name with accents the
/// paths go as their short ASCII names, which open the same files.
#[test]
fn paths_with_accents_go_to_the_engine_as_ascii() {
    let t = Fake::with_accents();
    let plan = make_plan(&t, &three_gpus()).unwrap();
    let a = &plan.spec.args;
    assert!(a.iter().all(|x| x.is_ascii()), "{a:?}");
    for flag in ["-m", "--slot-save-path", "--chat-template-file", "--cache-disk"] {
        let i = a.iter().position(|x| x == flag).unwrap_or_else(|| panic!("{flag} is missing: {a:?}"));
        assert!(std::path::Path::new(&a[i + 1]).exists(), "{flag} {}", a[i + 1]);
    }
    let model = std::fs::canonicalize(&a[a.iter().position(|x| x == "-m").unwrap() + 1]).unwrap();
    assert_eq!(model, std::fs::canonicalize(&plan.gguf).unwrap());
}

/// A start that is not a conversation (the computer's measure, the bench) keeps nothing of the user's conversations: no
/// on-disk memory, no restore, no save; the rest of the arguments stays as the plan made it.
#[test]
fn a_start_that_is_not_a_conversation_leaves_the_users_memory_alone() {
    let mut plan = make_plan(&Fake::new(), &three_gpus()).unwrap();
    let before = plan.spec.args.clone();
    plan.not_a_conversation();
    let a = &plan.spec.args;
    assert!(!a.iter().any(|x| x.starts_with("--cache-disk") || x == "--slot-save-path"), "{a:?}");
    assert!(plan.spec.startup_post.is_none() && plan.spec.shutdown_post.is_none() && plan.slots.is_none());
    let kept: Vec<&String> = before.iter().filter(|x| a.contains(x)).collect();
    assert_eq!(kept.len(), a.len(), "nothing else changed: {a:?}");
    assert!(a.windows(2).any(|w| w[0] == "-m"), "{a:?}");
}

/// Every profile engine has on-disk memory, in its own folder, and saves the conversation before stopping: with the
/// automatic split (TOQ), with the measured `-ts` (the prism models) and with MTP.
#[test]
fn disk_memory_for_every_model() {
    let mut prism = Fake::new().without_gpu_env();
    prism.profile.as_object_mut().unwrap().remove("split");
    prism.profile["ts"] = "16,16,10".into();
    let mut mtp = Fake::new();
    mtp.profile["mtp"] = 2.into();
    for t in [Fake::new(), prism, mtp] {
        let plan = make_plan(&t, &three_gpus()).unwrap();
        let a = &plan.spec.args;
        let dir = t.paths.data.join("memory").join("toq").display().to_string();
        assert!(a.windows(2).any(|w| w == ["--cache-disk", dir.as_str()]), "{a:?}");
        assert!(a.windows(2).any(|w| w == ["--cache-disk-mib", "6144"]), "{a:?}");
        assert!(a.windows(2).any(|w| w == ["--cache-disk-hours", "24"]), "{a:?}");
        assert!(!a.iter().any(|x| x == "--cache-ram"), "{a:?}");
        assert_eq!(
            plan.spec.shutdown_post,
            Some(mango_common::PostCall { url: "http://127.0.0.1:8080/slots/0?action=persist".into(), body: String::new(), timeout_s: 60 })
        );
        assert_eq!(plan.spec.startup_post, None, "the on-disk memory restores itself");
        assert!(t.paths.data.join("memory").join("toq").is_dir());
    }
}

/// A profile on official llama.cpp, which has no on-disk memory: the manager keeps the slot files, as for the general
/// plan, and the engine gets no option it doesn't know.
#[test]
fn profile_on_official_engine_has_no_disk_memory() {
    let mut t = Fake::new().without_gpu_env();
    t.llamacpp_installed();
    t.profile["engine"] = "llamacpp".into();
    t.profile.as_object_mut().unwrap().remove("split");
    t.profile["ts"] = "16,16,10".into();
    let plan = make_plan(&t, &three_gpus()).unwrap();
    let a = &plan.spec.args;
    assert!(!a.iter().any(|x| x.starts_with("--cache-disk")), "{a:?}");
    assert!(plan.spec.exe.starts_with(t.paths.engines.join("llamacpp")), "{:?}", plan.spec.exe);
    assert_eq!(plan.spec.shutdown_post, None);
    assert!(plan.slots.is_some());
}

/// End to end: without the GPUs' env in the profile the automatic plan rebuilds the
/// same environment as the override.
#[test]
fn automatic_environment_equals_the_explicit_one() {
    let explicit = make_plan(&Fake::new(), &three_gpus()).unwrap();
    let auto = make_plan(&Fake::new().without_gpu_env(), &three_gpus()).unwrap();
    assert_eq!(env_of(&auto), env_of(&explicit));
    let e = env_of(&auto);
    assert_eq!(e["CUDA_DEVICE_ORDER"], "PCI_BUS_ID");
    assert_eq!(e["GGML_CUDA_GRAPHS_ANY_ARCH"], "1");
    assert_eq!(e["CUDA_VISIBLE_DEVICES"], "0,2");
    assert_eq!(e["LLAMA_LAYER_DEVICES"], MAP_A);
    assert_eq!(e["GGML_CUDA_GRAPHS_PRE_AMPERE"], "1");
    assert_eq!(auto.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(), [0, 2]);
    assert_eq!(auto.spec.health_url.as_deref(), Some("http://127.0.0.1:8080/health"));
    assert_eq!(auto.spec.name, "engine");
    assert!(!auto.images);
}

#[test]
fn the_explicit_override_wins_over_the_automatic_one() {
    let mut t = Fake::new();
    t.profile["env"]["CUDA_VISIBLE_DEVICES"] = "0,1".into();
    let f = t.save();
    // Reading the GGUF must not even be needed in manual mode.
    let p = build_plan(&t.paths, &f, None, 8080, &three_gpus(), &[], |_, _, _| panic!("GGUF read")).unwrap();
    assert_eq!(env_of(&p)["CUDA_VISIBLE_DEVICES"], "0,1");
    assert_eq!(p.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(p.ctx, 122_880);
}

#[test]
fn plan_with_a_24gb_card_without_a_map() {
    let mut t = Fake::new().without_gpu_env();
    t.profile["hardware"]["gpus"] = serde_json::json!(["NVIDIA GeForce RTX 4090"]);
    t.profile["ctx"] = 131_072.into();
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4090", 24_564, (8, 9), (12, 6))], 65_536);
    let p = make_plan(&t, &hw).unwrap();
    let e = env_of(&p);
    assert_eq!(e["CUDA_VISIBLE_DEVICES"], "0");
    assert!(!e.contains_key("LLAMA_LAYER_DEVICES"));
    assert_eq!(p.ctx, 131_072);
    assert_eq!(p.spec.args[3], "131072");
}

/// A profile's engine has the fork's on-disk memory, made for one conversation at a time: it keeps its one slot.
#[test]
fn a_profile_engine_takes_one_conversation_at_a_time() {
    let t = Fake::new();
    let p = make_plan(&t, &three_gpus()).unwrap();
    assert!(has(&p.spec.args, ["-np", "1"]) && !p.spec.args.iter().any(|a| a == "--kv-unified" || a == "--no-cache-idle-slots"), "{:?}", p.spec.args);
    assert!(p.slots.is_none());
}

#[test]
fn readable_error_if_the_cards_are_not_enough() {
    let mut t = Fake::new().without_gpu_env();
    t.profile["hardware"]["gpus"] = serde_json::json!(["NVIDIA GeForce RTX 3060 Ti"]);
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6), (12, 6))], 65_536);
    let e = make_plan(&t, &hw).unwrap_err().to_string();
    assert!(e.contains(&tr!("non basta", "is not enough")), "{e}");
}

#[test]
fn errors_for_missing_files() {
    let t = Fake::new();
    for (rel, expected) in [
        ("models/Qwen3.8-27B-TOQ-v1.gguf", tr!("non è sul disco", "is not on disk")),
        ("engines/toq/llama-server.exe", tr!("Manca il motore", "The engine that runs the model is missing")),
        ("dist/chat-templates/qwen3.8-mango.jinja", tr!("Manca un file", "A Mango Code file is missing")),
    ] {
        let p = t._dir.path().join(rel);
        let bytes = std::fs::read(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        let e = make_plan(&t, &three_gpus()).unwrap_err();
        assert_eq!(e.is::<NotHere>(), rel.starts_with("models/"), "a file of the model is a model that is not here, a file of Mango Code's is not: {rel}");
        let e = e.to_string();
        let name = std::path::Path::new(rel).file_name().unwrap().to_str().unwrap();
        // The missing engine says it with the name of the folder where it looks for it.
        let name = if name == "llama-server.exe" { "toq" } else { name };
        assert!(e.contains(&expected) && e.contains(&tr!("dettaglio tecnico", "technical detail")) && e.contains(name), "{e}");
        std::fs::write(&p, bytes).unwrap();
    }
}

#[test]
fn unknown_model() {
    let t = Fake::new();
    let f = t.save();
    let e = build_plan(&t.paths, &f, Some("xyz"), 8080, &three_gpus(), &[], |_, _, _| unreachable!()).unwrap_err();
    assert!(e.is::<NotHere>(), "{e}");
    let e = e.to_string();
    assert!(e.contains("xyz") && e.contains("toq"), "{e}");
}

#[test]
fn mmproj_turns_on_images() {
    let mut t = Fake::new();
    std::fs::write(t.paths.models.join("mm.gguf"), b"").unwrap();
    t.toq()["mmproj"] = "mm.gguf".into();
    let p = make_plan(&t, &three_gpus()).unwrap();
    assert!(p.images);
    let i = p.spec.args.iter().position(|a| a == "--mmproj").unwrap();
    assert!(p.spec.args[i + 1].ends_with("mm.gguf"));
}

/// A profile without `split` (the prism and mainline models, tuned with their `-ts`) uses all the cards as they are:
/// no layer map, no GGUF reading.
#[test]
fn without_a_split_all_the_cards_and_its_ts() {
    let mut t = Fake::new().without_gpu_env();
    t.profile.as_object_mut().unwrap().remove("split");
    t.profile["ts"] = "16,16,10".into();
    let f = t.save();
    let p = build_plan(&t.paths, &f, None, 8080, &three_gpus(), &[], |_, _, _| panic!("GGUF read")).unwrap();
    let e = env_of(&p);
    assert!(!e.contains_key("CUDA_VISIBLE_DEVICES") && !e.contains_key("LLAMA_LAYER_DEVICES"), "{e:?}");
    assert_eq!(p.gpus_used.len(), 3);
    assert!(p.spec.args.windows(2).any(|w| w == ["-ts", "16,16,10"]), "{:?}", p.spec.args);
}

/// Released cards: a model that doesn't use them starts as before, one that does doesn't.
#[test]
fn excluded_cards() {
    let t = Fake::new(); // toq by hand on 0 and 2
    let f = t.save();
    let hw = three_gpus();
    let p = build_plan(&t.paths, &f, None, 8080, &hw, &[1], |_, _, _| unreachable!()).unwrap();
    assert_eq!(p.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(), [0, 2]);
    let e = build_plan(&t.paths, &f, None, 8080, &hw, &[2], |_, _, _| unreachable!()).unwrap_err().to_string();
    assert!(e.contains(&tr!("liberata", "released")) && e.contains(&tr!("scheda 2", "card 2")), "{e}");
    // With the automatic split, room is looked for on the remaining cards.
    let t = Fake::new().without_gpu_env();
    let f = t.save();
    match build_plan(&t.paths, &f, None, 8080, &hw, &[2], |_, _, _| Ok(qwen38_27b())) {
        Ok(p) => assert!(p.gpus_used.iter().all(|g| g.index != 2)),
        Err(e) => assert!(e.to_string().contains(&tr!("non basta", "is not enough")), "{e}"),
    }
}

#[test]
fn catalog_of_local_models() {
    let mut t = Fake::new();
    t.llamacpp_installed();
    t.catalog = serde_json::json!({ "ctx": 131072, "default": "a", "order": ["b", "a"], "models": {
        "a": { "label": "A", "gguf": "Qwen3.8-27B-TOQ-v1.gguf", "requires_engine": "toq", "ctx": 262144 },
        "b": { "label": "B", "gguf": "b.gguf", "mmproj": "b-mm.gguf", "ctx": 81920,
               "files": [ { "path": "b.gguf", "size": 2_000_000_000u64 } ], "memory": { "kv_kib_token": 32, "state_mib": 50 } },
        "c": { "label": "C", "cloud": { "provider": "openrouter" } } } });
    t.profile["model"] = "a".into();
    t.save();
    let (entries, default) = catalog_on_three_gpus(&t);
    assert_eq!(default, "a");
    assert_eq!(entries.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(), ["b", "a"], "the order is the catalog's, not alphabetical");
    assert!(entries.iter().all(|v| v.origin == Origin::Recommended));
    assert_eq!(entries[1].missing, None);
    assert_eq!(entries[1].ctx, 122_880, "with the profile the profile's context holds");
    assert!(entries[0].images);
    assert!(entries[0].missing.as_deref().unwrap().contains("b.gguf"), "{:?}", entries[0].missing);
    assert_eq!(entries[0].ctx, 81_920, "without a profile, the general plan: the model's target if it fits");
}

/// When the app opens it loads the user's default if it is on disk, otherwise the first model on disk in the catalog's
/// order; with no model on disk there is nothing to load.
#[test]
fn the_model_loaded_at_startup_is_the_users_default_or_the_first_on_disk() {
    let t = with_user_models(serde_json::json!({}));
    t.save();
    let startup = || catalog::startup_model(&t.paths, &catalog_on_three_gpus(&t).0).unwrap();
    assert_eq!(startup(), None, "no weights on disk");
    std::fs::write(t.paths.models.join("a.gguf"), b"").unwrap();
    assert_eq!(startup().as_deref(), Some("a"), "the only one on disk, though second in the order");
    std::fs::write(t.paths.models.join("b.gguf"), b"").unwrap();
    assert_eq!(startup().as_deref(), Some("b"), "the first in the catalog's order");
    choices::set_default(&t.paths, Some("a")).unwrap();
    assert_eq!(startup().as_deref(), Some("a"), "the user's default");
    std::fs::remove_file(t.paths.models.join("a.gguf")).unwrap();
    assert_eq!(startup().as_deref(), Some("b"), "a default that is no longer on disk gives way to the first that is");
}

/// The interface calls «default» the model the user chose, wherever it can run now; the model the app loads when that one
/// cannot start is not the user's default, and it changes as engines arrive.
#[test]
fn the_default_the_interface_shows_is_the_users_choice_not_the_model_that_stands_in() {
    let t = with_user_models(serde_json::json!({}));
    t.save();
    let shown = || {
        let entries = catalog_on_three_gpus(&t).0;
        catalog::shown_default(&t.paths, &entries, catalog::startup_model(&t.paths, &entries).unwrap()).unwrap()
    };
    assert_eq!(shown(), None, "nothing on disk, nothing chosen");
    std::fs::write(t.paths.models.join("b.gguf"), b"").unwrap();
    assert_eq!(shown().as_deref(), Some("b"), "no choice: the model the app loads");
    choices::set_default(&t.paths, Some("a")).unwrap();
    assert_eq!(shown().as_deref(), Some("a"), "the choice stays shown while its files are not there, and the app loads another");
    std::fs::write(t.paths.models.join("a.gguf"), b"").unwrap();
    assert_eq!(shown().as_deref(), Some("a"));
}

/// What a download needs to know about a model: its engine here, its files for that engine, whether they are on disk
/// and whether it fits.
#[test]
fn what_downloading_a_model_means_on_this_computer() {
    let t = with_user_models(serde_json::json!({}));
    t.save();
    let d = catalog::download_of(&t.paths, "a", &three_gpus()).unwrap();
    assert_eq!((d.label.as_str(), d.engine.as_str(), d.bytes, d.weights), ("A", "llamacpp", 2_000_000_000, false));
    assert_eq!(d.fits, Ok(()));
    std::fs::write(t.paths.models.join("a.gguf"), b"").unwrap();
    assert!(catalog::download_of(&t.paths, "a", &three_gpus()).unwrap().weights);
    // a cloud model and one that is not in the catalog are not downloaded
    let e = catalog::download_of(&t.paths, "c", &three_gpus()).unwrap_err().to_string();
    assert!(e.contains(&tr!("non si scarica", "is not downloaded")), "{e}");
    assert!(catalog::download_of(&t.paths, "ghost", &three_gpus()).is_err());
    // on a computer with too little memory the reason is told, and the engine is still named
    let small = catalog::download_of(&t.paths, "a", &pc(vec![], 1024)).unwrap();
    assert!(small.fits.is_err(), "{small:?}");
}

/// A model that makes images is in the catalog to be downloaded, with the image engine and all its files; it is not
/// among the models of a conversation, it does not start as one that writes, and the order cannot name it.
#[test]
fn a_model_that_makes_images_is_downloaded_and_never_listed() {
    let mut t = with_user_models(serde_json::json!({}));
    t.catalog["models"]["img"] = serde_json::json!({ "label": "Img",
        "image": { "diffusion": "i/d.gguf", "encoder": "e/e.gguf", "vae": "i/v.safetensors", "steps": 8, "cfg_scale": 1.0 },
        "files": [ { "path": "i/d.gguf", "size": 30 }, { "path": "e/e.gguf", "size": 20 }, { "path": "i/v.safetensors", "size": 10 } ] });
    let f = t.save();
    assert_eq!(catalog_on_three_gpus(&t).0.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(), ["b", "a"]);

    let d = catalog::download_of(&t.paths, "img", &three_gpus()).unwrap();
    assert_eq!((d.label.as_str(), d.engine.as_str(), d.build, d.bytes, d.weights), ("Img", "sd", mango_common::Build::Cuda12, 60, false));
    assert_eq!(d.fits, Ok(()));
    assert_eq!(engine_label(&d.engine, d.build), tr!("stable-diffusion.cpp per le schede video", "stable-diffusion.cpp for the graphics cards"));
    // the image engine has no CUDA 13 build: a PC that would get it for llama.cpp gets CUDA 12
    let new_driver = pc(vec![nvidia(0, "NVIDIA GeForce RTX 5060", 8192, (12, 0), (13, 5))], 16_384);
    assert_eq!(choose_build(&new_driver), mango_common::Build::Cuda13);
    assert_eq!(catalog::download_of(&t.paths, "img", &new_driver).unwrap().build, mango_common::Build::Cuda12);
    assert_eq!(catalog::download_of(&t.paths, "img", &pc(vec![], 16_384)).unwrap().build, mango_common::Build::Cpu);

    // on disk only when its three files are
    for (i, file) in ["i/d.gguf", "e/e.gguf", "i/v.safetensors"].into_iter().enumerate() {
        assert!(!catalog::download_of(&t.paths, "img", &three_gpus()).unwrap().weights, "{i} files of three");
        let path = t.paths.models.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }
    assert!(catalog::download_of(&t.paths, "img", &three_gpus()).unwrap().weights);

    let e = build_plan(&t.paths, &f, Some("img"), 8080, &three_gpus(), &[], |_, _, _| Ok(qwen38_27b())).unwrap_err().to_string();
    assert!(e.contains(&tr!("fa immagini", "makes images")), "{e}");

    t.catalog["order"] = serde_json::json!(["b", "a", "img"]);
    std::fs::write(t.paths.dist.join("mango-models.json"), t.catalog.to_string()).unwrap();
    let e = format!("{:#}", catalog::download_of(&t.paths, "img", &three_gpus()).unwrap_err());
    assert!(e.contains("the order names «img»"), "{e}");
}

/// The plan of a model that makes images: the image engine's program with the model's three files and the weights kept
/// in RAM, on one NVIDIA card (one with tensor cores first, then the one with more memory), or on the processor. Without
/// the engine, or without a file of the model, it says which is missing.
#[test]
fn the_plan_of_a_model_that_makes_images() {
    let mut t = with_user_models(serde_json::json!({}));
    t.catalog["models"]["img"] = serde_json::json!({ "label": "Img",
        "image": { "diffusion": "i/d.gguf", "encoder": "e/e.gguf", "vae": "i/v.safetensors", "steps": 8, "cfg_scale": 1.0 },
        "files": [ { "path": "i/d.gguf", "size": 30 }, { "path": "e/e.gguf", "size": 20 }, { "path": "i/v.safetensors", "size": 10 } ] });
    t.save();
    let plan = |hw: &Hardware| image::image_plan_for(&t.paths, "img", 8090, hw);
    let listed = || image::image_models(&t.paths, &three_gpus()).unwrap();
    assert_eq!(listed(), ImageCatalog { models: vec![ImageEntry { key: "img".into(), label: "Img".into(), license: None, bytes: 60, ready: false }], default: None });

    let e = format!("{:#}", plan(&three_gpus()).unwrap_err());
    assert!(e.contains(&tr!("Il motore delle immagini non è ancora su questo computer.", "The image engine is not on this computer yet.")) && e.contains("cuda-12"), "{e}");
    std::fs::write(t.paths.dist.join("mango-engines.json"), r#"{ "llamacpp": { "version": "b12986", "build": {} }, "sd": { "version": "v1", "exe": "sd-server.exe", "build": {} } }"#).unwrap();
    for build in ["cpu", "cuda-12"] {
        let d = t.paths.engines.join("sd").join(format!("v1-{build}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("sd-server.exe"), b"").unwrap();
    }
    let e = format!("{:#}", plan(&three_gpus()).unwrap_err());
    assert!(e.contains(&tr!("Il modello «Img» non è ancora su questo computer.", "The model «Img» is not on this computer yet.")) && e.contains("d.gguf"), "{e}");
    for file in ["i/d.gguf", "e/e.gguf", "i/v.safetensors"] {
        let path = t.paths.models.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }

    assert!(listed().models[0].ready, "the engine and the three files are there");

    let p = plan(&three_gpus()).unwrap();
    let engine = t.paths.engines.join("sd").join("v1-cuda-12");
    assert_eq!((p.key.as_str(), p.label.as_str(), p.steps, p.cfg_scale, p.url.as_str()), ("img", "Img", 8, 1.0, "http://127.0.0.1:8090"));
    assert_eq!((p.spec.exe.clone(), p.spec.cwd.clone()), (engine.join("sd-server.exe"), Some(engine)));
    assert_eq!(p.spec.health_url.as_deref(), Some("http://127.0.0.1:8090/sdcpp/v1/models/status"));
    let models = |rel: &str| t.paths.models.join(rel).display().to_string();
    let expected = ["--diffusion-model", &models("i/d.gguf"), "--llm", &models("e/e.gguf"), "--vae", &models("i/v.safetensors"), "--offload-to-cpu", "--listen-ip", "127.0.0.1", "--listen-port", "8090"];
    assert_eq!(p.spec.args, expected);
    assert_eq!(p.gpus.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["NVIDIA GeForce RTX 3060 Ti"], "the one with tensor cores");
    let visible = |p: &ImagePlan| p.spec.env.iter().find(|(k, _)| k == "CUDA_VISIBLE_DEVICES").map(|(_, v)| v.clone());
    assert_eq!(visible(&p).as_deref(), Some("0"));
    assert!(p.spec.env.contains(&("CUDA_DEVICE_ORDER".to_string(), "PCI_BUS_ID".to_string())));

    // without a card with tensor cores, the one with more memory
    let two = pc(three_gpus().gpus.into_iter().filter(|g| g.index != 0).collect(), 65_536);
    let p = plan(&two).unwrap();
    assert_eq!((p.gpus.iter().map(|g| g.index).collect::<Vec<_>>(), visible(&p).as_deref()), (vec![1], Some("1")));

    let p = plan(&pc(vec![], 16_384)).unwrap();
    assert!(p.gpus.is_empty() && p.spec.env.is_empty());
    assert_eq!(p.spec.exe, t.paths.engines.join("sd").join("v1-cpu").join("sd-server.exe"));

    let e = image::image_plan_for(&t.paths, "a", 8090, &three_gpus()).unwrap_err().to_string();
    assert!(e.contains(&tr!("non fa immagini", "does not make images")), "{e}");

    // The integrated graphics turned on asks for the engine's Vulkan build: it is fetched as the models' engine is.
    let mut igpu = pc(vec![integrated(0, "AMD Radeon(TM) Graphics", 512, 7_700)], 15_700);
    assert!(!engine_updates(&t.paths, &igpu).unwrap().iter().any(|u| u.model == "img"), "off, the processor's build is there");
    igpu.integrated = true;
    let updates = engine_updates(&t.paths, &igpu).unwrap();
    assert!(updates.iter().any(|u| u.model == "img" && !u.version), "{:?}", updates.iter().map(|u| &u.model).collect::<Vec<_>>());

    // A card the user left out does not draw: the next one does, and with every card left out the processor does.
    choices::set_gpu_used(&t.paths, &three_gpus(), "NVIDIA GeForce RTX 3060 Ti", false).unwrap();
    let p = plan(&three_gpus()).unwrap();
    assert_eq!((p.gpus.iter().map(|g| g.index).collect::<Vec<_>>(), visible(&p).as_deref()), (vec![1], Some("1")));
    assert_eq!(image::image_views(&t.paths, &three_gpus()).unwrap().models[0].place.gpus, ["NVIDIA GeForce GTX 1080"]);
    for name in ["NVIDIA GeForce GTX 1080", "NVIDIA GeForce GTX 1660 SUPER"] {
        choices::set_gpu_used(&t.paths, &three_gpus(), name, false).unwrap();
    }
    let p = plan(&three_gpus()).unwrap();
    assert!(p.gpus.is_empty() && p.spec.env.is_empty(), "{:?}", p.spec.env);
    assert_eq!(p.spec.exe, t.paths.engines.join("sd").join("v1-cpu").join("sd-server.exe"));
    assert_eq!(image::image_views(&t.paths, &three_gpus()).unwrap().models[0].place.placement, Placement::Cpu);

    // the default is a model that makes images, or the list is damaged
    t.catalog["image_default"] = "a".into();
    std::fs::write(t.paths.dist.join("mango-models.json"), t.catalog.to_string()).unwrap();
    let e = format!("{:#}", image::image_models(&t.paths, &three_gpus()).unwrap_err());
    assert!(e.contains("the default image model «a»"), "{e}");
}

/// The settings list the models that make images with the line under the name, the license, whether they are on the disk,
/// what a download brings and where they draw. The default is the user's choice while it is a model that makes images,
/// the catalog's otherwise; the order does not follow it.
#[test]
fn the_settings_list_the_models_that_make_images() {
    let mut t = with_user_models(serde_json::json!({}));
    let files = serde_json::json!([ { "path": "i/d.gguf", "size": 30 }, { "path": "e/e.gguf", "size": 20 }, { "path": "i/v.safetensors", "size": 10 } ]);
    let image = serde_json::json!({ "diffusion": "i/d.gguf", "encoder": "e/e.gguf", "vae": "i/v.safetensors", "steps": 8, "cfg_scale": 1.0 });
    t.catalog["models"]["img"] = serde_json::json!({ "label": "Img", "license": "MIT", "about": { "it": "Una riga.", "en": "A line." }, "image": image, "files": files });
    t.catalog["models"]["other"] = serde_json::json!({ "label": "Other", "image": image, "files": files });
    t.catalog["image_default"] = "img".into();
    t.save();
    std::fs::write(t.paths.dist.join("mango-engines.json"), r#"{ "llamacpp": { "version": "b12986", "build": {} }, "sd": { "version": "v1", "exe": "sd-server.exe", "build": {} } }"#).unwrap();
    let listed = |hw: &Hardware| image::image_views(&t.paths, hw).unwrap();

    let views = listed(&three_gpus());
    assert_eq!(views.models.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), ["img", "other"], "the catalog's default first");
    let img = &views.models[0];
    assert_eq!((img.label.as_str(), img.license.as_deref(), img.present, img.bytes), ("Img", Some("MIT"), false, 60));
    assert_eq!(img.about, tr!("Una riga.", "A line."));
    assert_eq!((views.models[1].license.clone(), views.models[1].about.as_str()), (None, ""));
    assert_eq!((img.place.placement, img.place.gpus.clone()), (Placement::Gpu, vec!["NVIDIA GeForce RTX 3060 Ti".to_string()]), "the card its plan would use");
    assert_eq!(listed(&pc(vec![], 16_384)).models[0].place, image::Draws { placement: Placement::Cpu, gpus: vec![] });

    // on the disk only with the engine and the three files
    for file in ["i/d.gguf", "e/e.gguf", "i/v.safetensors"] {
        let path = t.paths.models.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }
    assert!(!listed(&three_gpus()).models[0].present, "the engine is missing");
    let engine = t.paths.engines.join("sd").join("v1-cuda-12");
    std::fs::create_dir_all(&engine).unwrap();
    std::fs::write(engine.join("sd-server.exe"), b"").unwrap();
    let views = listed(&three_gpus());
    assert_eq!(views.models.iter().map(|m| (m.present, m.bytes)).collect::<Vec<_>>(), [(true, 60), (true, 60)]);
    assert_eq!(views.models[0].present, image::image_models(&t.paths, &three_gpus()).unwrap().models[0].ready);

    // the user's choice, kept in choices.json; the list's order stays
    assert_eq!(views.default.as_deref(), Some("img"));
    choices::set_image_default(&t.paths, Some("other")).unwrap();
    let views = listed(&three_gpus());
    assert_eq!((views.default.as_deref(), views.models[0].key.as_str()), (Some("other"), "img"));
    assert_eq!(image::image_models(&t.paths, &three_gpus()).unwrap().default.as_deref(), Some("other"), "a picture asked without a model uses it");
    let e = choices::set_image_default(&t.paths, Some("a")).unwrap_err().to_string();
    assert!(e.contains(&tr!("non è un modello che fa immagini", "is not a model that makes images")), "{e}");
    assert_eq!(choices::read(&t.paths).unwrap().image_default.as_deref(), Some("other"), "a refused choice changes nothing");
    assert_eq!(choices::read(&t.paths).unwrap().default, None, "the default model that writes is another choice");
    choices::set_image_default(&t.paths, None).unwrap();
    assert_eq!(listed(&three_gpus()).default.as_deref(), Some("img"));

    // a choice for a model the catalog no longer has makes the catalog's default stand
    choices::set_image_default(&t.paths, Some("other")).unwrap();
    t.catalog["models"].as_object_mut().unwrap().remove("other");
    t.save();
    assert_eq!(listed(&three_gpus()).default.as_deref(), Some("img"));

    // a choices file that cannot be read does not take the lists down: the catalog's default stands
    std::fs::write(t.paths.data.join(choices::FILE), "{ not json").unwrap();
    assert_eq!(listed(&three_gpus()).default.as_deref(), Some("img"));
    assert_eq!(image::image_models(&t.paths, &three_gpus()).unwrap().default.as_deref(), Some("img"));
    assert_eq!(std::fs::read_to_string(t.paths.data.join(choices::FILE)).unwrap(), "{ not json", "the file is left as it was");
}

/// A picture asked without a model is made with one that is on this computer: the default (the user's choice, otherwise
/// the catalog's) when it is there, otherwise another that is. With none there the default stays, to say which to get.
#[test]
fn the_default_image_model_is_one_that_is_on_the_computer() {
    let mut t = with_user_models(serde_json::json!({}));
    for (key, label) in [("img", "Img"), ("other", "Other")] {
        let files = serde_json::json!([ { "path": format!("{key}/d.gguf"), "size": 30 }, { "path": format!("{key}/e.gguf"), "size": 20 }, { "path": format!("{key}/v.safetensors"), "size": 10 } ]);
        let image = serde_json::json!({ "diffusion": format!("{key}/d.gguf"), "encoder": format!("{key}/e.gguf"), "vae": format!("{key}/v.safetensors"), "steps": 8, "cfg_scale": 1.0 });
        t.catalog["models"][key] = serde_json::json!({ "label": label, "image": image, "files": files });
    }
    t.catalog["image_default"] = "img".into();
    t.save();
    std::fs::write(t.paths.dist.join("mango-engines.json"), r#"{ "llamacpp": { "version": "b12986", "build": {} }, "sd": { "version": "v1", "exe": "sd-server.exe", "build": {} } }"#).unwrap();
    let engine = t.paths.engines.join("sd").join("v1-cuda-12");
    std::fs::create_dir_all(&engine).unwrap();
    std::fs::write(engine.join("sd-server.exe"), b"").unwrap();
    let download = |key: &str| {
        for file in ["d.gguf", "e.gguf", "v.safetensors"] {
            let path = t.paths.models.join(key).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
    };
    let defaults = || {
        let asked = image::image_models(&t.paths, &three_gpus()).unwrap().default;
        assert_eq!(asked, image::image_views(&t.paths, &three_gpus()).unwrap().default, "the settings show the model a picture is made with");
        asked
    };

    assert_eq!(defaults().as_deref(), Some("img"), "none is here: the catalog's default, the one to get");
    download("other");
    assert_eq!(defaults().as_deref(), Some("other"), "the one that is here, not the catalog's default that is not");
    choices::set_image_default(&t.paths, Some("img")).unwrap();
    assert_eq!(defaults().as_deref(), Some("other"), "nor the user's choice that is not here");
    download("img");
    assert_eq!(defaults().as_deref(), Some("img"));
    choices::set_image_default(&t.paths, Some("other")).unwrap();
    assert_eq!(defaults().as_deref(), Some("other"), "with both here the user's choice");
}

/// The models that make images of the real catalog: each names its three files among those it downloads, every file
/// has where it comes from and how to verify it, and the license is told.
#[test]
fn the_image_models_of_the_real_catalog_are_complete() {
    let file = load_models(&real_paths()).unwrap();
    let images: Vec<&str> = file.models.keys().map(String::as_str).filter(|k| file.is_image(k)).collect();
    assert_eq!(images, ["flux2-klein-4b", "z-image-turbo"]);
    let listed = image::image_models(&real_paths(), &three_gpus()).unwrap();
    assert_eq!(listed.default.as_deref(), Some("z-image-turbo"));
    assert_eq!(listed.models.iter().map(|m| (m.key.as_str(), m.label.as_str(), m.license.as_deref())).collect::<Vec<_>>(), [("z-image-turbo", "Z-Image Turbo", Some("Apache-2.0")), ("flux2-klein-4b", "FLUX.2 klein 4B", Some("Apache-2.0"))]);
    // the line under each name in the settings, in the language of the app
    let views = image::image_views(&real_paths(), &three_gpus()).unwrap();
    assert_eq!(
        views.models.iter().map(|m| m.about.as_str()).collect::<Vec<_>>(),
        [tr!("Di serie. Otto passi.", "Standard. Eight steps."), tr!("Più leggero: usa meno memoria.", "Lighter: uses less memory.")]
    );
    for key in images {
        let cfg = model_cfg(&file, key).unwrap();
        let image = cfg.image.unwrap();
        let mut named = [image.diffusion.as_str(), image.encoder.as_str(), image.vae.as_str()];
        let mut files: Vec<&str> = cfg.files.iter().map(|f| f.path.as_str()).collect();
        named.sort_unstable();
        files.sort_unstable();
        assert_eq!(named.as_slice(), files.as_slice(), "{key}");
        assert!(cfg.files.iter().all(|f| f.size > 0 && f.sha256.len() == 64 && f.engine.is_none()), "{key}");
        assert!(image.steps > 0 && image.cfg_scale > 0.0, "{key}");
        let raw = &file.models[key];
        assert_eq!(raw["license"], "Apache-2.0", "{key}");
        for f in raw["files"].as_array().unwrap() {
            assert!(f.get("repo").or(raw.get("repo")).is_some() && f.get("revision").or(raw.get("revision")).is_some(), "{key}: {f}");
        }
    }
}

/// A model on disk that does not fit this computer is not the one to load when another on disk does; the user's own
/// default is, and its start says why it does not fit.
#[test]
fn the_model_loaded_at_startup_fits_unless_it_is_the_users_default() {
    let entry = |key: &str, placement| ModelEntry {
        key: key.into(),
        label: key.into(),
        origin: Origin::Recommended,
        ctx: 4096,
        placement,
        images: false,
        missing: None,
        weights: true,
        waits_engine: false,
        engine: None,
        bytes: 1,
        speed: None,
        estimated: false,
    };
    let t = with_user_models(serde_json::json!({}));
    t.save();
    let entries = [entry("huge", None), entry("small", Some(Placement::Gpu))];
    assert_eq!(catalog::startup_model(&t.paths, &entries).unwrap().as_deref(), Some("small"));
    assert_eq!(catalog::startup_model(&t.paths, &entries[..1]).unwrap().as_deref(), Some("huge"), "nothing else on disk: its start says why");
    choices::set_default(&t.paths, Some("huge")).unwrap();
    assert_eq!(catalog::startup_model(&t.paths, &entries).unwrap().as_deref(), Some("huge"));
}

/// A model whose files are on the disk and whose engine is being updated (its old version is there) waits for it; one
/// whose files are missing does not.
#[test]
fn a_model_waits_for_the_new_version_of_its_engine_only_when_its_files_and_the_old_engine_are_there() {
    let t = with_user_models(serde_json::json!({}));
    t.save();
    std::fs::write(t.paths.models.join("a.gguf"), b"").unwrap();
    let waits = || catalog_on_three_gpus(&t).0.iter().map(|e| (e.key.clone(), e.waits_engine)).collect::<Vec<_>>();
    assert_eq!(waits(), [("b".to_string(), false), ("a".to_string(), false)], "the engine is there");
    for build in std::fs::read_dir(t.paths.engines.join("llamacpp")).unwrap().flatten() {
        let old = build.file_name().to_string_lossy().replace("b12986", "b0-old");
        std::fs::rename(build.path(), build.path().with_file_name(old)).unwrap();
    }
    assert_eq!(waits(), [("b".to_string(), false), ("a".to_string(), true)], "b has no files on the disk: it waits for nothing");
    let engines = || catalog_on_three_gpus(&t).0.iter().map(|e| e.engine.clone().map(|(engine, _)| engine)).collect::<Vec<_>>();
    assert_eq!(engines(), [Some("llamacpp".to_string()), Some("llamacpp".to_string())], "the engine each model runs with is told");
}

/// The default whose engine is being updated is the model to load: the app waits for the engine instead of loading
/// another model that is ready, and keeps it for the whole session.
#[test]
fn the_default_that_waits_for_its_engine_is_the_model_loaded_at_startup() {
    let entry = |key: &str, missing: Option<&str>, waits_engine| ModelEntry {
        key: key.into(),
        label: key.into(),
        origin: Origin::Recommended,
        ctx: 4096,
        placement: Some(Placement::Gpu),
        images: false,
        missing: missing.map(str::to_string),
        weights: true,
        waits_engine,
        engine: None,
        bytes: 1,
        speed: None,
        estimated: false,
    };
    let t = with_user_models(serde_json::json!({}));
    t.save();
    let entries = [entry("ready", None, false), entry("updating", Some("the engine is missing"), true)];
    let startup = |entries: &[ModelEntry]| catalog::startup_model(&t.paths, entries).unwrap();
    assert_eq!(startup(&entries).as_deref(), Some("ready"), "no default saved: the one that is ready");
    choices::set_default(&t.paths, Some("updating")).unwrap();
    assert_eq!(startup(&entries).as_deref(), Some("updating"));
    let not_coming = [entry("ready", None, false), entry("updating", Some("the engine is missing"), false)];
    assert_eq!(startup(&not_coming).as_deref(), Some("ready"), "an engine that no update brings: another model");
}

/// The catalog of the cases of `model_to_load`: `new` waits for the new version of its engine (files on the disk, the old
/// engine there); `ready` runs on another engine; `fresh` has no files yet and would bring the engine of `new`.
fn waiting_catalog() -> Vec<ModelEntry> {
    let entry = |key: &str, engine: (&str, Build), missing: Option<&str>, waits_engine| ModelEntry {
        key: key.into(),
        label: key.into(),
        origin: Origin::Recommended,
        ctx: 4096,
        placement: Some(Placement::Gpu),
        images: false,
        missing: missing.map(str::to_string),
        weights: waits_engine,
        waits_engine,
        engine: Some((engine.0.to_string(), engine.1)),
        bytes: 1,
        speed: None,
        estimated: false,
    };
    vec![
        entry("ready", ("llamacpp", Build::Cpu), None, false),
        entry("new", ("llamacpp", Build::Vulkan), Some("the engine is missing"), true),
        entry("fresh", ("llamacpp", Build::Vulkan), Some("missing the files"), false),
    ]
}

fn to_load(entries: &[ModelEntry], default: Option<&str>, engine: EngineNow, live: &[&str], removing: &[&str]) -> Load {
    let owned = |keys: &[&str]| keys.iter().map(|k| k.to_string()).collect::<Vec<_>>();
    model_to_load(&Situation { entries, default, engine: &engine, live: &owned(live), removing: &owned(removing) })
}

/// The default waits for its engine only while a download that brings that engine is queued or in progress.
#[test]
fn the_default_waits_only_while_a_download_brings_its_engine() {
    let entries = waiting_catalog();
    let go = |live: &[&str]| to_load(&entries, Some("new"), EngineNow::Free, live, &[]);
    assert_eq!(go(&["new"]), Load::Wait, "the engine alone, carried by the default");
    assert_eq!(go(&["fresh"]), Load::Wait, "a model that shares the engine brings it first");
    assert_eq!(go(&["ready"]), Load::Model("ready".into()), "another engine brings nothing for the default");
    assert_eq!(go(&[]), Load::Model("ready".into()), "no download: a model that is ready, at once");
}

/// The engine has arrived: the default loads, whether the engine is free or a start failed meanwhile for the missing
/// engine; a failure of another model, which the user chose, is left alone.
#[test]
fn the_default_loads_when_its_engine_arrives_also_after_a_failed_start() {
    let mut entries = waiting_catalog();
    entries[1].missing = None;
    entries[1].waits_engine = false;
    let go = |engine| to_load(&entries, Some("new"), engine, &[], &[]);
    assert_eq!(go(EngineNow::Free), Load::Model("new".into()));
    assert_eq!(go(EngineNow::Failed("new".into())), Load::Model("new".into()), "the start that failed for the missing engine does not block");
    assert_eq!(go(EngineNow::Failed("ready".into())), Load::Nothing, "the user's choice failed: they see it");
    assert_eq!(go(EngineNow::Busy), Load::Nothing, "something runs or loads");
}

/// The wait is over (nothing brings the engine) while a start failed for the missing engine: a model that is ready loads.
#[test]
fn a_failed_start_does_not_keep_the_app_waiting_for_an_engine_that_is_not_coming() {
    let entries = waiting_catalog();
    assert_eq!(to_load(&entries, Some("new"), EngineNow::Failed("new".into()), &["new"], &[]), Load::Wait, "still coming");
    assert_eq!(to_load(&entries, Some("new"), EngineNow::Failed("new".into()), &[], &[]), Load::Model("ready".into()));
    assert_eq!(to_load(&entries, Some("new"), EngineNow::Busy, &[], &[]), Load::Nothing, "a model in use stays");
}

/// A model being taken off the computer is never the one to load, whether it is the default or the fallback.
#[test]
fn a_model_being_removed_is_not_loaded() {
    let mut entries = waiting_catalog();
    assert_eq!(to_load(&entries, Some("new"), EngineNow::Free, &[], &["ready"]), Load::Nothing, "the only one ready is going");
    entries[1].missing = None;
    entries[1].waits_engine = false;
    assert_eq!(to_load(&entries, Some("new"), EngineNow::Free, &[], &["new"]), Load::Model("ready".into()));
    assert_eq!(to_load(&entries, Some("new"), EngineNow::Free, &[], &["new", "ready"]), Load::Nothing);
}

/// Nothing to wait for and nothing ready: nothing to load.
#[test]
fn without_a_model_that_is_ready_nothing_is_loaded() {
    let entries = waiting_catalog();
    assert_eq!(to_load(&entries[1..], Some("new"), EngineNow::Free, &[], &[]), Load::Nothing);
    assert_eq!(to_load(&entries, Some("ready"), EngineNow::Free, &["new"], &[]), Load::Model("ready".into()), "the default is ready");
}

/// The default saved while the user has none: only a model on the disk with a place to run; the last model of 0.1.2
/// first, if it is there and fits; nothing once a default is saved.
#[test]
fn the_default_to_save_is_a_model_that_fits() {
    let entry = |key: &str, placement, missing: Option<&str>| ModelEntry {
        key: key.into(),
        label: key.into(),
        origin: Origin::Recommended,
        ctx: 4096,
        placement,
        images: false,
        missing: missing.map(str::to_string),
        weights: true,
        waits_engine: false,
        engine: None,
        bytes: 1,
        speed: None,
        estimated: false,
    };
    let t = with_user_models(serde_json::json!({}));
    t.save();
    let save = |entries: &[ModelEntry], remembered| catalog::default_to_save(&t.paths, entries, remembered).unwrap();
    let huge = entry("huge", None, None);
    assert_eq!(save(&[huge.clone()], None), None, "the only one on the disk does not fit: it is not kept");
    let entries = [huge.clone(), entry("small", Some(Placement::Gpu), None), entry("tiny", Some(Placement::Gpu), None)];
    assert_eq!(save(&entries, None).as_deref(), Some("small"));
    assert_eq!(save(&entries, Some("tiny")).as_deref(), Some("tiny"), "the model 0.1.2 started with");
    assert_eq!(save(&entries, Some("huge")).as_deref(), Some("small"), "a remembered model that does not fit is not kept");
    let gone = [entry("small", Some(Placement::Gpu), None), entry("tiny", Some(Placement::Gpu), Some("missing"))];
    assert_eq!(save(&gone, Some("tiny")).as_deref(), Some("small"), "nor one no longer on the disk");
    choices::set_default(&t.paths, Some("tiny")).unwrap();
    assert_eq!(save(&entries, None), None, "the user has one");
}

const LOCAL_ORDER: [&str; 11] = ["3.6", "qwen4", "inkling", "3.8", "bonsai2", "toq", "lfm", "ling", "fusion", "3.5-4b", "3.5-2b"];

fn real_paths() -> Paths {
    Paths {
        dist: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../launcher").canonicalize().unwrap(),
        engines: "e".into(),
        models: "m".into(),
        opencode: "o".into(),
        data: "d".into(),
    }
}

/// The default is 3.6 and the local models come in the catalog's order, in every list.
#[test]
fn the_real_catalog_has_the_wanted_default_and_order() {
    let (entries, default) = catalog::catalog_for(&real_paths(), &three_gpus()).unwrap();
    assert_eq!(default, "3.6");
    assert_eq!(entries.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(), LOCAL_ORDER);
    let c = recommended(&real_paths(), &three_gpus()).unwrap();
    assert_eq!(c.iter().map(|c| c.model.as_str()).collect::<Vec<_>>(), LOCAL_ORDER);
}

/// The weights and image encoder the catalog names (`gguf`, `mmproj`) are among the files to download, with their
/// path: what is downloaded is what the engine opens.
#[test]
fn in_the_real_catalog_the_model_files_are_the_ones_downloaded() {
    let file = load_models(&real_paths()).unwrap();
    for key in file.local() {
        let cfg = model_cfg(&file, key).unwrap();
        let path: Vec<&str> = file.models[key]["files"].as_array().into_iter().flatten().map(|f| f["path"].as_str().unwrap()).collect();
        for rel in [cfg.gguf.as_deref(), cfg.mmproj.as_deref()].into_iter().flatten() {
            assert!(path.contains(&rel), "«{key}»: {rel} is not among the files to download {path:?}");
        }
    }
}

/// The 3.8 is the official unsloth Qwen3.8-27B, at a fixed revision, open and with the weights in the repo's folder.
#[test]
fn the_3_8_is_the_official_unsloth_qwen3_8() {
    let file = load_models(&real_paths()).unwrap();
    let m = &file.models["3.8"];
    assert_eq!(m["label"], "Qwen3.8-27B");
    assert_eq!((m["repo"].as_str(), m["revision"].as_str()), (Some("unsloth/Qwen3.8-27B-GGUF"), Some("4ca720788d1e01f1bff70c033e0d0028fd02e502")));
    assert!(m.get("_gated").is_none(), "the repo is open");
    assert_eq!((m["gguf"].as_str(), m["mmproj"].as_str()), (Some("Qwen3.8-27B-GGUF/Qwen3.8-27B-UD-IQ4_XS.gguf"), Some("Qwen3.8-27B-GGUF/mmproj-F16.gguf")));
    let f: Vec<(u64, &str)> = m["files"].as_array().unwrap().iter().map(|f| (f["size"].as_u64().unwrap(), f["sha256"].as_str().unwrap())).collect();
    assert_eq!(f, [
        (14_252_845_984, "40fac4050e940397dbf13087afd50f4734a11805bf9d65ef8ddd7483470e6199"),
        (927_607_488, "cbb841a9ee0636b2ec172f5bb8df2ea8dfeb01e90fe7c6126581d662a0b4e43e"),
    ]);
}

/// A local model outside `order`, or an `order` that names a model that isn't there, is a wrong catalog.
#[test]
fn the_order_must_name_all_the_local_models_and_only_those() {
    let mut t = Fake::new();
    t.catalog["order"] = serde_json::json!([]);
    let e = t.write_and_load().unwrap_err().to_string();
    assert!(e.contains("toq") && e.contains("order"), "{e}");
    t.catalog["order"] = serde_json::json!(["toq", "ghost"]);
    let e = t.write_and_load().unwrap_err().to_string();
    assert!(e.contains("ghost") && e.contains("order"), "{e}");
    t.catalog["order"] = serde_json::json!(["toq", "toq"]);
    let e = t.write_and_load().unwrap_err().to_string();
    assert!(e.contains("toq") && e.contains("twice"), "{e}");
}

fn catalog_on_three_gpus(t: &Fake) -> (Vec<ModelEntry>, String) {
    catalog::catalog_for(&t.paths, &three_gpus()).unwrap()
}

/// A model that requires an engine of its own doesn't run with the general one: a clear error, no fallbacks.
#[test]
fn a_model_that_requires_an_engine_does_not_run_without_its_profile() {
    let mut t = Fake::new();
    t.profile["hardware"]["gpus"] = serde_json::json!(["NVIDIA GeForce RTX 4090"]);
    let e = make_plan(&t, &three_gpus()).unwrap_err().to_string();
    assert!(e.contains(&tr!("solo sul motore «toq»", "only runs on the engine «toq»")), "{e}");
}

/// The engines our forks build are compiled for AVX2 and cannot start on a processor without it (the official llama.cpp
/// picks its code for the processor at run time and does). A model that requires such an engine says so in one sentence;
/// a model with a profile on such an engine falls back to the general plan.
#[test]
fn an_engine_built_for_avx2_is_not_planned_on_a_processor_without_it() {
    let mut t = Fake::new();
    t.llamacpp_installed();
    t.save();
    std::fs::write(
        t.paths.dist.join("mango-engines.json"),
        r#"{ "llamacpp": { "version": "b12986", "build": {} }, "toq": { "version": "1", "avx2": true, "build": {} } }"#,
    )
    .unwrap();
    let mut old = three_gpus();
    old.cpu.avx2 = false;
    assert!(make_plan(&t, &three_gpus()).is_ok(), "with AVX2 the profile applies");
    let e = make_plan(&t, &old).unwrap_err().to_string();
    assert!(e.contains(&tr!("richiede un processore con AVX2", "needs a processor with AVX2")), "{e}");
    let (entries, _) = catalog::catalog_for(&t.paths, &old).unwrap();
    assert_eq!(entries[0].placement, None);

    // a model that can run on the official engine does so
    t.catalog["models"]["toq"].as_object_mut().unwrap().remove("requires_engine");
    let plan = make_plan(&t, &old).unwrap();
    assert!(plan.spec.exe.to_string_lossy().contains("llamacpp"), "{:?}", plan.spec.exe);
}

/// Where the plan is the general one the views do not say «tailored» either: a profile on an engine built for AVX2 does not
/// apply on a processor without it, for the list of models, the computer and the profile asked for.
#[test]
fn a_profile_that_does_not_apply_without_avx2_is_not_called_tailored() {
    let mut t = Fake::new();
    t.llamacpp_installed();
    t.catalog["models"]["toq"].as_object_mut().unwrap().remove("requires_engine");
    t.save();
    std::fs::write(
        t.paths.dist.join("mango-engines.json"),
        r#"{ "llamacpp": { "version": "b12986", "build": {} }, "toq": { "version": "1", "avx2": true, "build": {} } }"#,
    )
    .unwrap();
    let mut old = three_gpus();
    old.cpu.avx2 = false;
    let tailored = |hw: &Hardware| {
        let listed = models_view(&t.paths, hw).unwrap().into_iter().find(|m| m.key == "toq").unwrap().tailored;
        let computer = computer_view(&t.paths, hw).unwrap().tailored.is_some();
        (listed, computer, profile_for(&t.paths, "toq", hw).unwrap().is_some())
    };
    assert_eq!(tailored(&three_gpus()), (true, true, true));
    assert_eq!(tailored(&old), (false, false, false));
}

// --- the user's models -------------------------------------------------------------------------------

fn local_entry(label: &str, gguf: &str) -> serde_json::Value {
    serde_json::json!({ "label": label, "gguf": gguf, "ctx": 81920,
        "files": [ { "path": gguf, "size": 2_000_000_000u64 } ], "memory": { "kv_kib_token": 32, "state_mib": 50 } })
}

/// A catalog with two recommended models (`b`, `a`) and a cloud one, plus the user's list with `models`.
fn with_user_models(models: serde_json::Value) -> Fake {
    let mut t = Fake::new();
    t.llamacpp_installed();
    t.catalog = serde_json::json!({ "ctx": 131072, "default": "a", "order": ["b", "a"], "models": {
        "a": local_entry("A", "a.gguf"), "b": local_entry("B", "b.gguf"),
        "c": { "label": "C", "cloud": { "provider": "openrouter" } } } });
    t.profile = serde_json::Value::Null;
    std::fs::create_dir_all(&t.paths.data).unwrap();
    std::fs::write(t.paths.data.join("user-models.json"), serde_json::json!({ "models": models }).to_string()).unwrap();
    t
}

/// The user's models are added to the catalog: after the recommended ones, by key, with the origin that tells them
/// apart; the selector, the first run and the plan treat them like the others.
#[test]
fn the_users_models_follow_the_recommended_ones_and_start_like_the_others() {
    let t = with_user_models(serde_json::json!({ "zeta": local_entry("Z", "z.gguf"), "alpha": local_entry("Alpha", "alpha.gguf") }));
    std::fs::write(t.paths.models.join("alpha.gguf"), b"").unwrap();
    let f = t.save();
    let (entries, default) = catalog_on_three_gpus(&t);
    assert_eq!(default, "a");
    assert_eq!(entries.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(), ["b", "a", "alpha", "zeta"]);
    assert_eq!(entries.iter().map(|v| v.origin).collect::<Vec<_>>(), [Origin::Recommended, Origin::Recommended, Origin::User, Origin::User]);
    assert_eq!(entries[2].missing.as_deref().filter(|m| m.contains("alpha.gguf")), None, "the file is there: at most the engine is missing");
    assert!(entries[3].missing.as_deref().unwrap().contains("z.gguf"));

    let c = recommended(&t.paths, &three_gpus()).unwrap();
    assert_eq!(c.iter().map(|c| (c.model.as_str(), c.origin)).collect::<Vec<_>>(), [
        ("b", Origin::Recommended), ("a", Origin::Recommended), ("alpha", Origin::User), ("zeta", Origin::User)]);

    let p = build_plan(&t.paths, &f, Some("alpha"), 8080, &three_gpus(), &[], |_, _, _| panic!("GGUF read")).unwrap();
    assert_eq!((p.key.as_str(), p.label.as_str(), p.gguf), ("alpha", "Alpha", t.paths.models.join("alpha.gguf")));
}

#[test]
fn a_user_model_with_the_key_of_a_recommended_one_is_an_error() {
    let t = with_user_models(serde_json::json!({ "a": local_entry("Mine", "mine.gguf") }));
    let e = t.write_and_load().unwrap_err().to_string();
    assert!(e.contains("«a»") && e.contains(&tr!("stesso nome", "same name")), "{e}");
}

#[test]
fn a_user_model_without_a_name_is_an_error_that_names_it() {
    let t = with_user_models(serde_json::json!({ "mine": { "gguf": "mine.gguf" } }));
    let e = t.write_and_load().unwrap_err().to_string();
    assert!(e.contains("«mine»") && e.contains("user-models.json") && e.contains("label"), "{e}");
}

// --- the general plan --------------------------------------------------------------------------------

fn general_plan(hw: &Hardware, excluded: &[u32]) -> Result<EnginePlan> {
    let t = Fake::small();
    let f = t.save();
    build_plan(&t.paths, &f, None, 8080, hw, excluded, |_, _, _| panic!("GGUF read"))
}

fn has(args: &[String], pair: [&str; 2]) -> bool {
    args.windows(2).any(|w| w == pair)
}

/// On the cards the model sits entirely there: `-fit` off (on, it would move layers or experts to RAM if memory isn't
/// enough), every layer on the cards, no option that keeps weights on the processor.
fn all_on_gpus(a: &[String]) {
    assert!(has(a, ["-fit", "off"]) && has(a, ["-ngl", "all"]), "{a:?}");
    let to_cpu = ["-dev", "--device", "-ot", "--override-tensor", "-cmoe", "--cpu-moe", "-ncmoe", "--n-cpu-moe", "--n-cpu-ffn"];
    assert!(!a.iter().any(|x| to_cpu.contains(&x.as_str())), "{a:?}");
}

/// On the processor the model sits entirely in RAM: nothing on the cards, not even the image encoder.
fn all_on_cpu(p: &EnginePlan) {
    let a = &p.spec.args;
    assert!(has(a, ["-fit", "off"]) && has(a, ["-dev", "none"]) && has(a, ["-t", "8"]), "{a:?}");
    assert!(!a.iter().any(|x| x == "-ngl") && p.gpus_used.is_empty() && !env_of(p).contains_key("CUDA_VISIBLE_DEVICES"), "{a:?} {:?}", p.spec.env);
}

/// A model of two files whose second, the engine keeps on the processor (llama.cpp's per-layer embedding table, which it reads
/// from the disk row by row): 9 GiB for the cards and 12 GiB more that the cards never see.
fn with_table(on_cpu: bool) -> Fake {
    let mut t = Fake::small();
    t.catalog = serde_json::json!({ "ctx": 131072, "default": "big", "order": ["big"], "models": { "big": {
        "label": "Big", "gguf": "big-00001-of-00002.gguf", "ctx": 32768,
        "files": [
            { "path": "big-00001-of-00002.gguf", "size": 9u64 << 30 },
            { "path": "big-00002-of-00002.gguf", "size": 12u64 << 30, "on_cpu": on_cpu } ],
        "memory": { "kv_kib_token": 16, "state_mib": 50 } } } });
    t.save();
    t
}

/// The file the engine keeps on the processor takes no memory of the cards, nor RAM: the engine reads its rows from the disk.
#[test]
fn a_file_the_engine_keeps_on_the_processor_takes_no_card_memory() {
    let placement = |t: &Fake, hw: &Hardware| recommended(&t.paths, hw).unwrap().remove(0).placement;
    let card = pc(vec![nvidia(0, "NVIDIA GeForce RTX 3060", 12_288, (8, 6), (12, 6))], 32_768);
    assert_eq!(placement(&with_table(true), &card), Some(Placement::Gpu));
    assert_eq!(placement(&with_table(false), &card), Some(Placement::Cpu), "counted with the weights, the 21 GiB do not fit the card");
    // on the processor the RAM holds the 9 GiB and the cache, not the table
    assert_eq!(placement(&with_table(true), &pc(vec![], 20_480)), Some(Placement::Cpu));
    assert_eq!(placement(&with_table(false), &pc(vec![], 20_480)), None, "counted with the weights, the 21 GiB do not fit 20 GB");
    assert_eq!(placement(&with_table(true), &pc(vec![], 8_192)), None);
    // what each token reads is the weights of the cards: the table gives one row
    let file = load_models(&with_table(true).paths).unwrap();
    let cfg = model_cfg(&file, "big").unwrap();
    assert_eq!((cfg.read_per_token(catalog::GENERAL_ENGINE), cfg.weights_bytes(catalog::GENERAL_ENGINE)), (9 << 30, 21 << 30));
}

/// A part of the model that is not on the disk is missing like the model itself: the list says so, the download brings it, and the
/// start says it in the same words.
#[test]
fn a_missing_part_of_the_model_is_missing_like_the_model() {
    let t = with_table(true);
    std::fs::write(t.paths.models.join("big-00001-of-00002.gguf"), b"").unwrap();
    let hw = three_gpus();
    let entry = || catalog::catalog_for(&t.paths, &hw).unwrap().0.remove(0);
    let e = entry();
    assert!(!e.weights && e.missing.as_deref().is_some_and(|m| m.contains("big-00002-of-00002.gguf")), "{e:?}");
    assert!(!catalog::download_of(&t.paths, "big", &hw).unwrap().weights);
    let e = plan_for(&t.paths, Some("big"), 8080, &hw, &[]).unwrap_err().to_string();
    assert!(e.contains(&tr!("Il modello «Big» non è sul disco.", "The model «Big» is not on disk.")), "{e}");

    std::fs::write(t.paths.models.join("big-00002-of-00002.gguf"), b"").unwrap();
    let e = entry();
    assert!(e.weights && e.missing.is_none(), "{e:?}");
    assert!(catalog::download_of(&t.paths, "big", &hw).unwrap().weights);
    plan_for(&t.paths, Some("big"), 8080, &hw, &[]).unwrap();
}

/// On the integrated graphics that borrows the PC's memory the model sits whole on it, with the Vulkan build, and the plan
/// carries the same model on the processor with the same program: the processor's own build may not be on the disk. No other
/// plan carries one: on dedicated cards the user chooses the processor (`a_plan_on_dedicated_cards_carries_the_memory_fit`).
#[test]
fn a_plan_on_the_integrated_graphics_carries_the_plan_on_the_processor() {
    let t = Fake::small();
    std::fs::remove_dir_all(t.paths.engines.join("llamacpp").join("b12986-cpu")).unwrap();
    let f = t.save();
    let mut hw = pc(vec![integrated(0, "AMD Radeon(TM) Graphics", 512, 7_700)], 15_700);
    hw.integrated = true;
    let p = build_plan(&t.paths, &f, None, 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
    all_on_gpus(&p.spec.args);
    assert!(p.spec.exe.ends_with(std::path::Path::new("b12986-vulkan").join("llama-server.exe")), "{:?}", p.spec.exe);
    assert_eq!(p.gpus_used.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["AMD Radeon(TM) Graphics"]);
    let processor = p.fallback.as_deref().expect("the plan on the processor");
    all_on_cpu(processor);
    assert_eq!((&processor.spec.exe, processor.fallback.is_none()), (&p.spec.exe, true));
    assert!(p.fit.is_none(), "the integrated graphics borrows the RAM: there is no card memory to look at");
    assert!(general_plan(&pc(vec![], 16_384), &[]).unwrap().fallback.is_none());
}

/// A model whole on dedicated cards with official llama.cpp carries the engine's own memory fit: the tool next to the server and
/// the context the plan asked for; the start keeps `-fit off`, the plan has decided the context. It carries no plan on the
/// processor: when the cards cannot hold it the user is told and chooses. A plan on the processor has no fit.
#[test]
fn a_plan_on_dedicated_cards_carries_the_memory_fit() {
    let p = general_plan(&three_gpus(), &[]).unwrap();
    let fit = p.fit.as_ref().expect("the memory fit");
    assert_eq!(fit.exe, p.spec.exe.with_file_name("llama-fit-params.exe"));
    assert_eq!((fit.target, fit.min, fit.step), (p.ctx, 32_768, 4096));
    assert_eq!(p.wanted_context(), p.ctx);
    all_on_gpus(&p.spec.args);
    assert!(p.fallback.is_none());

    let cpu = general_plan(&pc(vec![], 16_384), &[]).unwrap();
    assert!(cpu.fit.is_none() && cpu.fallback.is_none());

    let t = Fake::small();
    let f = t.save();
    let plan = |hw: &Hardware| build_plan(&t.paths, &f, None, 8080, hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
    for place in [crate::choices::WhereChoice::Auto, crate::choices::WhereChoice::One, crate::choices::WhereChoice::All, crate::choices::WhereChoice::Cpu] {
        choices::set_model(&t.paths, "4b", Choices { place, ..Choices::default() }).unwrap();
        let p = plan(&three_gpus());
        assert_eq!((p.fit.is_some(), p.fallback.is_some()), (place != crate::choices::WhereChoice::Cpu, false), "{place:?}");
    }

    choices::set_model(&t.paths, "4b", Choices::default()).unwrap();
    let measured = plan_at(&t.paths, "4b", 8080, &three_gpus(), &Place { cards: vec!["NVIDIA GeForce RTX 3060 Ti".into()], threads: None }).unwrap();
    assert!(measured.fit.is_some() && measured.fallback.is_none());
}

/// The fit names the cards to the tool as the CUDA build numbers them (`CUDA_VISIBLE_DEVICES` holds the plan's cards in its order), and
/// leaves `fit::MARGIN_MIB` free on each; a model that reads images leaves on the first card, where the encoder goes, its projector
/// (the file's own size) and its compute besides.
#[test]
fn the_fit_names_the_cards_and_keeps_room_for_the_encoder() {
    let p = general_plan(&three_gpus(), &[]).unwrap();
    let fit = p.fit.as_ref().unwrap();
    assert_eq!(fit.devices, (0..p.gpus_used.len()).map(|i| format!("CUDA{i}")).collect::<Vec<_>>());
    assert_eq!(fit.margins_mib, vec![fit::MARGIN_MIB; p.gpus_used.len()]);

    let mut t = Fake::small();
    std::fs::write(t.paths.models.join("mm.gguf"), vec![0u8; 3 << 20]).unwrap();
    t.catalog["models"]["4b"]["mmproj"] = "mm.gguf".into();
    let f = t.save();
    let p = build_plan(&t.paths, &f, None, 8080, &three_gpus(), &[], |_, _, _| panic!("GGUF read")).unwrap();
    let margins = &p.fit.as_ref().unwrap().margins_mib;
    assert_eq!(margins[0], fit::MARGIN_MIB + 3 + 150, "{margins:?}");
    assert!(margins[1..].iter().all(|m| *m == fit::MARGIN_MIB), "{margins:?}");
}

/// The plan with the q8_0 cache: the start and the start with more slots take it, and the saved conversations of the f16 cache are
/// no longer its own.
#[test]
fn a_plan_takes_the_q8_cache_everywhere_it_is_written() {
    let mut p = general_plan(&three_gpus(), &[]).unwrap();
    assert!(!p.q8_cache(), "{:?}", p.spec.args);
    p.slots.as_mut().unwrap().growth = Some(Growth { parallel: 2, args: p.spec.args.clone() });
    let before = p.slots.as_ref().unwrap().signature.clone();
    p.with_q8_cache();
    assert!(p.q8_cache());
    assert!(has(&p.spec.args, ["-ctk", "q8_0"]) && has(&p.spec.args, ["-ctv", "q8_0"]) && has(&p.spec.args, ["-fa", "on"]), "{:?}", p.spec.args);
    let cache = p.slots.as_ref().unwrap();
    assert!(has(&cache.growth.as_ref().unwrap().args, ["-ctk", "q8_0"]));
    assert_ne!(cache.signature, before);
}

/// A fork of llama.cpp that takes its options runs the general plan with its own program: it is not asked for the tool of the fit.
#[test]
fn a_fork_that_takes_the_general_plan_has_no_memory_fit() {
    let mut t = Fake::small();
    t.catalog["models"]["4b"]["requires_engine"] = "fusion".into();
    let f = t.save();
    std::fs::write(
        t.paths.dist.join("mango-engines.json"),
        r#"{ "llamacpp": { "version": "b12986", "build": {} }, "fusion": { "version": "1", "general": true, "build": { "cuda-12": { "url": "u", "size": 1, "sha256": "x" } } } }"#,
    )
    .unwrap();
    let dir = t.paths.engines.join("fusion").join("1-cuda-12");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("llama-server.exe"), b"").unwrap();
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6), (12, 6))], 32_768);
    let p = build_plan(&t.paths, &f, None, 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
    assert!(p.spec.exe.starts_with(t.paths.engines.join("fusion")), "{:?}", p.spec.exe);
    all_on_gpus(&p.spec.args);
    assert!(p.fit.is_none() && p.fallback.is_none());
}

/// The plan with the context the fit gave: the start's arguments, the slots' pool and the start with more slots say it, the
/// context the plan asked for stays.
#[test]
fn a_plan_takes_the_context_of_the_fit_everywhere_it_is_written() {
    let mut p = general_plan(&three_gpus(), &[]).unwrap();
    let asked = p.ctx;
    p.slots.as_mut().unwrap().growth = Some(Growth { parallel: 2, args: p.spec.args.clone() });
    p.with_context(176_128);
    let context = |args: &[String]| args.windows(2).find(|w| w[0] == "-c").map(|w| w[1].clone());
    assert_eq!((p.ctx, p.wanted_context()), (176_128, asked));
    assert_eq!(context(&p.spec.args).as_deref(), Some("176128"));
    let cache = p.slots.as_ref().unwrap();
    assert_eq!(cache.pool, 176_128);
    assert_eq!(context(&cache.growth.as_ref().unwrap().args).as_deref(), Some("176128"));
    assert_eq!(context(&p.with_more_slots().unwrap().spec.args).as_deref(), Some("176128"));
}

/// Every weight on dedicated cards: the engine reads the model instead of mapping it, with its own option (`no_mmap` in
/// `mango-engines.json`). Mapped, the file stays in the RAM as large as the model after the copy to the cards (measured on
/// Windows: 17 GB of working set for Qwen3.6, 1.4 GB read). On the processor, and on the integrated graphics that borrows
/// the RAM, the weights live in the RAM: the mapping stays.
#[test]
fn a_model_whole_on_the_cards_is_read_not_mapped() {
    let t = Fake::small();
    std::fs::write(t.paths.dist.join("mango-engines.json"), r#"{ "llamacpp": { "version": "b12986", "no_mmap": ["-lm", "none"], "build": {} } }"#).unwrap();
    let f = t.save();
    let args = |hw: &Hardware| build_plan(&t.paths, &f, None, 8080, hw, &[], |_, _, _| panic!("GGUF read")).unwrap().spec.args;
    assert!(has(&args(&three_gpus()), ["-lm", "none"]), "{:?}", args(&three_gpus()));
    assert!(!args(&pc(vec![], 16_384)).iter().any(|x| x == "-lm"));
    let mut igpu = pc(vec![integrated(0, "AMD Radeon(TM) Graphics", 512, 7_700)], 15_700);
    igpu.integrated = true;
    assert!(!args(&igpu).iter().any(|x| x == "-lm"), "{:?}", args(&igpu));
}

/// A PC that has only the processor's engine when the user turns the integrated graphics on: the model stays on the
/// processor until the engine for the graphics arrives, it stays among the models on the disk, waiting for that engine,
/// and the download of a model on the disk brings it; the computer does not call it a new version of the engine.
#[test]
fn until_the_engine_for_the_integrated_graphics_arrives_the_model_runs_on_the_processor() {
    let t = Fake::small();
    std::fs::remove_dir_all(t.paths.engines.join("llamacpp").join("b12986-vulkan")).unwrap();
    let f = t.save();
    let mut hw = pc(vec![integrated(0, "AMD Radeon(TM) Graphics", 512, 7_700)], 15_700);
    hw.integrated = true;
    let p = build_plan(&t.paths, &f, None, 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
    all_on_cpu(&p);
    assert!(p.spec.exe.ends_with(std::path::Path::new("b12986-cpu").join("llama-server.exe")), "{:?}", p.spec.exe);
    assert!(p.fallback.is_none());

    let view = models_view(&t.paths, &hw).unwrap().into_iter().find(|v| v.key == f.default).unwrap();
    assert!(view.waits_engine && !view.present, "{view:?}");
    let updates = engine_updates(&t.paths, &hw).unwrap();
    assert_eq!(updates.iter().map(|u| (u.model.as_str(), u.version)).collect::<Vec<_>>(), [(f.default.as_str(), false)]);
    assert!(!computer_view(&t.paths, &hw).unwrap().engine.update);

    // At the start of the app it is a model ready on the processor, not one missing its engine.
    let (entries, _) = catalog_for(&t.paths, &hw).unwrap();
    let entry = entries.iter().find(|e| e.key == f.default).unwrap();
    assert_eq!((entry.missing.as_deref(), entry.waits_engine), (None, false), "{entry:?}");
    assert_eq!(startup_model(&t.paths, &entries).unwrap().as_deref(), Some(f.default.as_str()));

    hw.integrated = false;
    assert!(engine_updates(&t.paths, &hw).unwrap().is_empty(), "off, nothing waits");
}

#[test]
fn without_cards_the_general_plan_runs_on_the_cpu() {
    let p = general_plan(&pc(vec![], 16_384), &[]).unwrap();
    let a = &p.spec.args;
    assert!(p.spec.exe.ends_with(std::path::Path::new("engines").join("llamacpp").join("b12986-cpu").join("llama-server.exe")), "{:?}", p.spec.exe);
    assert!(has(a, ["-t", "8"]) && has(a, ["-c", "131072"]) && has(a, ["-fit", "off"]) && has(a, ["-dev", "none"]), "{a:?}");
    assert!(!a.iter().any(|x| x == "--cache-disk" || x == "-ngl"), "{a:?}");
    assert!(p.spec.env.is_empty() && p.gpus_used.is_empty());
    assert_eq!(p.ctx, 131_072);
}

/// Official llama.cpp has no on-disk memory: the manager keeps its slot files (the conversations that leave a slot, the system prompt of the
/// new ones), so the plan carries where, for which model and for which engine, and asks the engine for nothing at start or stop.
#[test]
fn the_general_plan_hands_the_slot_files_to_the_manager() {
    let t = Fake::small();
    let f = t.save();
    let hw = pc(vec![], 16_384);
    let p = build_plan(&t.paths, &f, None, 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
    assert_eq!((p.spec.shutdown_post.as_ref(), p.spec.startup_post.as_ref()), (None, None));
    let slots = p.slots.as_ref().unwrap();
    assert_eq!((slots.folder.as_path(), slots.memory.as_path(), slots.model.as_str()), (t.paths.data.join("slots").as_path(), t.paths.data.join("memory").as_path(), "4b"));
    assert!(slots.folder.is_dir());
    let a = &p.spec.args;
    assert!(a.windows(2).any(|w| w[0] == "--slot-save-path" && std::path::Path::new(&w[1]) == slots.folder), "{a:?}");
    // The same plan on another port is the same state; a profile keeps its own memory.
    let again = build_plan(&t.paths, &f, None, 9090, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
    assert_eq!(again.slots.unwrap().signature, slots.signature);
    assert_eq!(make_plan(&Fake::new(), &three_gpus()).unwrap().slots, None);
}

/// What a saved state depends on besides the text: the model file, the engine, the chat template and what shapes the
/// cache. Not where the engine listens, its context, its threads, its paths or how it places the layers.
#[test]
fn the_signature_of_a_state_follows_the_model_the_engine_the_template_and_the_cache_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("m.gguf");
    let template = dir.path().join("t.jinja");
    std::fs::write(&model, b"abc").unwrap();
    std::fs::write(&template, b"{{ messages }}").unwrap();
    let template_arg = template.display().to_string();
    let exe = Path::new(r"C:\engines\llamacpp\1-cpu\llama-server.exe");
    let args = |extra: &[&str], port: &str, ctx: &str| -> Vec<String> {
        ["-m", "x.gguf", "-c", ctx, "--port", port, "-t", "8", "--slot-save-path", r"C:\data\slots", "--chat-template-file", &template_arg]
            .iter()
            .chain(extra)
            .map(|a| a.to_string())
            .collect()
    };
    let base = slot_signature(exe, &model, &args(&["-fit", "off"], "8080", "65536"));
    assert_eq!(base, slot_signature(exe, &model, &args(&["-fit", "off"], "9999", "131072")), "port and context are not the state");
    assert_eq!(base, slot_signature(exe, &model, &args(&["-fit", "off", "-ngl", "all", "--metrics"], "8080", "65536")), "placing and watching are not");
    assert_ne!(base, slot_signature(exe, &model, &args(&["-fit", "off", "-ctk", "q8_0"], "8080", "65536")), "the cache type is");
    assert_ne!(base, slot_signature(Path::new(r"C:\engines\llamacpp\2-cpu\llama-server.exe"), &model, &args(&["-fit", "off"], "8080", "65536")), "the engine is");
    std::fs::write(&template, b"{{ messages }} and more").unwrap();
    let new_template = slot_signature(exe, &model, &args(&["-fit", "off"], "8080", "65536"));
    assert_ne!(base, new_template, "the template is");
    std::fs::write(&model, b"abcd").unwrap();
    assert_ne!(new_template, slot_signature(exe, &model, &args(&["-fit", "off"], "8080", "65536")), "the model file is");
}

#[test]
fn an_nvidia_card_runs_on_cuda_entirely_on_the_card() {
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4070", 12_282, (8, 9), (12, 6))], 32_768);
    let p = general_plan(&hw, &[]).unwrap();
    all_on_gpus(&p.spec.args);
    assert!(!p.spec.args.iter().any(|x| x == "-ctk"), "with enough memory the cache stays f16");
    assert_eq!(env_of(&p)["CUDA_VISIBLE_DEVICES"], "0");
    assert_eq!(env_of(&p)["CUDA_DEVICE_ORDER"], "PCI_BUS_ID");
    assert_eq!(p.gpus_used.len(), 1);
}

/// 6 GB: with the f16 cache the target context doesn't fit, with q8_0 it does.
#[test]
fn with_little_memory_the_cache_goes_down_to_q8() {
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 3060", 6144, (8, 6), (12, 6))], 32_768);
    let p = general_plan(&hw, &[]).unwrap();
    let a = &p.spec.args;
    assert!(has(a, ["-ctk", "q8_0"]) && has(a, ["-ctv", "q8_0"]) && has(a, ["-fa", "on"]), "{a:?}");
    assert_eq!(p.ctx, 131_072);
}

/// A model with the 4B's size whose cache per token is `kv_kib_token` KiB (f16): small values make it fit one card.
fn general_plan_with_cache(hw: &Hardware, excluded: &[u32], kv_kib_token: u64, weights_bytes: u64) -> Result<EnginePlan> {
    let mut t = Fake::small();
    t.catalog["models"]["4b"]["memory"]["kv_kib_token"] = kv_kib_token.into();
    t.catalog["models"]["4b"]["files"][0]["size"] = weights_bytes.into();
    let f = t.save();
    build_plan(&t.paths, &f, None, 8080, hw, excluded, |_, _, _| panic!("GGUF read"))
}

/// The model on one 8 GB card, with a recurrent state of `state_mib` for each conversation and weights that leave `spare_mib`
/// beyond one conversation's state and the q8_0 cache of the whole target context (131,072 tokens, 17 KiB each), on a PC
/// with `ram_mib` of RAM.
fn plan_leaving(state_mib: u64, spare_mib: u64, ram_mib: u64) -> EnginePlan {
    let mut t = Fake::small();
    t.catalog["models"]["4b"]["memory"]["state_mib"] = state_mib.into();
    t.catalog["models"]["4b"]["files"][0]["size"] = ((8192 - crate::hardware::GPU_RESERVE_MIB - state_mib - 2176 - spare_mib) << 20).into();
    let f = t.save();
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 3060", 8192, (8, 6), (12, 6))], ram_mib);
    build_plan(&t.paths, &f, None, 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap()
}

/// The model on the processor of a PC with `ram_mib` of RAM: `weights_mib` of weights, a state of `state_mib` for each
/// conversation and the q8_0 cache of the whole target context (2,176 MiB).
fn plan_on_the_processor(weights_mib: u64, state_mib: u64, ram_mib: u64) -> EnginePlan {
    let mut t = Fake::small();
    t.catalog["models"]["4b"]["memory"]["state_mib"] = state_mib.into();
    t.catalog["models"]["4b"]["files"][0]["size"] = (weights_mib << 20).into();
    let f = t.save();
    build_plan(&t.paths, &f, None, 8080, &pc(vec![], ram_mib), &[], |_, _, _| panic!("GGUF read")).unwrap()
}

/// What the official engine is told. It starts with one slot, as for a conversation alone (no flag of the slots), and the plan
/// carries how it is started when several conversations must work at once (`SlotCache::growth`): `-np` slots over one shared
/// pool of context, so that a conversation alone can still use all of it. The manager keeps the idle conversations on disk and in
/// the slots, so the engine's RAM cache of prompts is off (and the clearing of idle slots into it, which needs it), and the
/// contexts it keeps in RAM to roll a slot back (the checkpoints) are as many as the plan counts. The pool is the manager's
/// budget. What the function says is the slots the plan can grow to (1 when it cannot).
fn parallel_of(p: &EnginePlan) -> u32 {
    let cache = p.slots.as_ref().expect("slot files");
    let one = &p.spec.args;
    assert!(has(one, ["-np", "1"]) && !has(one, ["--cache-ram", "0"]) && !one.iter().any(|x| x == "--kv-unified" || x == "--no-cache-idle-slots"), "{one:?}");
    assert_eq!((cache.parallel, cache.pool), (1, p.ctx), "{one:?}");
    let Some(grown) = p.with_more_slots() else {
        assert!(cache.growth.is_none());
        return 1;
    };
    let (a, g) = (&grown.spec.args, grown.slots.as_ref().expect("slot files"));
    let np: u32 = a.windows(2).find(|w| w[0] == "-np").map(|w| w[1].parse().unwrap()).unwrap();
    assert!(np > 1, "{a:?}");
    assert_eq!((g.parallel, g.pool, g.signature.as_str()), (np, p.ctx, cache.signature.as_str()), "{a:?}: the files of one are the other's");
    assert!(g.growth.is_none() && grown.with_more_slots().is_none(), "it does not grow again");
    assert!(a.iter().any(|x| x == "--kv-unified") && a.iter().any(|x| x == "--no-cache-idle-slots"), "{a:?}");
    assert!(has(a, ["--cache-ram", "0"]) && has(a, ["--ctx-checkpoints", &CHECKPOINTS_PER_SLOT.to_string()]), "{a:?}");
    let without = |args: &[String]| -> Vec<String> {
        let mut v = args.to_vec();
        for flag in ["--kv-unified", "--no-cache-idle-slots"] {
            v.retain(|x| x != flag);
        }
        for pair in [["-np", ""], ["--cache-ram", "0"], ["--ctx-checkpoints", ""]] {
            while let Some(i) = v.iter().position(|x| x == pair[0]) {
                v.drain(i..i + 2);
            }
        }
        v
    };
    assert_eq!(without(one), without(a), "the two ways to start differ in the slots only");
    assert_eq!((grown.url.as_str(), grown.ctx, &grown.gguf), (p.url.as_str(), p.ctx, &p.gguf));
    np
}

#[test]
fn the_general_plan_takes_four_conversations_at_once() {
    let p = general_plan(&three_gpus(), &[]).unwrap();
    assert_eq!(parallel_of(&p), 4);
    assert_eq!(parallel_of(&general_plan(&pc(vec![], 16_384), &[]).unwrap()), 4, "on the processor too");
}

/// A slot costs the state of its recurrent layers, and the context of a conversation alone is the same as with one slot:
/// the slots that would take it away are not made.
#[test]
fn a_slot_is_added_only_while_the_context_stays_the_same() {
    for (state, spare, parallel) in [(100, 1000, 4), (100, 250, 3), (100, 100, 2), (100, 99, 1), (100, 0, 1)] {
        let p = plan_leaving(state, spare, 65_536);
        assert_eq!(p.ctx, 131_072, "state {state}, spare {spare}");
        assert_eq!(parallel_of(&p), parallel, "state {state}, spare {spare}");
    }
}

/// The contexts the engine keeps in RAM for each slot are in the host's memory, not the card's: a PC with a card that holds the
/// slots but not enough RAM beyond the plan's reserve for their checkpoints gets fewer slots.
#[test]
fn the_checkpoints_of_the_slots_must_fit_the_ram() {
    let reserve = crate::hardware::RAM_RESERVE_MIB;
    let per_slot = 100 * CHECKPOINTS_PER_SLOT;
    for (spare_ram, parallel) in [(per_slot * 4, 4), (per_slot * 3 + 1, 3), (per_slot * 2, 2), (per_slot - 1, 1), (0, 1)] {
        let p = plan_leaving(100, 1000, reserve + spare_ram);
        assert_eq!(p.ctx, 131_072, "spare RAM {spare_ram}");
        assert_eq!(parallel_of(&p), parallel, "spare RAM {spare_ram}");
    }
}

/// On the processor the weights, the cache, the states and the checkpoints are all in the one RAM the plan keeps a reserve of.
#[test]
fn on_the_processor_the_checkpoints_take_the_memory_of_the_context() {
    let reserve = crate::hardware::RAM_RESERVE_MIB;
    let (weights, state) = (1000, 20);
    let one_slot = weights + state + 2176;
    // With several slots every one of them has its state and its checkpoints; with one the engine is told nothing of them.
    let more = |slots: u64| slots * state * (1 + CHECKPOINTS_PER_SLOT) - state;
    for (parallel, extra) in [(4, more(4)), (3, more(4) - 1), (3, more(3)), (2, more(3) - 1), (2, more(2)), (1, more(2) - 1)] {
        let p = plan_on_the_processor(weights, state, reserve + one_slot + extra);
        assert_eq!(p.ctx, 131_072, "extra {extra}");
        assert_eq!(parallel_of(&p), parallel, "extra {extra}");
    }
}

fn visible(p: &EnginePlan) -> &str {
    env_of(p)["CUDA_VISIBLE_DEVICES"]
}

/// A card is added only to reach 64,000 tokens of context: the f16 cache (128k tokens) doesn't fit one 6 GB card next
/// to the weights, but the q8_0 one does, and that is enough: the second card is not taken for the f16 cache.
#[test]
fn a_card_is_added_only_if_the_context_needs_it() {
    let hw = pc(
        vec![nvidia(0, "NVIDIA GeForce RTX 3060", 6144, (8, 6), (12, 6)), nvidia(1, "NVIDIA GeForce RTX 3060", 6144, (8, 6), (12, 6))],
        32_768,
    );
    let p = general_plan(&hw, &[]).unwrap();
    assert_eq!(visible(&p), "0");
    assert!(has(&p.spec.args, ["-ctk", "q8_0"]) && p.ctx == 131_072, "one card with the q8_0 cache gives the whole target: {:?}", p.spec.args);
    let p = general_plan(&hw, &[0]).unwrap();
    assert_eq!(visible(&p), "1");
    assert_eq!(p.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(), [1]);
    let e = general_plan(&hw, &[0, 1]).unwrap_err().to_string();
    assert!(e.contains(&tr!("liberate", "released")), "{e}");
}

/// The cache of the test model (`kv_kib_token` 32) at q8_0 weighs 17 KiB a token. The weights that leave `free_mib` of
/// an 8 GB card for the cache, once the reserve and the model's state (53 MiB) are taken out.
fn weights_leaving(free_mib: u64) -> u64 {
    (8192 - crate::hardware::GPU_RESERVE_MIB - 53 - free_mib) << 20
}

/// The context the test model gets on the 3060 Ti alone with those weights.
fn context_on_one_card(weights_bytes: u64) -> u32 {
    general_plan_with_cache(&pc(vec![three_gpus().gpus[0].clone()], 65_536), &[], 32, weights_bytes).unwrap().ctx
}

/// `auto` reaches for 64,000 tokens, which with the context in steps of 4096 means 65,536 (61,440 is under it): a card
/// that leaves 41,000 to 49,000 tokens of cache is not enough, and a second one is taken, the GTX 1080.
#[test]
fn a_card_that_leaves_between_40000_and_60000_tokens_takes_a_second_one() {
    for free_mib in [700, 830] {
        let weights = weights_leaving(free_mib);
        assert!((40_000..60_000).contains(&context_on_one_card(weights)), "{free_mib} MiB");
        let p = general_plan_with_cache(&three_gpus(), &[], 32, weights).unwrap();
        assert_eq!(visible(&p), "0,1", "{free_mib} MiB");
        assert!(p.ctx >= 65_536, "{}", p.ctx);
    }
}

/// A card that gives 65,536 tokens or more is enough alone.
#[test]
fn a_card_that_gives_65536_tokens_or_more_stays_alone() {
    for free_mib in [1088, 1500, 3000] {
        let weights = weights_leaving(free_mib);
        assert!(context_on_one_card(weights) >= 65_536, "{free_mib} MiB");
        assert_eq!(visible(&general_plan_with_cache(&three_gpus(), &[], 32, weights).unwrap()), "0", "{free_mib} MiB");
    }
}

/// The edge: 61,440 tokens on one card take two cards, 65,536 take one.
#[test]
fn at_the_edge_61440_tokens_take_two_cards_and_65536_take_one() {
    let (below, at) = (weights_leaving(1087), weights_leaving(1088));
    assert_eq!((context_on_one_card(below), context_on_one_card(at)), (61_440, 65_536));
    assert_eq!(visible(&general_plan_with_cache(&three_gpus(), &[], 32, below).unwrap()), "0,1");
    assert_eq!(visible(&general_plan_with_cache(&three_gpus(), &[], 32, at).unwrap()), "0");
}

/// On the RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER a model that fits one card, with the context and the cache the three
/// would give, runs on the card with the highest compute capability alone.
#[test]
fn a_model_that_fits_one_card_runs_on_the_strongest() {
    let p = general_plan_with_cache(&three_gpus(), &[], 8, 2_740_937_888).unwrap();
    all_on_gpus(&p.spec.args);
    assert_eq!(visible(&p), "0");
    assert_eq!(p.gpus_used.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["NVIDIA GeForce RTX 3060 Ti"]);
    assert_eq!(p.ctx, 131_072);
    assert!(!p.spec.args.iter().any(|x| x == "-ctk"), "same cache type as on three cards: f16");
}

/// A model that doesn't fit one card takes the fewest cards (the count comes first), the fastest ones: the second is the
/// GTX 1080, not the GTX 1660 SUPER, which declares compute capability 7.5 but has no tensor cores and reads the prompt
/// five times slower. A third card joins only if two don't reach 64,000 tokens, and then they give the largest context.
#[test]
fn a_model_that_does_not_fit_one_card_takes_the_fewest() {
    let p = general_plan_with_cache(&three_gpus(), &[], 8, 8 << 30).unwrap();
    all_on_gpus(&p.spec.args);
    assert_eq!(visible(&p), "0,1");
    assert_eq!(p.gpus_used.len(), 2);
    assert_eq!(p.ctx, 131_072);
    // A cache that doesn't hold 128k tokens in the two cards but holds 64,000 or more: the two are enough, with the
    // context they give.
    let p = general_plan_with_cache(&three_gpus(), &[], 32, 13 << 30).unwrap();
    assert_eq!(visible(&p), "0,1");
    assert!((65_536..131_072).contains(&p.ctx), "{}", p.ctx);
    // Weights that leave the two cards room for less than 64,000 tokens: the third joins in.
    let p = general_plan_with_cache(&three_gpus(), &[], 32, 14 << 30).unwrap();
    assert_eq!(visible(&p), "0,1,2");
    assert_eq!(p.ctx, 131_072);
    // Not even the three reach 64,000: all of them, with the largest context there is.
    let p = general_plan_with_cache(&three_gpus(), &[], 32, 19_968 << 20).unwrap();
    assert_eq!(visible(&p), "0,1,2");
    assert!((32_768..65_536).contains(&p.ctx), "{}", p.ctx);
}

/// The catalog's models without a profile on the three cards: the 2B and the 4B on the 3060 Ti alone (the 4B with the
/// q8_0 cache and the context the image encoder leaves it).
#[test]
fn the_small_catalog_models_on_the_three_cards() {
    let paths = Paths { dist: real_paths().dist, engines: "x".into(), models: "x".into(), opencode: "x".into(), data: "x".into() };
    let file = load_models(&paths).unwrap();
    let on = |key: &str| {
        let p = general::plan(&file, &model_cfg(&file, key).unwrap(), &three_gpus(), &[], &Scope::default()).unwrap();
        (p.ctx, p.gpus.iter().map(|g| g.index).collect::<Vec<_>>())
    };
    assert_eq!(on("3.5-2b"), (262_144, vec![0]));
    assert_eq!(on("3.5-4b"), (253_952, vec![0]));
}

/// The card lent to another job stays out; the model goes to the fastest of the others (the 1080, not the 1660 SUPER),
/// and the context is computed on those.
#[test]
fn with_the_main_card_lent_the_next_one_is_used() {
    let p = general_plan_with_cache(&three_gpus(), &[0], 8, 2_740_937_888).unwrap();
    assert_eq!(visible(&p), "1");
    assert_eq!(p.ctx, 131_072);
    let p = general_plan_with_cache(&three_gpus(), &[0, 1], 8, 2_740_937_888).unwrap();
    assert_eq!(visible(&p), "2");
}

/// On Vulkan the engine's device numbers are not the PCI order of `Gpu::index` (the integrated card sits among them),
/// so the cards are not chosen: all of them stay visible.
#[test]
fn on_vulkan_all_the_cards_stay_visible() {
    let hw = pc(vec![other(0, "AMD Radeon RX 7800 XT", Vendor::Amd, 16_368), other(1, "AMD Radeon RX 6800", Vendor::Amd, 16_368)], 32_768);
    let p = general_plan_with_cache(&hw, &[], 8, 2_740_937_888).unwrap();
    all_on_gpus(&p.spec.args);
    assert_eq!(p.gpus_used.len(), 2);
}

/// What the user is told about where the model runs is the plan's: the memory counted is that of the cards chosen.
#[test]
fn the_reason_counts_the_memory_of_the_cards_the_plan_uses() {
    let mut t = Fake::small();
    t.catalog["models"]["4b"]["memory"]["kv_kib_token"] = 8.into();
    let f = t.save();
    let cfg = model_cfg(&f, "4b").unwrap();
    let located = general::evaluate(&f, &cfg, &three_gpus(), mango_common::Build::Cuda12, &Scope::default(), &[]);
    let reason = located.reason;
    assert_eq!(located.fit.map(|f| f.ctx), Some(131_072));
    assert!(reason.contains(&tr!("su 7,5 GB disponibili", "out of 7.5 GB available")), "{reason}");
    // the context is written as the settings write it, not as a raw number
    assert!(reason.contains(&tr!("per 128K token", "for 128K tokens")) && !reason.contains("131072"), "{reason}");
}

/// The catalog's context is the maximum of a model that does not say its own; below the agent's minimum (the integration
/// tests use 16384) it stays as it is.
#[test]
fn a_target_below_the_minimum_stays_its_own() {
    let mut t = Fake::small();
    t.catalog["ctx"] = 16_384.into();
    t.catalog["models"]["4b"].as_object_mut().unwrap().remove("ctx");
    let f = t.save();
    let p = build_plan(&t.paths, &f, None, 8080, &pc(vec![], 16_384), &[], |_, _, _| unreachable!()).unwrap();
    assert_eq!(p.ctx, 16_384);
}

#[test]
fn on_vulkan_a_single_card_is_not_released() {
    let hw = pc(vec![other(0, "AMD Radeon RX 7800 XT", Vendor::Amd, 16_368)], 32_768);
    let p = general_plan(&hw, &[]).unwrap();
    all_on_gpus(&p.spec.args);
    assert!(p.spec.env.is_empty());
    assert_eq!(p.gpus_used.len(), 1);
    let e = general_plan(&hw, &[0]).unwrap_err().to_string();
    assert!(e.contains(&tr!("non si può liberare una scheda singola", "a single card can't be released")) && !e.contains("Vulkan"), "{e}");
}

#[test]
fn if_it_does_not_fit_the_error_says_how_much_is_missing_and_what_to_do() {
    let e = general_plan(&pc(vec![], 6144), &[]).unwrap_err().to_string();
    assert_eq!(
        e,
        tr!(
            "Il modello «Qwen3.5-4B» non ci sta in questo computer: servono almeno 3,1 GB (pesi e cache per 32K token) e la RAM ne ha 2,0. Scegli un modello più piccolo.",
            "The model «Qwen3.5-4B» doesn't fit on this computer: at least 3.1 GB are needed (weights and cache for 32K tokens) and the RAM has 2.0. Choose a smaller model."
        )
    );
    // a 2 GiB card doesn't count; a 3 GiB one does, with the most it can give: 3072 less what the driver keeps (180) and what the
    // engine needs before a request (200)
    let e = general_plan(&pc(vec![nvidia(0, "NVIDIA GeForce GTX 1050", 3072, (6, 1), (12, 6))], 6144), &[]).unwrap_err().to_string();
    assert!(e.contains(&tr!("le schede video ne hanno 2,6 e la RAM 2,0", "the graphics cards have 2.6 and the RAM 2.0")), "{e}");
}

/// A 4 GB card (GTX 1650): the 2B, without the image encoder, is the one that fits on it, with a large context; the 4B
/// runs on the processor.
#[test]
fn a_4gb_card_takes_the_2b() {
    let c = recommendations(&pc(vec![nvidia(0, "NVIDIA GeForce GTX 1650", 4096, (7, 5), (12, 6))], 16_384));
    assert_eq!(c["3.5-2b"].placement, Some(Placement::Gpu), "{:?}", c["3.5-2b"]);
    assert!(c["3.5-2b"].context >= 65_536, "{:?}", c["3.5-2b"]);
    assert_eq!(c["3.5-4b"].placement, Some(Placement::Cpu), "{:?}", c["3.5-4b"]);
    assert!(c["3.5-2b"].fastest, "{:?}", c["3.5-2b"]);
}

/// TOQ is only on request: on a big NVIDIA card where it fits, it is never the fastest proposed.
#[test]
fn toq_is_never_proposed_as_the_fastest() {
    let c = recommendations(&pc(vec![nvidia(0, "NVIDIA GeForce RTX 4090", 24_576, (8, 9), (12, 8))], 65_536));
    assert!(c["toq"].on_request, "{:?}", c["toq"]);
    assert!(!c["toq"].fastest, "{:?}", c["toq"]);
    assert!(c.values().any(|r| r.fastest), "{c:?}");
}

/// The card is too small for the model: it runs entirely on the processor, with the processor-only build and the cards
/// empty. Never a part here and a part there.
#[test]
fn when_the_card_is_not_enough_it_runs_entirely_on_the_processor() {
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce GTX 1050", 3072, (6, 1), (12, 6))], 16_384);
    let p = general_plan(&hw, &[]).unwrap();
    all_on_cpu(&p);
    assert!(p.spec.exe.parent().unwrap().ends_with("b12986-cpu"), "{:?}", p.spec.exe);
    assert_eq!(p.ctx, 131_072);
    // Cards lent to another job don't touch a model that runs on the processor.
    let p = general_plan(&hw, &[0]).unwrap();
    all_on_cpu(&p);
}

/// A model that fits only on the two cards together, with one lent to another job, stays on the cards: it doesn't fit
/// on the one left, and says so, instead of ending up on the processor.
#[test]
fn with_a_card_lent_the_gpu_model_does_not_go_to_the_processor() {
    let mut t = Fake::small();
    t.catalog["models"]["4b"]["files"][0]["size"] = (8u64 << 30).into();
    let f = t.save();
    let two = pc(vec![nvidia(0, "A", 8192, (8, 6), (12, 6)), nvidia(1, "B", 8192, (8, 6), (12, 6))], 32_768);
    let p = build_plan(&t.paths, &f, None, 8080, &two, &[], |_, _, _| unreachable!()).unwrap();
    all_on_gpus(&p.spec.args);
    assert_eq!(env_of(&p)["CUDA_VISIBLE_DEVICES"], "0,1");
    let e = build_plan(&t.paths, &f, None, 8080, &two, &[0], |_, _, _| unreachable!()).unwrap_err().to_string();
    assert!(
        e.contains(&tr!("non ci sta nelle schede video rimaste", "doesn't fit in the remaining graphics cards")) && e.contains(&tr!("prestate", "lent")),
        "{e}"
    );
}

#[test]
fn the_general_engine_missing_gives_a_clear_error() {
    let t = Fake::small();
    std::fs::remove_dir_all(t.paths.engines.join("llamacpp")).unwrap();
    let f = t.save();
    let e = build_plan(&t.paths, &f, None, 8080, &pc(vec![], 16_384), &[], |_, _, _| unreachable!()).unwrap_err().to_string();
    assert!(e.contains(&tr!("Manca il motore", "The engine that runs the model is missing")) && e.contains("llamacpp") && e.contains("cpu"), "{e}");
}

/// A downloaded engine lives in `<engines>/<engine>/<version>-<build>/`, with the version from the engine catalog.
#[test]
fn the_downloaded_engine_is_found_by_build() {
    let t = Fake::small();
    std::fs::remove_dir_all(t.paths.engines.join("llamacpp").join("b12986-cuda-12")).unwrap();
    let d = installed_engine(&t.paths, "llamacpp", mango_common::Build::Vulkan).unwrap();
    assert!(d.ends_with("b12986-vulkan"), "{d:?}");
    assert!(installed_engine(&t.paths, "llamacpp", mango_common::Build::Cuda12).is_none());
}

// --- the recommended models ------------------------------------------------------------------------

fn recommendations(hw: &Hardware) -> BTreeMap<String, Recommendation> {
    recommended(&real_paths(), hw).unwrap().into_iter().map(|c| (c.model.clone(), c)).collect()
}

/// A model on the processor says how fast it writes, from what each token reads: the catalog's real files on a PC without cards.
/// On cards it says nothing (the page shows the speed only where it is slower than one reads).
#[test]
fn a_model_on_the_processor_says_how_fast_it_writes() {
    let c = recommendations(&pc(vec![], 65_536));
    assert_eq!((c["3.6"].placement, c["3.6"].speed), (Some(Placement::Cpu), Some(Speed::Fair)), "{:?}", c["3.6"]);
    assert_eq!((c["3.8"].placement, c["3.8"].speed), (Some(Placement::Cpu), Some(Speed::Slow)), "dense: every weight is read for each token");
    assert_eq!(c["3.5-4b"].speed, Some(Speed::Fair));
    assert!(recommendations(&three_gpus()).values().all(|r| r.speed.is_none()));
}

/// The bytes of Bonsai 2's files for official llama.cpp: the `Q2_0` weights and the image encoder.
const BONSAI_Q2_0: u64 = 7_626_008_928 + 629_246_976;

/// On 16 GB of RAM the small model and Bonsai 2 fit; without the three-GPU profile Bonsai 2 downloads only the `Q2_0` weights.
#[test]
fn on_a_cpu_with_16gb_the_small_model_and_bonsai_fit() {
    let c = recommendations(&pc(vec![], 16_384));
    for k in ["3.5-4b", "bonsai2"] {
        assert!(c[k].placement == Some(Placement::Cpu) && c[k].context >= 32_768 && c[k].reason.contains(&tr!("nella RAM", "in RAM")), "{k}: {:?}", c[k]);
    }
    assert_eq!(c["bonsai2"].bytes, BONSAI_Q2_0);
    for k in ["3.6", "3.8", "lfm", "toq"] {
        assert!(c[k].placement.is_none() && c[k].context == 0 && !c[k].reason.is_empty(), "{k}: {:?}", c[k]);
    }
    assert!(
        c["3.6"].reason.contains(&tr!("non ci sta in questo computer", "doesn't fit on this computer")) && c["3.6"].reason.contains(&tr!("la RAM ne ha", "the RAM has")),
        "{}",
        c["3.6"].reason
    );
    assert!(c["toq"].reason.contains(&tr!("solo sul motore «toq»", "only runs on the engine «toq»")), "{}", c["toq"].reason);
}

#[test]
fn with_a_24gb_card_all_the_models_fit() {
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4090", 24_564, (8, 9), (12, 6))], 65_536);
    let c = recommendations(&hw);
    let file = load_models(&real_paths()).unwrap();
    for k in LOCAL_ORDER {
        let max = model_cfg(&file, k).unwrap().max_context(&file);
        assert!(c[k].placement == Some(Placement::Gpu) && (131_072.min(max)..=max).contains(&c[k].context) && !c[k].profile, "{k}: {:?}", c[k]);
    }
    assert_eq!((c["3.6"].context, c["ling"].context), (262_144, 131_072), "no cap above the model's own maximum");
    assert!(c["toq"].reason.contains(&tr!("col suo motore", "its own engine")) && !c["toq"].reason.contains("toq"), "{}", c["toq"].reason);
    // the context as the interface writes it, never in tokens
    let k = format!("{}K", (c["toq"].context + 512) / 1024);
    assert!(c["toq"].reason.contains(&k) && !c["toq"].reason.contains("token"), "{}", c["toq"].reason);
    assert_eq!(c["bonsai2"].bytes, BONSAI_Q2_0);
}

/// An 8 GB card and 32 GB of RAM: Bonsai 2 (7.6 GB) and Qwen3.6 (17 GB) don't fit on the card and run on the
/// processor; the 4B fits on the card with the image encoder and a large context; Ling fits too and is
/// the fastest (a MoE that reads fewer weights per token than the 4B; the 2B is for smaller cards); TOQ, which only has
/// the cards' engine, doesn't fit.
#[test]
fn an_8gb_card_and_32gb_of_ram() {
    let c = recommendations(&pc(vec![nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6), (12, 6))], 32_768));
    for k in ["bonsai2", "3.6", "3.8", "lfm"] {
        assert!(c[k].placement == Some(Placement::Cpu) && c[k].reason.contains(&tr!("gira sul processore", "runs on the processor")), "{k}: {:?}", c[k]);
    }
    assert_eq!((c["3.5-4b"].placement, c["3.5-4b"].context), (Some(Placement::Gpu), 253_952), "{:?}", c["3.5-4b"]);
    assert!(c["toq"].placement.is_none(), "{:?}", c["toq"]);
    assert_eq!((c["ling"].placement, c["ling"].context), (Some(Placement::Gpu), 131_072), "{:?}", c["ling"]);
    assert_eq!(c.values().filter(|c| c.fastest).map(|c| c.model.as_str()).collect::<Vec<_>>(), ["ling"]);

    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6), (12, 6))], 32_768);
    for k in ["bonsai2", "3.6"] {
        all_on_cpu(&real_plan(k, &hw).0);
    }
    all_on_gpus(&real_plan("3.5-4b", &hw).0.spec.args);
}

/// Three cards (22 GB in all) without a profile: every model goes on the cards, Qwen3.6 and Qwen3.8 too. The fastest is Ling,
/// on the cards and with the fewest weights read per token (a MoE with 1.3 billion active parameters); the 2B is for smaller cards.
#[test]
fn three_cards_without_a_profile() {
    let hw = pc(vec![nvidia(0, "A", 8192, (8, 6), (12, 6)), nvidia(1, "B", 8192, (6, 1), (12, 6)), nvidia(2, "C", 6144, (7, 5), (12, 6))], 65_536);
    let c = recommendations(&hw);
    for k in ["3.6", "3.8", "bonsai2", "toq", "lfm", "ling", "3.5-4b", "3.5-2b"] {
        assert_eq!(c[k].placement, Some(Placement::Gpu), "{k}: {:?}", c[k]);
    }
    assert_eq!(c.values().filter(|c| c.fastest).map(|c| c.model.as_str()).collect::<Vec<_>>(), ["ling"]);
    let (p, _, _d) = real_plan("bonsai2", &hw);
    all_on_gpus(&p.spec.args);
    // Bonsai 2 (8.9 GB with the encoder) needs two of the three cards for 64,000 tokens: the fastest two.
    assert_eq!(env_of(&p)["CUDA_VISIBLE_DEVICES"], "0,1");
}

/// Without cards and without enough RAM there is no fastest to propose.
#[test]
fn if_nothing_fits_there_is_no_fastest() {
    assert!(recommendations(&pc(vec![], 4096)).values().all(|c| c.placement.is_none() && !c.fastest));
}

/// The cards' profiles start the model entirely on the cards: explicit `-ngl` (which also turns off the `-fit` of the
/// engines that have it) and no option that brings weights to RAM.
#[test]
fn the_cards_profiles_keep_everything_on_the_cards() {
    let mut seen = 0;
    let mut folders = vec![real_paths().dist.join("profiles")];
    while let Some(d) = folders.pop() {
        for e in std::fs::read_dir(&d).unwrap().map(Result::unwrap) {
            let f = e.path();
            if f.is_dir() {
                folders.push(f);
                continue;
            }
            if f.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let p: Profile = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
            assert_eq!(p.placement(), Placement::Gpu, "{}", p.id);
            assert!(has(&p.args, ["-ngl", "999"]), "{}: {:?}", p.id, p.args);
            let to_cpu = ["-dev", "--device", "-ot", "--override-tensor", "-cmoe", "--cpu-moe", "-ncmoe", "--n-cpu-moe", "--n-cpu-ffn"];
            assert!(!p.args.iter().any(|x| to_cpu.contains(&x.as_str())), "{}: {:?}", p.id, p.args);
            seen += 1;
        }
    }
    assert!(seen >= 6, "{seen}");
}

/// TOQ without a profile: on every NVIDIA PC that supports it with its engine, with the context memory leaves (image
/// encoder included); on CPU, Vulkan and small cards no, with the reason.
#[test]
fn toq_on_every_nvidia_pc_that_supports_it() {
    let n = |i, name, mib, cc| nvidia(i, name, mib, cc, (12, 6));
    let c = recommendations(&pc(vec![n(0, "NVIDIA GeForce RTX 3060", 12_288, (8, 6))], 32_768));
    assert!(c["toq"].placement == Some(Placement::Gpu) && (32_768..131_072).contains(&c["toq"].context), "{:?}", c["toq"]);
    // Two 8 GB cards hold 120k without images (`split.rs`); the encoder on the main one takes context away, on the
    // third card it doesn't.
    let c = recommendations(&pc(vec![n(0, "A", 8192, (8, 6)), n(1, "B", 8192, (8, 6))], 32_768));
    assert!(c["toq"].placement.is_some() && (32_768..122_880).contains(&c["toq"].context), "{:?}", c["toq"]);
    let c = recommendations(&pc(vec![n(0, "A", 8192, (8, 6)), n(1, "B", 8192, (8, 6)), n(2, "C", 8192, (8, 6))], 32_768));
    assert_eq!((c["toq"].placement, c["toq"].context), (Some(Placement::Gpu), 122_880), "{:?}", c["toq"]);
    assert_eq!(c["toq"].bytes, 9_489_952_128 + 927_607_488);

    let c = recommendations(&pc(vec![n(0, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6))], 32_768));
    assert!(c["toq"].placement.is_none() && c["toq"].reason.contains(&tr!("non basta", "is not enough")), "{:?}", c["toq"]);
    let old = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4090", 24_564, (8, 9), (11, 8))], 65_536);
    let amd = pc(vec![other(0, "AMD Radeon RX 7900 XTX", Vendor::Amd, 24_560)], 65_536);
    for hw in [pc(vec![], 65_536), old, amd] {
        let c = recommendations(&hw);
        assert!(c["toq"].placement.is_none() && c["toq"].reason.contains(&tr!("solo sul motore «toq»", "only runs on the engine «toq»")), "{:?}", c["toq"]);
    }
}

/// A profile without a measurement date (a tune put together, not yet measured) says so, without inventing a date.
#[test]
fn a_profile_not_yet_measured_says_so() {
    let mut t = Fake::new();
    t.profile["measurements"] = serde_json::json!({ "note": "to be measured" });
    t.save();
    let c = recommended(&t.paths, &three_gpus()).unwrap();
    assert!(c[0].placement.is_some() && c[0].profile && c[0].reason.contains(&tr!("non ancora misurato", "not measured yet")), "{}", c[0].reason);
    assert!(!c[0].reason.contains(&tr!("misurato il", "measured on")), "{}", c[0].reason);
}

#[test]
fn on_three_gpus_every_local_model_has_its_profile() {
    let c = recommendations(&three_gpus());
    assert_eq!(c["toq"].context, 122_880);
    assert_eq!(c["3.8"].context, 92_160);
    assert_eq!(c["qwen4"].context, 131_072);
    for k in ["toq", "3.6", "qwen4", "3.8", "lfm", "bonsai2"] {
        assert!(c[k].placement == Some(Placement::Gpu) && c[k].profile && !c[k].reason.contains("3060ti-1080-1660s"), "{k}: {:?}", c[k]);
    }
    // The small model has no profile: on the three GPUs the general plan applies.
    assert!(c["3.5-4b"].placement == Some(Placement::Gpu) && c["3.5-4b"].reason.starts_with(&tr!("Ci sta", "It fits")), "{:?}", c["3.5-4b"]);
}

/// Qwen4 on the three cards runs with prism2, on the build of that engine for the GTX 16 family (the 1660 SUPER is the only
/// Turing card), which the profile reaches by saying `cuda-12`.
#[test]
fn qwen4_on_the_three_cards_runs_on_the_gtx_16_build_of_prism2() {
    let paths = real_paths();
    let file = load_models(&paths).unwrap();
    let cfg = model_cfg(&file, "qwen4").unwrap();
    let setup = setup_for(&paths, "qwen4", &cfg, &three_gpus(), &Choices::default()).unwrap();
    assert_eq!((setup.engine(), setup.build()), ("prism2", Build::Cuda12Gtx16));
}

/// Qwen4's second file is a table the engine keeps on the processor and reads from the disk row by row: the cards hold the
/// first file and the cache, so a 24 GB card takes the model with its whole context (counted with the table, 27 GiB, it
/// would not), and on a PC without cards it does not take RAM either: 32 GB run it.
#[test]
fn qwen4_without_a_profile_counts_the_cards_without_its_table() {
    let c = recommendations(&pc(vec![nvidia(0, "NVIDIA GeForce RTX 4090", 24_564, (8, 9), (12, 6))], 65_536));
    assert_eq!((c["qwen4"].placement, c["qwen4"].context), (Some(Placement::Gpu), 131_072), "{:?}", c["qwen4"]);
    assert_eq!(c["qwen4"].bytes, 17_214_963_808 + 11_520_258_240 + 899_283_200, "the download is every file");
    let c = recommendations(&pc(vec![nvidia(0, "NVIDIA GeForce RTX 4080", 16_376, (8, 9), (12, 6))], 65_536));
    assert_eq!(c["qwen4"].placement, Some(Placement::Cpu), "16 GiB of weights and the cache do not fit 16 GB");
    let c = recommendations(&pc(vec![], 65_536));
    assert_eq!(c["qwen4"].placement, Some(Placement::Cpu), "{:?}", c["qwen4"]);
    assert!(c["qwen4"].speed.is_some());
    let c = recommendations(&pc(vec![], 32_768));
    assert_eq!(c["qwen4"].placement, Some(Placement::Cpu), "the table is not RAM: {:?}", c["qwen4"]);
}

/// The behavior on the RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER doesn't change: for every local model of the real catalog and profiles (`launcher/`),
/// `plan()` gives the arguments, environment and cards recorded in
/// `3060ti-1080-1660s-expected.json`.
#[test]
fn three_gpus_have_the_recorded_plan() {
    let launcher = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../launcher");
    let expected: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/3060ti-1080-1660s-expected.json")).unwrap()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let paths = Paths { dist: launcher.canonicalize().unwrap(), engines: r.join("engines"), models: r.join("models"), opencode: r.join("opencode"), data: r.join("data") };
    let file = load_models(&paths).unwrap();
    let hw = three_gpus();
    let mut seen = 0;
    for key in file.models.keys() {
        let cfg = model_cfg(&file, key).unwrap();
        if cfg.cloud.is_some() {
            continue;
        }
        // Only the models that have a three-GPU profile: the others have the general plan, tested separately.
        let Setup::Profile(a) = setup_for(&paths, key, &cfg, &hw, &Choices::default()).unwrap() else { continue };
        for f in cfg.files_needed(&a.engine) {
            let p = paths.models.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        }
        let exe = paths.engines.join(&a.engine);
        std::fs::create_dir_all(&exe).unwrap();
        std::fs::write(exe.join("llama-server.exe"), b"").unwrap();
        // The models of the three-GPU profiles have the cards written by hand or `-ts`: the GGUF isn't read.
        let plan = build_plan(&paths, &file, Some(key), 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
        let subst = |s: String| {
            s.replace(&paths.models.display().to_string(), "<models>")
                .replace(&paths.engines.display().to_string(), "<engines>")
                .replace(&paths.data.display().to_string(), "<data>")
                .replace(&paths.dist.display().to_string(), "<dist>")
                .replace('\\', "/")
        };
        let env: BTreeMap<String, String> = plan.spec.env.iter().map(|(k, v)| (k.clone(), subst(v.clone()))).collect();
        let today = serde_json::json!({
            "exe": subst(plan.spec.exe.display().to_string()),
            "args": plan.spec.args.iter().map(|a| subst(a.clone())).collect::<Vec<_>>(),
            "env": env,
            "ctx": plan.ctx,
            "label": plan.label,
            "images": plan.images,
            "gpus": plan.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(),
            "gguf": subst(plan.gguf.display().to_string()),
            "shutdown_post": plan.spec.shutdown_post.as_ref().map(|c| serde_json::json!([c.url, c.timeout_s])),
        });
        assert_eq!(today, expected[key], "model «{key}»");
        seen += 1;
    }
    assert_eq!(seen, expected.as_object().unwrap().len(), "every expected model has its profile");
}

// --- without a three-GPU profile, with the real catalog and profiles -----------------------------------------------

/// The plan of `key` on `hw` with the real catalog and profiles (`launcher/`): the files its engine opens (empty) and
/// the engine installed as the download puts it. The GGUF's shape is TOQ's.
fn real_plan(key: &str, hw: &Hardware) -> (EnginePlan, Paths, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let paths = Paths { dist: real_paths().dist, engines: r.join("engines"), models: r.join("models"), opencode: r.join("o"), data: r.join("data") };
    let file = load_models(&paths).unwrap();
    let cfg = model_cfg(&file, key).unwrap();
    let a = setup_for(&paths, key, &cfg, hw, &Choices::default()).unwrap();
    for f in cfg.files_needed(a.engine()) {
        let p = paths.models.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"").unwrap();
    }
    let version = if a.engine() == "toq" { "35e7256" } else { "b12986" };
    // The processor build too: a model that ends up on the processor of a PC with cards runs with it.
    for build in [a.build().as_str(), "cpu"] {
        let exe = paths.engines.join(a.engine()).join(format!("{version}-{build}"));
        std::fs::create_dir_all(&exe).unwrap();
        std::fs::write(exe.join("llama-server.exe"), b"").unwrap();
    }
    let plan = build_plan(&paths, &file, Some(key), 8080, hw, &[], |_, _, _| Ok(qwen38_27b())).unwrap();
    (plan, paths, dir)
}

/// Bonsai 2 without a profile runs with official llama.cpp and the `Q2_0` weights, on CPU, CUDA and Vulkan.
#[test]
fn bonsai_without_a_profile_uses_q2_0_with_the_official_engine() {
    let cpu = pc(vec![], 32_768);
    let cuda = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4070 Ti SUPER", 16_376, (8, 9), (12, 6))], 32_768);
    let vulkan = pc(vec![other(0, "AMD Radeon RX 7800 XT", Vendor::Amd, 16_368)], 32_768);
    for (hw, build) in [(cpu, "cpu"), (cuda, "cuda-12"), (vulkan, "vulkan")] {
        let (p, paths, _d) = real_plan("bonsai2", &hw);
        assert_eq!(p.gguf, paths.models.join("Ternary-Bonsai-2-27B-gguf/Ternary-Bonsai-2-27B-Q2_0.gguf"), "{build}");
        assert!(p.spec.exe.parent().unwrap().ends_with(std::path::Path::new("llamacpp").join(format!("b12986-{build}"))), "{:?}", p.spec.exe);
        assert!(p.images && p.ctx >= 32_768, "{build}: ctx {}", p.ctx);
    }
    // On the three GPUs the profile stays, with the prism engine's `PQ2_0` weights (`three_gpus_have_the_same_plan_as_before`).
}

/// TOQ without a profile on a single card: `toq` engine, layers and context from memory, encoder on the same card.
#[test]
fn toq_on_a_single_card() {
    let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4090", 24_564, (8, 9), (13, 5))], 65_536);
    let (p, paths, _d) = real_plan("toq", &hw);
    let e = env_of(&p);
    assert!(p.spec.exe.starts_with(paths.engines.join("toq").join("35e7256-cuda-12")), "{:?}", p.spec.exe);
    assert_eq!((e["CUDA_VISIBLE_DEVICES"], e["MTMD_BACKEND_DEVICE"]), ("0", "CUDA0"));
    assert!(!e.contains_key("LLAMA_LAYER_DEVICES"), "{e:?}");
    assert_eq!(p.ctx, 131_072);
    let a = &p.spec.args;
    for pair in [["-wgt", "1"], ["-sm", "layer"], ["-ctk", "q8_0"], ["-ctv", "q8_0"], ["-ub", "512"], ["--image-min-tokens", "1024"]] {
        assert!(has(a, pair), "{pair:?} in {a:?}");
    }
    assert!(a.iter().any(|x| x == "--mmproj") && a.iter().any(|x| x == "--cache-disk"), "{a:?}");
    assert!(!a.iter().any(|x| x == "--spec-type"), "MTP off: {a:?}");
}

/// Three equal cards (not the three-GPU profile's): the model on two, the encoder on the third, like that profile.
#[test]
fn toq_on_three_cards_puts_the_encoder_on_the_third() {
    let n = |i, name| nvidia(i, name, 8192, (8, 6), (12, 6));
    let hw = pc(vec![n(0, "NVIDIA GeForce RTX 3070"), n(1, "NVIDIA GeForce RTX 3070"), n(2, "NVIDIA GeForce RTX 3070")], 65_536);
    let (p, _paths, _d) = real_plan("toq", &hw);
    let e = env_of(&p);
    assert_eq!((e["CUDA_VISIBLE_DEVICES"], e["MTMD_BACKEND_DEVICE"], e["LLAMA_LAYER_DEVICES"]), ("0,1,2", "CUDA2", MAP_A));
    assert_eq!(p.ctx, 122_880);
    assert_eq!(p.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>(), [0, 1, 2]);
}

/// On the three GPUs of the profile the automatic split with images rebuilds the profile's measured
/// environment for TOQ (model on the 3060 Ti and the 1660 SUPER, encoder on the 1080).
#[test]
fn on_the_three_gpus_the_automatic_encoder_is_the_profiles() {
    let mut t = Fake::new().without_gpu_env();
    std::fs::write(t.paths.models.join("mm.gguf"), b"").unwrap();
    t.toq()["mmproj"] = "mm.gguf".into();
    let e = env_of(&make_plan(&t, &three_gpus()).unwrap()).into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
    let profile: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(real_paths().dist.join("profiles/3060ti-1080-1660s/toq.json")).unwrap()).unwrap();
    for k in ["CUDA_VISIBLE_DEVICES", "MTMD_BACKEND_DEVICE", "LLAMA_LAYER_DEVICES"] {
        assert_eq!(e[k], profile["env"][k].as_str().unwrap(), "{k}");
    }
}

/// TOQ's shape in the catalog splits like the one read from the GGUF (the fixture): the verdict before downloading is
/// the plan's.
#[test]
fn the_catalog_shape_splits_like_the_gguf() {
    let file = load_models(&real_paths()).unwrap();
    let cfg = model_cfg(&file, "toq").unwrap();
    let estimated = cfg.shape("q8_0", "q8_0").unwrap().unwrap();
    let real = qwen38_27b();
    assert_eq!(estimated.layers.iter().map(|l| (l.kind, l.weight_bytes, l.cache_bytes_per_token)).collect::<Vec<_>>(),
        real.layers.iter().map(|l| (l.kind, l.weight_bytes, l.cache_bytes_per_token)).collect::<Vec<_>>());
    assert_eq!((estimated.output_bytes, estimated.mtp.clone()), (real.output_bytes, real.mtp.clone()));
    let n = |i, mib, cc| nvidia(i, "S", mib, cc, (12, 6));
    let test_pcs = [
        vec![n(0, 24_564, (8, 9))],
        vec![n(0, 12_288, (8, 6))],
        vec![n(0, 8192, (8, 6)), n(1, 8192, (8, 6))],
        vec![n(0, 6144, (7, 5)), n(1, 6144, (7, 5)), n(2, 6144, (7, 5))],
        three_gpus().gpus,
    ];
    for gpus in test_pcs {
        for enc in [0, cfg.encoder_bytes()] {
            let a = split::partition(&gpus, &estimated, 131_072, false, enc).map(|p| (p.gpus, p.ctx, p.encoder)).map_err(|e| e.to_string());
            let b = split::partition(&gpus, &real, 131_072, false, enc).map(|p| (p.gpus, p.ctx, p.encoder)).map_err(|e| e.to_string());
            assert_eq!(a, b, "{gpus:?}");
        }
    }
}

/// For every model, with every engine that can start it, the weights the engine opens and the encoder are among the
/// files downloaded for that engine; and Bonsai 2 downloads a single weights file.
#[test]
fn every_engine_downloads_the_files_it_opens() {
    let paths = real_paths();
    let file = load_models(&paths).unwrap();
    for key in file.local() {
        let cfg = model_cfg(&file, key).unwrap();
        let profiles = std::fs::read_dir(paths.dist.join("profiles")).unwrap().flatten().filter(|d| d.path().is_dir()).flat_map(|d| std::fs::read_dir(d.path()).unwrap().flatten());
        let mut engines: Vec<String> = profiles
            .filter_map(|f| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(f.path()).unwrap()).ok())
            .filter(|p| p["model"] == key)
            .map(|p| p["engine"].as_str().unwrap().to_string())
            .collect();
        match cfg.requires_engine.as_deref() {
            None => engines.push(catalog::GENERAL_ENGINE.into()),
            Some(m) if mango_common::download::takes_general_plan(&paths, m) => engines.push(m.into()),
            Some(_) => {}
        }
        assert!(!engines.is_empty(), "«{key}» has no engine");
        for m in &engines {
            let downloaded: Vec<&str> = cfg.files_for(m).map(|f| f.path.as_str()).collect();
            for rel in [cfg.gguf_for(m), cfg.mmproj.as_deref()].into_iter().flatten() {
                assert!(downloaded.contains(&rel), "«{key}» with {m}: {rel} is not among {downloaded:?}");
            }
        }
    }
    let b = model_cfg(&file, "bonsai2").unwrap();
    let weights = |m| b.files_for(m).filter(|f| Some(f.path.as_str()) != b.mmproj.as_deref()).map(|f| (f.path.clone(), f.size)).collect::<Vec<_>>();
    assert_eq!(weights("llamacpp"), [("Ternary-Bonsai-2-27B-gguf/Ternary-Bonsai-2-27B-Q2_0.gguf".to_string(), 7_626_008_928)]);
    assert_eq!(weights("prism"), [("Ternary-Bonsai-2-27B-gguf/Ternary-Bonsai-2-27B-PQ2_0.gguf".to_string(), 7_206_168_928)]);
    assert_eq!(file.models["bonsai2"]["files"][0]["sha256"], "4f99aed01b8a877e153f9aa6569a4440fe17c59701cc0953e36d7f460549e70e");
}

/// Tests on the real machine (real cards and files): not part of the normal `cargo test`.
/// `MANGO_DIST=<dist> cargo test -p engine-cfg -- --ignored --nocapture`
mod real {
    use super::*;

    /// An HTTP/1.1 request on the local port; returns (status, body).
    fn http(port: u16, method: &str, path: &str, body: &str) -> std::io::Result<(u16, String)> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port))?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(300)))?;
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )?;
        let mut r = String::new();
        s.read_to_string(&mut r)?;
        let (head, rest) = r.split_once("\r\n\r\n").unwrap_or((&r, ""));
        let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        Ok((status, rest.to_string()))
    }

    /// Base64 of `data`, to send an image to the engine in a `data:` URL.
    fn base64(data: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        data.chunks(3)
            .flat_map(|c| {
                let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
                (0..4).map(move |i| if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
            })
            .collect()
    }

    #[test]
    fn the_images_base64() {
        assert_eq!([base64(b"Man"), base64(b"Ma"), base64(b"M"), base64(b"")], ["TWFu", "TWE=", "TQ==", ""]);
    }

    /// A model of the real catalog started without a profile, with the plan the app would make on any PC:
    /// starts the real engine and answers, and if there is an
    /// image it reads it.
    /// - `MANGO_TEST_ENGINES`: engines folder (`llamacpp/b12986-<build>/`, `toq/`...);
    /// - `MANGO_TEST_MODELS`: models folder;
    /// - `MANGO_TEST_MODEL`: the model key (`3.5-4b` if missing);
    /// - `MANGO_TEST_GPUS`: `no` = the PC without cards (CPU build); otherwise the real cards, with a name no
    ///   profile recognizes;
    /// - `MANGO_TEST_EXCLUDED`: cards to leave out (PCI indexes separated by commas, like a `release`);
    /// - `MANGO_TEST_IMAGE`, `MANGO_TEST_EXPECTED`: an image with a text, and the text the answer must contain.
    #[test]
    #[ignore = "starts a real model (MANGO_TEST_* variables)"]
    fn outside_the_profile_a_model_starts_and_answers() {
        let var = |n: &str| std::path::PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} is missing")));
        let data = tempfile::tempdir().unwrap();
        let paths = Paths {
            dist: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../launcher").canonicalize().unwrap(),
            engines: var("MANGO_TEST_ENGINES"),
            models: var("MANGO_TEST_MODELS"),
            opencode: "o".into(),
            data: data.path().to_path_buf(),
        };
        let key = std::env::var("MANGO_TEST_MODEL").unwrap_or_else(|_| "3.5-4b".into());
        let mut hw = detect_bare().unwrap();
        match std::env::var("MANGO_TEST_GPUS").as_deref() {
            Ok("no") => hw.gpus.clear(),
            _ => hw.gpus.iter_mut().for_each(|g| g.name.push_str(" (test)")),
        }
        let excluded: Vec<u32> = std::env::var("MANGO_TEST_EXCLUDED").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(|s| s.trim().parse().unwrap()).collect();
        let image = std::env::var("MANGO_TEST_IMAGE").ok().map(|f| (base64(&std::fs::read(&f).unwrap()), std::env::var("MANGO_TEST_EXPECTED").expect("MANGO_TEST_EXPECTED is missing")));
        let port = mango_common::free_port(18_080).unwrap();
        let file = load_models(&paths).unwrap();
        let p = build_plan(&paths, &file, Some(&key), port, &hw, &excluded, gguf::read_shape).unwrap();
        println!("{} {}", p.spec.exe.display(), p.spec.args.join(" "));
        for (k, v) in &p.spec.env {
            println!("  {k}={v}");
        }
        println!("ctx {}  cards: {:?}", p.ctx, p.gpus_used.iter().map(|g| g.index).collect::<Vec<_>>());

        let log = std::fs::File::create(paths.data.join("engine.log")).unwrap();
        let mut child = std::process::Command::new(&p.spec.exe)
            .args(&p.spec.args)
            .envs(p.spec.env.iter().cloned())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let outcome = std::panic::catch_unwind(|| {
            let start = std::time::Instant::now();
            loop {
                if http(port, "GET", "/health", "").is_ok_and(|(s, _)| s == 200) {
                    break;
                }
                assert!(start.elapsed().as_secs() < 300, "the engine is not ready in 300 s");
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            // The request the agent sends after a tool's result, as captured from the integration test, asking for a short answer.
            let fixture: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/requests/tool-result.json")).unwrap()).unwrap();
            let request = serde_json::json!({ "messages": fixture["messages"], "tools": fixture["tools"], "max_tokens": 16, "temperature": 0, "chat_template_kwargs": { "enable_thinking": false } });
            let (status, body) = http(port, "POST", "/v1/chat/completions", &request.to_string()).unwrap();
            assert_eq!(status, 200, "{body}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
            let text = v["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_string();
            println!("answer: {text:?}");
            assert!(!text.trim().is_empty(), "{body}");
            if let Some((b64, expected)) = &image {
                let request = serde_json::json!({
                    "messages": [{ "role": "user", "content": [
                        { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{b64}") } },
                        { "type": "text", "text": "What text is in the image? Answer with the text only." } ] }],
                    "max_tokens": 32, "temperature": 0, "chat_template_kwargs": { "enable_thinking": false } });
                let (status, body) = http(port, "POST", "/v1/chat/completions", &request.to_string()).unwrap();
                assert_eq!(status, 200, "{body}");
                let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
                let text = v["choices"][0]["message"]["content"].as_str().unwrap_or_default();
                println!("image: {text:?}");
                assert!(text.contains(expected.as_str()), "expected {expected:?}: {body}");
            }
        });
        child.kill().unwrap();
        child.wait().unwrap();
        if let Err(e) = outcome {
            std::panic::resume_unwind(e);
        }
    }

    #[test]
    #[ignore = "requires three NVIDIA cards (RTX 3060 Ti, GTX 1080, GTX 1660 SUPER) and a built distribution"]
    fn real_cards_and_plan() {
        let hw = detect_bare().unwrap();
        for g in &hw.gpus {
            println!("card {}: {} {} MiB {:?} cuda {:?}", g.index, g.name, g.memory_mib, g.cc, g.cuda_driver);
        }
        let paths = Paths::discover().unwrap();
        let file = load_models(&paths).unwrap();
        let p = build_plan(&paths, &file, Some("toq"), 8080, &hw, &[], gguf::read_shape).unwrap();
        println!("{} {}", p.spec.exe.display(), p.spec.args.join(" "));
        for (k, v) in &p.spec.env {
            println!("  {k}={v}");
        }
        println!("ctx {}  cards used: {:?}", p.ctx, p.gpus_used.iter().map(|g| &g.name).collect::<Vec<_>>());
        // The shape read from the real file matches the one used in the tests.
        let shape = gguf::read_shape(&p.gguf, "q8_0", "q8_0").unwrap();
        assert!(shape == qwen38_27b(), "the shape read from the GGUF doesn't match the fixture");
    }
}

/// Issue #2's PC: Core Ultra 5 245K, 16 GB, a GT 710 read from DXGI (1 or 2 GiB). The card hosts nothing, the engine
/// is the processor's, and the real catalog still has a model that writes faster than one reads: Ling.
#[test]
fn a_pc_with_only_an_old_small_card_gets_a_quick_model_on_the_processor() {
    for memory_mib in [1024, 2048] {
        let mut hw = pc(vec![other(0, "NVIDIA GeForce GT 710", Vendor::Nvidia, memory_mib)], 16_384);
        hw.cpu = Cpu { name: "Intel(R) Core(TM) Ultra 5 245K".into(), cores: 14, performance_cores: 8, avx2: true, avx512: false };
        assert_eq!(choose_build(&hw), mango_common::Build::Cpu, "{memory_mib} MiB");
        let all = recommended(&real_paths(), &hw).unwrap();
        assert!(all.iter().all(|r| r.placement != Some(Placement::Gpu)), "{memory_mib} MiB: nothing fits on the card");
        let ling = all.iter().find(|r| r.model == "ling").unwrap();
        assert_eq!((ling.placement, ling.speed, ling.fastest), (Some(Placement::Cpu), Some(Speed::Quick), true), "{memory_mib} MiB");
    }
}

/// What the PC of a laptop with 16 GB and integrated graphics only is proposed (invented values): a model that writes at
/// the speed of reading or faster on the processor, not the first one of the catalog that merely fits in memory.
#[test]
fn a_laptop_without_a_graphics_card_is_proposed_a_model_that_is_quick_on_its_processor() {
    let hw = pc(vec![other(0, "AMD Radeon Graphics", Vendor::Amd, 512)], 15_700);
    let views = models_view(&real_paths(), &hw).unwrap();
    let speed = |key: &str| views.iter().find(|v| v.key == key).unwrap().verdict.speed;
    assert_eq!((speed("bonsai2"), speed("ling")), (Some(Speed::Slow), Some(Speed::Quick)), "27B dense is slow here, Ling is quick");
    assert_eq!(views.iter().filter(|v| v.recommended).map(|v| v.key.as_str()).collect::<Vec<_>>(), ["ling"]);
}

/// The line of a model that cannot run here is a sentence in the user's language: the technical detail of the error
/// that says why stays out of it (the log has it).
#[test]
fn the_verdict_of_a_model_that_cannot_run_here_has_no_technical_detail() {
    let hw = pc(vec![other(0, "AMD Radeon Graphics", Vendor::Amd, 512)], 15_700);
    let toq = models_view(&real_paths(), &hw).unwrap().into_iter().find(|v| v.key == "toq").unwrap();
    assert!(!toq.verdict.fits);
    assert_eq!(toq.verdict.reason, tr!("Il modello «Qwen3.8-27B-TOQ-v1» gira solo sul motore «toq», che per questo PC non c'è ancora.", "The model «Qwen3.8-27B-TOQ-v1» only runs on the engine «toq», which isn't available for this PC yet."));
}

/// A laptop whose BIOS gives the integrated graphics 4 GiB: the models are planned on the processor, as with 512 MiB.
#[test]
fn integrated_graphics_with_4_gib_from_the_bios_is_not_a_card_in_the_plan() {
    let hw = pc(vec![other(0, "AMD Radeon(TM) Graphics", Vendor::Amd, 4096)], 15_700);
    let views = models_view(&real_paths(), &hw).unwrap();
    let ling = views.iter().find(|v| v.key == "ling").unwrap();
    assert_eq!(ling.verdict.place.as_ref().map(|p| (p.placement, p.gpus.clone())), Some((Placement::Cpu, vec![])));
    assert!(views.iter().all(|v| v.verdict.place.as_ref().is_none_or(|p| p.placement == Placement::Cpu)));
}

/// A PC whose integrated graphics was given 64 GiB of its 128 (invented values): the models are planned on it, whole.
#[test]
fn integrated_graphics_with_much_memory_is_the_card_of_the_plan() {
    const RADEON_8060S: &str = "AMD Radeon(TM) 8060S Graphics";
    let hw = pc(vec![other(0, RADEON_8060S, Vendor::Amd, 65_536)], 63_000);
    let views = models_view(&real_paths(), &hw).unwrap();
    for key in ["ling", "bonsai2"] {
        let place = views.iter().find(|v| v.key == key).unwrap().verdict.place.clone();
        assert_eq!(place.map(|p| (p.placement, p.gpus)), Some((Placement::Gpu, vec![RADEON_8060S.to_string()])), "{key}");
    }
}

/// A laptop with only the processor's graphics (values as Windows gives them for a Ryzen 7 5825U with 16 GB): with the
/// user's switch on, a model that fits the memory the graphics may borrow runs there, whole; one that does not runs on the
/// processor. Pictures go where the models go: on the processor at first, on the graphics once it is on.
#[test]
fn integrated_graphics_that_borrows_the_ram_is_the_card_of_the_plan() {
    const RADEON: &str = "AMD Radeon(TM) Graphics";
    let mut hw = pc(vec![integrated(0, RADEON, 512, 7_700)], 15_700);
    let place = |hw: &Hardware, key: &str| models_view(&real_paths(), hw).unwrap().into_iter().find(|v| v.key == key).unwrap().verdict;
    let pictures = |hw: &Hardware| crate::image::image_views(&real_paths(), hw).unwrap().models[0].place.clone();
    assert_eq!(place(&hw, "ling").place.map(|p| (p.placement, p.gpus)), Some((Placement::Cpu, vec![])), "off at first");
    assert_eq!(pictures(&hw).placement, Placement::Cpu);

    hw.integrated = true;
    let ling = place(&hw, "ling");
    assert_eq!(ling.place.map(|p| (p.placement, p.gpus)), Some((Placement::Gpu, vec![RADEON.to_string()])));
    assert!(ling.reason.contains(&tr!("grafica integrata", "integrated graphics")), "{}", ling.reason);
    assert_eq!(place(&hw, "bonsai2").place.map(|p| p.placement), Some(Placement::Cpu), "27B does not fit the memory it may borrow");
    assert_eq!((pictures(&hw).placement, pictures(&hw).gpus), (Placement::Gpu, vec![RADEON.to_string()]));
}

// --- a model whose file the user moved ----------------------------------------------------------------

/// The file of a catalog model is in another folder (`model-files.json`): the plan opens it there, the model is on disk
/// there and not in the models folder, and what is not in the map still opens from the models folder.
#[test]
fn a_model_moved_to_another_folder_starts_from_there() {
    let t = Fake::small();
    let elsewhere = t._dir.path().join("fast disk");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::rename(t.paths.models.join("4b.gguf"), elsewhere.join("4b.gguf")).unwrap();
    let hw = pc(vec![], 16_384);

    let f = t.save();
    let e = build_plan(&t.paths, &f, None, 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap_err().to_string();
    assert!(e.contains(&tr!("non è sul disco", "is not on disk")), "without the map the file is missing: {e}");

    let place = mango_common::model_files::Place { at: elsewhere.join("4b.gguf"), own: true };
    mango_common::model_files::update(&t.paths.data, |places| drop(places.insert("4b.gguf".into(), place))).unwrap();
    let f = t.save();
    let p = build_plan(&t.paths, &f, None, 8080, &hw, &[], |_, _, _| panic!("GGUF read")).unwrap();
    assert!(has(&p.spec.args, ["-m", &elsewhere.join("4b.gguf").display().to_string()]), "{:?}", p.spec.args);
}

//! A fake `llama-fit-params` for the manager's tests: it answers as the real one does (`-c 177152 -ngl -2`, or an abort), for cards
//! that hold `FAKE_FIT_HOLDS` tokens of context (`FAKE_FIT_HOLDS_Q8` with the q8_0 cache, default the same). No GPUs.
//!
//! - It takes only the options the engine gives it, all of which the real one takes; any other (`--mmproj`, `--kv-unified`,
//!   `--no-mmap`, which the real one refuses) ends it as the real one does.
//! - The cards it sees are those `CUDA_VISIBLE_DEVICES` lists (`-1`: none). `-dev` names cards from them; a name it does not see
//!   ends it. With no card it answers for the RAM, as the real one does: the trained context, ending well.
//! - `-c 0`: the model's trained context, `FAKE_FIT_TRAIN` (default 1,048,576), if the cards hold it; otherwise the context they
//!   hold, rounded down to 256 and not below `-fitc` (default 4096). With more than one card it gives up as soon as it had to lower
//!   the context, as the real one does with `-ngl` set.
//! - `-c N`: `N` if the cards hold it, otherwise an abort.
//! - `FAKE_FIT_MODE=crash` ends with an unknown error, `silent` ends well and prints nothing, `damaged` says the model file is
//!   truncated as the real one does (the loader's error and the closing line, exit 1), `bare-refusal` refuses with the closing
//!   line alone.
//! - `-fitp on`: prints, for each card, its name and the MiB of model, context and compute buffer at `-c`, then the host's line, as
//!   the real one does whatever the cards hold. `FAKE_FIT_PRINT` gives them for each card as `model:context at 32,768 tokens:compute`
//!   separated by commas (default `1000:100:100` for every card); the context's share grows with `-c`.
//! - `FAKE_FIT_LOG`: a line for each run, with the arguments and the cards the environment shows.

use std::io::Write;

/// What the real tool prints, in this order, when the cards cannot take the model with `-ngl` set.
const ABORT: [&str; 2] = [
    "W common_fit_params: failed to fit params to free device memory: n_gpu_layers already set by user to -2, abort",
    CLOSING,
];
const CLOSING: &str = "llama_fit_params: failed to fit CLI arguments to free memory, exiting...";

/// The options the engine gives the tool, each with its value.
const TAKEN: [&str; 11] = ["-m", "-c", "-ngl", "-ctk", "-ctv", "-fa", "-np", "-dev", "-fitt", "-fitc", "-fitp"];

fn end(lines: &[&str]) -> ! {
    lines.iter().for_each(|l| eprintln!("{l}"));
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let var = |name: &str| std::env::var(name).ok();
    if let Some(log) = var("FAKE_FIT_LOG") {
        let line = format!("{} cards={}\n", args.join(" "), var("CUDA_VISIBLE_DEVICES").unwrap_or_default());
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(log).and_then(|mut f| f.write_all(line.as_bytes()));
    }
    if let Some(unknown) = args.iter().step_by(2).find(|a| !TAKEN.contains(&a.as_str())) {
        end(&[&format!("error: invalid argument: {unknown}")]);
    }
    let value = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let number = |name: &str| value(name).and_then(|v| v.parse::<u64>().ok());
    let seen = var("CUDA_VISIBLE_DEVICES").unwrap_or_default().split(',').filter(|c| c.parse::<u32>().is_ok()).count();
    let cards = match value("-dev") {
        Some(names) => {
            let names: Vec<&str> = names.split(',').collect();
            if let Some(unseen) = names.iter().find(|n| n.strip_prefix("CUDA").and_then(|i| i.parse::<usize>().ok()).is_none_or(|i| i >= seen)) {
                end(&[&format!("error while handling argument \"-dev\": invalid device: {unseen}")]);
            }
            names.len()
        }
        None => seen,
    };
    match var("FAKE_FIT_MODE").as_deref() {
        Some("crash") => {
            eprintln!("ggml_cuda_init: failed to initialize CUDA: driver version is insufficient");
            std::process::exit(3);
        }
        Some("silent") => return,
        Some("damaged") => end(&[
            "llama_model_load: error loading model: tensor 'per_layer_token_embd.weight' data is not within the file bounds, model is corrupted or incomplete",
            CLOSING,
        ]),
        Some("bare-refusal") => end(&[CLOSING]),
        _ => {}
    }
    if value("-fitp").as_deref() == Some("on") {
        let given = var("FAKE_FIT_PRINT").unwrap_or_default();
        let at = number("-c").unwrap_or(0);
        for i in 0..cards {
            let part: Vec<u64> = given.split(',').nth(i).unwrap_or("1000:100:100").split(':').filter_map(|n| n.parse().ok()).collect();
            let (model, per_32k, compute) = (part[0], part[1], part[2]);
            let name = value("-dev").map_or_else(|| format!("CUDA{i}"), |d| d.split(',').nth(i).unwrap_or("CUDA0").to_string());
            println!("{name} {model} {} {compute} ", per_32k * at / 32_768);
        }
        println!("Host 0 0 0 ");
        return;
    }
    let train: u64 = var("FAKE_FIT_TRAIN").and_then(|v| v.parse().ok()).unwrap_or(1 << 20);
    let f16: u64 = var("FAKE_FIT_HOLDS").and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
    let holds = match value("-ctk").as_deref() {
        Some("q8_0") => var("FAKE_FIT_HOLDS_Q8").and_then(|v| v.parse().ok()).unwrap_or(f16),
        _ => f16,
    };
    let holds = if cards == 0 { u64::MAX } else { holds };
    let asked = number("-c").unwrap_or(0);
    let context = if asked > 0 {
        if asked > holds {
            end(&ABORT);
        }
        asked
    } else if holds >= train {
        train
    } else {
        if cards > 1 || holds < number("-fitc").unwrap_or(4096) {
            end(&ABORT);
        }
        holds / 256 * 256
    };
    eprintln!("llama_params_fit: successfully fit params to free device memory");
    println!("-c {context} -ngl -2");
}

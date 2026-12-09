//! The context of a model on dedicated cards, from llama.cpp's own memory fit. The estimate of `hardware.rs` decides where a model
//! runs and what the interface offers before anything starts; at the start the engine's own tool, `llama-fit-params` (in the
//! folder of `llama-server`), projects the real memory use (weights, cache, compute buffers) against the real free memory of the
//! cards and lowers only the context until a margin is left. Windows does not fail an allocation that does not fit in a card: it
//! moves it to the shared memory and the model reads the prompt several times slower, with nothing to say so.
//!
//! The tool is run with `-ngl all` as the plan has it, so it never moves a layer to the processor: when not even the smallest
//! context fits it gives up (`failed to fit params to free device memory`). With several cards it gives up also when it had to
//! lower the context (it checks the layers' placement after that, which `-ngl` forbids); the engine then asks it about one
//! context at a time (`FitContext::args`, `Some`). The tool knows nothing of the image encoder (it refuses `--mmproj`): the
//! encoder's room is part of the margin of its card. A tool that sees no card answers for the RAM and ends well: the cards are
//! named to it where the build allows, and then it fails instead.

use crate::{general, EnginePlan};
use std::path::PathBuf;

/// What is left free on each card after the model, so that what the engine takes after it is ready (compute buffers that grow with
/// a long prompt: 43 MiB over ready on a 133,892-token request, measured on a GTX 1650) and the swing of the screen's own use of
/// the card (about 60 MiB) fit; the rest is an arbitrary margin.
pub const MARGIN_MIB: u64 = 256;

/// The options of the engine that decide how much memory it takes and that the tool accepts (it refuses the server's own:
/// `--mmproj`, `--no-mmap`, and `--kv-unified`, whose single cache for all the slots is as large as one cache for each).
const MEMORY_ARGS: [&str; 6] = ["-m", "-ngl", "-ctk", "-ctv", "-fa", "-np"];

/// The memory fit of a plan: the tool to run, the cards, and the context the plan asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FitContext {
    /// `llama-fit-params.exe`, in the engine's folder.
    pub exe: PathBuf,
    /// The context the plan wanted, before the fit: what a later comparison of plans uses, and the most a start gets.
    pub target: u32,
    /// The smallest context the agent works with (or the target, if lower): under it the model does not go on the cards.
    pub min: u32,
    /// The context is in multiples of this.
    pub step: u32,
    /// The engine's names of the cards the model takes (`CUDA0`, `CUDA1`...), when the build numbers them as the plan does (CUDA,
    /// with `CUDA_VISIBLE_DEVICES`). Empty with Vulkan, which numbers the cards in its own order.
    pub devices: Vec<String>,
    /// What is left free on each card the model takes, in the engine's order: `MARGIN_MIB`, and on the first card, where official
    /// llama.cpp puts the image encoder, the encoder's weights and compute besides.
    pub margins_mib: Vec<u64>,
}

impl FitContext {
    /// The arguments of the tool for an engine started with `engine_args`: those of `MEMORY_ARGS`, the cards, then the context
    /// asked of the fit and the margins. `Some(n)`: whether `n` tokens fit; `None`: the largest that does (`-c 0` first, then
    /// `-fitc`, which `-c 0` sets to its own).
    pub fn args(&self, engine_args: &[String], context: Option<u32>) -> Vec<String> {
        let mut args: Vec<String> = engine_args.windows(2).filter(|w| MEMORY_ARGS.contains(&w[0].as_str())).flatten().cloned().collect();
        if !self.devices.is_empty() {
            args.extend(["-dev".to_string(), self.devices.join(",")]);
        }
        let slots = engine_args.windows(2).find(|w| w[0] == "-np").and_then(|w| w[1].parse::<u32>().ok()).unwrap_or(1).max(1);
        match context {
            Some(n) => args.extend(["-c".to_string(), n.to_string()]),
            // The fit counts its minimum for each slot, the engine's context is one pool for all of them.
            None => args.extend(["-c", "0", "-fitc"].map(String::from).into_iter().chain([self.min.div_ceil(slots).to_string()])),
        }
        // One value is the margin of every card; a list leaves the cards it does not name the tool's own 1024 MiB.
        let margins = match self.margins_mib.windows(2).all(|w| w[0] == w[1]) {
            true => self.margins_mib[0].to_string(),
            false => self.margins_mib.iter().map(u64::to_string).collect::<Vec<_>>().join(","),
        };
        args.extend(["-fitt".to_string(), margins]);
        args
    }

    /// The arguments that make the tool print what it projects the plan takes on each card at `context` (`-fitp on`: for each card
    /// its name and the MiB of model, context and compute buffer), whatever the cards have free: the same arguments as `args`
    /// without the margins, which belong to the question of what fits.
    pub fn print_args(&self, engine_args: &[String], context: u32) -> Vec<String> {
        let mut args: Vec<String> = engine_args.windows(2).filter(|w| MEMORY_ARGS.contains(&w[0].as_str())).flatten().cloned().collect();
        if !self.devices.is_empty() {
            args.extend(["-dev".to_string(), self.devices.join(",")]);
        }
        args.extend(["-c".to_string(), context.to_string(), "-fitp".to_string(), "on".to_string()]);
        args
    }

    /// What the tool projects on each card (`print_args`), in MiB, in the order it names the cards: model, context and compute
    /// buffer added. The host's line (`Host`) is not a card's.
    pub fn printed_memory(stdout: &str) -> Vec<u64> {
        stdout
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let name = words.next().filter(|n| *n != "Host")?;
                let parts: Vec<u64> = words.map(|w| w.parse().ok()).collect::<Option<_>>()?;
                (parts.len() == 3 && !name.is_empty()).then(|| parts.iter().sum())
            })
            .collect()
    }

    /// The context the tool printed (`-c 177152 -ngl -2`), if it printed one.
    pub fn printed(stdout: &str) -> Option<u32> {
        let mut words = stdout.split_whitespace();
        words.find(|w| *w == "-c")?;
        words.next()?.parse().ok()
    }

    /// The context the engine starts with when the fit says `fitted` tokens fit: the target if it does, otherwise a multiple
    /// of the step, not below the minimum.
    pub fn context(&self, fitted: u32) -> u32 {
        if fitted >= self.target {
            return self.target;
        }
        (fitted / self.step * self.step).max(self.min)
    }
}

impl EnginePlan {
    /// The context the plan asked for, before the memory of the cards was looked at.
    pub fn wanted_context(&self) -> u32 {
        self.fit.as_ref().map_or(self.ctx, |f| f.target)
    }

    /// The same plan with `ctx` as its context: the arguments of the start, the slots' pool and the start with more slots.
    pub fn with_context(&mut self, ctx: u32) {
        let set = |args: &mut Vec<String>| {
            if let Some(at) = args.iter().position(|a| a == "-c") {
                args[at + 1] = ctx.to_string();
            }
        };
        self.ctx = ctx;
        set(&mut self.spec.args);
        if let Some(cache) = &mut self.slots {
            cache.pool = ctx;
            if let Some(growth) = &mut cache.growth {
                set(&mut growth.args);
            }
        }
    }

    /// Whether the plan's cache is q8_0. The plan keeps the f16 cache only where its estimate held the whole target with it.
    pub fn q8_cache(&self) -> bool {
        self.spec.args.iter().any(|a| a == "-ctk")
    }

    /// The same plan with the q8_0 cache: the arguments of the start and of the start with more slots, and the signature of the saved
    /// conversations, which a cache of another type cannot restore.
    pub fn with_q8_cache(&mut self) {
        let q8 = general::cache_q8(general::KvType::Q8_0);
        self.spec.args.extend(q8.iter().cloned());
        if let Some(cache) = &mut self.slots {
            cache.signature = crate::slot_signature(&self.spec.exe, &self.gguf, &self.spec.args);
            if let Some(growth) = &mut cache.growth {
                growth.args.extend(q8);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit() -> FitContext {
        FitContext { exe: r"C:\engines\llama-fit-params.exe".into(), target: 262_144, min: 32_768, step: 4096, devices: vec!["CUDA0".into()], margins_mib: vec![256] }
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// The engine's own arguments for the arguments of the fit tool, with the options of the server (that the tool refuses, among
    /// them `--mmproj` and `--kv-unified`) left out, the cards named, the context left to the fit with its minimum set after `-c 0`,
    /// and the margin.
    #[test]
    fn the_tool_gets_the_memory_options_and_leaves_the_context_to_the_fit() {
        let engine = args(&[
            "-m", "model.gguf", "-c", "262144", "--jinja", "--host", "127.0.0.1", "--port", "8080", "--slot-save-path", r"C:\slots", "-np", "1", "--no-warmup",
            "--kv-unified", "--no-cache-idle-slots", "--metrics", "-fit", "off", "-ngl", "all", "-ctk", "q8_0", "-ctv", "q8_0", "-fa", "on", "-lm", "none", "--no-mmap",
            "--mmproj", r"C:\m\p.gguf", "--chat-template-file", "t.jinja",
        ]);
        let asked = fit().args(&engine, None);
        assert_eq!(
            asked,
            args(&["-m", "model.gguf", "-np", "1", "-ngl", "all", "-ctk", "q8_0", "-ctv", "q8_0", "-fa", "on", "-dev", "CUDA0", "-c", "0", "-fitc", "32768", "-fitt", "256"])
        );
        let one = fit().args(&engine, Some(65_536));
        assert_eq!(one[one.len() - 4..], args(&["-c", "65536", "-fitt", "256"]));
        assert!(!one.contains(&"-fitc".to_string()));
    }

    /// The image encoder sits on the engine's first card and the tool does not count it: its margin there is larger. The other cards
    /// are named one by one (a list leaves the cards it does not name the tool's own 1024 MiB). Cards the build numbers in its own
    /// order are not named.
    #[test]
    fn the_first_card_keeps_room_for_the_image_encoder() {
        let three = FitContext { devices: ["CUDA0", "CUDA1", "CUDA2"].map(String::from).to_vec(), margins_mib: vec![1223, 256, 256], ..fit() };
        let asked = three.args(&args(&["-m", "a.gguf", "-ngl", "all"]), None);
        assert_eq!(asked, args(&["-m", "a.gguf", "-ngl", "all", "-dev", "CUDA0,CUDA1,CUDA2", "-c", "0", "-fitc", "32768", "-fitt", "1223,256,256"]));
        let vulkan = FitContext { devices: Vec::new(), margins_mib: vec![256, 256], ..fit() };
        assert_eq!(vulkan.args(&args(&["-m", "a.gguf"]), Some(4096)), args(&["-m", "a.gguf", "-c", "4096", "-fitt", "256"]));
    }

    /// With several slots the pool is shared and the fit counts its minimum for each of them.
    #[test]
    fn the_minimum_of_the_fit_is_for_each_slot() {
        let asked = fit().args(&args(&["-m", "a.gguf", "-np", "4", "-ngl", "all"]), None);
        assert_eq!(asked[asked.len() - 6..], args(&["-c", "0", "-fitc", "8192", "-fitt", "256"]));
    }

    /// The tool's print mode gets the memory options, the cards and the context, and none of the margins.
    #[test]
    fn the_tool_is_asked_to_print_what_a_context_takes() {
        let engine = args(&["-m", "model.gguf", "-c", "262144", "--jinja", "-np", "1", "-ngl", "all", "-ctk", "q8_0", "-ctv", "q8_0", "-fa", "on", "--mmproj", "p.gguf"]);
        let three = FitContext { devices: ["CUDA0", "CUDA1", "CUDA2"].map(String::from).to_vec(), margins_mib: vec![1223, 256, 256], ..fit() };
        assert_eq!(
            three.print_args(&engine, 65_536),
            args(&["-m", "model.gguf", "-np", "1", "-ngl", "all", "-ctk", "q8_0", "-ctv", "q8_0", "-fa", "on", "-dev", "CUDA0,CUDA1,CUDA2", "-c", "65536", "-fitp", "on"])
        );
    }

    /// One line for each card with its model, context and compute buffer, then the host's: a card's number is the three added.
    #[test]
    fn what_the_tool_prints_for_each_card_is_added_up() {
        let said = "CUDA0 10463 475 39887 \nCUDA1 3697 481 6955 \nCUDA2 362 310 3083 \nHost 120 0 40 \n";
        assert_eq!(FitContext::printed_memory(said), [50_825, 11_133, 3_755]);
        assert_eq!(FitContext::printed_memory("-c 4096 -ngl -2\n"), Vec::<u64>::new());
        assert_eq!(FitContext::printed_memory("CUDA0 many 1 2\n"), Vec::<u64>::new());
    }

    #[test]
    fn the_context_is_read_from_what_the_tool_prints() {
        assert_eq!(FitContext::printed("-c 177152 -ngl -2\n"), Some(177_152));
        assert_eq!(FitContext::printed("-c 4096 -ngl 48 -ot \"blk\\.14\\.ffn_(up|down)_exps=CPU\"\n"), Some(4096));
        assert_eq!(FitContext::printed("-ngl -2\n"), None);
        assert_eq!(FitContext::printed("-c many\n"), None);
        assert_eq!(FitContext::printed(""), None);
    }

    /// What starts is the target when it fits, otherwise the fit rounded down to the step, never under the minimum.
    #[test]
    fn the_context_that_starts_is_the_target_or_the_fit_rounded_down() {
        let f = fit();
        assert_eq!((f.context(1_000_000), f.context(262_144)), (262_144, 262_144));
        assert_eq!(f.context(177_152), 176_128);
        assert_eq!(f.context(176_128), 176_128);
        assert_eq!(f.context(32_769), 32_768);
        let small = FitContext { target: 10_000, min: 10_000, ..fit() };
        assert_eq!((small.context(9_000), small.context(10_000), small.context(20_000)), (10_000, 10_000, 10_000));
    }
}

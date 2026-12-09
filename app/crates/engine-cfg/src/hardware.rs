//! The PC's hardware as the plans read it: graphics cards of every brand, CPU, RAM. From here the engine build is chosen
//! (`choose_build`) and it is decided whether an optimized profile applies (`profiles.rs`).
//!
//! It is a projection of the readings of `inspect` (`Hardware::from_parts`), the one place that reads the computer:
//! - **NVIDIA** from NVML (`nvml.dll`, the driver's library): name, memory, compute capability and the maximum
//!   CUDA version the driver supports. No process to launch (so no console window), no text to interpret, and the
//!   errors have a type. The index is that of `CUDA_DEVICE_ORDER=PCI_BUS_ID`, the same that `CUDA_VISIBLE_DEVICES`
//!   needs.
//! - **all the others** from DXGI (Windows' graphics system): brand from the vendor id, dedicated memory, and the PC's
//!   memory the adapter may borrow (what the integrated graphics runs on, when the user lets it). DXGI
//!   sees the NVIDIA cards too, but doesn't give the CUDA version and for NVIDIA ones NVML rules; DXGI's NVIDIA
//!   cards are only used if NVML doesn't answer (broken driver): they stay in the list, without CUDA version, and
//!   the build will be Vulkan.
//! - **the memory in use** on each card (`gpu_memory`, and `Gpu::used_mib` less what Mango Code's own engine holds, which the
//!   manager reports with `set_own_memory`): NVML for the NVIDIA cards; for every other card Windows' counters of the memory dedicated to each adapter
//!   («GPU Adapter Memory», the ones Task Manager shows), matched to the DXGI adapter by its LUID. DXGI's own
//!   `QueryVideoMemoryInfo` is not used for it: it counts only the calling process. The engine's `--list-devices`, which
//!   gives the free memory of every brand, costs a process to start (and the card's driver loaded in it) at every
//!   reading, and the reading is made whenever the state of the engine is asked.

use crate::inspect::graphics::{self, Adapter, Graphics, NvidiaCard};
use crate::inspect::{memory, processor::Processor, Inspection};
use anyhow::{Context, Result};
use mango_common::{Build, Paths};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE,
    PDH_MORE_DATA,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gpu {
    /// NVIDIA: position in PCI order (that of `CUDA_VISIBLE_DEVICES`). The others: the position after the NVIDIA ones.
    pub index: u32,
    pub name: String,
    pub vendor: Vendor,
    /// Dedicated memory.
    pub memory_mib: u64,
    /// Memory of the PC that Windows lets the adapter borrow; 0 for the cards read from NVML. Only the integrated graphics
    /// is planned on it (`Hardware::borrows_ram`).
    pub shared_mib: u64,
    /// Maximum CUDA version the NVIDIA driver supports, e.g. (12, 6). `None` if it isn't an NVIDIA or NVML doesn't answer.
    pub cuda_driver: Option<(u32, u32)>,
    /// CUDA compute capability, e.g. (8, 6). NVIDIA with NVML only.
    pub cc: Option<(u32, u32)>,
    /// Memory in use on the card by the programs other than Mango Code's own engine (the desktop, a game, another model), as
    /// read when the hardware was detected. `None` when there is no reading (a card whose memory counters do not answer):
    /// the plans then count nothing beyond what the engine itself takes.
    #[serde(default)]
    pub used_mib: Option<u64>,
}

/// Whether the name says the graphics are built into the processor. The BIOS gives such graphics part of the PC's own
/// memory, and whether it counts as a card depends on how much (`Hardware::counts`). Windows does not say it in the
/// adapter's description, so the name tells, and only a name that says it for certain is taken as integrated: any other is
/// a card. Intel's integrated graphics are the HD, UHD and Iris ones, «Graphics» alone, «Arc Graphics» and the Arc 100V
/// and 100T series; its discrete cards are the Arc A and B series (also the M ones of laptops), Iris Xe MAX and the Data
/// Center GPUs. AMD's integrated ones end in «Graphics» (Radeon Graphics, Vega 8 Graphics, 780M Graphics) or are a number
/// with an M and no RX; the cards named «RX <number>» and the professional ones (Pro, FirePro, WX) are discrete whatever
/// the driver adds to the name.
pub(crate) fn names_integrated_graphics(vendor: Vendor, name: &str) -> bool {
    let name = name.replace("(TM)", "").replace("(tm)", "").replace("(R)", "").replace("(r)", "");
    let words: Vec<&str> = name.split_whitespace().collect();
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    match vendor {
        Vendor::Intel => {
            let arc_card = |w: &&str| {
                let number = w.strip_suffix('M').unwrap_or(*w);
                number.starts_with(['A', 'B']) && (3..=4).contains(&number.len()) && digits(&number[1..])
            };
            let discrete = words.iter().any(|w| w.eq_ignore_ascii_case("MAX") || matches!(*w, "Data" | "Flex") || arc_card(w));
            let rest = &words[words.len().min(1)..];
            let integrated = words.iter().any(|w| matches!(*w, "HD" | "UHD" | "Iris"))
                || rest == ["Graphics"]
                || rest == ["Arc", "Graphics"]
                || (rest.first() == Some(&"Arc") && words.iter().any(|w| w.strip_suffix(['V', 'T']).is_some_and(|n| n.len() == 3 && digits(n))));
            integrated && !discrete
        }
        Vendor::Amd => {
            let discrete_rx = words.windows(2).any(|w| w[0] == "RX" && w[1].starts_with(|c: char| c.is_ascii_digit()));
            let professional = words.iter().any(|w| matches!(*w, "Pro" | "FirePro" | "WX"));
            let mobile_number = words.iter().any(|w| w.strip_suffix('M').is_some_and(|n| n.len() == 3 && digits(n))) && !words.contains(&"RX");
            !discrete_rx && !professional && (words.last() == Some(&"Graphics") || mobile_number)
        }
        Vendor::Nvidia | Vendor::Other => false,
    }
}

/// The brand of a graphics card from the vendor number the adapter declares.
pub(crate) fn vendor_from_id(id: u32) -> Vendor {
    match id {
        0x10DE => Vendor::Nvidia,
        0x1002 | 0x1022 => Vendor::Amd,
        0x8086 => Vendor::Intel,
        _ => Vendor::Other,
    }
}

impl Gpu {
    /// The graphics built into the processor, as its name says (`names_integrated_graphics`); whether it counts as a card
    /// depends on its memory (`Hardware::counts`).
    pub fn is_integrated(&self) -> bool {
        names_integrated_graphics(self.vendor, &self.name)
    }

    /// Something is left on the card's own memory after the reserve; integrated graphics needs the memory of a card.
    pub(crate) fn holds_a_model(&self) -> bool {
        self.memory_mib >= if self.is_integrated() { MIN_INTEGRATED_GPU_MEMORY_MIB } else { MIN_GPU_MEMORY_MIB }
    }

    /// Integrated graphics without the memory of a card: the models can use it only on the PC's memory, when the user
    /// lets them (`Hardware::borrows_ram`).
    pub fn needs_ram(&self) -> bool {
        self.is_integrated() && !self.holds_a_model()
    }

    /// What other programs hold on the card, in MiB; nothing when there is no reading.
    pub fn others_mib(&self) -> u64 {
        self.used_mib.unwrap_or(0)
    }

    /// What other programs hold, from `OTHER_PROGRAM_MIB` up: below it is the desktop, which the setups measured with the
    /// profiles' engines already contain.
    pub(crate) fn programs_mib(&self) -> u64 {
        self.used_mib.filter(|&u| u >= OTHER_PROGRAM_MIB).unwrap_or(0)
    }

    /// What the engine and the driver take of the card (`most`: before any request), by what the measure covers: an NVIDIA card with
    /// CUDA has it, the others keep the count from before.
    fn reserve_mib(&self, most: bool) -> u64 {
        match (self.vendor == Vendor::Nvidia && self.cuda_driver.is_some(), most) {
            (true, false) => GPU_RESERVE_MIB,
            (true, true) => GPU_MOST_RESERVE_MIB,
            (false, _) => UNMEASURED_RESERVE_MIB,
        }
    }

    /// The card has tensor cores, which llama.cpp's fast paths for reading the prompt count on. Volta and Ampere and
    /// later have them; Turing (compute capability 7.5) has them in the RTX, TITAN RTX, Quadro RTX and T4 cards, not in
    /// the GTX 16 family or the other small ones, which declare 7.5 all the same (a GTX 1660 SUPER reads the prompt at
    /// 264 tokens/s, a GTX 1080 at 1383).
    pub fn has_tensor_cores(&self) -> bool {
        match self.cc {
            Some((7, 5)) => self.name.contains("RTX") || self.name.split_whitespace().any(|w| w == "T4"),
            Some(cc) => cc >= (7, 0),
            None => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cpu {
    pub name: String,
    /// Physical cores (not threads), those of low efficiency included.
    pub cores: u32,
    /// The cores of the highest efficiency class; 0 when it is not known (a computer described by hand).
    #[serde(default)]
    pub performance_cores: u32,
    pub avx2: bool,
    pub avx512: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hardware {
    pub gpus: Vec<Gpu>,
    pub cpu: Cpu,
    pub ram_mib: u64,
    /// The user lets the models use the integrated graphics on the PC's memory (Settings › Computer); off at first.
    #[serde(default)]
    pub integrated: bool,
    /// Why NVML didn't answer although the NVIDIA driver is there (an old card with a legacy driver, a broken
    /// installation). The NVIDIA cards then come from DXGI, without CUDA. For the startup log.
    pub nvml_error: Option<String>,
    /// The bandwidth of the memory a model reaches writing on the processor, in MiB/s, from the computer's measure
    /// (`measure::File::processor_bandwidth_mib_s`); `None` when it was not measured, and the speed bands use a fixed one.
    #[serde(default)]
    pub cpu_bandwidth_mib_s: Option<u64>,
}

// The three constants below (`ENGINE_FLOOR_MIB`, `ENGINE_OVERHEAD_MIB`, `DRIVER_RESERVED_MIB`) are the estimate made before anything
// starts: where a model runs, which cards it takes, what the settings offer. They come from one card and one model and can be wrong
// for others, so the context a model on dedicated cards starts with is not theirs: official llama.cpp's own fit measures it at the
// start (`fit.rs`).

/// What the engine takes on a card beyond weights, the image encoder and the cache: its CUDA context and its compute buffers. Measured
/// with NVML's memory in use on an empty RTX 3060 Ti, official-engine arguments (`-fit off -ngl all --no-warmup`, default f16 cache),
/// Mango Fusion 0.1 Q4_K_M (4600 MiB) with its f16 projector (817 MiB), engine b12110-5dc4b99 for CUDA 12: ready, 5785 MiB at 32,768
/// tokens and 6529 at 131,072, which is 123 and 195 MiB over weights, projector and cache; after one request with a 1024x768
/// picture 5921 and 6665, 136 MiB more at both (that is the encoder's compute, counted in the model's need:
/// `catalog::ENCODER_COMPUTE_MIB`). This is the 195 at the largest context measured, rounded up.
const ENGINE_FLOOR_MIB: u64 = 200;

/// The same, counted with room to spare: the cost grows with the context (123 to 195 MiB over 98,304 more tokens, about 0.7 MiB for
/// each 1,024), which at 262,144 tokens, the largest context of the catalog, makes about 300. It is one model on one card with
/// one engine: other engines and models (the compute buffers follow the model's shape) may differ, which is what the gap to
/// `ENGINE_FLOOR_MIB` is for.
const ENGINE_OVERHEAD_MIB: u64 = 300;

/// What the driver keeps of a card for itself, which NVML's memory in use does not count: total less in use less free, read on
/// idle cards (RTX 3060 Ti 167 MiB, GTX 1660 SUPER 178 MiB), rounded up.
pub(crate) const DRIVER_RESERVED_MIB: u64 = 180;

/// What is taken off a card that nothing else holds, for a model to count on: the cards the measure above covers.
pub(crate) const GPU_RESERVE_MIB: u64 = DRIVER_RESERVED_MIB + ENGINE_OVERHEAD_MIB;

/// The same, for the most a model can count on.
pub(crate) const GPU_MOST_RESERVE_MIB: u64 = DRIVER_RESERVED_MIB + ENGINE_FLOOR_MIB;

/// What is taken off the other cards (AMD, Intel, NVIDIA without CUDA), as before that measure: 1100 MiB for the driver and the
/// context, read from the profiles' engines' log on NVIDIA cards with CUDA, and the 1024 MiB that llama.cpp's own `-fit` leaves free
/// on every device. No reading of those cards supports a smaller one.
pub(crate) const UNMEASURED_RESERVE_MIB: u64 = 1100 + 1024;

/// What a card holds from this on counts as another program's: the desktop of one screen was read at a few hundred MiB, and a
/// large one, or two, hold less than this. Round, not measured.
pub(crate) const OTHER_PROGRAM_MIB: u64 = 1024;

/// What the engine's margin is counted at on the PC's memory that the integrated graphics borrows, which no reading covers: what
/// llama.cpp's own `-fit` leaves free on every device by default (`-fitt`, 1024 MiB).
const RAM_COMPUTE_MARGIN_MIB: u64 = 1024;

/// RAM left to Windows and the other programs when a model takes the PC's memory: on the processor, or on the
/// integrated graphics that borrows it.
pub(crate) const RAM_RESERVE_MIB: u64 = 4096;

/// A card counts only above 2 GiB: a GT 710, sold with 1 or 2 GiB, holds no model, and counting it would pick an engine build for a
/// card no model uses.
const MIN_GPU_MEMORY_MIB: u64 = 2049;

/// Integrated graphics counts when the BIOS gives it 8 GB or more: a Ryzen AI Max, or a mini PC set that way. What a laptop gives
/// by default (512 MiB to 4 GiB) is taken from the processor's memory without leaving room for a model and its
/// context. Windows reports a setting some MiB short (8176 for 8 GB), hence the margin.
const MIN_INTEGRATED_GPU_MEMORY_MIB: u64 = 7 * 1024;

/// CUDA version of the official llama.cpp builds: the driver must support it, and for 13 the cards must be Turing
/// or later (CUDA 13 dropped the earlier architectures).
const CUDA_12_BUILD: (u32, u32) = (12, 4);
const CUDA_13_BUILD: (u32, u32) = (13, 5);
const CC_MIN_CUDA_13: (u32, u32) = (7, 5);

impl Hardware {
    /// What tells a card apart in the choices and on screen: its name, and with other cards of the same name `#1`, `#2`…
    /// in their order (for NVIDIA the PCI one, which does not change while the cards stay in their slots).
    pub fn card_id(&self, g: &Gpu) -> String {
        let twins: Vec<u32> = self.gpus.iter().filter(|o| o.name == g.name).map(|o| o.index).collect();
        if twins.len() < 2 {
            return g.name.clone();
        }
        format!("{} #{}", g.name, twins.iter().filter(|&&i| i < g.index).count() + 1)
    }

    /// Whether `entry` of a choice names `g`: its id, or its name, which names every card that has it.
    pub fn names(&self, entry: &str, g: &Gpu) -> bool {
        entry == g.name || entry == self.card_id(g)
    }

    /// The cards that count (`counts`); software adapters are not in the list at all.
    pub fn usable(&self) -> impl Iterator<Item = &Gpu> {
        self.gpus.iter().filter(|g| self.counts(g))
    }

    /// The card can hold a model. The integrated graphics never counts beside a dedicated card that does: a model takes
    /// one kind of memory, and with Vulkan the engine leaves it out by itself there. Alone, it counts with the memory of a
    /// card from the BIOS, or on the PC's memory when the user lets it (`borrows_ram`).
    pub fn counts(&self, g: &Gpu) -> bool {
        if !g.is_integrated() {
            return g.holds_a_model();
        }
        !self.dedicated_counts() && (g.holds_a_model() || self.borrows_ram(g))
    }

    /// A dedicated card of the PC can hold a model.
    pub(crate) fn dedicated_counts(&self) -> bool {
        self.gpus.iter().any(|d| !d.is_integrated() && d.holds_a_model())
    }

    /// The integrated graphics runs the models on the PC's memory: the user lets it, its own memory is not a card's, no
    /// dedicated card counts and some memory is left to borrow.
    pub fn borrows_ram(&self, g: &Gpu) -> bool {
        self.integrated && g.needs_ram() && !self.dedicated_counts() && self.borrowable_mib(g) > 0
    }

    /// The PC's memory the integrated graphics can take for a model: what Windows lets it borrow, never more than the RAM
    /// left to Windows and the other programs, less the engine's margin. Whether it really holds is seen at the start
    /// (`taken_before_start`), where the processor takes over if it does not.
    pub(crate) fn borrowable_mib(&self, g: &Gpu) -> u64 {
        g.shared_mib.min(self.ram_mib.saturating_sub(RAM_RESERVE_MIB)).saturating_sub(RAM_COMPUTE_MARGIN_MIB)
    }

    /// The memory of `g` a model can count on for its weights and cache with room to spare: what the card has beyond what other
    /// programs hold, the driver's reserve and the engine's context and compute buffers (`GPU_RESERVE_MIB`).
    pub fn model_memory_mib(&self, g: &Gpu) -> u64 {
        if self.borrows_ram(g) { self.borrowable_mib(g) } else { g.memory_mib.saturating_sub(g.others_mib() + g.reserve_mib(false)) }
    }

    /// The most `g` can give a model: with only what the engine needs before a request (`ENGINE_FLOOR_MIB`). What is between this and
    /// `model_memory_mib` is where the engine's start says whether the model fits.
    pub fn most_memory_mib(&self, g: &Gpu) -> u64 {
        if self.borrows_ram(g) { self.borrowable_mib(g) } else { g.memory_mib.saturating_sub(g.others_mib() + g.reserve_mib(true)) }
    }

    /// The PC has Turing cards (compute capability 7.5) and none of them has tensor cores: the GTX 16 family. An engine
    /// built without the tensor-core kernels for that capability reads the prompt about twice as fast there (measured
    /// with an RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER: 538 tokens/s against 315). The choice is made when the engine
    /// is built and holds for every card of that capability, so with an RTX 20 in the PC the plain build stays.
    pub fn turing_without_tensor_cores(&self) -> bool {
        let mut turing = self.usable().filter(|g| g.vendor == Vendor::Nvidia && g.cc == Some((7, 5))).peekable();
        turing.peek().is_some() && turing.all(|g| !g.has_tensor_cores())
    }
}

/// This PC's hardware with the user's choice on the integrated graphics: what every plan and every verdict reads.
pub fn detect(paths: &Paths) -> Result<Hardware> {
    let (choices, bare) = (crate::choices::read(paths)?, detect_bare()?);
    let cpu_bandwidth_mib_s = crate::measure::processor_bandwidth_mib_s(paths, bare.cpu.cores, choices.computer.threads);
    Ok(Hardware { integrated: choices.computer.integrated, cpu_bandwidth_mib_s, ..bare })
}

/// This PC's hardware as it is, without the user's choices. Development builds read it from the JSON file `MANGO_HARDWARE`
/// names, when set: the integration tests give the app a computer other than the one they run on.
pub fn detect_bare() -> Result<Hardware> {
    if cfg!(debug_assertions) {
        if let Some(file) = std::env::var_os("MANGO_HARDWARE") {
            let text = std::fs::read_to_string(&file).with_context(|| format!("MANGO_HARDWARE {}", file.to_string_lossy()))?;
            return serde_json::from_str(&text).with_context(|| format!("MANGO_HARDWARE {}", file.to_string_lossy()));
        }
    }
    let (graphics, nvidia_used) = graphics::read_with_memory(false)?;
    let mut hw = Hardware::from_parts(&graphics, &crate::inspect::processor::read()?, memory::total_mib()?);
    // The counters of the other brands cost the first reading of a process about a second: asked only if a card needs them.
    let others_count = hw.gpus.iter().skip(graphics.nvidia.len()).any(|g| g.holds_a_model());
    let nvidia: Vec<(NvidiaCard, u64)> = graphics.nvidia.iter().cloned().zip(nvidia_used).collect();
    let in_use = if others_count || graphics.nvidia.is_empty() { adapter_memory() } else { HashMap::new() };
    hw.read_memory(&memory_of(&nvidia, &graphics.adapters, &in_use), &own_memory());
    Ok(hw)
}

impl Hardware {
    /// The hardware the plans read, from the readings of `inspect`. The NVIDIA cards are NVML's, in PCI order; the other
    /// adapters of Windows follow them, and DXGI's NVIDIA ones count only when NVML sees none. The processor's cores are
    /// the physical ones, those of low efficiency included.
    pub(crate) fn from_parts(graphics: &Graphics, processor: &Processor, ram_mib: u64) -> Hardware {
        let nvidia = graphics.nvidia.iter().enumerate().map(|(i, card)| Gpu {
            index: i as u32,
            name: card.name.value.clone(),
            vendor: Vendor::Nvidia,
            memory_mib: card.memory_mib.value,
            shared_mib: 0,
            cuda_driver: Some(card.cuda_driver.value),
            cc: Some(card.compute_capability.value),
            used_mib: None,
        });
        let others = beside_nvml(graphics.nvidia.is_empty(), &graphics.adapters).enumerate().map(|(i, (vendor, a))| Gpu {
            index: (graphics.nvidia.len() + i) as u32,
            name: a.name.value.clone(),
            vendor,
            memory_mib: a.dedicated_mib.value,
            shared_mib: a.shared_mib.value,
            cuda_driver: None,
            cc: None,
            used_mib: None,
        });
        let features = processor.features.value;
        Hardware {
            gpus: nvidia.chain(others).collect(),
            cpu: Cpu { name: processor.name.value.clone(), cores: processor.physical_cores.value, performance_cores: processor.performance_cores.value, avx2: features.avx2, avx512: features.avx512f },
            ram_mib,
            integrated: false,
            nvml_error: graphics.nvml_error.clone(),
            cpu_bandwidth_mib_s: None,
        }
    }
}

impl From<&Inspection> for Hardware {
    fn from(i: &Inspection) -> Hardware {
        Hardware::from_parts(&i.graphics, &i.processor, i.memory.total_mib.value)
    }
}

/// Which llama.cpp build suits this hardware.
pub fn choose_build(hw: &Hardware) -> Build {
    let gpus: Vec<&Gpu> = hw.usable().collect();
    if gpus.is_empty() {
        return Build::Cpu;
    }
    let nvidia: Vec<&Gpu> = gpus.iter().copied().filter(|s| s.vendor == Vendor::Nvidia).collect();
    // CUDA only if all the NVIDIA cards have a driver that says its version: a single one without, and the driver
    // isn't reliable.
    let driver = nvidia.iter().map(|s| s.cuda_driver).collect::<Option<Vec<_>>>().and_then(|v| v.into_iter().min());
    if let Some(driver) = driver {
        let turing_or_later = nvidia.iter().all(|s| s.cc.is_some_and(|cc| cc >= CC_MIN_CUDA_13));
        if driver >= CUDA_13_BUILD && turing_or_later {
            return Build::Cuda13;
        }
        if driver >= CUDA_12_BUILD {
            return Build::Cuda12;
        }
    }
    Build::Vulkan
}

// --- memory in use of every card -------------------------------------------------------------

/// What the engines of this process hold on the cards: one entry for each manager (its owner number), with what it holds on each
/// card (index, MiB) and, once it stopped, the moment from which the card has given the memory back.
struct Own {
    owner: u64,
    held: Vec<(u32, u64)>,
    until: Option<std::time::Instant>,
}

static OWN_ENGINES: std::sync::Mutex<Vec<Own>> = std::sync::Mutex::new(Vec::new());

fn own_engines() -> std::sync::MutexGuard<'static, Vec<Own>> {
    OWN_ENGINES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The manager `owner` says what its engine holds on the cards it runs on. A plan made while the engine runs counts that memory as
/// free: the model it starts takes the engine's place. It is the gain in the memory in use of the whole card while the engine loaded
/// (NVML gives no memory by process for a card Windows drives: `nvidia-smi` shows N/A), so what another program took meanwhile is
/// counted as the engine's.
pub fn set_own_memory(owner: u64, held: Vec<(u32, u64)>) {
    let mut all = own_engines();
    all.retain(|o| o.owner != owner);
    all.push(Own { owner, held, until: None });
}

/// The engine of `owner` stopped: the cards give its memory back within `within`, and until then it is still not another program's.
pub fn release_own_memory(owner: u64, within: std::time::Duration) {
    if let Some(o) = own_engines().iter_mut().find(|o| o.owner == owner) {
        o.until = Some(std::time::Instant::now() + within);
    }
}

/// The manager `owner` is gone.
pub fn forget_own_memory(owner: u64) {
    own_engines().retain(|o| o.owner != owner);
}

/// A stopped engine's memory is still counted as its own, for the cards have not given it back yet: whoever shows what the cards
/// hold reads them again when this ends.
pub fn own_memory_settling() -> bool {
    own_memory_settles_at().is_some()
}

/// When the last stopped engine's memory stops being counted as its own, if one still is: whoever shows what the cards hold
/// looks again then.
pub fn own_memory_settles_at() -> Option<std::time::Instant> {
    let now = std::time::Instant::now();
    own_engines().iter().filter_map(|o| o.until).filter(|u| *u > now).max()
}

fn own_memory() -> Vec<(u32, u64)> {
    let now = std::time::Instant::now();
    let mut held: Vec<(u32, u64)> = Vec::new();
    for o in own_engines().iter().filter(|o| o.until.is_none_or(|u| u > now)) {
        for (index, mib) in &o.held {
            match held.iter_mut().find(|h| h.0 == *index) {
                Some(h) => h.1 += mib,
                None => held.push((*index, *mib)),
            }
        }
    }
    held
}

impl Hardware {
    /// Sets `Gpu::used_mib` from `used` (as `gpu_memory` gives it): the memory in use on each card less `own`, what Mango Code's
    /// own engine holds there. A card that `used` does not tell keeps no reading.
    pub(crate) fn read_memory(&mut self, used: &[(u32, u64, u64)], own: &[(u32, u64)]) {
        for g in self.gpus.iter_mut() {
            let held = own.iter().find(|o| o.0 == g.index).map_or(0, |o| o.1);
            g.used_mib = used.iter().find(|u| u.0 == g.index).map(|u| u.1.saturating_sub(held));
        }
    }
}

/// Memory in use right now on each card, numbered as `detect` numbers them: (index, MiB used, MiB total). A card that cannot
/// be read is not in the list: whoever needs it says so, it is not a card with nothing in use.
pub fn gpu_memory() -> Vec<(u32, u64, u64)> {
    let nvidia = graphics::nvidia_cards().unwrap_or_default();
    match graphics::adapters(false) {
        Ok(adapters) => memory_of(&nvidia, &adapters, &adapter_memory()),
        Err(_) => memory_of(&nvidia, &[], &HashMap::new()),
    }
}

/// `gpu_memory` from its three sources: the NVML cards with what is in use on them, the DXGI adapters, and the bytes of
/// dedicated memory in use by LUID. The cards are numbered as `Hardware::from_parts` numbers them.
fn memory_of(nvidia: &[(NvidiaCard, u64)], adapters: &[Adapter], in_use: &HashMap<u64, u64>) -> Vec<(u32, u64, u64)> {
    let mut cards: Vec<(u32, u64, u64)> = nvidia.iter().enumerate().map(|(i, (card, used))| (i as u32, *used, card.memory_mib.value)).collect();
    for (i, (_, adapter)) in beside_nvml(nvidia.is_empty(), adapters).enumerate() {
        if let Some(bytes) = in_use.get(&adapter.luid) {
            cards.push(((nvidia.len() + i) as u32, bytes >> 20, adapter.dedicated_mib.value));
        }
    }
    cards
}

/// Bytes of dedicated memory in use on each graphics adapter by all the programs together, by the adapter's LUID. An adapter
/// that does not answer is not in the map.
fn adapter_memory() -> HashMap<u64, u64> {
    let mut in_use = HashMap::new();
    let (mut query, mut counter) = (0isize, 0isize);
    // SAFETY: the query and the counter are handles of this function, closed before it returns. The buffer has the size the
    // counters ask for, in u64 units for the alignment of the items, and is read only up to the count they give.
    unsafe {
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
            return in_use;
        }
        if PdhAddEnglishCounterW(query, w!(r"\GPU Adapter Memory(*)\Dedicated Usage"), 0, &mut counter) == 0 && PdhCollectQueryData(query) == 0 {
            let (mut size, mut count) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut size, &mut count, None) == PDH_MORE_DATA {
                let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
                let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut size, &mut count, Some(items)) == 0 {
                    for item in std::slice::from_raw_parts(items, count as usize) {
                        let luid = item.szName.to_string().ok().and_then(|name| luid_of(&name));
                        if let (Some(luid), 0) = (luid, item.FmtValue.CStatus) {
                            *in_use.entry(luid).or_insert(0) += item.FmtValue.Anonymous.largeValue.max(0) as u64;
                        }
                    }
                }
            }
        }
        PdhCloseQuery(query);
    }
    in_use
}

/// The LUID an instance of the adapter counters names: `luid_0x00000000_0x00011920_phys_0` is `0x11920`.
fn luid_of(instance: &str) -> Option<u64> {
    let mut parts = instance.strip_prefix("luid_")?.split('_').map(|p| u64::from_str_radix(p.strip_prefix("0x")?, 16).ok());
    let (high, low) = (parts.next()??, parts.next()??);
    Some(high << 32 | low)
}


/// The adapters of Windows that are cards of the list after the NVML ones, with their brand: the NVIDIA ones only if NVML
/// sees no NVIDIA card (`nvml_empty`).
fn beside_nvml(nvml_empty: bool, adapters: &[Adapter]) -> impl Iterator<Item = (Vendor, &Adapter)> {
    adapters.iter().map(|a| (a.vendor.value, a)).filter(move |(vendor, _)| *vendor != Vendor::Nvidia || nvml_empty)
}

/// The RAM the programs leave free right now.
pub fn free_ram_mib() -> Result<u64> {
    memory::free_mib()
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::*;

    pub fn nvidia(index: u32, name: &str, memory_mib: u64, cc: (u32, u32), cuda_driver: (u32, u32)) -> Gpu {
        Gpu { index, name: name.into(), vendor: Vendor::Nvidia, memory_mib, shared_mib: 0, cuda_driver: Some(cuda_driver), cc: Some(cc), used_mib: None }
    }

    pub fn other(index: u32, name: &str, vendor: Vendor, memory_mib: u64) -> Gpu {
        Gpu { index, name: name.into(), vendor, memory_mib, shared_mib: 0, cuda_driver: None, cc: None, used_mib: None }
    }

    /// The processor's graphics, with the memory the BIOS gives it and the memory of the PC it may borrow.
    pub fn integrated(index: u32, name: &str, memory_mib: u64, shared_mib: u64) -> Gpu {
        let vendor = if name.starts_with("Intel") { Vendor::Intel } else { Vendor::Amd };
        Gpu { index, name: name.into(), vendor, memory_mib, shared_mib, cuda_driver: None, cc: None, used_mib: None }
    }

    pub fn fake_cpu() -> Cpu {
        Cpu { name: "Fake CPU".into(), cores: 8, performance_cores: 8, avx2: true, avx512: false }
    }

    pub fn pc(gpus: Vec<Gpu>, ram_mib: u64) -> Hardware {
        Hardware { gpus, cpu: fake_cpu(), ram_mib, integrated: false, nvml_error: None, cpu_bandwidth_mib_s: None }
    }

    /// What `detect` assembles from the readings: the cards NVML lists and the adapters Windows lists.
    pub fn from_readings(nvidia: Vec<crate::inspect::NvidiaCard>, adapters: Vec<crate::inspect::Adapter>, ram_mib: u64) -> Hardware {
        use crate::inspect::tests::{graphics, processor};
        Hardware::from_parts(&graphics(adapters, nvidia), &processor(8, 0), ram_mib)
    }

    /// Two identical cards, RTX 3060 12 GB, and a GTX 1080, in PCI order.
    pub fn twin_gpus() -> Hardware {
        pc(
            vec![
                nvidia(0, "NVIDIA GeForce RTX 3060", 12288, (8, 6), (12, 6)),
                nvidia(1, "NVIDIA GeForce GTX 1080", 8192, (6, 1), (12, 6)),
                nvidia(2, "NVIDIA GeForce RTX 3060", 12288, (8, 6), (12, 6)),
            ],
            65_536,
        )
    }

    /// Three cards, RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER (driver 560.94: CUDA 12.6), in PCI order.
    pub fn three_gpus() -> Hardware {
        pc(
            vec![
                nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6), (12, 6)),
                nvidia(1, "NVIDIA GeForce GTX 1080", 8192, (6, 1), (12, 6)),
                nvidia(2, "NVIDIA GeForce GTX 1660 SUPER", 6144, (7, 5), (12, 6)),
            ],
            65_536,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;
    use crate::inspect::graphics::adapter;
    use crate::inspect::tests::nvidia_card;

    #[test]
    fn identical_cards_are_told_apart_by_their_order_and_a_name_alone_names_them_all() {
        let hw = twin_gpus();
        let ids: Vec<String> = hw.gpus.iter().map(|g| hw.card_id(g)).collect();
        assert_eq!(ids, ["NVIDIA GeForce RTX 3060 #1", "NVIDIA GeForce GTX 1080", "NVIDIA GeForce RTX 3060 #2"]);
        let named = |entry: &str| hw.gpus.iter().filter(|g| hw.names(entry, g)).map(|g| g.index).collect::<Vec<_>>();
        assert_eq!(named("NVIDIA GeForce RTX 3060 #2"), [2]);
        assert_eq!(named("NVIDIA GeForce RTX 3060"), [0, 2]);
        assert_eq!(named("NVIDIA GeForce GTX 1080"), [1]);
        assert_eq!(named("NVIDIA GeForce RTX 3060 #3"), Vec::<u32>::new());
        let three = three_gpus();
        assert!(three.gpus.iter().all(|g| three.card_id(g) == g.name), "a card without a twin keeps its name");
    }

    #[test]
    fn without_cards_the_cpu_is_used() {
        assert_eq!(choose_build(&pc(vec![], 16_384)), Build::Cpu);
    }

    #[test]
    fn integrated_graphics_does_not_count() {
        let hw = pc(vec![other(0, "Intel(R) UHD Graphics 770", Vendor::Intel, 128)], 16_384);
        assert_eq!(choose_build(&hw), Build::Cpu);
        assert_eq!(hw.usable().count(), 0);
    }

    /// The BIOS of a laptop gives the integrated graphics up to 4 GiB of the PC's own memory: no model fits there with
    /// its context, and the processor has the rest.
    #[test]
    fn integrated_graphics_does_not_count_with_the_memory_a_laptop_gives_it() {
        for (name, vendor) in [
            ("AMD Radeon(TM) Graphics", Vendor::Amd),
            ("AMD Radeon(TM) Vega 8 Graphics", Vendor::Amd),
            ("AMD Radeon RX Vega 11 Graphics", Vendor::Amd),
            ("AMD Radeon 780M Graphics", Vendor::Amd),
            ("Intel(R) UHD Graphics 770", Vendor::Intel),
            ("Intel(R) Iris(R) Xe Graphics", Vendor::Intel),
            ("Intel(R) Arc(TM) Graphics", Vendor::Intel),
            ("Intel(R) HD Graphics 620", Vendor::Intel),
            ("Intel(R) Graphics", Vendor::Intel),
            ("Intel(R) Arc(TM) 140V GPU (16GB)", Vendor::Intel),
            ("Intel(R) Arc(TM) 140T GPU (16GB)", Vendor::Intel),
            ("Intel(R) Arc(TM) 130T GPU", Vendor::Intel),
            ("AMD Radeon(TM) 610M", Vendor::Amd),
            ("AMD Radeon(TM) R5 Graphics", Vendor::Amd),
            ("AMD Radeon 8060S Graphics", Vendor::Amd),
        ] {
            let hw = pc(vec![other(0, name, vendor, 4096)], 16_384);
            assert_eq!(hw.usable().count(), 0, "{name}");
            assert_eq!(choose_build(&hw), Build::Cpu, "{name}");
        }
    }

    /// Integrated graphics that was given 8 GB or more (a Ryzen AI Max, a mini PC set that way) is the card of that PC:
    /// the memory is taken from the processor's and the models run on Vulkan. Windows reports a setting some MiB short.
    #[test]
    fn integrated_graphics_given_8_gb_or_more_is_a_card() {
        for (name, vendor, memory_mib, ram_mib) in [
            ("AMD Radeon(TM) 8060S Graphics", Vendor::Amd, 98_304, 32_000),
            ("AMD Radeon(TM) 8060S Graphics", Vendor::Amd, 32_768, 32_000),
            ("AMD Radeon(TM) 8050S Graphics", Vendor::Amd, 8176, 24_000),
            ("AMD Radeon 780M Graphics", Vendor::Amd, 16_384, 16_000),
            ("Intel(R) Arc(TM) Graphics", Vendor::Intel, 8192, 24_000),
        ] {
            let hw = pc(vec![other(0, name, vendor, memory_mib)], ram_mib);
            assert_eq!(hw.usable().map(|g| g.name.as_str()).collect::<Vec<_>>(), [name], "{memory_mib} MiB");
            assert_eq!(choose_build(&hw), Build::Vulkan, "{name}, {memory_mib} MiB");
        }
        let below = pc(vec![other(0, "AMD Radeon(TM) 8060S Graphics", Vendor::Amd, 6144)], 58_000);
        assert_eq!((below.usable().count(), choose_build(&below)), (0, Build::Cpu));
    }

    /// A laptop with only the processor's graphics (values as Windows gives them for a Ryzen 7 5825U with 16 GB): off at
    /// first; with the user's switch on it is the card of the plan, with the PC's memory it may borrow, less what Windows
    /// and the other programs keep and the engine's margin.
    #[test]
    fn integrated_graphics_borrows_the_ram_when_the_user_lets_it() {
        let mut hw = pc(vec![integrated(0, "AMD Radeon(TM) Graphics", 512, 7_700)], 15_700);
        assert_eq!((hw.usable().count(), choose_build(&hw)), (0, Build::Cpu), "off at first");

        hw.integrated = true;
        assert_eq!(hw.usable().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["AMD Radeon(TM) Graphics"]);
        assert_eq!(choose_build(&hw), Build::Vulkan);
        assert!(hw.borrows_ram(&hw.gpus[0]));
        assert_eq!(hw.model_memory_mib(&hw.gpus[0]), 7_700 - 1024, "the memory it may borrow, less the engine's margin");

        hw.ram_mib = 8_000;
        assert_eq!(hw.model_memory_mib(&hw.gpus[0]), 8_000 - 4096 - 1024, "never more than the RAM Windows and the programs leave");
        hw.ram_mib = 5_000;
        assert_eq!((hw.usable().count(), choose_build(&hw)), (0, Build::Cpu), "nothing left to borrow");
    }

    /// The integrated graphics is never added to a dedicated card that counts, whatever memory it has: a model runs on one
    /// kind of memory, and the engine with Vulkan leaves the integrated one out by itself when there is a dedicated card.
    #[test]
    fn with_a_dedicated_card_the_integrated_graphics_does_not_count() {
        let mut hw = three_gpus();
        hw.gpus.push(integrated(3, "Intel(R) UHD Graphics 630", 128, 32_000));
        hw.integrated = true;
        assert_eq!(hw.usable().count(), 3);
        assert_eq!(choose_build(&hw), Build::Cuda12);

        let mut amd = pc(vec![other(0, "AMD Radeon RX 7800 XT", Vendor::Amd, 16_368), integrated(1, "AMD Radeon(TM) 8060S Graphics", 32_768, 16_000)], 64_000);
        assert_eq!(amd.usable().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["AMD Radeon RX 7800 XT"]);
        amd.integrated = true;
        assert_eq!(amd.usable().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["AMD Radeon RX 7800 XT"]);
        assert!(!amd.borrows_ram(&amd.gpus[1]));
    }

    /// Integrated graphics given the memory of a card by the BIOS counts on that memory, switch or not: it does not borrow.
    #[test]
    fn integrated_graphics_with_a_card_of_memory_does_not_borrow() {
        let mut hw = pc(vec![integrated(0, "AMD Radeon(TM) 8060S Graphics", 65_536, 31_000)], 64_000);
        for on in [false, true] {
            hw.integrated = on;
            assert_eq!(hw.usable().count(), 1);
            assert!(!hw.borrows_ram(&hw.gpus[0]));
            assert_eq!(hw.model_memory_mib(&hw.gpus[0]), 65_536 - UNMEASURED_RESERVE_MIB, "a card of another brand keeps the count from before the measure");
        }
    }

    #[test]
    fn dxgi_gives_the_memory_an_adapter_may_borrow() {
        let hw = from_readings(vec![], vec![adapter("AMD Radeon(TM) Graphics", 0x1002, 0x1638, 512, 7_700, 0x200)], 16_384);
        assert_eq!(hw.gpus[0].shared_mib, 7_700);
    }

    /// Next to an NVIDIA card with CUDA the engine uses only that one, as with any card of another brand.
    #[test]
    fn integrated_graphics_with_much_memory_does_not_take_cuda_away() {
        let mut hw = three_gpus();
        hw.gpus.push(other(3, "AMD Radeon(TM) 8060S Graphics", Vendor::Amd, 32_768));
        assert_eq!(choose_build(&hw), Build::Cuda12);
    }

    #[test]
    fn a_discrete_card_counts_whoever_makes_it() {
        for (name, vendor, memory_mib) in [
            ("AMD Radeon RX 7800 XT", Vendor::Amd, 16_368),
            ("AMD Radeon RX 6800M", Vendor::Amd, 12_272),
            ("AMD Radeon RX Vega 64", Vendor::Amd, 8176),
            ("AMD Radeon Pro W7800", Vendor::Amd, 32_752),
            ("Intel(R) Arc(TM) A770 Graphics", Vendor::Intel, 16_256),
            ("Intel(R) Arc(TM) B580 Graphics", Vendor::Intel, 12_272),
            ("Intel(R) Iris(R) Xe MAX Graphics", Vendor::Intel, 4096),
            ("Intel(R) Arc(TM) A370M Graphics", Vendor::Intel, 4096),
            ("Intel(R) Arc(TM) A550M Graphics", Vendor::Intel, 8192),
            ("Intel(R) Arc(TM) A730M Graphics", Vendor::Intel, 12_288),
            ("Intel(R) Arc(TM) A770M Graphics", Vendor::Intel, 16_256),
            ("Intel(R) Arc(TM) Pro A60 Graphics", Vendor::Intel, 12_288),
            ("Intel(R) Data Center GPU Max 1100", Vendor::Intel, 49_152),
            ("AMD Radeon Pro WX 7100", Vendor::Amd, 8176),
            ("AMD Radeon Pro WX 7100 Graphics", Vendor::Amd, 8176),
            ("AMD Radeon(TM) Pro W6600 Graphics", Vendor::Amd, 8176),
            ("AMD FirePro W5100", Vendor::Amd, 4096),
            ("AMD FirePro W5100 Graphics", Vendor::Amd, 4096),
        ] {
            let hw = pc(vec![other(0, name, vendor, memory_mib)], 16_384);
            assert_eq!(hw.usable().count(), 1, "{name}");
            assert_eq!(choose_build(&hw), Build::Vulkan, "{name}");
        }
    }

    #[test]
    fn amd_and_intel_go_on_vulkan() {
        assert_eq!(choose_build(&pc(vec![other(0, "AMD Radeon RX 7800 XT", Vendor::Amd, 16_368)], 32_768)), Build::Vulkan);
        assert_eq!(choose_build(&pc(vec![other(0, "Intel(R) Arc(TM) A770", Vendor::Intel, 16_256)], 32_768)), Build::Vulkan);
    }

    #[test]
    fn nvidia_with_a_cuda_13_driver_and_recent_cards_uses_cuda_13() {
        let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 5070", 12_227, (12, 0), (13, 5))], 32_768);
        assert_eq!(choose_build(&hw), Build::Cuda13);
    }

    #[test]
    fn nvidia_with_a_cuda_12_driver_uses_cuda_12() {
        assert_eq!(choose_build(&three_gpus()), Build::Cuda12);
        let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4070", 12_282, (8, 9), (12, 4))], 32_768);
        assert_eq!(choose_build(&hw), Build::Cuda12);
    }

    /// CUDA 13 dropped Pascal: with a GTX 10 in the PC the build is 12 even if the driver supports 13.
    #[test]
    fn a_pascal_card_stays_on_cuda_12_even_with_a_13_driver() {
        let hw = pc(
            vec![
                nvidia(0, "NVIDIA GeForce RTX 3060 Ti", 8192, (8, 6), (13, 5)),
                nvidia(1, "NVIDIA GeForce GTX 1080", 8192, (6, 1), (13, 5)),
            ],
            65_536,
        );
        assert_eq!(choose_build(&hw), Build::Cuda12);
    }

    /// A CUDA 13.0-13.4 driver isn't enough for build 13.5 but supports 12.
    #[test]
    fn an_old_13_driver_uses_cuda_12() {
        for driver in [(13, 0), (13, 4)] {
            let hw = pc(vec![nvidia(0, "NVIDIA GeForce RTX 4090", 24_564, (8, 9), driver)], 65_536);
            assert_eq!(choose_build(&hw), Build::Cuda12, "{driver:?}");
        }
    }

    #[test]
    fn nvidia_with_an_old_or_mute_driver_goes_on_vulkan() {
        let old = pc(vec![nvidia(0, "NVIDIA GeForce GTX 1060", 6144, (6, 1), (11, 4))], 16_384);
        assert_eq!(choose_build(&old), Build::Vulkan);
        let mute = pc(vec![other(0, "NVIDIA GeForce GTX 1060", Vendor::Nvidia, 6144)], 16_384);
        assert_eq!(choose_build(&mute), Build::Vulkan);
    }

    #[test]
    fn nvidia_with_cuda_beats_amd_in_the_same_pc() {
        let hw = pc(
            vec![nvidia(0, "NVIDIA GeForce RTX 3060", 12_288, (8, 6), (12, 6)), other(1, "AMD Radeon RX 6600", Vendor::Amd, 8176)],
            32_768,
        );
        assert_eq!(choose_build(&hw), Build::Cuda12);
    }

    #[test]
    fn the_vendor_id_gives_the_brand() {
        assert_eq!(vendor_from_id(0x10DE), Vendor::Nvidia);
        assert_eq!(vendor_from_id(0x1002), Vendor::Amd);
        assert_eq!(vendor_from_id(0x8086), Vendor::Intel);
        assert_eq!(vendor_from_id(0x1414), Vendor::Other);
    }

    #[test]
    fn merging_nvml_and_dxgi_does_not_duplicate_the_nvidia_cards() {
        let adapters = vec![
            adapter("NVIDIA GeForce RTX 3060", 0x10DE, 0x2504, 12_090, 0, 0x100),
            adapter("AMD Radeon(TM) Graphics", 0x1002, 0x1638, 512, 0, 0x200),
        ];
        let v = from_readings(vec![nvidia_card("NVIDIA GeForce RTX 3060", 12_288, (8, 6), (12, 6))], adapters, 32_768).gpus;
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].memory_mib, 12_288, "for NVIDIA cards NVML rules");
        assert_eq!((v[1].vendor, v[1].index, v[1].cuda_driver), (Vendor::Amd, 1, None));
    }

    /// The memory in use of every brand: NVML's for the NVIDIA cards, Windows' counters by LUID for the others, numbered as the
    /// list of `detect`. An adapter the counters do not give is not in the reading, and the cards after it keep their numbers.
    #[test]
    fn the_memory_in_use_is_read_for_every_brand_with_the_numbers_of_the_list() {
        let dxgi = |luid: u64, vendor_id: u32, memory_mib: u64| adapter("", vendor_id, 0, memory_mib, 0, luid);
        let adapters = [dxgi(0x100, 0x10DE, 12_090), dxgi(0x200, 0x1002, 16_368), dxgi(0x300, 0x8086, 128), dxgi(0x400, 0x1002, 8_176)];
        let gib = |n: u64| n << 30;
        let in_use = HashMap::from([(0x100, gib(1)), (0x200, gib(15)), (0x300, 5 << 20), (0x999, gib(3))]);

        let nvml = vec![(nvidia_card("NVIDIA GeForce RTX 3060", 12_288, (8, 6), (12, 6)), 700)];
        assert_eq!(memory_of(&nvml, &adapters, &in_use), [(0, 700, 12_288), (1, 15_360, 16_368), (2, 5, 128)], "NVML rules for the NVIDIA card; the fourth adapter has no counter");

        let radeon = [adapters[1].clone()];
        assert_eq!(memory_of(&[], &radeon, &in_use), [(0, 15_360, 16_368)], "a PC without NVIDIA: the Radeon is card 0, as in `detect`");
        assert_eq!(memory_of(&[], &adapters, &in_use), [(0, 1_024, 12_090), (1, 15_360, 16_368), (2, 5, 128)], "NVML silent: DXGI's NVIDIA card is read from the counters");
        assert_eq!(memory_of(&[], &radeon, &HashMap::new()), [], "counters that do not answer: nothing is read");
    }

    /// The instances of «GPU Adapter Memory» as Windows names them (two of them as read on a PC of the tests).
    #[test]
    fn an_adapter_counter_is_named_by_its_luid() {
        assert_eq!(luid_of("luid_0x00000000_0x00011920_phys_0"), Some(0x11920));
        assert_eq!(luid_of("luid_0x00000001_0x000118f3_phys_1"), Some(0x1_000118f3));
        assert_eq!(luid_of("_Total"), None);
        assert_eq!(luid_of("luid_0x00000000_phys_0"), None);
    }

    #[test]
    fn if_nvml_is_silent_dxgis_nvidia_cards_stay_without_cuda() {
        let v = from_readings(vec![], vec![adapter("NVIDIA GeForce GTX 1650", 0x10DE, 0x1F82, 4096, 0, 0x100)], 16_384).gpus;
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].vendor, v[0].cuda_driver, v[0].cc), (Vendor::Nvidia, None, None));
        assert_eq!(choose_build(&pc(v, 16_384)), Build::Vulkan);
    }

    /// Issue #2: a GT 710 has a legacy driver whose NVML lacks functions, so it comes from DXGI. It is sold with 1 or
    /// 2 GiB: either way no model fits on it and it doesn't count, like the processor's integrated graphics next to
    /// it. The build is the processor's.
    #[test]
    fn an_old_small_nvidia_card_read_from_dxgi_leaves_the_processor() {
        for memory_mib in [1024, 2048] {
            let adapters = vec![
                adapter("NVIDIA GeForce GT 710", 0x10DE, 0x128B, memory_mib, 0, 0x100),
                adapter("Intel(R) Graphics", 0x8086, 0x4680, 128, 0, 0x200),
            ];
            let hw = from_readings(vec![], adapters, 16_384);
            assert_eq!(hw.usable().count(), 0, "{memory_mib} MiB");
            assert_eq!(choose_build(&hw), Build::Cpu, "{memory_mib} MiB");
        }
    }

    /// Test on a real PC with RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER, in PCI order, with driver 560.94 (CUDA 12.6).
    #[test]
    #[ignore = "requires an RTX 3060 Ti, a GTX 1080 and a GTX 1660 SUPER"]
    fn detects_the_three_real_gpus() {
        let hw = detect_bare().unwrap();
        println!("{hw:#?}");
        // The three NVIDIA cards, and the CPU's integrated graphics (Intel UHD 630, 128 MiB) which doesn't count.
        let names: Vec<&str> = hw.usable().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["NVIDIA GeForce RTX 3060 Ti", "NVIDIA GeForce GTX 1080", "NVIDIA GeForce GTX 1660 SUPER"]);
        assert!(hw.usable().all(|s| s.vendor == Vendor::Nvidia && s.cuda_driver == Some((12, 6))));
        assert_eq!(hw.usable().map(|s| s.cc).collect::<Vec<_>>(), [Some((8, 6)), Some((6, 1)), Some((7, 5))]);
        assert!(hw.gpus.iter().any(|s| s.vendor == Vendor::Intel && s.memory_mib < MIN_GPU_MEMORY_MIB));
        assert_eq!(choose_build(&hw), Build::Cuda12);
        assert!(hw.cpu.cores >= 1 && hw.cpu.avx2 && !hw.cpu.name.is_empty());
        assert!(hw.ram_mib > 4096);
    }
}

#[cfg(test)]
mod own_memory_tests {
    use super::*;
    use std::time::Duration;

    /// What an engine of ours holds is not another program's, also for the time the cards take to give it back after it stopped;
    /// then it is gone, and a manager that is gone takes its memory with it. Card numbers of this test are its own.
    #[test]
    fn a_stopped_engines_memory_is_ours_until_the_cards_have_given_it_back() {
        let held = |index: u32| own_memory().iter().find(|h| h.0 == index).map(|h| h.1);
        set_own_memory(9_001, vec![(9_000, 6000)]);
        set_own_memory(9_002, vec![(9_000, 500), (9_001, 100)]);
        assert_eq!((held(9_000), held(9_001)), (Some(6500), Some(100)), "two managers, each its own");
        release_own_memory(9_001, Duration::from_secs(60));
        assert!(own_memory_settling() && held(9_000) == Some(6500), "just stopped: still counted");
        release_own_memory(9_001, Duration::ZERO);
        assert_eq!(held(9_000), Some(500), "given back");
        forget_own_memory(9_002);
        assert_eq!(held(9_000), None);
        forget_own_memory(9_001);
    }
}

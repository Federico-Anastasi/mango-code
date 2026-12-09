//! What this computer is: its graphics cards, processor, memory and system, read once into one versioned structure.
//!
//! Every field says where it comes from (`Source`): counted or listed by Windows or the processor (`Read`), worked out
//! by us from what was read (`Inferred`), or stated by a driver or by the firmware and passed on as it is (`Declared`).
//! The structure is the shape in which a description of a computer is kept and exchanged, so it holds no name of a
//! person or of the PC, no path, no serial number and no free text but the reason NVML gives when it fails: the memory a
//! driver declares, the model of a card, the counts of cores and caches.
//!
//! `Hardware` (`hardware.rs`) is what the plans read: it is derived from the same readings (`Hardware::from_parts`), so
//! the plans and this description never disagree. The graphics cards, the processor and the memory total are read at every
//! `detect` (without the adapters' driver version and budget, which load the card's driver); the rest (`read`: WMI,
//! the system's device list, the engine) is read only when a description is asked for.

pub(crate) mod graphics;
pub(crate) mod memory;
pub(crate) mod processor;
mod engine_devices;
mod registry;
mod system;
mod wmi;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub use engine_devices::{EngineDevice, EngineDevices, Unavailable};
pub use graphics::{Adapter, Budget, Graphics, NvidiaCard, PciId, PcieLink, SegmentBudget};
pub use memory::{Memory, MemoryForm, MemoryKind, MemoryModule, Modules, ModulesUnread};
pub use processor::{Cache, CacheKind, CoreClass, Features, Processor, Signature};
pub use system::{windows_version, PowerPlan, System, WindowsVersion};

/// The version of the structure: it changes with every change of a field's name, meaning or unit.
pub const VERSION: u32 = 1;

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Counted or listed by Windows or by the processor.
    Read,
    /// Worked out by us from what was read: the brand from the vendor number, performance cores from the efficiency classes.
    Inferred,
    /// Stated by a driver or by the firmware, passed on as it is: a card's memory, a memory module's speed.
    Declared,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sourced<T> {
    pub value: T,
    pub source: Source,
}

impl<T> Sourced<T> {
    pub fn read(value: T) -> Self {
        Sourced { value, source: Source::Read }
    }

    pub fn inferred(value: T) -> Self {
        Sourced { value, source: Source::Inferred }
    }

    pub fn declared(value: T) -> Self {
        Sourced { value, source: Source::Declared }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inspection {
    pub version: u32,
    pub graphics: Graphics,
    pub processor: Processor,
    pub memory: Memory,
    pub system: System,
    /// What the engine says it sees, when it was asked (`read`). `Unavailable` when it did not answer.
    pub engine_devices: Option<Sourced<EngineDevices>>,
}

/// The whole description. `engine` is the program of the engine whose device list is wanted (`llama-server.exe` of an
/// installed build): it is started with `--list-devices` and left at most `engine_devices::LIMIT` to answer, because a
/// graphics driver may never reply. With `None` the engine is not asked.
/// Windows, the power and the NPUs alone: what never fails to read (each field says if it was not there).
pub fn system() -> System {
    system::read()
}

pub fn read(engine: Option<&Path>) -> Result<Inspection> {
    Ok(Inspection {
        version: VERSION,
        graphics: graphics::read(true)?,
        processor: processor::read()?,
        memory: memory::read()?,
        system: system::read(),
        engine_devices: engine.map(|program| engine_devices::ask(program, engine_devices::LIMIT)),
    })
}

#[cfg(test)]
pub(crate) mod tests;

//! The memory of the PC: how much Windows sees, and the modules the firmware declares.

use super::wmi::{self, ModuleRow};
pub use super::wmi::ModulesUnread;
use super::Sourced;
use anyhow::{Context, Result};
use mango_common::tr;
use serde::{Deserialize, Serialize};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// The memory Windows can use: less than what is installed, by what the hardware keeps for itself.
    pub total_mib: Sourced<u64>,
    /// The modules the firmware describes. A laptop with soldered memory lists it as one or more modules of the
    /// `Soldered` form.
    pub modules: Modules,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modules {
    Listed(Sourced<Vec<MemoryModule>>),
    Unread(ModulesUnread),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryModule {
    /// `None` when the firmware leaves it out.
    pub capacity_mib: Option<u64>,
    pub kind: MemoryKind,
    pub form: MemoryForm,
    /// What the module is rated for, in mega-transfers per second.
    pub speed_mts: Option<u32>,
    /// What the memory controller runs it at.
    pub configured_speed_mts: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Ddr,
    Ddr2,
    Ddr3,
    Ddr4,
    Ddr5,
    Lpddr,
    Lpddr2,
    Lpddr3,
    Lpddr4,
    Lpddr5,
    Hbm,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryForm {
    Dimm,
    SoDimm,
    Soldered,
    Unknown,
}

pub(crate) fn read() -> Result<Memory> {
    let listed = match wmi::memory_modules() {
        Ok(rows) => Modules::Listed(Sourced::declared(modules(&rows))),
        Err(why) => Modules::Unread(why),
    };
    Ok(Memory { total_mib: Sourced::read(total_mib()?), modules: listed })
}

/// The modules from what the management service lists. The kind is the SMBIOS memory type, the form the CIM form factor.
pub(crate) fn modules(rows: &[ModuleRow]) -> Vec<MemoryModule> {
    rows.iter()
        .map(|row| MemoryModule {
            capacity_mib: row.capacity_bytes.map(|b| b >> 20),
            kind: match row.smbios_type {
                Some(18) => MemoryKind::Ddr,
                Some(19) => MemoryKind::Ddr2,
                Some(24) => MemoryKind::Ddr3,
                Some(26) => MemoryKind::Ddr4,
                Some(34) => MemoryKind::Ddr5,
                Some(27) => MemoryKind::Lpddr,
                Some(28) => MemoryKind::Lpddr2,
                Some(29) => MemoryKind::Lpddr3,
                Some(30) => MemoryKind::Lpddr4,
                Some(35) => MemoryKind::Lpddr5,
                Some(32 | 33 | 36) => MemoryKind::Hbm,
                _ => MemoryKind::Unknown,
            },
            form: match row.form_factor {
                Some(8) => MemoryForm::Dimm,
                Some(12) => MemoryForm::SoDimm,
                // The chips on the board: SMD, SSMP, QFP, TQFP, SOIC, LCC, PLCC, BGA, FPBGA, LGA.
                Some(14..=23) => MemoryForm::Soldered,
                _ => MemoryForm::Unknown,
            },
            speed_mts: row.speed_mts.filter(|&s| s > 0),
            configured_speed_mts: row.configured_speed_mts.filter(|&s| s > 0),
        })
        .collect()
}

/// The RAM the programs leave free right now.
pub fn free_mib() -> Result<u64> {
    Ok(status()?.ullAvailPhys / (1 << 20))
}

pub(crate) fn total_mib() -> Result<u64> {
    Ok(status()?.ullTotalPhys / (1 << 20))
}

fn status() -> Result<MEMORYSTATUSEX> {
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `m` is initialized with its length, as the function requires.
    unsafe { GlobalMemoryStatusEx(&mut m) }.with_context(|| tr!("Non riesco a leggere la memoria del computer.", "I can't read the computer's memory."))?;
    Ok(m)
}

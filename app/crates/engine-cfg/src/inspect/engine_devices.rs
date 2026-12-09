//! The devices the engine sees: what `llama-server --list-devices` prints, which is the only list that holds for every
//! brand of card with the free memory as the driver declares it. The engine loads the card's driver to answer, and a
//! driver may never reply (a GT 710 did), so it runs as a child process that is killed after a time.

use super::Sourced;
use mango_common::download::{run_with_limit, RunEnd};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// How long the engine has to list its devices.
pub(super) const LIMIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineDevices {
    /// The devices in the order the engine numbers them; empty when it sees none.
    Listed(Vec<EngineDevice>),
    Unavailable(Unavailable),
}

/// Why the engine did not give its devices. No text of the engine goes in: it may carry paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    NotInstalled,
    NotStarted,
    /// It did not answer within the limit and was stopped.
    TimedOut,
    Failed { code: Option<i32> },
    /// It exited well and said something that is not a list of devices.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineDevice {
    /// The engine's way to reach the card: `CUDA`, `Vulkan`.
    pub backend: String,
    pub index: u32,
    pub name: String,
    pub total_mib: u64,
    pub free_mib: u64,
}

/// Asks the engine at `program` for its devices.
pub(super) fn ask(program: &Path, limit: Duration) -> Sourced<EngineDevices> {
    let (Some(dir), Some(name)) = (program.parent(), program.file_name().and_then(|n| n.to_str())) else {
        return Sourced::read(EngineDevices::Unavailable(Unavailable::NotInstalled));
    };
    if !program.is_file() {
        return Sourced::read(EngineDevices::Unavailable(Unavailable::NotInstalled));
    }
    let unavailable = |reason| Sourced::read(EngineDevices::Unavailable(reason));
    match run_with_limit(dir, name, "--list-devices", limit) {
        RunEnd::NotStarted(_) => unavailable(Unavailable::NotStarted),
        RunEnd::NoOutput(_) => unavailable(Unavailable::Unreadable),
        RunEnd::TimedOut => unavailable(Unavailable::TimedOut),
        RunEnd::Exited { status, .. } if !status.success() => unavailable(Unavailable::Failed { code: status.code() }),
        RunEnd::Exited { stdout, stderr, .. } => match [stdout, stderr].iter().find_map(|output| parse(output)) {
            Some(devices) => Sourced::declared(EngineDevices::Listed(devices)),
            None => unavailable(Unavailable::Unreadable),
        },
    }
}

/// The devices of an output that has the `Available devices:` list (llama.cpp writes it, then a line per device or
/// `(none)`); `None` for an output that does not, or whose list has a line of another shape: an engine that changed its
/// format must read as unreadable, not as one that sees no card.
pub(crate) fn parse(output: &str) -> Option<Vec<EngineDevice>> {
    let mut lines = output.lines().skip_while(|l| l.trim() != "Available devices:");
    lines.next()?;
    lines.map(str::trim).filter(|l| !l.is_empty() && *l != "(none)").map(device).collect()
}

/// `  Vulkan0: AMD Radeon(TM) Graphics (8176 MiB, 8000 MiB free)`
fn device(line: &str) -> Option<EngineDevice> {
    let (id, rest) = line.trim().split_once(": ")?;
    let digits = id.chars().rev().take_while(char::is_ascii_digit).count();
    let (backend, index) = id.split_at(id.len() - digits);
    let (name, sizes) = rest.strip_suffix(" free)")?.rsplit_once(" (")?;
    let (total, free) = sizes.split_once(" MiB, ")?;
    Some(EngineDevice {
        backend: backend.to_string(),
        index: index.parse().ok()?,
        name: name.to_string(),
        total_mib: total.parse().ok()?,
        free_mib: free.strip_suffix(" MiB")?.parse().ok()?,
    })
}

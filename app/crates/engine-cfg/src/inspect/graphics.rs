//! The graphics cards, from two places. Windows' adapters (DXGI) list every card of every brand with the memory the
//! driver declares and the budget the system gives; NVML, the NVIDIA driver's own library, adds what only it knows (the
//! CUDA version the driver supports, the compute capability) and numbers the cards in PCI order, the order of
//! `CUDA_VISIBLE_DEVICES`. NVML is the authority for the NVIDIA cards (`hardware::Hardware::from_parts`); DXGI's NVIDIA
//! adapters stand in only when NVML does not answer.

use super::Sourced;
use crate::hardware::{names_integrated_graphics, vendor_from_id, Vendor};
use crate::user;
use anyhow::Result;
use mango_common::tr;
use nvml_wrapper::error::NvmlError;
use nvml_wrapper::Nvml;
use serde::{Deserialize, Serialize};
use windows::core::Interface;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter3, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
    DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
};

/// The graphics of the computer: what Windows lists and what NVML declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Graphics {
    /// Windows' adapters in its order, the processor's integrated graphics among them; software adapters are left out.
    pub adapters: Vec<Adapter>,
    /// The NVIDIA cards as NVML gives them, in PCI order; empty when the NVIDIA driver is not there or does not answer.
    pub nvidia: Vec<NvidiaCard>,
    /// Why NVML did not answer although the NVIDIA driver is there (an old card with a legacy driver, a broken
    /// installation). `None` when it answered or there is no NVIDIA driver.
    pub nvml_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapter {
    pub name: Sourced<String>,
    pub pci_id: Sourced<PciId>,
    pub vendor: Sourced<Vendor>,
    /// The graphics built into the processor. Windows does not say it, so the name tells (`Gpu::is_integrated`).
    pub integrated: Sourced<bool>,
    /// The card's own memory as the driver declares it; for integrated graphics, the part of the PC's memory the BIOS gives it.
    pub dedicated_mib: Sourced<u64>,
    /// The PC's memory the adapter may borrow.
    pub shared_mib: Sourced<u64>,
    /// The four-part version of the driver's user-mode library, as Windows gives it (`32.0.15.6094`).
    pub driver_version: Option<Sourced<String>>,
    /// What the system's video memory manager lets a program use now; `None` when it does not answer.
    pub budget: Option<Sourced<Budget>>,
    /// What Windows' counters name the adapter by. It changes at every boot and joins the memory counters
    /// (`hardware::gpu_memory`): it is not part of the description.
    #[serde(skip)]
    pub luid: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PciId {
    pub vendor: u32,
    pub device: u32,
}

/// `QueryVideoMemoryInfo`, for the two segment groups of DXGI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    /// The card's own memory.
    pub local: SegmentBudget,
    /// The PC's memory the adapter borrows.
    pub non_local: SegmentBudget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentBudget {
    pub budget_mib: u64,
    pub available_for_reservation_mib: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NvidiaCard {
    pub name: Sourced<String>,
    pub pci_id: Sourced<PciId>,
    pub memory_mib: Sourced<u64>,
    /// CUDA compute capability, e.g. (8, 6).
    pub compute_capability: Sourced<(u32, u32)>,
    /// The highest CUDA version the driver supports, e.g. (12, 6).
    pub cuda_driver: Sourced<(u32, u32)>,
    /// The NVIDIA driver's version as it is written on its installer (`560.94`).
    pub driver_version: Option<Sourced<String>>,
    pub pcie: Option<Sourced<PcieLink>>,
}

/// The widest link the card and its slot allow (what a card reaches under load; at rest it slows down).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcieLink {
    pub generation: u32,
    pub lanes: u32,
}

/// An adapter as the system lists it. The brand and whether it is integrated come from the vendor number and the name.
pub(crate) fn adapter(name: &str, vendor_id: u32, device_id: u32, dedicated_mib: u64, shared_mib: u64, luid: u64) -> Adapter {
    let vendor = vendor_from_id(vendor_id);
    Adapter {
        name: Sourced::declared(name.to_string()),
        pci_id: Sourced::read(PciId { vendor: vendor_id, device: device_id }),
        vendor: Sourced::inferred(vendor),
        integrated: Sourced::inferred(names_integrated_graphics(vendor, name)),
        dedicated_mib: Sourced::declared(dedicated_mib),
        shared_mib: Sourced::declared(shared_mib),
        driver_version: None,
        budget: None,
        luid,
    }
}

/// `full`: also the driver version and Windows' memory budget of each adapter, which load the card's driver and which no
/// plan reads; the plans and the memory in use ask without them, the description of the computer with them.
pub(crate) fn read(full: bool) -> Result<Graphics> {
    read_with_memory(full).map(|(graphics, _)| graphics)
}

/// `read`, with the MiB in use on each NVIDIA card, in the order of `Graphics::nvidia`: the same NVML reading that gives the cards.
pub(crate) fn read_with_memory(full: bool) -> Result<(Graphics, Vec<u64>)> {
    let reading = nvidia_cards();
    let used = reading.as_ref().map(|cards| cards.iter().map(|(_, used)| *used).collect()).unwrap_or_default();
    let (nvidia, nvml_error) = nvml_outcome(reading);
    Ok((Graphics { adapters: adapters(full)?, nvidia, nvml_error }, used))
}

/// What an NVML reading gives: the cards, or the reason it did not answer. No NVIDIA driver on the PC is not an error.
pub(crate) fn nvml_outcome(reading: Result<Vec<(NvidiaCard, u64)>, NvmlError>) -> (Vec<NvidiaCard>, Option<String>) {
    match reading {
        Ok(cards) => (cards.into_iter().map(|(card, _)| card).collect(), None),
        Err(NvmlError::DriverNotLoaded | NvmlError::LibraryNotFound | NvmlError::LibloadingError(_)) => (Vec::new(), None),
        // A driver that doesn't answer as asked (a GT 710's legacy driver lacks functions of today's NVML) must not keep
        // the app from starting: DXGI's cards stand in and at worst the model runs on the processor.
        Err(e) => (Vec::new(), Some(e.to_string())),
    }
}

/// The NVIDIA cards in PCI order, as NVML gives them, each with the MiB in use on it.
pub(crate) fn nvidia_cards() -> Result<Vec<(NvidiaCard, u64)>, NvmlError> {
    let nvml = Nvml::init()?;
    let version = nvml.sys_cuda_driver_version()?;
    let cuda_driver = ((version / 1000) as u32, ((version % 1000) / 10) as u32);
    // Only described, never planned on: a driver that lacks the call keeps its cards.
    let driver_version = nvml.sys_driver_version().ok();
    let mut found = Vec::new();
    for i in 0..nvml.device_count()? {
        let d = nvml.device_by_index(i)?;
        let pci = d.pci_info()?;
        let cc = d.cuda_compute_capability()?;
        let memory = d.memory_info()?;
        let pcie = d.max_pcie_link_gen().ok().zip(d.max_pcie_link_width().ok()).map(|(generation, lanes)| Sourced::declared(PcieLink { generation, lanes }));
        let card = NvidiaCard {
            name: Sourced::declared(d.name()?),
            pci_id: Sourced::read(PciId { vendor: pci.pci_device_id & 0xFFFF, device: pci.pci_device_id >> 16 }),
            memory_mib: Sourced::declared(memory.total >> 20),
            compute_capability: Sourced::declared((cc.major as u32, cc.minor as u32)),
            cuda_driver: Sourced::declared(cuda_driver),
            driver_version: driver_version.clone().map(Sourced::declared),
            pcie,
        };
        found.push(((pci.domain, pci.bus, pci.device), card, memory.used >> 20));
    }
    // CUDA_DEVICE_ORDER=PCI_BUS_ID numbers the cards by PCI address: they are ordered explicitly, without trusting
    // NVML's order.
    found.sort_by_key(|t| t.0);
    Ok(found.into_iter().map(|(_, card, used_mib)| (card, used_mib)).collect())
}

/// Windows' graphics adapters, without the software ones (Microsoft Basic Render Driver).
pub(crate) fn adapters(full: bool) -> Result<Vec<Adapter>> {
    let err = |e: windows::core::Error| user(&tr!("Non riesco a leggere le schede video del computer.", "I can't read the computer's graphics cards."), e);
    // SAFETY: read-only COM calls on the graphics system; the structures passed are ours and the right size.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(err)?;
        let mut v = Vec::new();
        // `EnumAdapters1` ends with DXGI_ERROR_NOT_FOUND: it's the end of the list, not a failure.
        let mut i = 0;
        while let Ok(a) = factory.EnumAdapters1(i) {
            i += 1;
            let d = a.GetDesc1().map_err(err)?;
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let end = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
            let mut entry = adapter(
                &String::from_utf16_lossy(&d.Description[..end]),
                d.VendorId,
                d.DeviceId,
                d.DedicatedVideoMemory as u64 >> 20,
                d.SharedSystemMemory as u64 >> 20,
                u64::from(d.AdapterLuid.HighPart as u32) << 32 | u64::from(d.AdapterLuid.LowPart),
            );
            if !full {
                v.push(entry);
                continue;
            }
            entry.driver_version = a.CheckInterfaceSupport(&IDXGIDevice::IID).ok().map(|v| {
                Sourced::read(format!("{}.{}.{}.{}", (v >> 48) & 0xFFFF, (v >> 32) & 0xFFFF, (v >> 16) & 0xFFFF, v & 0xFFFF))
            });
            entry.budget = a.cast::<IDXGIAdapter3>().ok().and_then(|a3| {
                let segment = |group: DXGI_MEMORY_SEGMENT_GROUP| {
                    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                    a3.QueryVideoMemoryInfo(0, group, &mut info).ok()?;
                    Some(SegmentBudget { budget_mib: info.Budget >> 20, available_for_reservation_mib: info.AvailableForReservation >> 20 })
                };
                Some(Sourced::declared(Budget { local: segment(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?, non_local: segment(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)? }))
            });
            v.push(entry);
        }
        Ok(v)
    }
}

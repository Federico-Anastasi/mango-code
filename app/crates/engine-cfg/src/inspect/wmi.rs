//! One query to Windows' management service (WMI): the memory modules the firmware declares. It is read once per
//! description, on a thread of its own with a time limit, because the service may not answer.

use std::time::Duration;
use windows::core::{BSTR, HSTRING, VARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Wmi::{IWbemClassObject, IWbemLocator, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE};

const LIMIT: Duration = Duration::from_secs(10);

/// A row of `Win32_PhysicalMemory`: one memory module. Serial number, part number and maker are not asked for.
#[derive(Debug, Clone, Default)]
pub(crate) struct ModuleRow {
    pub capacity_bytes: Option<u64>,
    pub speed_mts: Option<u32>,
    pub configured_speed_mts: Option<u32>,
    pub smbios_type: Option<u32>,
    pub form_factor: Option<u32>,
}

/// Why the management service gave no modules. Its own message stays out: the description carries no free text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModulesUnread {
    /// No answer within the limit. The thread that asked stays blocked in the service and ends with the process: WMI's
    /// calls cannot be cancelled from outside.
    TimedOut,
    /// The service answered with an error (not running, access denied, a broken repository).
    Failed,
}

/// The memory modules, or why they could not be read.
pub(crate) fn memory_modules() -> Result<Vec<ModuleRow>, ModulesUnread> {
    let (sender, receiver) = std::sync::mpsc::channel();
    // A thread of its own: COM is initialised per thread, and the caller's may already be in another mode.
    std::thread::spawn(move || {
        let _ = sender.send(query_modules());
    });
    match receiver.recv_timeout(LIMIT) {
        Ok(Ok(rows)) => Ok(rows),
        Ok(Err(_)) => Err(ModulesUnread::Failed),
        Err(_) => Err(ModulesUnread::TimedOut),
    }
}

fn query_modules() -> windows::core::Result<Vec<ModuleRow>> {
    // SAFETY: COM is initialised and released on this thread; the interfaces are all inside the closure, dropped before
    // `CoUninitialize`.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let rows = (|| {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let services = locator.ConnectServer(&BSTR::from(r"ROOT\CIMV2"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
            CoSetProxyBlanket(&services, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            let objects = services.ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT Capacity, Speed, ConfiguredClockSpeed, SMBIOSMemoryType, FormFactor FROM Win32_PhysicalMemory"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )?;
            let mut rows = Vec::new();
            loop {
                let mut object = [None::<IWbemClassObject>];
                let mut returned = 0u32;
                objects.Next(WBEM_INFINITE, &mut object, &mut returned).ok()?;
                let Some(object) = object[0].take().filter(|_| returned == 1) else { break };
                rows.push(ModuleRow {
                    capacity_bytes: property(&object, "Capacity"),
                    speed_mts: property(&object, "Speed").map(|v| v as u32),
                    configured_speed_mts: property(&object, "ConfiguredClockSpeed").map(|v| v as u32),
                    smbios_type: property(&object, "SMBIOSMemoryType").map(|v| v as u32),
                    form_factor: property(&object, "FormFactor").map(|v| v as u32),
                });
            }
            Ok(rows)
        })();
        CoUninitialize();
        rows
    }
}

/// A numeric property of a WMI object: the 64-bit ones come as text, the smaller ones as integers, and the conversion
/// reads both. A property that is empty or of another kind is `None`.
fn property(object: &IWbemClassObject, name: &str) -> Option<u64> {
    let mut value = VARIANT::default();
    // SAFETY: `value` is an empty variant the call fills; it is cleared when it goes out of scope.
    unsafe { object.Get(&HSTRING::from(name), 0, &mut value, None, None) }.ok()?;
    u64::try_from(&value).ok()
}

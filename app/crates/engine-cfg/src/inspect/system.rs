//! The system the models run on: the Windows version, the power plan and source, the neural processors it lists.

use super::{registry, Sourced};
use serde::{Deserialize, Serialize};
use windows::core::{GUID, PCWSTR};
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceRegistryPropertyW, DIGCF_PRESENT, SPDRP_DEVICEDESC, SP_DEVINFO_DATA,
};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::System::Power::{GetSystemPowerStatus, PowerGetActiveScheme, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

/// The setup class Windows 11 gives the neural processors (NPUs) and other compute accelerators.
const COMPUTE_ACCELERATOR: GUID = GUID::from_u128(0xf01a9d53_3ff6_48d2_9f97_c8a7004be10c);

const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct System {
    pub windows: Sourced<WindowsVersion>,
    /// `None` when Windows does not say.
    pub power_plan: Option<Sourced<PowerPlan>>,
    pub has_battery: Option<Sourced<bool>>,
    pub on_ac_power: Option<Sourced<bool>>,
    /// The names the neural processors have in the device list; none when Windows lists no such device.
    pub npus: Sourced<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsVersion {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    /// The revision of the build, which monthly updates raise.
    pub revision: Option<u32>,
    /// The release name (`24H2`).
    pub release: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerPlan {
    PowerSaver,
    Balanced,
    HighPerformance,
    UltimatePerformance,
    /// A plan of the manufacturer or of the user.
    Custom,
}

pub(crate) fn read() -> System {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is the structure the function fills.
    let status = unsafe { GetSystemPowerStatus(&mut status) }.is_ok().then_some(status);
    System {
        windows: Sourced::read(windows_version()),
        power_plan: active_plan().map(|guid| Sourced::inferred(plan_of(guid))),
        has_battery: status.and_then(|s| has_battery_from(s.BatteryFlag)).map(Sourced::read),
        on_ac_power: status.and_then(|s| on_ac_from(s.ACLineStatus)).map(Sourced::read),
        npus: Sourced::read(npu_names()),
    }
}

pub fn windows_version() -> WindowsVersion {
    let mut info = OSVERSIONINFOW { dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: `info` carries its size, as the function requires. The call cannot fail.
    let _ = unsafe { RtlGetVersion(&mut info) };
    WindowsVersion {
        major: info.dwMajorVersion,
        minor: info.dwMinorVersion,
        build: info.dwBuildNumber,
        revision: registry::dword(CURRENT_VERSION, "UBR"),
        release: registry::string(CURRENT_VERSION, "DisplayVersion"),
    }
}

/// The GUID of the plan in use.
fn active_plan() -> Option<u128> {
    // SAFETY: the function gives a GUID it allocated; it is copied and the allocation freed.
    unsafe {
        let mut guid: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut guid).is_err() || guid.is_null() {
            return None;
        }
        let plan = (*guid).to_u128();
        let _ = LocalFree(HLOCAL(guid.cast()));
        Some(plan)
    }
}

/// The plans Windows ships have fixed identifiers; any other is the manufacturer's or the user's.
pub(crate) fn plan_of(guid: u128) -> PowerPlan {
    match guid {
        0xa1841308_3541_4fab_bc81_f71556f20b4a => PowerPlan::PowerSaver,
        0x381b4222_f694_41f0_9685_ff5bb260df2e => PowerPlan::Balanced,
        0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c => PowerPlan::HighPerformance,
        0xe9a42b02_d5df_448d_aa00_03f14749eb61 => PowerPlan::UltimatePerformance,
        _ => PowerPlan::Custom,
    }
}

/// `BatteryFlag` of the power status: 128 says there is no battery, 255 that it is not known.
pub(crate) fn has_battery_from(flag: u8) -> Option<bool> {
    match flag {
        255 => None,
        flag => Some(flag & 128 == 0),
    }
}

/// `ACLineStatus` of the power status: 0 on battery, 1 on the mains, 255 not known.
pub(crate) fn on_ac_from(line: u8) -> Option<bool> {
    match line {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn npu_names() -> Vec<String> {
    // SAFETY: the list of devices is created and destroyed here; each device's description is read into a buffer of the
    // size the function asks for and cut at its terminator.
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(Some(&COMPUTE_ACCELERATOR), PCWSTR::null(), None, DIGCF_PRESENT) else { return Vec::new() };
        let mut names = Vec::new();
        let mut data = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        let mut i = 0;
        while SetupDiEnumDeviceInfo(set, i, &mut data).is_ok() {
            i += 1;
            let mut buffer = [0u8; 512];
            if SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_DEVICEDESC, None, Some(&mut buffer), None).is_ok() {
                let text: Vec<u16> = buffer.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&c| c != 0).collect();
                names.push(String::from_utf16_lossy(&text));
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
        names
    }
}

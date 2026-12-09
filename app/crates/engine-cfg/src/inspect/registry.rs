//! Values of the machine's registry that Windows and the firmware fill in.

use windows::core::HSTRING;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};

pub(super) fn dword(subkey: &str, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `data` is a u32 and `size` says so; the strings live through the call.
    let status = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(subkey), &HSTRING::from(value), RRF_RT_REG_DWORD, None, Some((&mut data as *mut u32).cast()), Some(&mut size))
    };
    status.is_ok().then_some(data)
}

pub(super) fn string(subkey: &str, value: &str) -> Option<String> {
    let mut size = 0u32;
    let (subkey, value) = (HSTRING::from(subkey), HSTRING::from(value));
    // SAFETY: the first call asks for the size in bytes; the buffer of the second has that size, in u16 units, and what is
    // read is cut at the first terminator.
    unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, &subkey, &value, RRF_RT_REG_SZ, None, None, Some(&mut size)).ok().ok()?;
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        RegGetValueW(HKEY_LOCAL_MACHINE, &subkey, &value, RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size)).ok().ok()?;
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}

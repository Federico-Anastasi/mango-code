//! A program that cannot load a library it needs makes Windows open a message box and wait for a click. The error mode
//! of a process says to answer with an exit code instead, and a child process inherits it.

use windows::Win32::System::Diagnostics::Debug::{GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, THREAD_ERROR_MODE};

/// The exit code of a program that could not find a library it imports (`STATUS_DLL_NOT_FOUND`).
pub const DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;

/// From now on the processes this one starts fail at once, with an exit code, when they cannot load a library: no
/// message box to wait on. Called where a program starts, before anything spawns an engine.
pub fn children_fail_quietly() {
    // SAFETY: both calls only read and write the error mode of this process.
    unsafe {
        let _ = SetErrorMode(THREAD_ERROR_MODE(GetErrorMode()) | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
}

/// The error mode of this process, as `children_fail_quietly` left it.
pub fn error_mode() -> u32 {
    // SAFETY: reads the error mode of this process.
    unsafe { GetErrorMode() }
}

/// The exit codes of a program whose libraries could not be loaded: one is missing (`STATUS_DLL_NOT_FOUND`), lacks a
/// function the program imports (`STATUS_ENTRYPOINT_NOT_FOUND`), is not a library for this machine
/// (`STATUS_INVALID_IMAGE_FORMAT`) or failed to start (`STATUS_DLL_INIT_FAILED`).
const LIBRARY_FAILURES: [u32; 4] = [0xC000_0135, 0xC000_0139, 0xC000_007B, 0xC000_0142];

/// The program ended because a library it needs is missing or is not the right one: the exit code, if so.
pub fn library_failure(status: &std::process::ExitStatus) -> Option<u32> {
    status.code().map(|c| c as u32).filter(|c| LIBRARY_FAILURES.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::ExitStatusExt;
    use std::process::ExitStatus;

    #[test]
    fn only_the_codes_of_a_library_that_does_not_load_are_recognised() {
        for code in [0xC000_0135_u32, 0xC000_0139, 0xC000_007B, 0xC000_0142] {
            assert_eq!(library_failure(&ExitStatus::from_raw(code)), Some(code));
        }
        assert_eq!(library_failure(&ExitStatus::from_raw(1)), None);
        assert_eq!(library_failure(&ExitStatus::from_raw(0)), None);
        assert_eq!(library_failure(&ExitStatus::from_raw(0xC000_0005)), None);
    }

    #[test]
    fn the_process_does_not_wait_on_a_message_box_after_it() {
        children_fail_quietly();
        let wanted = SEM_FAILCRITICALERRORS.0 | SEM_NOGPFAULTERRORBOX.0;
        assert_eq!(error_mode() & wanted, wanted);
    }
}

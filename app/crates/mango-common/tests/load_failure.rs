//! A child process that cannot load a library ends at once with an exit code: it does not wait on a message box.

use mango_common::load_failure::{children_fail_quietly, library_failure};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn a_child_that_cannot_load_a_library_exits_at_once_without_a_box() {
    children_fail_quietly();
    let mut child = Command::new(env!("CARGO_BIN_EXE_fake-missing-library"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(mango_common::CREATE_NO_WINDOW)
        .spawn()
        .unwrap();
    let t0 = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if t0.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child is still waiting after 30 s: a message box holds it");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(library_failure(&status), Some(0xC000_0135), "{status:?}");
}

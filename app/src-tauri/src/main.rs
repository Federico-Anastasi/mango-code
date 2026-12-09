// No console: it is an app with a window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    mango_common::load_failure::children_fail_quietly();
    if let Some(code) = mango_code_lib::helper::run() {
        std::process::exit(code);
    }
    mango_code_lib::run()
}

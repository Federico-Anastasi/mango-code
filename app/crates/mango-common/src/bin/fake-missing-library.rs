//! A program that imports a library that does not exist: Windows cannot load it, as for an engine whose package lacks
//! a DLL. Used by `tests/load_failure.rs`.

#[link(name = "mango_no_such_library", kind = "raw-dylib")]
extern "C" {
    fn needed();
}

fn main() {
    unsafe { needed() }
}

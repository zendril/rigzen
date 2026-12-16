use std::env;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // The generated CLI parser can exceed a 1 MiB Windows main stack in
    // debug builds, even for --help. Reserve virtual space only for this
    // executable. Let the OS commit stack pages as they are used.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let reserve = match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => "/STACK:8388608",
            Ok("gnu") => "-Wl,--stack,8388608",
            _ => return,
        };
        println!("cargo::rustc-link-arg-bin=rigzen={reserve}");
    }
}

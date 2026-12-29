//! Compiles the runtime: once into `ling` itself, and as a library for the programs it builds.
fn main() {
    println!("cargo:rerun-if-changed=runtime");
    let flags = |b: &mut cc::Build| { b.std("c11").define("_GNU_SOURCE", None).opt_level(2).pic(true).flag_if_supported("-fno-strict-aliasing").warnings(false); };
    let mut b = cc::Build::new();
    flags(&mut b);
    b.file("runtime/runtime.c").compile("ling_runtime");
    // the start of a program is not linked into `ling`, which has a start of its own
    let mut b = cc::Build::new();
    flags(&mut b);
    b.file("runtime/start.c").cargo_metadata(false).compile("ling_start");
}

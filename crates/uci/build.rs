// Compiles the libuci shim (src/shim.c) and links libuci.
//
// uci.h and libuci come from the OpenWrt staging directory in the package
// build, or from UCI_DIR (with include/ and lib/) for a host build, e.g.
// one made by scripts/build-host-libuci.sh.
fn main() {
    println!("cargo:rerun-if-changed=src/shim.c");
    println!("cargo:rerun-if-env-changed=UCI_DIR");
    let mut build = cc::Build::new();
    build.file("src/shim.c").warnings(true);
    if let Ok(dir) = std::env::var("UCI_DIR") {
        build.include(format!("{dir}/include"));
        println!("cargo:rustc-link-search=native={dir}/lib");
    }
    build.compile("uci_shim");
    println!("cargo:rustc-link-lib=dylib=uci");
}

//! Names each build target once, for every crate's build script, so one search finds all target-specific code.

/// Each name, the target property that selects it and that property's value.
/// Rust already names `windows`, and naming it again is an error. `browser`
/// covers every wasm32 target; the browser is the only one built.
const TARGET_NAMES: [(&str, &str, &str); 3] = [
    ("macos", "CARGO_CFG_TARGET_OS", "macos"),
    ("linux", "CARGO_CFG_TARGET_OS", "linux"),
    ("browser", "CARGO_CFG_TARGET_ARCH", "wasm32"),
];

pub fn declare() {
    for (name, property, value) in TARGET_NAMES {
        println!("cargo:rustc-check-cfg=cfg({name})");
        if std::env::var(property).is_ok_and(|actual| actual == value) {
            println!("cargo:rustc-cfg={name}");
        }
    }
}

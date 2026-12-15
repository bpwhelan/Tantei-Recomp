#[path = "src/icon_pack.rs"]
mod icon_pack;

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/tantei.png");
    println!("cargo:rerun-if-changed=src/icon_pack.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let png = fs::read("assets/icons/tantei.png").expect("Missing assets/icons/tantei.png");
    let resources = icon_pack::build_icon_resources(&png).expect("Invalid Tantei PNG icon");
    let res_bytes = icon_pack::build_win32_res(&resources);
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Missing OUT_DIR")).join("tantei.res");
    fs::write(&out, res_bytes).expect("Failed to write tantei.res");
    println!("cargo:rustc-link-arg-bin=tantei={}", out.display());
}

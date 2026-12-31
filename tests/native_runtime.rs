// Exercise the C helpers in cargo test without downloading SwitchRecomp or a game.
#[test]
fn native_runtime() {
    run_native("native_runtime");
}

#[test]
fn native_pointer() {
    run_native("native_pointer");
}

fn run_native(test: &str) {
    use std::{path::Path, process::Command};
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(format!("{test}.c"));
    let exe = format!("{test}.exe");
    #[cfg(target_env = "msvc")]
    let mut compiler = {
        let mut cl = find_msvc_tools::find("x86_64-pc-windows-msvc", "cl.exe")
            .expect("Visual Studio C++ build tools");
        cl.args(["/nologo", "/std:c11", "/W4", "/WX"]);
        cl
    };
    #[cfg(not(target_env = "msvc"))]
    let mut compiler = {
        let mut gcc = Command::new("gcc");
        gcc.args(["-std=c11", "-Wall", "-Werror", "-o", &exe]);
        gcc
    };
    let status = compiler
        .current_dir(dir.path())
        .arg(source)
        .status()
        .unwrap();
    assert!(status.success(), "compiling native runtime tests");
    let status = Command::new(dir.path().join(exe)).status().unwrap();
    assert!(
        status.success(),
        "native runtime tests failed with {status}"
    );
}

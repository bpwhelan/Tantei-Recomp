use crate::{
    library::{Library, copy_tree},
    runtime_edits::{
        AUDIO_EDITS, AUDOUT_CALL_EDITS, AUDOUT_MIX_EDITS, GL_READBACK_EDITS, ICON_EDITS,
        INPUT_EDITS, KEYBOARD_EDITS, KEYBOARD_WINDOW_EDITS, LANGUAGE_EDITS, MESSAGE_EDITS,
        VIDEO_EDITS, VK_READBACK_EDITS,
    },
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type Log<'a> = &'a dyn Fn(&str);
const RUNTIME_HEADERS: &[(&str, &[u8])] = &[
    ("tantei_input.h", include_bytes!("../native/tantei_input.h")),
    (
        "tantei_furigana.h",
        include_bytes!("../native/tantei_furigana.h"),
    ),
    (
        "tantei_startup.h",
        include_bytes!("../native/tantei_startup.h"),
    ),
    (
        "tantei_keyboard.h",
        include_bytes!("../native/tantei_keyboard.h"),
    ),
    (
        "tantei_gl_readback.h",
        include_bytes!("../native/tantei_gl_readback.h"),
    ),
    (
        "tantei_vk_readback.h",
        include_bytes!("../native/tantei_vk_readback.h"),
    ),
];
const FSR_SOURCES: &[(&str, &[u8])] = &[
    ("build.py", include_bytes!("../native/fsr/build.py")),
    ("present.comp", include_bytes!("../native/fsr/present.comp")),
    ("present.h", include_bytes!("../native/fsr/present.h")),
];
pub fn command(path: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(path);
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW for background build tools
    cmd
}
pub fn run(mut cmd: Command, log: Log) -> Result<()> {
    let name = cmd.get_program().to_owned();
    let (reader, writer) = io::pipe()?;
    cmd.stdout(Stdio::from(writer.try_clone()?))
        .stderr(Stdio::from(writer))
        .stdin(Stdio::null());
    let mut p = cmd
        .spawn()
        .with_context(|| format!("Starting {}", name.to_string_lossy()))?;
    drop(cmd);
    let mut last = String::new();
    for line in BufReader::new(reader).split(b'\n') {
        let line = line?;
        let raw = String::from_utf8_lossy(&line);
        let text = raw.trim_end_matches('\r');
        log(text);
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            last.clear();
            last.push_str(trimmed);
        }
    }
    let status = p.wait()?;
    if !status.success() {
        if last.is_empty() {
            anyhow::bail!("{} exited with {status}", name.to_string_lossy());
        }
        anyhow::bail!("{} exited with {status}: {last}", name.to_string_lossy());
    }
    Ok(())
}

struct Package {
    folder: &'static str,
    entry: &'static str,
    url: &'static str,
    sha: &'static str,
}
const HACTOOL: Package = Package {
    folder: "hactool-1.4.0",
    entry: "hactool.exe",
    url: "https://github.com/SciresM/hactool/releases/download/1.4.0/hactool-1.4.0-win.zip",
    sha: "36e9a221c8a7949c86ada9388eb703c90663aedfe9f65b6032429614c5e1abe8",
};
const RECOMP: Package = Package {
    folder: "SwitchRecomp-v190",
    entry: "SwitchRecomp/switchrecomp.py",
    url: "https://github.com/SwitchRECOMP-Dev/SwitchRECOMP/releases/download/v190/SwitchRecomp_v190_windows_x64.zip",
    sha: "5d3b75c85211793fe650296a33f9b58cb8c87143a0370cd806f51bf7d4d80ad9",
};
const INTERPRETER: Package = Package {
    folder: "compiler-python-3.14.9",
    entry: "tools/python.exe",
    url: "https://api.nuget.org/v3-flatcontainer/python/3.14.9/python.3.14.9.nupkg",
    sha: "7cd9d07aec975212344dc6f7e45019378cf6775dd564181e269010a1eddaaec7",
};

fn install(lib: &Library, package: &Package, log: Log) -> Result<PathBuf> {
    let tools = lib.build.join("tools");
    let folder = tools.join(package.folder);
    let exe = folder.join(package.entry);
    if exe.is_file() {
        return Ok(exe);
    }
    fs::create_dir_all(&tools)?;
    let stage = tempfile::tempdir_in(&tools)?;
    let zip = stage.path().join("download.zip");
    log(&format!("Downloading {}…", package.folder));
    let mut curl = command("curl.exe");
    curl.args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--retry",
        "3",
        "--output",
    ])
    .arg(&zip)
    .arg(package.url);
    run(curl, log)?;
    let mut hash = Sha256::new();
    let mut file = fs::File::open(&zip)?;
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    ensure!(
        format!("{:x}", hash.finalize()) == package.sha,
        "Checksum mismatch for {}",
        package.folder
    );
    let extracted = stage.path().join("package");
    fs::create_dir(&extracted)?;
    let mut tar = command("tar.exe");
    tar.arg("-xf").arg(zip).arg("-C").arg(&extracted);
    run(tar, log)?;
    ensure!(
        extracted.join(package.entry).is_file(),
        "Missing {} in tool package",
        package.entry
    );
    fs::rename(extracted, folder)?;
    Ok(exe)
}
pub fn hactool(lib: &Library, log: Log) -> Result<PathBuf> {
    install(lib, &HACTOOL, log)
}

pub struct Compiler {
    pub python: PathBuf,
    pub driver: PathBuf,
    pub cc: PathBuf,
    pub runtime: PathBuf,
}
pub fn compiler(lib: &Library, log: Log) -> Result<Compiler> {
    let driver = install(lib, &RECOMP, log)?;
    let python = install(lib, &INTERPRETER, log)?;
    let tool = driver.parent().unwrap();
    let cc = tool.join("gcc/Library/bin/x86_64-w64-mingw32-gcc.exe");
    let cxx = cc.with_file_name("x86_64-w64-mingw32-g++.exe");
    if !cc.is_file() {
        let mut cmd = command(&python);
        cmd.args(["-I", "-u"])
            .arg(tool.join("tool/get_deps.py"))
            .arg("gcc");
        run(cmd, log)?;
    }
    if !cxx.is_file() {
        log("Installing the C++ compiler for the Windows runtime…");
        // Use the pinned compiler installer's conda unpacking and relocation routines.
        let mut cmd = command(&python);
        cmd.args(["-I","-u","-c","import sys; sys.path.insert(0,sys.argv[1]); import get_deps as d; d.relocate(d.unpack(d.get(sys.argv[2],sys.argv[3])),d.DEST)"])
            .arg(tool.join("tool")).args(["win-64/gxx_impl_win-64-16.2.0-hdbe55fc_7.conda","a9ee571df9ca3ec7ac8ec85916a12615e7c5ab0740d17f930abfb8730528935c"]);
        run(cmd, log)?;
    }
    ensure!(
        cc.is_file() && cxx.is_file(),
        "Compiler installation is incomplete"
    );
    let cache = lib.build.join("tools/tantei-runtime");
    fs::create_dir_all(&cache)?;
    let runtime = cache.join(format!("v190-{}.exe", runtime_fingerprint()));
    if !runtime.is_file() {
        build_runtime(tool, &cache, &python, &cc, &runtime, log)?;
    }
    Ok(Compiler {
        python,
        driver,
        cc,
        runtime,
    })
}

pub fn runtime_fingerprint() -> String {
    let mut h = Sha256::new();
    h.update(include_bytes!("tools.rs"));
    h.update(include_bytes!("runtime_edits.rs"));
    for (_, bytes) in RUNTIME_HEADERS.iter().chain(FSR_SOURCES) {
        h.update(bytes);
    }
    format!("{:x}", h.finalize())
}

fn patch(path: &Path, edits: &[(&str, &str)]) -> Result<()> {
    let mut s = fs::read_to_string(path)?.replace("\r\n", "\n");
    for (before, after) in edits {
        ensure!(
            s.matches(before).count() == 1,
            "Unexpected upstream source in {} near {before}",
            path.display()
        );
        s = s.replacen(before, after, 1);
    }
    fs::write(path, s)?;
    Ok(())
}

fn build_runtime(
    tool: &Path,
    cache: &Path,
    python: &Path,
    cc: &Path,
    runtime: &Path,
    log: Log,
) -> Result<()> {
    log("Compiling the shared Windows runtime with Vulkan FSR…");
    let stage = tempfile::tempdir_in(cache)?;
    let src = stage.path().join("runtime");
    copy_tree(&tool.join("runtime"), &src)?;
    for (name, bytes) in RUNTIME_HEADERS {
        fs::write(src.join(name), bytes)?;
    }
    patch(&src.join("backend_win32.c"), INPUT_EDITS)?;
    patch(&src.join("backend_win32.c"), ICON_EDITS)?;
    patch(&src.join("audio.c"), AUDIO_EDITS)?;
    patch(&src.join("audio.c"), AUDOUT_MIX_EDITS)?;
    patch(&src.join("vp9video.inc"), VIDEO_EDITS)?;
    patch(&src.join("svc_fs.c"), MESSAGE_EDITS)?;
    patch(&src.join("svc_core.c"), KEYBOARD_EDITS)?;
    patch(&src.join("plat.c"), KEYBOARD_WINDOW_EDITS)?;
    patch(&src.join("svc_core.c"), LANGUAGE_EDITS)?;
    patch(&src.join("svc_core.c"), AUDOUT_CALL_EDITS)?;
    let fsr_dir = stage.path().join("fsr");
    fs::create_dir(&fsr_dir)?;
    for (name, bytes) in FSR_SOURCES {
        fs::write(fsr_dir.join(name), bytes)?;
    }
    patch(
        &src.join("snxvk/src/nx/gpu/vk/renderer.c"),
        VK_READBACK_EDITS,
    )?;
    patch(
        &src.join("snxvk/src/nx/gpu/vk/renderer.c"),
        &[
            (
                "static VkSemaphore g_acquired",
                "#include \"present.h\"\nstatic VkSemaphore g_acquired",
            ),
            (
                "                rec_CmdBlitImage(cb, src->img,",
                "                if (!fsr_present(cb, src, sc, &blit, g_last_w, g_last_h, dw, dh, srgb))\n                    rec_CmdBlitImage(cb, src->img,",
            ),
            (
                "const Renderer vk_renderer = {",
                "const Renderer tantei_vk_renderer = {",
            ),
            ("const Renderer* g_renderer = &vk_renderer;", ""),
        ],
    )?;
    patch(
        &src.join("snxvk_glue.c"),
        &[
            (
                "extern const SnxRenderer snxv_vk_renderer;",
                "#define snxv_vk_renderer tantei_vk_renderer\nextern const SnxRenderer tantei_vk_renderer;\nextern const SnxRenderer* snxv_g_renderer;",
            ),
            (
                "if(g_snxvk_want) snxv_gpu_init();",
                "if(g_snxvk_want){ snxv_g_renderer = &tantei_vk_renderer; snxv_gpu_init(); }",
            ),
        ],
    )?;
    patch(
        &src.join("main.c"),
        &[
            (
                "int g_opt_docked=0,",
                "int tantei_fsr_enabled=1, tantei_fsr_sharpening=100;\nint g_opt_docked=1,",
            ),
            ("{\"docked\",\"0\",", "{\"docked\",\"1\","),
            (
                "14 Spanish (Latin America)\"},",
                "14 Spanish (Latin America), 15 Simplified Chinese, 16 Traditional Chinese\"},",
            ),
            (
                "{\"renderer\",\"opengl\",",
                "{\"renderer\",\"vulkan_native\",",
            ),
            (
                "ini_open(ini);",
                "backend_ini(\"renderer\",\"vulkan_native\"); ini_open(ini);",
            ),
            (
                "  {\"resolution\",\"1\",",
                "  {\"scaling_filter\",\"fsr\",\"Vulkan presentation filter: fsr or bilinear\"},\n  {\"fsr_sharpening\",\"100\",\"Eden FSR slider (0..100)\"},\n  {\"resolution\",\"1\",",
            ),
        ],
    )?;
    patch(
        &src.join("backend_win32.c"),
        &[(
            "void backend_ini(const char* k, const char* v){",
            r#"void backend_ini(const char* k, const char* v){
  extern int tantei_show_furigana;
  if (!strcmp(k, "furigana")) {
    tantei_show_furigana = strcmp(v, "0") != 0;
    return;
  }
  extern int tantei_fsr_enabled, tantei_fsr_sharpening;
  if (!strcmp(k, "scaling_filter")) {
    __atomic_store_n(&tantei_fsr_enabled, strcmp(v, "bilinear") != 0, __ATOMIC_RELAXED);
    return;
  }
  if (!strcmp(k, "fsr_sharpening")) {
    int n = atoi(v);
    __atomic_store_n(&tantei_fsr_sharpening, n < 0 ? 0 : n > 100 ? 100 : n, __ATOMIC_RELAXED);
    return;
  }"#,
        )],
    )?;
    let mut fsr = command(python);
    fsr.args(["-I", "-u"])
        .arg(fsr_dir.join("build.py"))
        .arg(&src)
        .arg(cache.with_file_name("tantei-fsr-sdk"))
        .arg(cc);
    run(fsr, log)?;
    patch(
        &src.join("main.c"),
        &[
            (
                "#include \"audio.h\"\n#include <sys/stat.h>",
                "#include \"audio.h\"\n#include \"tantei_startup.h\"\n#include <sys/stat.h>",
            ),
            (
                "g_title_id=g_mod->title_id;",
                "g_title_id=g_mod->title_id; boot_begin();",
            ),
            (
                "if(g_opt_fps || g_rec_active){",
                "if((g_opt_fps && !boot_active()) || g_rec_active){",
            ),
        ],
    )?;
    patch(
        &src.join("kernel.c"),
        &[(
            "if(ns<=0) plat_yield(); else plat_sleep_ns(ns);",
            "extern int tantei_file_poll(u64,i64); if(tantei_file_poll(x[30],ns)) return; if(ns<=0) plat_yield(); else plat_sleep_ns(ns);",
        )],
    )?;
    patch(
        &src.join("host1x.c"),
        &[(
            "  h_init(); pm_lock(&g_hlk);\n  int k=0;",
            "  extern void tantei_boot_finish(void); tantei_boot_finish();\n  h_init(); pm_lock(&g_hlk);\n  int k=0;",
        )],
    )?;
    patch(
        &src.join("audio.c"),
        &[(
            "if(active && !a->logged){ a->logged=1;",
            "if(active && !a->logged){ extern void tantei_boot_finish(void); tantei_boot_finish(); a->logged=1;",
        )],
    )?;
    patch(&src.join("gpu_gl.c"), GL_READBACK_EDITS)?;
    patch(
        &src.join("gpu_gl.c"),
        &[(
            "#include \"glfn.h\"",
            "#include \"glfn.h\"\nextern void __stdcall glGetTexParameteriv(GLenum, GLenum, GLint *);",
        )],
    )?;
    patch(
        &src.join("plat.c"),
        &[("#include <time.h>", "#include <time.h>\n#include <math.h>")],
    )?;
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(src.join("entry.c"))?
        .write_all(b"\n__asm__(\".globl _setjmp\\n_setjmp: jmp __intrinsic_setjmp\");\n")?;
    for name in ["switchrecomp.py", "a64.py", "codegen.py", "nxloader.py"] {
        fs::copy(tool.join(name), stage.path().join(name))?;
    }
    patch(
        &stage.path().join("switchrecomp.py"),
        &[
            ("'-lgdi32', '-lwinmm'", "'-lbcrypt', '-lgdi32', '-lwinmm'"),
            (
                "if snxvk: cmd += ['-DSWR_HAVE_SNXVK', snxvk]",
                "if snxvk: cmd += ['-DSWR_HAVE_SNXVK', os.path.join(RT, 'tantei_present.o'), snxvk]",
            ),
        ],
    )?;
    let mut cmd = command(python);
    cmd.args(["-I", "-u"])
        .arg(stage.path().join("switchrecomp.py"))
        .args(["--build-runtime", "--target", "win64", "--cc"])
        .arg(cc)
        .args(["-O", "2"]);
    run(cmd, log)?;
    fs::rename(stage.path().join("bin/runtime_win64_win32.exe"), runtime)?;
    Ok(())
}

use crate::library::{GAMES, Game, Library, atomic_write, validate_dump};
use crate::tools::{self, Log, command};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::{
    cell::RefCell,
    ffi::OsStr,
    fmt, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const BUILD_STAMP_FILE: &str = ".tantei-build-stamp";

#[derive(Debug, Clone)]
pub struct WrongInput {
    pub input: String,
    pub message: String,
}

impl WrongInput {
    pub fn new(input: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            input: input.into(),
            message: message
                .into()
                .replace(['\r', '\n'], " ")
                .trim()
                .to_owned(),
        }
    }
}

impl fmt::Display for WrongInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for WrongInput {}

fn hac(tool: &Path, keys: &Path, args: &[&OsStr]) -> Result<String> {
    let out = command(tool)
        .arg("-k")
        .arg(keys)
        .args(["--suppresskeys", "--disablekeywarns"])
        .args(args)
        .output()?;
    ensure!(
        out.status.success(),
        "hactool failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
fn field<'a>(info: &'a str, key: &str) -> Option<&'a str> {
    info.lines()
        .filter_map(|l| l.trim().split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}
pub fn extract(
    lib: &Library,
    selected: Option<Game>,
    rom: &Path,
    keys: &Path,
    log: Log,
) -> Result<(Game, PathBuf)> {
    let ext = rom
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let input_id = selected.map_or("game", Game::input_id);
    ensure!(
        rom.is_file() && matches!(ext.as_str(), "xci" | "nsp"),
        WrongInput::new(
            input_id,
            "Select a Nintendo Switch .nup, .xci, or .nsp file, or an extracted exefs/romfs folder."
        )
    );
    ensure!(
        keys.is_file(),
        WrongInput::new("prod", "Select your Nintendo Switch prod.keys file.")
    );
    let tool = tools::hactool(lib, log)?;
    let stage = tempfile::tempdir_in(&lib.build)?;
    let secure = stage.path().join("secure");
    let (kind, flag) = if ext == "xci" {
        ("xci", "secure")
    } else {
        ("pfs0", "pfs0")
    };
    log(&format!("Reading {}…", rom.display()));
    hac(
        &tool,
        keys,
        &[
            "-x".as_ref(),
            "-t".as_ref(),
            kind.as_ref(),
            format!("--{flag}dir={}", secure.display()).as_ref(),
            rom.as_os_str(),
        ],
    )?;
    let mut programs = Vec::new();
    for entry in fs::read_dir(&secure)? {
        let p = entry?.path();
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nca")) {
            continue;
        }
        let info = hac(
            &tool,
            keys,
            &["-i".as_ref(), "-t".as_ref(), "nca".as_ref(), p.as_os_str()],
        )?;
        if field(&info, "Content Type") != Some("Program") {
            continue;
        }
        if let Some(g) = GAMES
            .into_iter()
            .find(|g| field(&info, "Title ID").is_some_and(|id| id.eq_ignore_ascii_case(g.id())))
            && selected.is_none_or(|s| s == g)
        {
            programs.push((g, p, field(&info, "Rights ID").map(str::to_ascii_lowercase)));
        }
    }
    if programs.is_empty() {
        return Err(anyhow!(WrongInput::new(
            input_id,
            "No matching base game found in this ROM. Check that you selected the right game file and prod.keys."
        )));
    }
    ensure!(
        programs.len() == 1,
        "Select a title for this multi-game cartridge with --game or the launcher."
    );
    let (g, program, rights) = programs.pop().unwrap();
    let dir = lib.build.join("dumps").join(g.id());
    let dump = dir.join(program.file_stem().context("NCA filename")?);
    if !dump.exists() {
        let title = stage.path().join("title");
        fs::create_dir(&title)?;
        let mut args = vec![
            "-x".to_owned(),
            "-t".into(),
            "nca".into(),
            format!("--exefsdir={}", title.join("exefs").display()),
            format!("--romfsdir={}", title.join("romfs").display()),
        ];
        if let Some(id) = rights.filter(|s| s.bytes().any(|b| b != b'0')) {
            ensure!(
                id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
                "Invalid NCA rights ID"
            );
            let ticket = secure.join(format!("{id}.tik"));
            if ticket.is_file() {
                let t = fs::read(ticket)?;
                let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
                if !(t.len() >= 0x2b0
                    && t[..4] == [4, 0, 1, 0]
                    && t[0x281] == 0
                    && hex(&t[0x2a0..0x2b0]) == id)
                {
                    return Err(anyhow!(WrongInput::new(
                        g.input_id(),
                        "This NSP uses a personalized ticket. Convert it to a .nup or supply a decrypted ExeFS and RomFS dump instead."
                    )));
                }
                args.push(format!("--titlekey={}", hex(&t[0x180..0x190])));
            }
        }
        let mut argv: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        argv.push(program.as_os_str());
        hac(&tool, keys, &argv)?;
        validate_dump(&title, Some(g))
            .context("Failed to extract matching ExeFS and RomFS. Check the keys for this game.")?;
        fs::create_dir_all(dir)?;
        fs::rename(title, &dump)?;
    }
    validate_dump(&dump, Some(g))?;
    log(&format!("Dump ready at {}", dump.display()));
    Ok((g, dump))
}

pub fn remember(lib: &Library, g: Game, dump: &Path) -> Result<()> {
    let out = lib.game(g);
    fs::create_dir_all(&out)?;
    atomic_write(&out.join("source.json"), &serde_json::to_vec(dump)?)
}
pub fn remembered(lib: &Library, g: Game) -> Result<PathBuf> {
    let source = lib.game(g).join("source.json");
    if source.exists() {
        let path: PathBuf = serde_json::from_slice(&fs::read(source)?)?;
        if path.is_dir() {
            return Ok(path);
        }
    }
    let legacy = lib.root.join(g.id());
    if legacy.join("exefs").is_dir() {
        return Ok(legacy);
    }
    Ok(lib.game(g).join(g.data()))
}

pub fn cleanup_stale_temps(lib: &Library, g: Game) {
    let dirs = [
        lib.build.clone(),
        lib.build.join("tools"),
        lib.build.join("tools/tantei-runtime"),
        lib.build.join("dumps").join(g.id()),
        lib.game(g),
    ];
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(".tmp") {
                let p = entry.path();
                let _ = if p.is_dir() {
                    fs::remove_dir_all(&p)
                } else {
                    fs::remove_file(&p)
                };
            }
        }
    }
}

fn main_build_id(dump: &Path) -> Result<String> {
    let mut header = [0u8; 96];
    fs::File::open(dump.join("exefs/main"))?.read_exact(&mut header)?;
    Ok(header[64..96]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn build_stamp(dump: &Path, g: Game) -> Result<String> {
    Ok(format!(
        "v1|pkg={}|game={}|rt={}|build={}",
        env!("CARGO_PKG_VERSION"),
        g.slug(),
        tools::runtime_fingerprint(),
        main_build_id(dump)?
    ))
}

pub fn is_up_to_date(lib: &Library, g: Game, dump: &Path) -> bool {
    if !lib.ready(g) {
        return false;
    }
    let stamp_path = lib.game(g).join(BUILD_STAMP_FILE);
    let Ok(existing) = fs::read_to_string(stamp_path) else {
        return false;
    };
    let Ok(expected) = build_stamp(dump, g) else {
        return false;
    };
    existing.trim() == expected
}

pub fn resolve_source(
    lib: &Library,
    selected: Option<Game>,
    source: &Path,
    keys: Option<&Path>,
    log: Log,
    on_nup_progress: &mut dyn FnMut(usize, usize),
) -> Result<(Game, PathBuf)> {
    let source = std::path::absolute(source)?;
    let input_id = selected.map_or("game", Game::input_id);
    if !source.exists() {
        return Err(anyhow!(WrongInput::new(
            input_id,
            format!("Selected game path does not exist: {}", source.display())
        )));
    }
    if source.is_dir() {
        let mut d = source;
        if d.file_name().is_some_and(|n| {
            n.eq_ignore_ascii_case("exefs") || n.eq_ignore_ascii_case("romfs")
        }) {
            d.pop();
        }
        let g = validate_dump(&d, selected)
            .map_err(|e| anyhow!(WrongInput::new(input_id, format!("{e:#}"))))?;
        return Ok((g, d));
    }
    let is_nup = source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nup"))
        || crate::nup::is_nup(&source);
    if is_nup {
        return crate::nup::extract_with_progress(lib, selected, &source, log, on_nup_progress);
    }
    let keys = keys.ok_or_else(|| {
        anyhow!(WrongInput::new(
            "prod",
            "Select prod.keys for an encrypted .xci or .nsp file."
        ))
    })?;
    extract(lib, selected, &source, keys, log)
}

pub fn prepare(
    lib: &Library,
    g: Game,
    source: &Path,
    keys: Option<&Path>,
    log: Log,
) -> Result<()> {
    log(&format!("progress 0.02 Checking your copy of {}", g.name()));
    cleanup_stale_temps(lib, g);
    let (game, dump) = resolve_source(
        lib,
        Some(g),
        source,
        keys,
        &|line| {
            if line.starts_with("Downloading ") {
                log(&format!("progress 0.08 {line}"));
            } else if line.starts_with("Reading ") || line.starts_with("Extracting ") {
                log(&format!("progress 0.14 {line}"));
            }
            log(line);
        },
        &mut |done, total| {
            if total > 0 {
                let frac = 0.14 + 0.18 * (done as f32 / total as f32);
                log(&format!(
                    "progress {frac:.2} Extracting .nup ({done}/{total} files)"
                ));
            }
        },
    )?;
    if is_up_to_date(lib, game, &dump) {
        log("progress 1 Already built");
        return Ok(());
    }
    log(&format!(
        "progress 0.34 Preparing build tools for {}",
        game.name()
    ));
    let progress_pct = RefCell::new(0.34f32);
    let advance = |pct: f32, msg: &str| {
        let mut cur = progress_pct.borrow_mut();
        if pct > *cur {
            *cur = pct;
        }
        log(&format!("progress {:.2} {msg}", *cur));
    };
    recompile(lib, game, &dump, None, &|line| {
        if line.starts_with("Downloading SwitchRecomp") {
            advance(0.38, "Downloading SwitchRecomp toolchain");
        } else if line.starts_with("Downloading compiler-python") {
            advance(0.42, "Downloading build Python interpreter");
        } else if line.starts_with("Installing the C++ compiler") {
            advance(0.48, "Installing MinGW compiler toolchain");
        } else if line.starts_with("Compiling the shared Windows runtime") {
            advance(0.55, "Building shared Windows runtime with Vulkan FSR");
        } else if line.contains("Generating C") || line.contains("Translating") {
            advance(0.65, "Translating ARM64 code to C");
        } else if line.contains("Compiling") && line.contains(".c") {
            let next = (*progress_pct.borrow() + 0.01).min(0.92);
            advance(next, "Compiling native x64 game library");
        } else if line.contains("Linking") {
            advance(0.95, "Linking native game DLL");
        }
        log(line);
    })?;
    log(&format!("progress 1 {} is ready to play", game.name()));
    Ok(())
}

pub fn recompile(lib: &Library, g: Game, dump: &Path, cc: Option<&Path>, log: Log) -> Result<()> {
    validate_dump(dump, Some(g))?;
    let compiler = tools::compiler(lib, log)?;
    let out = lib.game(g);
    let work = out.join("work");
    fs::create_dir_all(&work)?;
    let _ = fs::remove_file(out.join(BUILD_STAMP_FILE));
    let hints = format!("{}.hints", g.stem());
    if out.join(&hints).is_file() {
        fs::copy(out.join(&hints), work.join(hints))?;
    }
    let data = g.data();
    let staged = work.join(&data);
    if staged.exists() {
        ensure!(
            !dump.canonicalize()?.starts_with(staged.canonicalize()?),
            "Pick a dump outside the temporary compiler directory"
        );
        fs::remove_dir_all(&staged)?;
    }
    let mut cmd = command(&compiler.python);
    let driver = crate::dialogue::compiler_driver(&compiler.driver, g, &dump.join("exefs"))?;
    cmd.args(["-I", "-X", "utf8", "-u"])
        .arg(driver)
        .arg(dump)
        .arg("-o")
        .arg(g.stem())
        .arg("--outdir")
        .arg(&work)
        .args(["--target", "win64", "--runtime"])
        .arg(compiler.runtime)
        .arg("--cc")
        .arg(cc.unwrap_or(&compiler.cc))
        .args(["-O", "1", "--chunk", "12000", "--jobs"])
        .arg(
            std::thread::available_parallelism()
                .map_or(4, |n| n.get())
                .min(7)
                .to_string(),
        );
    let build_log_path = out.join(format!("{}.build.log", g.stem()));
    let file = RefCell::new(fs::File::create(&build_log_path)?);
    let run_result = tools::run(cmd, &|s| {
        log(s);
        let _ = writeln!(file.borrow_mut(), "{s}");
    });
    drop(file);
    lib.mirror_log(&build_log_path, &format!("{}.build.log", g.slug()));
    run_result?;
    validate_dump(&staged, Some(g))?;
    crate::icons::embed_game_icon(&work.join(format!("{}.exe", g.stem())), g)?;
    let mut parts = vec![
        PathBuf::from(format!("{}.exe", g.stem())),
        PathBuf::from(format!("{}_code.dll", g.stem())),
        Path::new(&data).join("exefs"),
        Path::new(&data).join("romfs"),
    ];
    fs::create_dir_all(out.join(&data))?;
    let ini = format!("{}.ini", g.stem());
    if !out.join(&ini).exists() {
        fs::write(work.join(&ini), crate::settings::DEFAULTS)?;
        parts.push(ini.into());
    }
    publish(&work, &out, &parts)?;
    remember(lib, g, dump)?;
    if let Ok(stamp) = build_stamp(dump, g) {
        let _ = atomic_write(&out.join(BUILD_STAMP_FILE), stamp.as_bytes());
    }
    log(&format!("{} is ready to play.", g.name()));
    Ok(())
}

fn publish(work: &Path, out: &Path, parts: &[PathBuf]) -> Result<()> {
    let backup = tempfile::tempdir_in(out)?;
    let mut moved = Vec::new();
    let mut published = Vec::new();
    let result = (|| -> Result<()> {
        for (i, part) in parts.iter().enumerate() {
            let old = out.join(part);
            if old.exists() {
                let saved = backup.path().join(i.to_string());
                fs::rename(&old, &saved)?;
                moved.push((saved, old.clone()));
            }
            fs::rename(work.join(part), &old)?;
            published.push(part);
        }
        Ok(())
    })();
    if let Err(error) = result {
        let path = backup.keep();
        for part in published.into_iter().rev() {
            fs::rename(out.join(part), work.join(part)).with_context(|| {
                format!("Build rollback interrupted. Backup at {}", path.display())
            })?;
        }
        for (saved, old) in moved.into_iter().rev() {
            fs::rename(saved, old).with_context(|| {
                format!("Build rollback interrupted. Backup at {}", path.display())
            })?;
        }
        fs::remove_dir(path)?;
        bail!("Could not publish game files: {error}. Close the game before rebuilding.");
    }
    Ok(())
}

use crate::library::{Game, Library, atomic_write, validate_dump};
use crate::tools::{self, Log, command};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::{
    cell::RefCell,
    ffi::OsStr,
    fmt, fs,
    io::{self, Read, Seek, SeekFrom, Write},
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

fn hac(tool: &Path, cwd: &Path, keys: &OsStr, args: &[&OsStr]) -> Result<String> {
    let out = command(tool)
        .current_dir(cwd)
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

fn is_safe_ascii_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '\0'])
        && name.is_ascii()
}

fn parse_fs0(
    file: &mut fs::File,
    file_len: u64,
    header_off: u64,
    expected_magic: &[u8; 4],
    entry_size: usize,
) -> Result<Vec<(String, u64, u64)>> {
    ensure!(
        header_off.checked_add(16).is_some_and(|e| e <= file_len),
        "Truncated container header"
    );
    file.seek(SeekFrom::Start(header_off))?;
    let mut hdr = [0u8; 16];
    file.read_exact(&mut hdr)?;
    ensure!(&hdr[..4] == expected_magic, "Invalid container header");
    let count = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
    let strtab_sz = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
    ensure!(
        count <= 65_536 && strtab_sz <= 16 * 1024 * 1024,
        "Container table is unexpectedly large"
    );
    let table_bytes = count
        .checked_mul(entry_size)
        .context("Container entry table overflow")?;
    let data_off = header_off
        .checked_add(16)
        .and_then(|v| v.checked_add(table_bytes as u64))
        .and_then(|v| v.checked_add(strtab_sz as u64))
        .filter(|&e| e <= file_len)
        .context("Container table extends past end of file")?;
    let mut table = vec![0u8; table_bytes];
    file.read_exact(&mut table)?;
    let mut strtab = vec![0u8; strtab_sz];
    file.read_exact(&mut strtab)?;

    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let e = &table[i * entry_size..(i + 1) * entry_size];
        let off = u64::from_le_bytes(e[0..8].try_into().unwrap());
        let size = u64::from_le_bytes(e[8..16].try_into().unwrap());
        let name_off = u32::from_le_bytes(e[16..20].try_into().unwrap()) as usize;
        ensure!(name_off < strtab.len(), "Container entry name out of bounds");
        let name_end = strtab[name_off..]
            .iter()
            .position(|&b| b == 0)
            .map_or(strtab.len(), |p| name_off + p);
        let name = std::str::from_utf8(&strtab[name_off..name_end])
            .context("Container entry name is not valid UTF-8")?
            .to_owned();
        let abs_off = data_off
            .checked_add(off)
            .filter(|&start| start.checked_add(size).is_some_and(|end| end <= file_len))
            .context("Container entry extends past end of file")?;
        out.push((name, abs_off, size));
    }
    Ok(out)
}

fn copy_container_entries(
    file: &mut fs::File,
    entries: &[(String, u64, u64)],
    dst: &Path,
) -> Result<()> {
    fs::create_dir_all(dst)?;
    for (name, off, size) in entries {
        if !is_safe_ascii_name(name) {
            continue;
        }
        let keep = Path::new(name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("nca") || e.eq_ignore_ascii_case("tik"));
        if !keep {
            continue;
        }
        file.seek(SeekFrom::Start(*off))?;
        let mut out = fs::File::create(dst.join(name))?;
        let mut reader = (&mut *file).take(*size);
        let copied = io::copy(&mut reader, &mut out)?;
        ensure!(copied == *size, "Short read extracting {name}");
    }
    Ok(())
}

// Pure-Rust container extraction avoids passing non-ASCII ROM paths (such as ™ or ꞉)
// to hactool.exe, which opens files through the ANSI C runtime on Windows.
fn extract_rom_container(rom: &Path, ext: &str, dst: &Path) -> Result<()> {
    let mut file = fs::File::open(rom).with_context(|| format!("Opening {}", rom.display()))?;
    let file_len = file.metadata()?.len();
    if ext == "nsp" {
        let entries = parse_fs0(&mut file, file_len, 0, b"PFS0", 24)?;
        return copy_container_entries(&mut file, &entries, dst);
    }
    let mut base = None;
    for candidate in [0u64, 0x1000u64] {
        if candidate + 0x140 <= file_len {
            file.seek(SeekFrom::Start(candidate + 0x100))?;
            let mut magic = [0u8; 4];
            file.read_exact(&mut magic)?;
            if &magic == b"HEAD" {
                base = Some(candidate);
                break;
            }
        }
    }
    let base = base.context("Invalid XCI header")?;
    file.seek(SeekFrom::Start(base + 0x130))?;
    let mut off_buf = [0u8; 8];
    file.read_exact(&mut off_buf)?;
    let root_off = base
        .checked_add(u64::from_le_bytes(off_buf))
        .context("XCI root partition offset overflow")?;
    let root_entries = parse_fs0(&mut file, file_len, root_off, b"HFS0", 64)?;
    let (_, secure_off, _) = root_entries
        .into_iter()
        .find(|(name, _, _)| name == "secure")
        .context("XCI does not contain a secure partition")?;
    let secure_entries = parse_fs0(&mut file, file_len, secure_off, b"HFS0", 64)?;
    copy_container_entries(&mut file, &secure_entries, dst)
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
    let staged_keys = OsStr::new("prod.keys");
    fs::copy(keys, stage.path().join(staged_keys))
        .with_context(|| format!("Reading {}", keys.display()))?;
    let secure = stage.path().join("secure");
    log(&format!("Reading {}…", rom.display()));
    extract_rom_container(rom, &ext, &secure).map_err(|e| {
        anyhow!(WrongInput::new(
            input_id,
            format!("Could not read Switch ROM: {e:#}")
        ))
    })?;
    let mut programs = Vec::new();
    for entry in fs::read_dir(&secure)? {
        let p = entry?.path();
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nca")) {
            continue;
        }
        let Some(name) = p.file_name() else {
            continue;
        };
        let rel = Path::new("secure").join(name);
        let info = hac(
            &tool,
            stage.path(),
            staged_keys,
            &["-i".as_ref(), "-t".as_ref(), "nca".as_ref(), rel.as_os_str()],
        )?;
        if field(&info, "Content Type") != Some("Program") {
            continue;
        }
        if let Some(tid) = field(&info, "Title ID")
            && let Some(g) = Game::from_id(tid)
            && selected.is_none_or(|s| s == g)
        {
            programs.push((
                g,
                tid.to_ascii_uppercase(),
                rel,
                p,
                field(&info, "Rights ID").map(str::to_ascii_lowercase),
            ));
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
    let (g, title_id, rel_program, program, rights) = programs.pop().unwrap();
    let dir = lib.build.join("dumps").join(&title_id);
    let dump = dir.join(program.file_stem().context("NCA filename")?);
    if !dump.exists() {
        let title = stage.path().join("title");
        fs::create_dir(&title)?;
        let mut args = vec![
            "-x".to_owned(),
            "-t".into(),
            "nca".into(),
            "--exefsdir=title/exefs".into(),
            "--romfsdir=title/romfs".into(),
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
        argv.push(rel_program.as_os_str());
        hac(&tool, stage.path(), staged_keys, &argv)?;
        validate_dump(&title, Some(g))
            .context("Failed to extract matching ExeFS and RomFS. Check the keys for this game.")?;
        fs::create_dir_all(&dir)?;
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
    for id in g.ids() {
        let legacy = lib.root.join(id);
        if legacy.join("exefs").is_dir() {
            return Ok(legacy);
        }
    }
    Ok(lib.game(g).join(g.data()))
}

pub fn cleanup_stale_temps(lib: &Library, g: Game) {
    let mut dirs = vec![
        lib.build.clone(),
        lib.build.join("tools"),
        lib.build.join("tools/tantei-runtime"),
        lib.game(g),
    ];
    for id in g.ids() {
        dirs.push(lib.build.join("dumps").join(id));
    }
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
        "v1|pkg={}|game={}|rt={}|code={}|build={}",
        env!("CARGO_PKG_VERSION"),
        g.slug(),
        tools::runtime_fingerprint(),
        crate::dialogue::compiler_fingerprint(),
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
        parts.push(PathBuf::from(&ini));
    }
    publish(&work, &out, &parts)?;
    crate::settings::prepare(&out.join(&ini), g, Some(&out.join(&data).join("romfs")))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn build_fs0(magic: &[u8; 4], entry_size: usize, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut strtab = Vec::new();
        let mut name_offs = Vec::new();
        for (name, _) in files {
            name_offs.push(strtab.len() as u32);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let mut data = Vec::new();
        let mut out = Vec::new();
        out.extend_from_slice(magic);
        out.extend_from_slice(&(files.len() as u32).to_le_bytes());
        out.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for ((_, bytes), name_off) in files.iter().zip(name_offs) {
            let mut rec = vec![0u8; entry_size];
            rec[0..8].copy_from_slice(&(data.len() as u64).to_le_bytes());
            rec[8..16].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
            rec[16..20].copy_from_slice(&name_off.to_le_bytes());
            out.extend_from_slice(&rec);
            data.extend_from_slice(bytes);
        }
        out.extend_from_slice(&strtab);
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn extracts_pfs0_and_xci_containers_from_unicode_paths() {
        let dir = tempfile::tempdir().unwrap();
        let nsp = dir
            .path()
            .join("Famicom Detective Club™꞉ The Missing Heir [010033F0126F4000][v0][Base].nsp");
        let pfs0 = build_fs0(
            b"PFS0",
            24,
            &[
                ("02bcc844562a24c9e0b2bebb5eeb2b4b.nca", b"nca-data"),
                ("010033f0126f4000000000000000000b.tik", b"tik-data"),
                ("ignored.xml", b"<xml/>"),
                ("../escape.nca", b"bad"),
            ],
        );
        fs::write(&nsp, pfs0).unwrap();
        let nsp_out = dir.path().join("out_nsp");
        extract_rom_container(&nsp, "nsp", &nsp_out).unwrap();
        assert_eq!(
            fs::read(nsp_out.join("02bcc844562a24c9e0b2bebb5eeb2b4b.nca")).unwrap(),
            b"nca-data"
        );
        assert_eq!(
            fs::read(nsp_out.join("010033f0126f4000000000000000000b.tik")).unwrap(),
            b"tik-data"
        );
        assert!(!nsp_out.join("ignored.xml").exists());

        let xci = dir.path().join("ファミコン探偵倶楽部™.xci");
        let secure = build_fs0(b"HFS0", 64, &[("game.nca", b"xci-nca")]);
        let root = build_fs0(b"HFS0", 64, &[("secure", &secure)]);
        let mut xci_bytes = vec![0u8; 0xF000];
        xci_bytes[0x100..0x104].copy_from_slice(b"HEAD");
        xci_bytes[0x130..0x138].copy_from_slice(&0xF000u64.to_le_bytes());
        xci_bytes.extend_from_slice(&root);
        fs::write(&xci, xci_bytes).unwrap();
        let xci_out = dir.path().join("out_xci");
        extract_rom_container(&xci, "xci", &xci_out).unwrap();
        assert_eq!(fs::read(xci_out.join("game.nca")).unwrap(), b"xci-nca");
    }
}

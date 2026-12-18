use crate::build::WrongInput;
use crate::library::{Game, Library, validate_dump};
use crate::tools::Log;
use anyhow::{Context, Result, anyhow, bail, ensure};
use ruzstd::decoding::StreamingDecoder;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const SUPERBLOCK_SIZE: usize = 0x80;
const TOC_HEADER_SIZE: usize = 0x30;
const PACKAGE_SIZE: usize = 0x40;
const DIR_SIZE: usize = 0x18;
const FILE_SIZE: usize = 0x50;
const NONE_DIR: u32 = u32::MAX;
const MAX_DEPTH: usize = 128;

pub fn is_nup(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && &magic == b"NUP\x01"
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct NupPackage {
    title_id: u64,
    exefs_dir: u32,
    romfs_dir: u32,
    version: u32,
    kind: u8,
    flags: u8,
}

struct NupDir {
    name_off: u32,
    name_len: u32,
    first_child: u32,
    child_count: u32,
}

struct NupFile {
    name_off: u32,
    name_len: u32,
    size: u64,
    extent_offset: u64,
    extent_size: u64,
    sha256: [u8; 32],
    codec: u8,
}

struct Toc {
    packages: Vec<NupPackage>,
    dirs: Vec<NupDir>,
    files: Vec<NupFile>,
    children: Vec<u32>,
    strings: Vec<u8>,
}

impl Toc {
    fn name(&self, off: u32, len: u32) -> Result<&str> {
        let start = off as usize;
        let end = start
            .checked_add(len as usize)
            .filter(|&e| e <= self.strings.len())
            .context("NUP string entry out of bounds")?;
        let s = std::str::from_utf8(&self.strings[start..end])
            .context("NUP contains non-UTF-8 entry name")?;
        ensure!(
            !s.is_empty()
                && s != "."
                && s != ".."
                && !s.contains(['/', '\\', ':', '\0']),
            "Unsafe entry name in NUP: {s:?}"
        );
        Ok(s)
    }

    fn count_files(&self, dir_idx: u32, depth: usize) -> Result<usize> {
        ensure!(depth <= MAX_DEPTH, "NUP directory tree is too deep");
        let dir = self
            .dirs
            .get(dir_idx as usize)
            .context("NUP directory index out of bounds")?;
        let first = dir.first_child as usize;
        let end = first
            .checked_add(dir.child_count as usize)
            .filter(|&e| e <= self.children.len())
            .context("NUP children range out of bounds")?;
        let dir_count = self.dirs.len() as u32;
        let mut total = 0usize;
        for &node in &self.children[first..end] {
            if node < dir_count {
                total += self.count_files(node, depth + 1)?;
            } else {
                let fidx = (node - dir_count) as usize;
                ensure!(fidx < self.files.len(), "NUP file index out of bounds");
                total += 1;
            }
        }
        Ok(total)
    }
}

fn parse_nup(file: &mut File, file_len: u64) -> Result<(String, u64, Toc)> {
    ensure!(
        file_len >= SUPERBLOCK_SIZE as u64,
        "That file is too small to be a Switch .nup package."
    );
    let mut sb = [0u8; SUPERBLOCK_SIZE];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut sb)?;
    ensure!(
        &sb[..4] == b"NUP\x01",
        "That isn't a Nintendo Switch .nup package."
    );
    let header_size = u16le(&sb, 0x04) as u64;
    let toc_offset = u64le(&sb, 0x08);
    let toc_size = u64le(&sb, 0x10);
    let toc_sha256: [u8; 32] = sb[0x18..0x38].try_into().unwrap();
    let blob_offset = u64le(&sb, 0x38);
    let declared_size = u64le(&sb, 0x40);
    let package_count = u32le(&sb, 0x48);
    let flags = u32le(&sb, 0x4C);
    let uuid = hex(&sb[0x50..0x60]);

    ensure!(header_size >= SUPERBLOCK_SIZE as u64, "Invalid NUP header size");
    ensure!(toc_offset == header_size, "Invalid NUP TOC offset");
    ensure!(toc_size >= TOC_HEADER_SIZE as u64, "Invalid NUP TOC size");
    ensure!(flags == 0, "Unsupported NUP flags (0x{flags:x})");
    ensure!(package_count >= 1, "NUP contains no packages");
    ensure!(
        declared_size == file_len,
        "This .nup file appears incomplete ({} bytes on disk, header expects {} bytes).",
        file_len,
        declared_size
    );
    let toc_end = toc_offset
        .checked_add(toc_size)
        .filter(|&e| e <= file_len)
        .context("NUP TOC extends past end of file")?;
    ensure!(
        blob_offset.is_multiple_of(16) && blob_offset >= toc_end && blob_offset <= file_len,
        "Invalid NUP blob offset"
    );
    ensure!(
        toc_size <= 256 * 1024 * 1024,
        "NUP TOC is unexpectedly large"
    );

    let mut toc = vec![0u8; toc_size as usize];
    file.seek(SeekFrom::Start(toc_offset))?;
    file.read_exact(&mut toc)?;
    let actual_toc_sha = Sha256::digest(&toc);
    ensure!(
        actual_toc_sha.as_slice() == toc_sha256,
        "NUP TOC checksum mismatch (the package may be corrupted)."
    );

    ensure!(&toc[..4] == b"TOC\x01", "Invalid NUP TOC magic");
    let toc_pkgs = u32le(&toc, 0x04);
    ensure!(
        toc_pkgs == package_count,
        "NUP package count mismatch between header and TOC"
    );
    let dir_count = u64le(&toc, 0x08) as usize;
    let file_count = u64le(&toc, 0x10) as usize;
    let string_pool_off = u64le(&toc, 0x18) as usize;
    let string_pool_size = u64le(&toc, 0x20) as usize;

    let pkgs_off = TOC_HEADER_SIZE;
    let pkgs_bytes = (package_count as usize)
        .checked_mul(PACKAGE_SIZE)
        .context("NUP package table overflow")?;
    let dirs_off = pkgs_off
        .checked_add(pkgs_bytes)
        .context("NUP directory table overflow")?;
    let dirs_bytes = dir_count
        .checked_mul(DIR_SIZE)
        .context("NUP directory table overflow")?;
    let files_off = dirs_off
        .checked_add(dirs_bytes)
        .context("NUP file table overflow")?;
    let files_bytes = file_count
        .checked_mul(FILE_SIZE)
        .context("NUP file table overflow")?;
    let children_off = files_off
        .checked_add(files_bytes)
        .context("NUP children table overflow")?;
    let string_end = string_pool_off
        .checked_add(string_pool_size)
        .filter(|&e| e <= toc.len())
        .context("NUP string pool out of bounds")?;
    ensure!(
        children_off <= string_pool_off,
        "NUP tables overlap string pool"
    );
    let children_bytes = string_pool_off - children_off;
    ensure!(children_bytes.is_multiple_of(4), "NUP children table is misaligned");

    let mut packages = Vec::with_capacity(package_count as usize);
    for i in 0..package_count as usize {
        let b = &toc[pkgs_off + i * PACKAGE_SIZE..pkgs_off + (i + 1) * PACKAGE_SIZE];
        let kind = b[0x18];
        ensure!(kind < 5, "Unsupported NUP package kind {kind}");
        packages.push(NupPackage {
            title_id: u64le(b, 0x00),
            exefs_dir: u32le(b, 0x0C),
            romfs_dir: u32le(b, 0x10),
            version: u32le(b, 0x14),
            kind,
            flags: b[0x19],
        });
    }

    let mut dirs = Vec::with_capacity(dir_count);
    for i in 0..dir_count {
        let b = &toc[dirs_off + i * DIR_SIZE..dirs_off + (i + 1) * DIR_SIZE];
        dirs.push(NupDir {
            name_off: u32le(b, 0x00),
            name_len: u32le(b, 0x04),
            first_child: u32le(b, 0x08),
            child_count: u32le(b, 0x0C),
        });
    }

    let mut files = Vec::with_capacity(file_count);
    for i in 0..file_count {
        let b = &toc[files_off + i * FILE_SIZE..files_off + (i + 1) * FILE_SIZE];
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(&b[0x20..0x40]);
        let codec = b[0x40];
        ensure!(codec <= 1, "Unsupported NUP compression codec {codec}");
        files.push(NupFile {
            name_off: u32le(b, 0x00),
            name_len: u32le(b, 0x04),
            size: u64le(b, 0x08),
            extent_offset: u64le(b, 0x10),
            extent_size: u64le(b, 0x18),
            sha256,
            codec,
        });
    }

    let mut children = Vec::with_capacity(children_bytes / 4);
    for &chunk in toc[children_off..string_pool_off].as_chunks::<4>().0 {
        children.push(u32::from_le_bytes(chunk));
    }
    let strings = toc[string_pool_off..string_end].to_vec();

    Ok((
        uuid,
        blob_offset,
        Toc {
            packages,
            dirs,
            files,
            children,
            strings,
        },
    ))
}

fn extract_file(
    src: &mut File,
    file_len: u64,
    blob_offset: u64,
    rec: &NupFile,
    dst: &Path,
) -> Result<()> {
    let mut out = File::create(dst).with_context(|| format!("Creating {}", dst.display()))?;
    let mut hasher = Sha256::new();
    let mut written = 0u64;

    if rec.size == 0 {
        ensure!(rec.extent_size == 0, "Zero-length NUP file has non-empty extent");
    } else {
        let end = rec
            .extent_offset
            .checked_add(rec.extent_size)
            .filter(|&e| rec.extent_offset >= blob_offset && e <= file_len)
            .context("NUP file extent out of bounds")?;
        let _ = end;
        src.seek(SeekFrom::Start(rec.extent_offset))?;
        let mut buf = [0u8; 64 * 1024];
        match rec.codec {
            0 => {
                ensure!(
                    rec.extent_size == rec.size,
                    "Raw NUP file extent size does not match uncompressed size"
                );
                let mut reader = src.take(rec.extent_size);
                loop {
                    let n = reader.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])?;
                    hasher.update(&buf[..n]);
                    written += n as u64;
                }
            }
            1 => {
                let mut decoder = StreamingDecoder::new(src.take(rec.extent_size))
                    .map_err(|e| anyhow!("Invalid zstd stream in NUP: {e}"))?;
                loop {
                    let n = decoder.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])?;
                    hasher.update(&buf[..n]);
                    written += n as u64;
                    ensure!(
                        written <= rec.size,
                        "Decompressed NUP file exceeded declared size"
                    );
                }
            }
            other => bail!("Unsupported NUP codec {other}"),
        }
    }

    out.flush()?;
    ensure!(
        written == rec.size,
        "Extracted size mismatch for {} (got {written}, expected {})",
        dst.display(),
        rec.size
    );
    let actual = hasher.finalize();
    ensure!(
        actual.as_slice() == rec.sha256,
        "SHA-256 mismatch while extracting {} from NUP",
        dst.display()
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn extract_dir(
    toc: &Toc,
    dir_idx: u32,
    src: &mut File,
    file_len: u64,
    blob_offset: u64,
    dst: &Path,
    depth: usize,
    done: &mut usize,
    total: usize,
    on_file: &mut dyn FnMut(usize, usize),
) -> Result<()> {
    ensure!(depth <= MAX_DEPTH, "NUP directory tree is too deep");
    fs::create_dir_all(dst)?;
    let dir = toc
        .dirs
        .get(dir_idx as usize)
        .context("NUP directory index out of bounds")?;
    let first = dir.first_child as usize;
    let end = first
        .checked_add(dir.child_count as usize)
        .filter(|&e| e <= toc.children.len())
        .context("NUP children range out of bounds")?;
    let dir_count = toc.dirs.len() as u32;
    for &node in &toc.children[first..end] {
        if node < dir_count {
            let sub = &toc.dirs[node as usize];
            let name = toc.name(sub.name_off, sub.name_len)?;
            extract_dir(
                toc,
                node,
                src,
                file_len,
                blob_offset,
                &dst.join(name),
                depth + 1,
                done,
                total,
                on_file,
            )?;
        } else {
            let fidx = (node - dir_count) as usize;
            let rec = toc
                .files
                .get(fidx)
                .context("NUP file index out of bounds")?;
            let name = toc.name(rec.name_off, rec.name_len)?;
            extract_file(src, file_len, blob_offset, rec, &dst.join(name))?;
            *done += 1;
            on_file(*done, total);
        }
    }
    Ok(())
}

#[cfg(test)]
pub fn extract(
    lib: &Library,
    selected: Option<Game>,
    path: &Path,
    log: Log,
) -> Result<(Game, PathBuf)> {
    extract_with_progress(lib, selected, path, log, &mut |_, _| {})
}

pub fn extract_with_progress(
    lib: &Library,
    selected: Option<Game>,
    path: &Path,
    log: Log,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<(Game, PathBuf)> {
    let mut file = File::open(path).with_context(|| format!("Opening {}", path.display()))?;
    let file_len = file.metadata()?.len();
    let input_id = selected.map_or("game", Game::input_id);

    let (uuid, blob_offset, toc) = parse_nup(&mut file, file_len)
        .map_err(|e| anyhow!(WrongInput::new(input_id, format!("{e:#}"))))?;

    let base_pkgs: Vec<&NupPackage> = toc.packages.iter().filter(|p| p.kind == 0).collect();
    if base_pkgs.is_empty() {
        let standalone = toc.packages.iter().any(|p| p.kind == 1 && (p.flags & 1) != 0);
        let msg = if standalone {
            "This .nup only contains an update, not the base game. Choose a .nup that includes the base game."
        } else {
            "This .nup package does not contain a base Switch game."
        };
        return Err(anyhow!(WrongInput::new(input_id, msg)));
    }

    let mut matched = Vec::new();
    for pkg in &base_pkgs {
        let tid = format!("{:016X}", pkg.title_id);
        if let Some(g) = Game::from_id(&tid) {
            matched.push((g, *pkg));
        }
    }
    if matched.is_empty() {
        let found: Vec<String> = base_pkgs
            .iter()
            .map(|p| format!("{:016X}", p.title_id))
            .collect();
        return Err(anyhow!(WrongInput::new(
            input_id,
            format!(
                "Unsupported Switch title ID {} in this .nup package.",
                found.join(", ")
            ),
        )));
    }

    let (game, base) = if let Some(want) = selected {
        if let Some(&pair) = matched.iter().find(|(g, _)| *g == want) {
            pair
        } else {
            let found = matched[0].0;
            return Err(anyhow!(WrongInput::new(
                want.input_id(),
                format!(
                    "This .nup belongs to {}. Pick your copy of {}.",
                    found.name(),
                    want.name()
                ),
            )));
        }
    } else if matched.len() == 1 {
        matched[0]
    } else {
        bail!("Select a title for this multi-game package with --game or the launcher.");
    };

    let mut updates: Vec<&NupPackage> = toc
        .packages
        .iter()
        .filter(|p| {
            p.kind == 1
                && (p.title_id == base.title_id || p.title_id == (base.title_id | 0x800))
        })
        .collect();
    updates.sort_by_key(|p| p.version);

    let dumps_dir = lib
        .build
        .join("dumps")
        .join(format!("{:016X}", base.title_id));
    let dump = dumps_dir.join(format!("nup-{uuid}"));
    if dump.is_dir() && validate_dump(&dump, Some(game)).is_ok() {
        log(&format!("Using extracted NUP dump at {}", dump.display()));
        return Ok((game, dump));
    }

    let mut total_files = 0usize;
    if base.exefs_dir != NONE_DIR {
        total_files += toc.count_files(base.exefs_dir, 0)?;
    }
    if base.romfs_dir != NONE_DIR {
        total_files += toc.count_files(base.romfs_dir, 0)?;
    }
    for upd in &updates {
        if upd.exefs_dir != NONE_DIR {
            total_files += toc.count_files(upd.exefs_dir, 0)?;
        }
        if upd.romfs_dir != NONE_DIR {
            total_files += toc.count_files(upd.romfs_dir, 0)?;
        }
    }

    fs::create_dir_all(&dumps_dir)?;
    let stage = tempfile::tempdir_in(&dumps_dir)?;
    let title_dir = stage.path().join("title");
    fs::create_dir(&title_dir)?;

    log(&format!("Extracting {}…", path.display()));
    let mut done_files = 0usize;
    let mut report = |done: usize, total: usize| {
        if done == total || done.is_multiple_of(64) {
            on_progress(done, total);
        }
    };

    if base.exefs_dir != NONE_DIR {
        extract_dir(
            &toc,
            base.exefs_dir,
            &mut file,
            file_len,
            blob_offset,
            &title_dir.join("exefs"),
            0,
            &mut done_files,
            total_files,
            &mut report,
        )?;
    }
    if base.romfs_dir != NONE_DIR {
        extract_dir(
            &toc,
            base.romfs_dir,
            &mut file,
            file_len,
            blob_offset,
            &title_dir.join("romfs"),
            0,
            &mut done_files,
            total_files,
            &mut report,
        )?;
    }

    for upd in updates {
        if upd.exefs_dir != NONE_DIR {
            let exefs_dst = title_dir.join("exefs");
            if exefs_dst.exists() {
                fs::remove_dir_all(&exefs_dst)?;
            }
            extract_dir(
                &toc,
                upd.exefs_dir,
                &mut file,
                file_len,
                blob_offset,
                &exefs_dst,
                0,
                &mut done_files,
                total_files,
                &mut report,
            )?;
        }
        if upd.romfs_dir != NONE_DIR {
            extract_dir(
                &toc,
                upd.romfs_dir,
                &mut file,
                file_len,
                blob_offset,
                &title_dir.join("romfs"),
                0,
                &mut done_files,
                total_files,
                &mut report,
            )?;
        }
    }

    validate_dump(&title_dir, Some(game)).map_err(|e| {
        anyhow!(WrongInput::new(
            game.input_id(),
            format!("Invalid extracted .nup contents: {e:#}"),
        ))
    })?;
    if dump.exists() {
        fs::remove_dir_all(&dump)?;
    }
    fs::rename(&title_dir, &dump)?;
    log(&format!("Dump ready at {}", dump.display()));
    Ok((game, dump))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_npdm(title_id: u64) -> Vec<u8> {
        let mut npdm = vec![0u8; 0x100];
        npdm[..4].copy_from_slice(b"META");
        npdm[0x70..0x74].copy_from_slice(&0x80u32.to_le_bytes());
        npdm[0x80..0x84].copy_from_slice(b"ACI0");
        npdm[0x90..0x98].copy_from_slice(&title_id.to_le_bytes());
        npdm
    }

    fn fake_nso(tag: &[u8]) -> Vec<u8> {
        let mut nso = vec![0u8; 0x100];
        nso[..4].copy_from_slice(b"NSO0");
        nso[0x40..0x40 + tag.len()].copy_from_slice(tag);
        nso
    }

    struct PkgSpec<'a> {
        title_id: u64,
        version: u32,
        kind: u8,
        exefs: Vec<(&'a str, Vec<u8>)>,
        romfs: Vec<(&'a str, Vec<u8>)>,
    }

    fn build_nup(pkgs: &[PkgSpec<'_>]) -> Vec<u8> {
        let mut strings = Vec::<u8>::new();
        let mut add_str = |s: &str| -> (u32, u32) {
            let off = strings.len() as u32;
            strings.extend_from_slice(s.as_bytes());
            (off, s.len() as u32)
        };

        let mut dirs: Vec<(u32, u32, u32, u32)> = Vec::new();
        let mut files: Vec<(u32, u32, Vec<u8>)> = Vec::new();
        let mut dir_children: Vec<Vec<(bool, usize)>> = Vec::new();
        let mut pkg_recs: Vec<(u64, u32, u32, u32, u32, u8)> = Vec::new();

        for pkg in pkgs {
            let root = dirs.len();
            let (no, nl) = add_str("");
            dirs.push((no, nl, 0, 0));
            dir_children.push(Vec::new());

            let exefs_idx = if pkg.exefs.is_empty() {
                NONE_DIR
            } else {
                let d = dirs.len();
                let (no, nl) = add_str("exefs");
                dirs.push((no, nl, 0, 0));
                let mut kids = Vec::new();
                for (name, data) in &pkg.exefs {
                    let (fo, fl) = add_str(name);
                    let fidx = files.len();
                    files.push((fo, fl, data.clone()));
                    kids.push((false, fidx));
                }
                dir_children.push(kids);
                dir_children[root].push((true, d));
                d as u32
            };

            let romfs_idx = if pkg.romfs.is_empty() {
                NONE_DIR
            } else {
                let d = dirs.len();
                let (no, nl) = add_str("romfs");
                dirs.push((no, nl, 0, 0));
                let mut kids = Vec::new();
                for (name, data) in &pkg.romfs {
                    let (fo, fl) = add_str(name);
                    let fidx = files.len();
                    files.push((fo, fl, data.clone()));
                    kids.push((false, fidx));
                }
                dir_children.push(kids);
                dir_children[root].push((true, d));
                d as u32
            };

            pkg_recs.push((
                pkg.title_id,
                root as u32,
                exefs_idx,
                romfs_idx,
                pkg.version,
                pkg.kind,
            ));
        }

        let dir_count = dirs.len() as u32;
        let mut children = Vec::<u32>::new();
        for (i, kids) in dir_children.iter().enumerate() {
            dirs[i].2 = children.len() as u32;
            dirs[i].3 = kids.len() as u32;
            for &(is_dir, idx) in kids {
                children.push(if is_dir {
                    idx as u32
                } else {
                    dir_count + idx as u32
                });
            }
        }

        let toc_without_blobs_len = TOC_HEADER_SIZE
            + pkg_recs.len() * PACKAGE_SIZE
            + dirs.len() * DIR_SIZE
            + files.len() * FILE_SIZE
            + children.len() * 4
            + strings.len();
        let toc_offset = SUPERBLOCK_SIZE as u64;
        let toc_size = toc_without_blobs_len as u64;
        let blob_offset = (toc_offset + toc_size).div_ceil(16) * 16;

        let mut blobs = Vec::<u8>::new();
        let mut file_extents = Vec::<(u64, u64, [u8; 32])>::new();
        for (_, _, data) in &files {
            let hash: [u8; 32] = Sha256::digest(data).into();
            if data.is_empty() {
                file_extents.push((0, 0, hash));
            } else {
                while !blobs.len().is_multiple_of(16) {
                    blobs.push(0);
                }
                let off = blob_offset + blobs.len() as u64;
                blobs.extend_from_slice(data);
                file_extents.push((off, data.len() as u64, hash));
            }
        }

        let string_pool_off = (TOC_HEADER_SIZE
            + pkg_recs.len() * PACKAGE_SIZE
            + dirs.len() * DIR_SIZE
            + files.len() * FILE_SIZE
            + children.len() * 4) as u64;

        let mut toc = Vec::with_capacity(toc_without_blobs_len);
        toc.extend_from_slice(b"TOC\x01");
        toc.extend_from_slice(&(pkg_recs.len() as u32).to_le_bytes());
        toc.extend_from_slice(&(dirs.len() as u64).to_le_bytes());
        toc.extend_from_slice(&(files.len() as u64).to_le_bytes());
        toc.extend_from_slice(&string_pool_off.to_le_bytes());
        toc.extend_from_slice(&(strings.len() as u64).to_le_bytes());
        toc.extend_from_slice(&0u64.to_le_bytes());

        for &(tid, root, ex, rom, ver, kind) in &pkg_recs {
            let mut rec = [0u8; PACKAGE_SIZE];
            rec[0x00..0x08].copy_from_slice(&tid.to_le_bytes());
            rec[0x08..0x0C].copy_from_slice(&root.to_le_bytes());
            rec[0x0C..0x10].copy_from_slice(&ex.to_le_bytes());
            rec[0x10..0x14].copy_from_slice(&rom.to_le_bytes());
            rec[0x14..0x18].copy_from_slice(&ver.to_le_bytes());
            rec[0x18] = kind;
            toc.extend_from_slice(&rec);
        }
        for &(no, nl, fc, cc) in &dirs {
            let mut rec = [0u8; DIR_SIZE];
            rec[0x00..0x04].copy_from_slice(&no.to_le_bytes());
            rec[0x04..0x08].copy_from_slice(&nl.to_le_bytes());
            rec[0x08..0x0C].copy_from_slice(&fc.to_le_bytes());
            rec[0x0C..0x10].copy_from_slice(&cc.to_le_bytes());
            toc.extend_from_slice(&rec);
        }
        for ((no, nl, data), (off, sz, hash)) in files.iter().zip(&file_extents) {
            let mut rec = [0u8; FILE_SIZE];
            rec[0x00..0x04].copy_from_slice(&no.to_le_bytes());
            rec[0x04..0x08].copy_from_slice(&nl.to_le_bytes());
            rec[0x08..0x10].copy_from_slice(&(data.len() as u64).to_le_bytes());
            rec[0x10..0x18].copy_from_slice(&off.to_le_bytes());
            rec[0x18..0x20].copy_from_slice(&sz.to_le_bytes());
            rec[0x20..0x40].copy_from_slice(hash);
            rec[0x40] = 0; // raw
            toc.extend_from_slice(&rec);
        }
        for &c in &children {
            toc.extend_from_slice(&c.to_le_bytes());
        }
        toc.extend_from_slice(&strings);
        assert_eq!(toc.len(), toc_without_blobs_len);

        let toc_sha: [u8; 32] = Sha256::digest(&toc).into();
        let file_size = blob_offset + blobs.len() as u64;

        let mut uuid_in = Vec::new();
        for &(tid, _, _, _, ver, kind) in &pkg_recs {
            uuid_in.extend_from_slice(&tid.to_le_bytes());
            uuid_in.extend_from_slice(&ver.to_le_bytes());
            uuid_in.push(kind);
        }
        let uuid_hash: [u8; 32] = Sha256::digest(&uuid_in).into();

        let mut sb = [0u8; SUPERBLOCK_SIZE];
        sb[0x00..0x04].copy_from_slice(b"NUP\x01");
        sb[0x04..0x06].copy_from_slice(&(SUPERBLOCK_SIZE as u16).to_le_bytes());
        sb[0x06..0x08].copy_from_slice(&1u16.to_le_bytes());
        sb[0x08..0x10].copy_from_slice(&toc_offset.to_le_bytes());
        sb[0x10..0x18].copy_from_slice(&toc_size.to_le_bytes());
        sb[0x18..0x38].copy_from_slice(&toc_sha);
        sb[0x38..0x40].copy_from_slice(&blob_offset.to_le_bytes());
        sb[0x40..0x48].copy_from_slice(&file_size.to_le_bytes());
        sb[0x48..0x4C].copy_from_slice(&(pkg_recs.len() as u32).to_le_bytes());
        sb[0x50..0x60].copy_from_slice(&uuid_hash[..16]);

        let mut out = Vec::with_capacity(file_size as usize);
        out.extend_from_slice(&sb);
        out.extend_from_slice(&toc);
        out.resize(blob_offset as usize, 0);
        out.extend_from_slice(&blobs);
        out
    }

    fn base_exefs(title_id: u64, main_tag: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("main.npdm", fake_npdm(title_id)),
            ("rtld", fake_nso(b"rtld")),
            ("main", fake_nso(main_tag)),
            ("subsdk0", fake_nso(b"s0")),
            ("subsdk1", fake_nso(b"s1")),
            ("sdk", fake_nso(b"sdk")),
        ]
    }

    #[test]
    fn extracts_nup_and_overlays_update() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library {
            root: dir.path().to_path_buf(),
            build: dir.path().to_path_buf(),
        };
        let tid = 0x0100_A950_1759_E000u64;
        let bytes = build_nup(&[
            PkgSpec {
                title_id: tid,
                version: 0,
                kind: 0,
                exefs: base_exefs(tid, b"base"),
                romfs: vec![
                    ("keep.txt", b"base-keep".to_vec()),
                    ("patch.txt", b"old".to_vec()),
                ],
            },
            PkgSpec {
                title_id: tid | 0x800,
                version: 0x10000,
                kind: 1,
                exefs: base_exefs(tid, b"upd1"),
                romfs: vec![("patch.txt", b"new".to_vec())],
            },
        ]);
        let nup_path = dir.path().join("emio.nup");
        fs::write(&nup_path, bytes).unwrap();
        assert!(is_nup(&nup_path));

        let (game, dump) = extract(&lib, Some(Game::Emio), &nup_path, &|_| {}).unwrap();
        assert_eq!(game, Game::Emio);
        assert_eq!(fs::read(dump.join("romfs/keep.txt")).unwrap(), b"base-keep");
        assert_eq!(fs::read(dump.join("romfs/patch.txt")).unwrap(), b"new");
        let main = fs::read(dump.join("exefs/main")).unwrap();
        assert_eq!(&main[0x40..0x44], b"upd1");
    }

    #[test]
    fn rejects_wrong_game_nup_as_wrong_input() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library {
            root: dir.path().to_path_buf(),
            build: dir.path().to_path_buf(),
        };
        let tid = 0x0100_B450_0F7A_E000u64; // Missing Heir
        let bytes = build_nup(&[PkgSpec {
            title_id: tid,
            version: 0,
            kind: 0,
            exefs: base_exefs(tid, b"mh"),
            romfs: vec![("a.txt", b"ok".to_vec())],
        }]);
        let nup_path = dir.path().join("mh.nup");
        fs::write(&nup_path, bytes).unwrap();

        let err = extract(&lib, Some(Game::Emio), &nup_path, &|_| {}).unwrap_err();
        let wi = err.downcast_ref::<WrongInput>().expect("expected WrongInput");
        assert_eq!(wi.input, "emio");
        assert!(wi.message.contains("The Missing Heir"));
    }

    #[test]
    fn extracts_western_remake_nups() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library {
            root: dir.path().to_path_buf(),
            build: dir.path().to_path_buf(),
        };
        for (expected, tid) in [
            (Game::MissingHeir, 0x0100_33F0_126F_4000u64),
            (Game::GirlWhoStandsBehind, 0x0100_D670_126F_6000u64),
        ] {
            let bytes = build_nup(&[PkgSpec {
                title_id: tid,
                version: 0,
                kind: 0,
                exefs: base_exefs(tid, b"us"),
                romfs: vec![("mes01.cls", b"ok".to_vec())],
            }]);
            let nup_path = dir.path().join(format!("{tid:016X}.nup"));
            fs::write(&nup_path, bytes).unwrap();
            let (game, dump) = extract(&lib, None, &nup_path, &|_| {}).unwrap();
            assert_eq!(game, expected);
            assert!(dump.starts_with(lib.build.join("dumps").join(format!("{tid:016X}"))));
        }
    }
}

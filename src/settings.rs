use crate::library::{Game, atomic_write};
use anyhow::{Context, Result};
use std::{fs, io::ErrorKind, path::Path};

pub const DEFAULTS: &str = include_str!("../config/game.ini");

pub struct TextOptions {
    pub languages: Vec<(u8, &'static str)>,
    pub language: u8,
    pub furigana: bool,
}

pub fn language_id(ini: &[u8]) -> u8 {
    match value(ini, "language")
        .and_then(|s| str::from_utf8(s).ok()?.parse().ok())
        .unwrap_or(0)
    {
        6 => 15,
        11 => 16,
        id => id,
    }
}

pub fn available_languages(romfs: &Path, game: Game) -> Vec<(u8, &'static str)> {
    let mut languages = Vec::new();
    if game == Game::Emio {
        // Regional Emio variants share a message bank and have separate UI packs.
        for (id, label, bank, ui) in [
            (0, "Japanese", 0, "system"),
            (1, "English (US)", 1, "system_usen"),
            (12, "English (UK)", 1, "system_gben"),
            (15, "Simplified Chinese", 2, "system_chs"),
            (16, "Traditional Chinese", 3, "system_cht"),
            (7, "Korean", 4, "system_kr"),
            (2, "French (France)", 5, "system_fr"),
            (13, "French (Canada)", 5, "system_frca"),
            (5, "Spanish (Spain)", 6, "system_es"),
            (14, "Spanish (Latin America)", 6, "system_esla"),
            (3, "German", 7, "system_de"),
            (4, "Italian", 8, "system_it"),
        ] {
            if romfs.join(format!("mes{bank:02}.mpk")).is_file()
                && romfs.join(format!("{ui}.mpk")).is_file()
            {
                languages.push((id, label));
            }
        }
    } else {
        for (id, label, bank, ui) in [
            (0, "Japanese", 0, "system"),
            (1, "English", 1, "system_en"),
            (15, "Simplified Chinese", 2, "system_chs"),
            (16, "Traditional Chinese", 3, "system_cht"),
        ] {
            if romfs.join(format!("mes{bank:02}.cls")).is_file()
                && romfs.join(format!("{ui}.cls")).is_file()
                && romfs.join(format!("script/mes{bank:02}")).is_dir()
            {
                languages.push((id, label));
            }
        }
    }
    languages
}

impl TextOptions {
    pub fn load(path: &Path, romfs: &Path, game: Game) -> Result<Self> {
        let current = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => DEFAULTS.as_bytes().to_owned(),
            Err(e) => return Err(e).with_context(|| format!("Reading {}", path.display())),
        };
        let ini = upgrade(&current, game).unwrap_or(current);
        let languages = available_languages(romfs, game);
        Ok(Self {
            languages,
            language: language_id(&ini),
            furigana: value(&ini, "furigana") != Some(b"0"),
        })
    }
}

pub fn write_display(path: &Path, game: Game, key: &str, new: u8) -> Result<()> {
    prepare(path, game, None)?;
    let mut ini = fs::read(path)?;
    set(&mut ini, "Display", key, &new.to_string());
    atomic_write(path, &ini)
}

pub fn prepare(path: &Path, game: Game, romfs: Option<&Path>) -> Result<()> {
    let mut ini = match fs::read(path) {
        Ok(current) => current,
        Err(e) if e.kind() == ErrorKind::NotFound => DEFAULTS.as_bytes().to_owned(),
        Err(e) => return Err(e).with_context(|| format!("Reading {}", path.display())),
    };
    let mut dirty = !path.exists();
    if let Some(updated) = upgrade(&ini, game) {
        ini = updated;
        dirty = true;
    }
    if let Some(romfs) = romfs {
        let available = available_languages(romfs, game);
        let current_lang = language_id(&ini);
        if !available.is_empty() && !available.iter().any(|&(id, _)| id == current_lang) {
            set(&mut ini, "Display", "language", &available[0].0.to_string());
            dirty = true;
        }
    }
    if dirty {
        atomic_write(path, &ini)?;
    }
    Ok(())
}

// The runtime ignores section names when reading and uses the last active value.
fn value_range(line: &[u8], key: &str) -> Option<std::ops::Range<usize>> {
    let eq = line.iter().position(|&b| b == b'=')?;
    if line[..eq].trim_ascii() != key.as_bytes() {
        return None;
    }
    let rest = line[eq + 1..].trim_ascii_start();
    let start = line.len() - rest.len();
    Some(start..start + rest.trim_ascii_end().len())
}

fn value<'a>(ini: &'a [u8], key: &str) -> Option<&'a [u8]> {
    ini.rsplit(|&b| b == b'\n')
        .find_map(|line| Some(&line[value_range(line, key)?]))
}

fn set(ini: &mut Vec<u8>, section: &str, key: &str, new: &str) {
    let eol = if ini.windows(2).any(|s| s == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let header = format!("[{section}]");
    let mut pos = 0;
    let mut existing = None;
    let mut section_start = None;
    for line in ini.split_inclusive(|&b| b == b'\n') {
        let content = line.strip_suffix(b"\n").unwrap_or(line);
        let content = content.strip_suffix(b"\r").unwrap_or(content);
        if let Some(range) = value_range(content, key) {
            existing = Some(pos + range.start..pos + range.end);
        }
        pos += line.len();
        if line.trim_ascii() == header.as_bytes() {
            section_start = Some(pos);
        }
    }
    if let Some(range) = existing {
        ini.splice(range, new.bytes());
    } else {
        if !ini.is_empty() && !ini.ends_with(b"\n") {
            ini.extend_from_slice(eol.as_bytes());
        }
        if let Some(at) = section_start {
            // A section header at EOF may have just received its newline.
            let at = if at == pos { ini.len() } else { at };
            ini.splice(at..at, format!("{key}={new}{eol}").bytes());
        } else {
            ini.extend_from_slice(format!("{header}{eol}{key}={new}{eol}").as_bytes());
        }
    }
}

fn upgrade(current: &[u8], game: Game) -> Option<Vec<u8>> {
    let version = value(current, "tantei_defaults")
        .and_then(|v| str::from_utf8(v).ok()?.parse::<u32>().ok())
        .unwrap_or(0);
    if version >= 3 {
        return None;
    }
    let mut updated = current.to_owned();
    let renderer = value(current, "renderer");
    if renderer.is_none() || (version < 2 && renderer == Some(b"opengl")) {
        set(&mut updated, "Graphics", "renderer", "vulkan_native");
    }
    if version < 2 && game == Game::Emio && matches!(value(current, "language"), None | Some(b"1"))
    {
        set(&mut updated, "Display", "language", "0");
    }
    if matches!(value(current, "docked"), None | Some(b"0")) {
        set(&mut updated, "Display", "docked", "1");
    }
    for (key, default) in [("scaling_filter", "fsr"), ("fsr_sharpening", "100")] {
        if value(current, key).is_none() {
            set(&mut updated, "Graphics", key, default);
        }
    }
    set(&mut updated, "Other", "tantei_defaults", "3");
    Some(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_choices_follow_assets_and_keep_per_game_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let remake = Game::MissingHeir;
        for (bank, ui) in [(0, "system"), (2, "system_chs")] {
            fs::create_dir_all(root.join(format!("script/mes{bank:02}"))).unwrap();
            fs::write(root.join(format!("mes{bank:02}.cls")), []).unwrap();
            fs::write(root.join(format!("{ui}.cls")), []).unwrap();
        }
        for file in ["system.mpk", "system_gben.mpk", "mes00.mpk", "mes01.mpk"] {
            fs::write(root.join(file), []).unwrap();
        }
        let ini = root.join("remake.ini");
        let emio = root.join("emio.ini");
        write_display(&ini, remake, "furigana", 0).unwrap();
        write_display(&ini, remake, "language", 15).unwrap();
        write_display(&emio, Game::Emio, "language", 12).unwrap();
        let a = TextOptions::load(&ini, root, remake).unwrap();
        let b = TextOptions::load(&emio, root, Game::Emio).unwrap();
        assert_eq!(a.languages, [(0, "Japanese"), (15, "Simplified Chinese")]);
        assert_eq!(b.languages, [(0, "Japanese"), (12, "English (UK)")]);
        assert_eq!((a.language, a.furigana), (15, false));
        assert_eq!((b.language, b.furigana), (12, true));
        assert_eq!(language_id(b";\xff\r\nlanguage=1\r\nlanguage = 11\r\n"), 16);
    }

    #[test]
    fn migrates_both_old_ini_formats_and_keeps_user_settings() {
        let minimal = b"[Display]\nlanguage=1\n";
        let emio = upgrade(minimal, Game::Emio).unwrap();
        assert_eq!(value(&emio, "renderer").unwrap(), b"vulkan_native");
        assert_eq!(value(&emio, "language").unwrap(), b"0");
        let girl = upgrade(minimal, Game::GirlWhoStandsBehind).unwrap();
        assert_eq!(value(&girl, "language").unwrap(), b"1");
        assert_eq!(value(&girl, "renderer").unwrap(), b"vulkan_native");
        let expanded = b"[Display]\r\n; \x82\xa0\r\nlanguage=2\r\nfullscreen=0\r\n[Graphics]\r\nrenderer = opengl\r\n[Other]";
        let updated = upgrade(expanded, Game::Emio).unwrap();
        assert!(
            updated
                .starts_with(b"[Display]\r\ndocked=1\r\n; \x82\xa0\r\nlanguage=2\r\nfullscreen=0")
        );
        assert!(updated.ends_with(b"renderer = vulkan_native\r\n[Other]\r\ntantei_defaults=3\r\n"));
        let customized = String::from_utf8(emio)
            .unwrap()
            .replace("language=0", "language=1")
            .replace("vulkan_native", "opengl");
        assert!(upgrade(customized.as_bytes(), Game::Emio).is_none());
    }

    #[test]
    fn upgrades_display_once_for_every_title() {
        let old = b"[Display]\ndocked=0\nlanguage=1\n[Graphics]\nresolution=1.5\nrenderer=opengl\n[Other]\ntantei_defaults=2";
        for g in crate::library::GAMES {
            let new = upgrade(old, g).unwrap();
            for (key, expected) in [
                ("docked", "1"),
                ("scaling_filter", "fsr"),
                ("fsr_sharpening", "100"),
                ("language", "1"),
                ("resolution", "1.5"),
                ("renderer", "opengl"),
            ] {
                assert_eq!(value(&new, key), Some(expected.as_bytes()));
            }
            let mut custom = new;
            set(&mut custom, "Display", "docked", "0");
            set(&mut custom, "Graphics", "scaling_filter", "bilinear");
            assert!(upgrade(&custom, g).is_none());
            assert!(upgrade(DEFAULTS.as_bytes(), g).is_none());
        }
    }

    #[test]
    fn detects_english_only_western_remake_and_updates_default_language() {
        let dir = tempfile::tempdir().unwrap();
        let romfs = dir.path().join("romfs");
        fs::create_dir_all(romfs.join("script/mes01")).unwrap();
        fs::write(romfs.join("mes00.cls"), []).unwrap();
        fs::write(romfs.join("mes01.cls"), []).unwrap();
        fs::write(romfs.join("system.cls"), []).unwrap();
        fs::write(romfs.join("system_en.cls"), []).unwrap();

        let ini = dir.path().join("MissingHeir.ini");
        prepare(&ini, Game::MissingHeir, Some(&romfs)).unwrap();
        let opts = TextOptions::load(&ini, &romfs, Game::MissingHeir).unwrap();
        assert_eq!(opts.languages, [(1, "English")]);
        assert_eq!(opts.language, 1);
    }
}

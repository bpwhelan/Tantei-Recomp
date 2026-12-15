use crate::library::{Game, atomic_write};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

// Message layout entry points for the supported base NSOs. Offsets in the
// 0xDC00/scripts references (Owlie and Koukdw) are relative to the main NSO.
// SwitchRecomp v190 maps main at 0x8005000 for these three builds.
fn entry(game: Game, exefs: &Path) -> Result<Option<(u32, u32)>> {
    let (id, pc, width) = match game {
        Game::MissingHeir => ("88c9304e66a41fa117c278024ceb1fe36788c5c5", 0x8053a10, 2),
        Game::GirlWhoStandsBehind => ("9d203a635a7b25be45ccbf1ab3ee364fc1bd43ed", 0x804db30, 2),
        Game::Emio => ("a68c14462e9ec9fd1682f8448f25350276888314", 0x8071f70, 4),
    };
    let mut header = [0; 96];
    fs::File::open(exefs.join("main"))?.read_exact(&mut header)?;
    let actual: String = header[64..96].iter().map(|b| format!("{b:02x}")).collect();
    Ok((actual == format!("{id}000000000000000000000000")).then_some((pc, width)))
}

pub fn compiler_driver(driver: &Path, game: Game, exefs: &Path) -> Result<PathBuf> {
    let Some((pc, width)) = entry(game, exefs)? else {
        return Ok(driver.to_owned());
    };
    let source = fs::read_to_string(driver)?;
    let anchor = "        # only prototype what this chunk references";
    ensure!(
        source.matches(anchor).count() == 1,
        "Unexpected SwitchRecomp code generator"
    );
    let header = serde_json::to_string(include_str!("../native/tantei_dialogue.h"))?;
    let pixels = serde_json::to_string(include_str!("../native/tantei_pixels.h"))?;
    let label = format!("L_{pc:X}:");
    let edit = format!(
        "        text = tantei_image_call('{}', text, {pixels})\n        if '\\n{label}\\n' in text:\n            text = {header} + '\\n' + text.replace('\\n{label}\\n', '\\n{label}\\n tantei_dialogue(c, {width});\\n', 1)\n{anchor}",
        game.stem()
    );
    let generator = "def gen_module(prog, mods, npdm, outdir, title, chunk_instrs, say):";
    let emit = "codegen.emit_function(prog, f, funcs) for f in ch";
    let module = "    L += ['void %s(CPU* RESTRICT c, u64 e);' % n for n in names]";
    for key in [generator, emit, module] {
        ensure!(
            source.matches(key).count() == 1,
            "Unexpected SwitchRecomp code generator"
        );
    }
    let source = source.replace(
        generator,
        &format!(
            "{}\n\n{generator}",
            include_str!("../native/tantei_codegen.py")
        ),
    );
    let source = if game == Game::Emio {
        source.replace(
            module,
            &format!("    L[1] = tantei_module_helpers(RT, prog)\n{module}"),
        )
    } else {
        let voices = serde_json::to_string(include_str!("../native/tantei_voices.h"))?;
        source.replace(module, &format!("    L.append({voices})\n{module}")).replace(
            emit,
            &format!(
                "tantei_remake_function('{}', f.start, codegen.emit_function(prog, f, funcs)) for f in ch",
                game.stem()
            ),
        )
    };
    let patched = driver.with_file_name(format!("tantei_{}.py", game.stem()));
    atomic_write(&patched, source.replace(anchor, &edit).as_bytes())?;
    Ok(patched)
}

pub struct Alphabet(Vec<char>);
impl Alphabet {
    pub fn load(romfs: &Path, name: &str) -> Result<Self> {
        let path = romfs.join(name);
        let source =
            fs::read_to_string(&path).with_context(|| format!("Reading {}", path.display()))?;
        let mut glyphs = Vec::new();
        for row in source
            .trim_start_matches('\u{feff}')
            .lines()
            .filter(|s| !s.is_empty())
        {
            let start = glyphs.len();
            glyphs.extend(row.chars().filter(|&c| c != ' '));
            ensure!(
                glyphs.len() == start + 64,
                "Invalid glyph row in {}",
                path.display()
            );
        }
        ensure!(!glyphs.is_empty(), "Empty game font table");
        glyphs[63] = ' ';
        Ok(Self(glyphs))
    }

    pub fn decode(&self, mut record: &str) -> Option<String> {
        let mut text = String::new();
        while !record.is_empty() {
            let n = match record.as_bytes()[0] {
                b'|' => {
                    text.push('\n');
                    1
                }
                b'S' => {
                    text.push_str("[surname]");
                    1
                }
                b'G' => {
                    text.push_str("[given name]");
                    1
                }
                b'_' => {
                    text.push_str("＿＿＿");
                    1
                }
                _ => {
                    let index = usize::from_str_radix(record.get(..4)?, 16).ok()?;
                    text.push(*self.0.get(index).unwrap_or(&'�'));
                    4
                }
            };
            record = record.get(n..)?;
        }
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

pub fn default_font(g: Game, ini: &Path) -> &'static str {
    let language = crate::settings::language_id(&fs::read(ini).unwrap_or_default());
    match g {
        Game::Emio if language != 0 => "font_gl.txt",
        Game::MissingHeir | Game::GirlWhoStandsBehind if matches!(language, 15 | 16) => {
            "font_ch.txt"
        }
        _ => "font.txt",
    }
}

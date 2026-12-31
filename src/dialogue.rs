use crate::library::{Game, atomic_write};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
struct BuildHooks {
    variant: &'static str,
    build_id: &'static str,
    dialogue_pc: u32,
    glyph_width: u32,
}

// Message layout entry points for the supported base NSOs. Offsets in the
// 0xDC00/scripts references (Owlie and Koukdw) are relative to the main NSO.
// SwitchRecomp v190 maps main at 0x8005000 for these builds.
fn entry(game: Game, exefs: &Path) -> Result<Option<BuildHooks>> {
    let candidates: &[BuildHooks] = match game {
        Game::MissingHeir => &[
            BuildHooks {
                variant: "MissingHeir",
                build_id: "88c9304e66a41fa117c278024ceb1fe36788c5c5",
                dialogue_pc: 0x8053a10,
                glyph_width: 2,
            },
            BuildHooks {
                variant: "MissingHeirUS",
                build_id: "4b3feaad90edcc12acc2672e9e1bd7cc294282a6",
                dialogue_pc: 0x80539e0,
                glyph_width: 2,
            },
        ],
        Game::GirlWhoStandsBehind => &[
            BuildHooks {
                variant: "GirlWhoStandsBehind",
                build_id: "9d203a635a7b25be45ccbf1ab3ee364fc1bd43ed",
                dialogue_pc: 0x804db30,
                glyph_width: 2,
            },
            BuildHooks {
                variant: "GirlWhoStandsBehindUS",
                build_id: "44e3683b8efb4e5d5d60bf108f56d8ba9b6c9ccd",
                dialogue_pc: 0x804db10,
                glyph_width: 2,
            },
        ],
        Game::Emio => &[BuildHooks {
            variant: "Emio",
            build_id: "a68c14462e9ec9fd1682f8448f25350276888314",
            dialogue_pc: 0x8071f70,
            glyph_width: 4,
        }],
    };
    let mut header = [0; 96];
    fs::File::open(exefs.join("main"))?.read_exact(&mut header)?;
    let actual: String = header[64..96].iter().map(|b| format!("{b:02x}")).collect();
    Ok(candidates
        .iter()
        .find(|b| actual == format!("{}000000000000000000000000", b.build_id))
        .copied())
}

// These hooks go into the game's code DLL independently of the runtime EXE.
pub fn compiler_fingerprint() -> String {
    let mut hash = Sha256::new();
    hash.update(include_bytes!("dialogue.rs"));
    hash.update(include_bytes!("../native/tantei_codegen.py"));
    hash.update(include_bytes!("../native/tantei_dialogue.h"));
    hash.update(include_bytes!("../native/tantei_pixels.h"));
    hash.update(include_bytes!("../native/tantei_pointer.h"));
    hash.update(include_bytes!("../native/tantei_voices.h"));
    format!("{:x}", hash.finalize())
}

pub fn compiler_driver(driver: &Path, game: Game, exefs: &Path) -> Result<PathBuf> {
    let Some(hooks) = entry(game, exefs)? else {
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
    let pointer = serde_json::to_string(include_str!("../native/tantei_pointer.h"))?;
    let label = format!("L_{:X}:", hooks.dialogue_pc);
    let edit = format!(
        r#"        text = tantei_image_call('{}', text, {pixels})
        text = tantei_pointer_chunk(pointer_sites, text, {pointer})
        if '\n{label}\n' in text:
            text = {header} + '\n' + text.replace('\n{label}\n', '\n{label}\n tantei_dialogue(c, {});\n', 1)
{anchor}"#,
        hooks.variant, hooks.glyph_width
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
            "{}\n\n{generator}\n    pointer_sites = tantei_pointer_sites('{}')",
            include_str!("../native/tantei_codegen.py"),
            hooks.variant
        ),
    );
    let source = source.replace(
        module,
        &format!(
            "    if pointer_sites:\n        raise ValueError('Missing pointer hooks: %s' % list(map(hex, pointer_sites)))\n{module}"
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
                hooks.variant
            ),
        )
    };
    let patched = driver.with_file_name(format!("tantei_{}.py", hooks.variant));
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

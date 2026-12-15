#![windows_subsystem = "windows"]
mod build;
mod dialogue;
mod gui;
mod hook;
mod icon_pack;
mod icons;
mod library;
mod nup;
mod runtime_edits;
mod settings;
mod tools;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use library::{GAMES, Game, Library, Profile};
use std::{io::Write, path::PathBuf};

#[derive(Parser)]
#[command(version, about = "Build and play Famicom Detective Club on Windows")]
struct Cli {
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    #[arg(long, global = true, value_enum)]
    game: Option<Game>,
    #[command(subcommand)]
    action: Option<Action>,
}
#[derive(Clone, Subcommand)]
pub enum Action {
    /// Extract the ExeFS and RomFS of a base game.
    Extract {
        rom: PathBuf,
        #[arg(long)]
        keys: PathBuf,
    },
    /// Recompile a ROM (.nup, .xci, .nsp) or a decrypted dump.
    Build {
        source: PathBuf,
        #[arg(long)]
        keys: Option<PathBuf>,
    },
    /// Windowless setup step for RecompLauncher Easy Setup.
    Prepare {
        #[arg(long = "missing-heir")]
        missing_heir: Option<PathBuf>,
        #[arg(long = "girl")]
        girl: Option<PathBuf>,
        #[arg(long = "emio")]
        emio: Option<PathBuf>,
        #[arg(long)]
        keys: Option<PathBuf>,
    },
    /// Repeat the build using the previously selected source.
    Recompile {
        #[arg(long)]
        compiler: Option<PathBuf>,
    },
    /// Play an installed native build.
    Launch {
        #[arg(long, value_enum, default_value = "desktop")]
        input: Profile,
        /// Stream live dialogue to ws://127.0.0.1:6677/.
        #[arg(long)]
        text_hook: bool,
    },
    /// List the installed games.
    Status,
}

fn execute(lib: &Library, selected: Option<Game>, action: Action, log: tools::Log) -> Result<()> {
    if let Action::Status = action {
        for g in GAMES {
            log(&format!(
                "{}   {}",
                g.name(),
                if lib.ready(g) {
                    "Ready to play"
                } else {
                    "Build required"
                }
            ));
        }
        return Ok(());
    }
    let _lock = lib.lock()?;
    let game = selected.unwrap_or(Game::MissingHeir);
    match action {
        Action::Extract { rom, keys } => {
            let (g, d) = build::extract(lib, selected, &rom, &keys, log)?;
            build::remember(lib, g, &d)
        }
        Action::Build { source, keys } => {
            let (g, dump) =
                build::resolve_source(lib, selected, &source, keys.as_deref(), log, &mut |_, _| {})?;
            build::recompile(lib, g, &dump, None, log)
        }
        Action::Prepare {
            missing_heir,
            girl,
            emio,
            keys,
        } => {
            let picks: Vec<(Game, PathBuf)> = [
                missing_heir.map(|p| (Game::MissingHeir, p)),
                girl.map(|p| (Game::GirlWhoStandsBehind, p)),
                emio.map(|p| (Game::Emio, p)),
            ]
            .into_iter()
            .flatten()
            .collect();
            if picks.is_empty() {
                bail!("No game source provided to prepare. Pass --missing-heir, --girl, or --emio.");
            }
            for (g, source) in picks {
                build::prepare(lib, g, &source, keys.as_deref(), log)?;
            }
            Ok(())
        }
        Action::Recompile { compiler } => build::recompile(
            lib,
            game,
            &build::remembered(lib, game)?,
            compiler.as_deref(),
            log,
        ),
        Action::Launch { input, text_hook } => lib.launch(game, input, text_hook, log),
        Action::Status => unreachable!(),
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(pid: u32) -> i32;
    fn GetFileType(handle: std::os::windows::io::RawHandle) -> u32;
    fn SetStdHandle(id: u32, handle: std::os::windows::io::RawHandle) -> i32;
}

fn attach_cli_console() {
    use std::os::windows::io::{AsHandle, AsRawHandle, IntoRawHandle};
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    // cmd.exe can supply redirected handles that AttachConsole would replace.
    let redirected = |h: std::os::windows::io::BorrowedHandle<'_>| {
        matches!(unsafe { GetFileType(h.as_raw_handle()) }, 1 | 3)
    };
    if redirected(stdout.as_handle()) && redirected(stderr.as_handle()) {
        return;
    }
    let saved = [(-11i32, stdout.as_handle()), (-12i32, stderr.as_handle())].map(|(id, h)| {
        (
            id,
            redirected(h).then(|| h.try_clone_to_owned().ok()).flatten(),
        )
    });
    if unsafe { AttachConsole(u32::MAX) } != 0 {
        for (id, handle) in saved {
            if let Some(handle) = handle {
                unsafe { SetStdHandle(id as u32, handle.into_raw_handle()) };
            }
        }
    }
}

fn main() {
    let has_args = std::env::args_os().len() > 1;
    if has_args {
        attach_cli_console();
    }
    let args = Cli::parse();
    let is_prepare = matches!(args.action, Some(Action::Prepare { .. }));
    let cli = args.action.is_some();
    let result = Library::locate(args.root).and_then(|lib| {
        if let Some(action) = args.action {
            execute(&lib, args.game, action, &|s| {
                println!("{s}");
                let _ = std::io::stdout().flush();
            })
        } else {
            gui::open(lib, args.game.unwrap_or(Game::MissingHeir))
        }
    });
    if let Err(e) = result {
        if is_prepare && let Some(wrong) = e.downcast_ref::<build::WrongInput>() {
            println!("wrong-input {} {}", wrong.input, wrong.message);
            let _ = std::io::stdout().flush();
        } else if cli {
            eprintln!("Tantei: {e:#}");
            let _ = std::io::stderr().flush();
        } else {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Tantei")
                .set_description(format!("{e:#}"))
                .show();
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_recomplauncher_start_and_prepare_command_lines() {
        let start = Cli::try_parse_from([
            "Tantei.exe",
            "--root=C:\\Recomp Library\\Tantei\\recompdata",
            "launch",
            "--input=classic",
            "--text-hook",
            "--game=missing-heir",
        ])
        .unwrap();
        assert_eq!(start.game, Some(Game::MissingHeir));
        assert!(matches!(
            start.action,
            Some(Action::Launch {
                input: Profile::Classic,
                text_hook: true
            })
        ));

        let prep = Cli::try_parse_from([
            "Tantei.exe",
            "--root=C:\\Recomp Library\\Tantei\\recompdata",
            "prepare",
            "--emio=D:\\Games\\Emio.nsp",
            "--keys=D:\\Switch\\prod.keys",
        ])
        .unwrap();
        assert!(matches!(
            prep.action,
            Some(Action::Prepare {
                missing_heir: None,
                girl: None,
                emio: Some(_),
                keys: Some(_)
            })
        ));
    }
}

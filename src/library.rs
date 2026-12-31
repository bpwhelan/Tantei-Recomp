use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::ValueEnum;
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Game {
    MissingHeir,
    GirlWhoStandsBehind,
    Emio,
}

pub const GAMES: [Game; 3] = [Game::MissingHeir, Game::GirlWhoStandsBehind, Game::Emio];

impl Game {
    pub fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::MissingHeir => ("missing-heir", "The Missing Heir", "MissingHeir"),
            Self::GirlWhoStandsBehind => (
                "girl-who-stands-behind",
                "The Girl Who Stands Behind",
                "GirlWhoStandsBehind",
            ),
            Self::Emio => ("emio", "Emio – The Smiling Man", "Emio"),
        }
    }
    pub fn slug(self) -> &'static str {
        self.info().0
    }
    pub fn name(self) -> &'static str {
        self.info().1
    }
    pub fn stem(self) -> &'static str {
        self.info().2
    }
    pub fn ids(self) -> &'static [&'static str] {
        match self {
            Self::MissingHeir => &["0100B4500F7AE000", "010033F0126F4000"],
            Self::GirlWhoStandsBehind => &["010078400F7B0000", "0100D670126F6000"],
            Self::Emio => &["0100A9501759E000"],
        }
    }
    pub fn matches_id(self, id: &str) -> bool {
        self.ids().iter().any(|known| known.eq_ignore_ascii_case(id))
    }
    pub fn from_id(id: &str) -> Option<Self> {
        GAMES.into_iter().find(|g| g.matches_id(id))
    }
    pub fn data(self) -> String {
        format!("{}_data", self.stem())
    }
    pub fn input_id(self) -> &'static str {
        match self {
            Self::MissingHeir => "missingheir",
            Self::GirlWhoStandsBehind => "girl",
            Self::Emio => "emio",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Profile {
    #[default]
    Desktop,
    Touch,
    Classic,
}
impl Profile {
    pub fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Desktop => (
                "desktop",
                "Mouse and keyboard",
                "Point at a choice or move the magnifier, then click to select. Right-click goes back. Scroll or use arrows to navigate.",
            ),
            Self::Touch => (
                "touch",
                "Mouse as touchscreen",
                "Click or drag on the handheld screen. Enter confirms and Backspace goes back.",
            ),
            Self::Classic => (
                "classic",
                "Controller and classic keys",
                "Use an XInput controller or the classic key layout. X or Space confirms, Z goes back, and Enter opens the menu.",
            ),
        }
    }
}

#[derive(Clone)]
pub struct Library {
    pub root: PathBuf,
    pub build: PathBuf,
}
impl Library {
    pub fn locate(root: Option<PathBuf>) -> Result<Self> {
        let exe = env::current_exe()?;
        let next = exe.parent().context("Missing executable directory")?;
        if root.is_none()
            && let Some(data) = env::var_os("RECOMPLAUNCHER_DATA").filter(|v| !v.is_empty())
        {
            let data = std::path::absolute(PathBuf::from(data))?;
            return Ok(Self {
                root: next.to_owned(),
                build: data,
            });
        }
        let root = match root {
            Some(p) => p,
            None if next.join("games").is_dir() || next.join("Cargo.toml").is_file() => {
                next.to_owned()
            }
            None => env::var_os("CARGO_MANIFEST_DIR")
                .map(PathBuf::from)
                .filter(|p| p.join("src/library.rs").is_file())
                .unwrap_or(next.to_owned()),
        };
        let root = std::path::absolute(root)?;
        let project = root.join("Cargo.toml").is_file() || root.join("build/games").is_dir();
        let build = if project {
            root.join("build")
        } else {
            root.clone()
        };
        Ok(Self { root, build })
    }
    pub fn mirror_log(&self, src: &Path, name: &str) {
        if !src.is_file() {
            return;
        }
        let logs = self.build.join("logs");
        if fs::create_dir_all(&logs).is_ok() {
            let _ = fs::copy(src, logs.join(name));
        }
    }
    pub fn game(&self, g: Game) -> PathBuf {
        self.build.join("games").join(g.slug())
    }
    pub fn lock(&self) -> Result<fs::File> {
        fs::create_dir_all(&self.build)?;
        let f = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.build.join("tantei.lock"))?;
        f.try_lock()
            .context("Another Tantei command is in progress")?;
        Ok(f)
    }
    pub fn ready(&self, g: Game) -> bool {
        let dir = self.game(g);
        dir.join(format!("{}.exe", g.stem())).is_file()
            && dir.join(format!("{}_code.dll", g.stem())).is_file()
            && dir.join(g.data()).join("exefs/main.npdm").is_file()
            && dir.join(g.data()).join("romfs").is_dir()
    }
    pub fn launch(
        &self,
        g: Game,
        profile: Profile,
        text_hook: bool,
        log: crate::tools::Log,
    ) -> Result<()> {
        ensure!(
            self.ready(g),
            "Build {} from a ROM or a dump first.",
            g.name()
        );
        let dir = self.game(g);
        let data = dir.join(g.data());
        validate_dump(&data, Some(g))?;
        let ini = dir.join(format!("{}.ini", g.stem()));
        crate::settings::prepare(&ini, g, Some(&data.join("romfs")))?;
        let old = self.build.join("missing-heir/MissingHeir_data/save");
        if g == Game::MissingHeir && old.is_dir() && !data.join("save").exists() {
            let stage = tempfile::tempdir_in(&dir)?;
            copy_tree(&old, &stage.path().join("save"))?;
            fs::rename(stage.path().join("save"), data.join("save"))?;
        }
        let exe = dir.join(format!("{}.exe", g.stem()));
        if !crate::icons::has_exe_icon(&exe) {
            let _ = crate::icons::embed_game_icon(&exe, g);
        }
        let mut cmd = Command::new(&exe);
        cmd.arg(format!("--input={}", profile.info().0))
            .current_dir(&dir)
            .env_remove("TANTEI_TEXT_STREAM");
        if env::var("RECOMPLAUNCHER_MODE")
            .is_ok_and(|m| m.eq_ignore_ascii_case("bigpicture"))
        {
            cmd.arg("--fullscreen=1");
        }
        let result = if text_hook {
            crate::hook::play(&mut cmd, g, &dir, log)
        } else {
            cmd.status().map_err(Into::into)
        };
        self.mirror_log(
            &dir.join(format!("{}.log", g.stem())),
            &format!("{}.log", g.slug()),
        );
        let status = result?;
        ensure!(status.success(), "{} exited with {status}", g.name());
        Ok(())
    }
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().context("Missing parent folder")?)?;
    f.write_all(data)?;
    f.persist(path)?;
    Ok(())
}

pub fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let to = dst.join(item.file_name());
        if item.file_type()?.is_dir() {
            copy_tree(&item.path(), &to)?;
        } else {
            fs::copy(item.path(), &to).with_context(|| format!("Copying {}", to.display()))?;
        }
    }
    Ok(())
}

pub fn validate_dump(dump: &Path, selected: Option<Game>) -> Result<Game> {
    let ex = dump.join("exefs");
    let m = fs::read(ex.join("main.npdm")).with_context(|| {
        format!(
            "Select a dump with exefs/main.npdm and romfs in {}",
            dump.display()
        )
    })?;
    let invalid = || anyhow!("Invalid ExeFS main.npdm");
    ensure!(m.get(..4) == Some(b"META"), "Invalid ExeFS main.npdm");
    let aci = u32::from_le_bytes(m.get(0x70..0x74).ok_or_else(invalid)?.try_into()?) as usize;
    ensure!(
        m.get(aci..aci + 4) == Some(b"ACI0"),
        "Invalid ACI0 in main.npdm"
    );
    let id = u64::from_le_bytes(m.get(aci + 16..aci + 24).ok_or_else(invalid)?.try_into()?);
    let tid = format!("{id:016X}");
    let game = Game::from_id(&tid).with_context(|| format!("Unsupported game ID {tid}"))?;
    if let Some(s) = selected
        && s != game
    {
        bail!("This dump belongs to {}. Select that game.", game.name());
    }
    for n in ["rtld", "main", "subsdk0", "subsdk1", "sdk"] {
        let mut magic = [0; 4];
        fs::File::open(ex.join(n))
            .with_context(|| format!("Missing ExeFS module {n}"))?
            .read_exact(&mut magic)?;
        ensure!(&magic == b"NSO0", "Invalid NSO module {n}");
    }
    ensure!(
        dump.join("romfs")
            .read_dir()
            .context("Missing RomFS")?
            .next()
            .transpose()?
            .is_some(),
        "RomFS is empty"
    );
    Ok(game)
}

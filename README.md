# Tantei Recomp

A native Windows (x64) Rust and egui launcher and local static recompilation frontend for the Switch releases of **The Missing Heir**, **The Girl Who Stands Behind**, and **Emio – The Smiling Man**.

<a href="https://recomplauncher.com/game/tantei-recomp"><picture><source media="(prefers-color-scheme: dark)" srcset="https://recomplauncher.com/assets/press/launcher/badge-light.svg"><img alt="Get it on RecompLauncher" src="https://recomplauncher.com/assets/press/launcher/badge-dark.svg" height="48"></picture></a>

> [!IMPORTANT]
> **No copyrighted game files, ROMs, extracted assets, or encryption keys are included in or distributed by this repository or its releases.** You must supply your own legally obtained copies (and your own console's `prod.keys` if extracting from an encrypted `.xci` or `.nsp`). All static recompilation happens locally on your PC.

![Tantei launcher window showing The Missing Heir, The Girl Who Stands Behind, and Emio – The Smiling Man](assets/screenshots/launcher.png)

## Features

- **Native Windows x64 execution:** Translates each title's ARM64 code into a local x64 DLL using [SwitchRecomp by MZ Labs](https://github.com/SwitchRECOMP-Dev/SwitchRECOMP/releases/tag/v190), sharing one Windows runtime across all three games.
- **Vulkan 1.3 with AMD FSR 1 upscaling:** Defaults to Vulkan (with OpenGL 4.3 fallback) in docked mode, preventing brief full-screen artwork flashes during dialogue and upscaling cleanly with AMD FidelityFX Super Resolution 1 (EASU + RCAS).
- **Faster startup:** Uncaps loading frames until the first video or audio playback on supported base builds and caches decoded startup artwork locally in `startup-cache` without modifying original game files.
- **Runtime audio & video fixes:** Mixes movie audio (`audout`) separately from game BGM/SFX (`audren`) to prevent video stalls, raises the VP9 indexing cap for Emio's finale anime, and fixes active voice handling and Chinese language tags (`zh-Hans` / `zh-Hant`).
- **Point-and-click controls** let you aim the magnifier and select choices with the mouse. Keyboard, touchscreen emulation, and XInput gamepads are also supported.
- **Japanese reading aids:** Automatic language detection from your game files, an in-memory **Show furigana** toggle for *The Missing Heir* and *The Girl Who Stands Behind*, and optional live UTF-8 dialogue streaming over WebSocket (`ws://127.0.0.1:6677/`).

## Supported titles

| Title | Base Title ID (JP) | Base Title ID (US/EU) |
| --- | --- | --- |
| The Missing Heir | `0100B4500F7AE000` | `010033F0126F4000` |
| The Girl Who Stands Behind | `010078400F7B0000` | `0100D670126F6000` |
| Emio – The Smiling Man | `0100A9501759E000` | `0100A9501759E000` |

## How to play

### Requirements

- Windows 10 or 11 (64-bit)
- A GPU supporting **Vulkan 1.3** (falls back to **OpenGL 4.3**)
- **Your own legally dumped base game copy:** `.nup` (preferred—unencrypted, no keys needed), decrypted `exefs` + `romfs` dump folder, or `.xci`/`.nsp` with your own `prod.keys`
- Disk space for your dump, temporary extraction, generated C sources, and compiled output

> [!NOTE]
> Playing an already-built game works completely offline. The first local recompilation automatically downloads pinned, SHA-256-verified build tools (SwitchRecomp v190, a private Python interpreter, MinGW GCC/G++, hactool 1.4.0, AMD FSR 1 headers, Vulkan headers, and `glslang`) into the local `tools` directory. Allow several minutes for the first build.

### Option 1: Build from a `.nup`, `.xci`, or `.nsp`

1. Download and extract the portable Windows release ZIP to a writable folder, then open **Tantei.exe** (or install via [**RecompLauncher**](https://recomplauncher.com/game/tantei-recomp), which includes Easy Setup via `recomplauncher.json`).
2. Select a game in the sidebar and click **Build from ROM…**.
3. Choose your `.nup` (no keys required), or your base `.xci`/`.nsp` followed by your local `prod.keys` (must cover the game's firmware generation; for *Emio*, Tantei reads the common ticket from the base NSP).
4. Wait until the status changes to **Ready to play**, then click **Play**.
   - On the Japanese double-game cartridge, repeat steps 2–4 with the second title selected.

### Option 2: Build from a decrypted dump

Export both **ExeFS** and **RomFS** for the same title and revision. With an existing decrypted Program NCA, `hactool` can create both folders with:

```powershell
hactool -k prod.keys --exefsdir=exefs --romfsdir=romfs program.nca
```

Place them in the following layout, then click **Build from dump…** and select the parent folder:

```text
MyDump/
  exefs/    main, main.npdm, rtld, sdk, subsdk0, subsdk1
  romfs/    the game's original files and folders
```

A decrypted dump may live on another drive; Tantei verifies the program identity and copies only the required files into its build folder. For a patched game, supply a dump with the update already applied to both `exefs` and `romfs`.

### Local files

In portable builds, Tantei keeps built games, settings, and saves in `games/<title>`, extracted dumps in `dumps`, and downloaded build tools in `tools` beside `Tantei.exe`. In a source checkout, those folders live under `build/`. Each game's folder contains its executable, local code DLL, data folder, build log, and most recent runtime log.

### Updating an existing installation

The new controls need a rebuilt game executable and code DLL. Rebuilding keeps your saves. It cannot restore missing letters in a name already saved.

- **RecompLauncher** runs Easy Setup again before you play an updated game. Keep your original inputs available and let the build finish.
- **Portable ZIP users** should close the games, extract the update over the existing launcher, then run `.\Tantei.cmd --game emio recompile` from the launcher folder. Run it once for each installed game, substituting `missing-heir` or `girl-who-stands-behind` for the other titles. This reuses the remembered dump.

## Controls

During play, **Esc** asks whether to quit (defaulting to **No** to protect unsaved progress) and **F11** toggles fullscreen.

| Control profile | Input |
| --- | --- |
| **Mouse and keyboard** | Move the mouse to aim the magnifier or highlight a choice. Left-click to select or advance dialogue. Enter, X, or Space also confirms. Right-click, Backspace, or Z goes back. Scroll or use the arrow keys to navigate. Tab opens the Switch `+` menu. |
| **Mouse as touchscreen** | Left-click and drag send handheld touch coordinates to the game (where supported by the screen). Desktop keyboard controls and right-click remain available. |
| **Controller and classic keys** | XInput uses Switch button positions (Xbox B = Switch A). X or Space confirms, Z goes back, arrows navigate, WASD moves the left stick, Enter is `+`, and Backspace is `−`. |

Point-and-click works on the supported base builds in searches, investigation menus, title and pause menus, save slots, and confirmation prompts. On other screens or unrecognized builds, a click confirms the current selection. Leave **Right stick** set to **I J K L keys** in F1 to keep the pointer free. WASD, middle-drag, and XInput controllers still work alongside the mouse.

## Graphics, language & furigana

- **Graphics & FSR:** Games start in **docked mode** on Vulkan (`renderer=vulkan_native`). To customize scaling or display options, edit `<Game>.ini` in `games/<title>/`:
  - `[Display]` → `docked=1` (docked) or `0` (handheld)
  - `[Graphics]` → `scaling_filter=fsr` or `bilinear`, and `fsr_sharpening=0`–`100` (default `100`, matching Eden's sharpening slider scale)
- **Text language:** **Text language** lists only the languages present in your game files (Japanese releases include Japanese, Simplified Chinese, and Traditional Chinese; Western releases of *The Missing Heir* and *The Girl Who Stands Behind* include English; *Emio* includes Japanese, English, French, German, Italian, Korean, Spanish, and Chinese with regional variants). New installations automatically select an available language (Japanese when present, otherwise English).
- **Show furigana:** For Japanese dialogue in *The Missing Heir* and *The Girl Who Stands Behind*, toggle **Show furigana** to hide or restore kana readings above kanji on the next launch. Text is filtered in memory without altering original game files.

## Stream dialogue over WebSocket

Toggle **Stream dialogue over WebSocket** before clicking **Play** (or pass `--text-hook` on the command line), then connect your text hook / reader client to:

```text
ws://127.0.0.1:6677/
```

Each dialogue line is sent as a plain UTF-8 WebSocket text message, and connecting or reconnecting mid-line replays the latest message. The local server runs only while the game is open. Unresolved player-name control codes appear as `[surname]` or `[given name]`.

The base-game message function addresses were identified by Koukdw and Owlie in the [0xDC00 scripts](https://github.com/0xDC00/scripts) project; Tantei automatically instruments them when compiling matching base ExeFS build IDs.

## Command line

```powershell
.\Tantei.cmd build 'D:\Games\MissingHeir.nup'
.\Tantei.cmd --game missing-heir build 'D:\Games\Detective Club.xci' --keys 'D:\Switch\prod.keys'
.\Tantei.cmd --game girl-who-stands-behind build 'D:\Games\Detective Club.xci' --keys 'D:\Switch\prod.keys'
.\Tantei.cmd build 'D:\Games\Emio.nsp' --keys 'D:\Switch\prod.keys'
.\Tantei.cmd build 'D:\Dumps\Emio'
.\Tantei.cmd --game emio launch --input desktop
.\Tantei.cmd --game missing-heir launch --text-hook
.\Tantei.cmd status
```

Single-title inputs are identified automatically; multi-title cartridges require `--game`. Use `extract` to unpack a ROM without compiling, `recompile` to rebuild from a remembered dump, `status` to list installed titles, and `--root PATH` to choose a library directory.

## Build from source

Install stable **Rust for Windows x64 (MSVC toolchain)**, then run:

```powershell
cargo build --release --locked
cargo run --release --locked -- status
```

Cargo outputs `tantei.exe` to `target\release` (or your `CARGO_TARGET_DIR`). Copy it beside this README for standalone use.

## Credits & third-party components

- **SwitchRecomp by MZ Labs** ([v190](https://github.com/SwitchRECOMP-Dev/SwitchRECOMP/releases/tag/v190)) — ARM64-to-C static recompiler and base Windows runtime
- **hactool 1.4.0** by [SciresM](https://github.com/SciresM/hactool/releases/tag/1.4.0) — local ROM extraction
- **0xDC00 text scripts** by [Koukdw and Owlie](https://github.com/0xDC00/scripts) — base-game message hook locations
- **AMD FidelityFX Super Resolution 1**, **Vulkan Headers**, **VulkanMemoryAllocator**, **volk**, and **glslang** — Vulkan presentation and upscaling pipeline

## Legal & license

- This is an independent, unofficial open-source project and is **not** affiliated with, endorsed by, or sponsored by Nintendo or MAGES. All game titles, trademarks, and copyrights belong to their respective owners.
- No game code, assets, ROMs, or decryption keys are stored in or distributed by this project.
- Tantei Recomp builds on SwitchRecomp under the **GNU Affero General Public License v3.0 (AGPL-3.0)** with SwitchRecomp's Section 7 attribution terms (preserving the SwitchRecomp startup notice and legal attributions). See [native/LICENSE.txt](native/LICENSE.txt) and [native/NOTICE.txt](native/NOTICE.txt) for full license terms and third-party notices.

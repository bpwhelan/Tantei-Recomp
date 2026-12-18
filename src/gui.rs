use crate::{
    Action, execute, icons,
    library::{GAMES, Game, Library, Profile, atomic_write},
    settings::{self, TextOptions},
};
use anyhow::Result;
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Layout, Margin, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2, WidgetInfo, WidgetType, epaint::Shadow, pos2, vec2,
};
use std::{
    collections::{BTreeMap, VecDeque},
    env, fs,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

enum Event {
    Line(String),
    End(Result<(), String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BusyKind {
    Playing,
    Building,
}

struct Launcher {
    lib: Library,
    game: Game,
    prefs: BTreeMap<String, String>,
    ready: [bool; 3],
    text: Option<TextOptions>,
    tantei_icon: Option<TextureHandle>,
    game_icons: [Option<TextureHandle>; 3],
    worker: Option<Receiver<Event>>,
    busy_kind: Option<BusyKind>,
    status: String,
    error: bool,
    lines: VecDeque<String>,
    copied_url_until: Option<Instant>,
    copied_log_until: Option<Instant>,
}

const BG_SIDEBAR: Color32 = Color32::from_rgb(19, 22, 27);
const BG_MAIN: Color32 = Color32::from_rgb(26, 30, 36);
const BG_FOOTER: Color32 = Color32::from_rgb(22, 25, 31);
const BG_CARD: Color32 = Color32::from_rgb(33, 38, 46);
const BG_CONTROL: Color32 = Color32::from_rgb(24, 28, 34);
const BG_CONTROL_HOVER: Color32 = Color32::from_rgb(41, 47, 57);
const BG_LOG: Color32 = Color32::from_rgb(18, 21, 26);

const BORDER: Color32 = Color32::from_rgb(49, 56, 68);
const BORDER_HOVER: Color32 = Color32::from_rgb(82, 92, 108);
const DIVIDER: Color32 = Color32::from_rgb(43, 49, 59);

const GOLD: Color32 = Color32::from_rgb(230, 193, 123);
const GOLD_HOVER: Color32 = Color32::from_rgb(241, 209, 146);
const GOLD_ACTIVE: Color32 = Color32::from_rgb(206, 169, 98);
const GOLD_TINT: Color32 = Color32::from_rgb(40, 36, 29);
const GOLD_TINT_BORDER: Color32 = Color32::from_rgb(92, 78, 52);
const TEXT_ON_GOLD: Color32 = Color32::from_rgb(24, 20, 14);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 237, 230);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(166, 174, 186);
const TEXT_MUTED: Color32 = Color32::from_rgb(118, 127, 140);

const READY_DOT: Color32 = Color32::from_rgb(103, 197, 135);
const READY_BG: Color32 = Color32::from_rgb(25, 43, 34);
const READY_BORDER: Color32 = Color32::from_rgb(44, 77, 58);
const READY_TEXT: Color32 = Color32::from_rgb(154, 224, 178);

const WARN_DOT: Color32 = Color32::from_rgb(221, 168, 83);
const WARN_BG: Color32 = Color32::from_rgb(44, 37, 26);
const WARN_BORDER: Color32 = Color32::from_rgb(82, 66, 41);
const WARN_TEXT: Color32 = Color32::from_rgb(235, 199, 134);

const ERR_BG: Color32 = Color32::from_rgb(48, 28, 31);
const ERR_BORDER: Color32 = Color32::from_rgb(112, 54, 60);
const ERR_TEXT: Color32 = Color32::from_rgb(246, 192, 196);

const SIDEBAR_WIDTH: f32 = 282.0;
const COMBO_WIDTH: f32 = 220.0;
const COPY_FEEDBACK: Duration = Duration::from_millis(1800);

fn semibold_family() -> FontFamily {
    FontFamily::Name(Arc::from("semibold"))
}

fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(semibold_family()).size(size)
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = env::var_os("WINDIR")
        .map(|w| PathBuf::from(w).join("Fonts"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\Fonts"));

    let mut load = |key: &str, candidates: &[&str]| -> bool {
        for name in candidates {
            if let Ok(bytes) = fs::read(dir.join(name)) {
                fonts
                    .font_data
                    .insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
                return true;
            }
        }
        false
    };

    let has_regular = load("win_ui", &["segoeui.ttf"]);
    let has_semibold = load("win_ui_semibold", &["seguisb.ttf", "segoeuib.ttf"]);
    let has_mono = load("win_mono", &["CascadiaMono.ttf", "consola.ttf"]);

    if has_regular {
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "win_ui".to_owned());
    }

    let mut sb_chain = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if has_semibold {
        sb_chain.insert(0, "win_ui_semibold".to_owned());
    }
    fonts.families.insert(semibold_family(), sb_chain);

    if has_mono {
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "win_mono".to_owned());
    }

    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_MAIN;
    visuals.window_fill = BG_CARD;
    visuals.faint_bg_color = BG_CONTROL;
    visuals.extreme_bg_color = BG_LOG;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.hyperlink_color = GOLD;

    visuals.selection.bg_fill = Color32::from_rgb(68, 59, 42);
    visuals.selection.stroke = Stroke::new(1.0_f32, GOLD);

    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CONTROL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, DIVIDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_CONTROL;
    visuals.widgets.inactive.weak_bg_fill = BG_CONTROL;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_HOVER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = Color32::from_rgb(47, 54, 66);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(47, 54, 66);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, GOLD);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.open.weak_bg_fill = BG_CONTROL_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, GOLD);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.interact_size = vec2(40.0, 28.0);
        style.spacing.combo_height = 240.0;
        style.interaction.tooltip_delay = 0.35;
    });
}

pub fn open(lib: Library, game: Game) -> Result<()> {
    let prefs = fs::read(lib.build.join("launcher.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let ready = GAMES.map(|g| lib.ready(g));
    let mut app = Launcher {
        lib,
        game,
        prefs,
        ready,
        text: None,
        tantei_icon: None,
        game_icons: [None, None, None],
        worker: None,
        busy_kind: None,
        status: String::new(),
        error: false,
        lines: VecDeque::new(),
        copied_url_until: None,
        copied_log_until: None,
    };
    app.read_text_options();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([880., 545.])
        .with_min_inner_size([770., 500.]);
    if let Ok(icon) = icons::launcher_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let opt = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Tantei · Famicom Detective Club",
        opt,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            apply_theme(&cc.egui_ctx);
            app.tantei_icon = icons::ui_image(icons::TANTEI_PNG, 128).ok().map(|img| {
                cc.egui_ctx
                    .load_texture("icon-tantei", img, TextureOptions::LINEAR)
            });
            app.game_icons = GAMES.map(|g| {
                icons::ui_image(icons::game_png(g), 128).ok().map(|img| {
                    cc.egui_ctx.load_texture(
                        format!("icon-{}", g.slug()),
                        img,
                        TextureOptions::LINEAR,
                    )
                })
            });
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

impl Launcher {
    fn read_text_options(&mut self) {
        let dir = self.lib.game(self.game);
        self.text = None;
        if !self.lib.ready(self.game) {
            return;
        }
        match TextOptions::load(
            &dir.join(format!("{}.ini", self.game.stem())),
            &dir.join(self.game.data()).join("romfs"),
            self.game,
        ) {
            Ok(options) => self.text = Some(options),
            Err(e) => {
                self.error = true;
                self.status = format!("Could not read game settings: {e:#}");
            }
        }
    }

    fn text_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(text) = &self.text else {
            return false;
        };
        let has_japanese = text.languages.iter().any(|&(id, _)| id == 0);
        let selected = text.languages.iter().find(|&&(id, _)| id == text.language);
        let japanese_default = selected.is_none() && has_japanese;
        let label = selected.map_or(
            if japanese_default {
                "Japanese (game default)"
            } else {
                "Game default"
            },
            |&(_, label)| label,
        );
        let mut language = text.language;
        let mut furigana = text.furigana;
        let languages = text.languages.clone();

        settings_row(
            ui,
            "Text language",
            "Dialogue and interface language from this game's files",
            COMBO_WIDTH,
            |ui| {
                egui::ComboBox::from_id_salt(("language", self.game.slug()))
                    .width(COMBO_WIDTH)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for &(id, lang_label) in &languages {
                            ui.selectable_value(&mut language, id, lang_label);
                        }
                    });
            },
        );

        let show_furigana =
            self.game != Game::Emio && has_japanese && (language == 0 || japanese_default);
        if show_furigana {
            card_divider(ui);
            settings_row(
                ui,
                "Show furigana",
                "Display kana readings above kanji in Japanese dialogue",
                44.0,
                |ui| {
                    toggle_switch(ui, &mut furigana)
                        .on_hover_text("Show kana readings above kanji in Japanese text");
                },
            );
        }

        let change = if language != text.language {
            Some(("language", language))
        } else if furigana != text.furigana {
            Some(("furigana", u8::from(furigana)))
        } else {
            None
        };
        if let Some((key, value)) = change {
            let path = self
                .lib
                .game(self.game)
                .join(format!("{}.ini", self.game.stem()));
            let saved = self
                .lib
                .lock()
                .and_then(|_lock| settings::write_display(&path, self.game, key, value));
            match saved {
                Ok(()) => {
                    self.error = false;
                    self.status.clear();
                    self.read_text_options();
                }
                Err(e) => {
                    self.error = true;
                    self.status = format!("Could not save game settings: {e:#}");
                }
            }
        }
        true
    }

    fn profile(&self) -> Profile {
        [Profile::Desktop, Profile::Touch, Profile::Classic]
            .into_iter()
            .find(|p| {
                self.prefs
                    .get(self.game.slug())
                    .is_some_and(|v| v == p.info().0)
            })
            .unwrap_or_default()
    }

    fn save(&mut self) {
        let result = (|| -> Result<()> {
            fs::create_dir_all(&self.lib.build)?;
            atomic_write(
                &self.lib.build.join("launcher.json"),
                &serde_json::to_vec_pretty(&self.prefs)?,
            )
        })();
        if let Err(e) = result {
            self.error = true;
            self.status = format!("Could not save preferences: {e:#}");
        }
    }

    fn run(&mut self, ctx: &egui::Context, action: Action) {
        self.busy_kind = Some(if matches!(action, Action::Launch { .. }) {
            BusyKind::Playing
        } else {
            BusyKind::Building
        });
        self.status.clear();
        self.lines.clear();
        self.error = false;
        let (lib, game, ctx) = (self.lib.clone(), self.game, ctx.clone());
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        std::thread::spawn(move || {
            let result = execute(&lib, Some(game), action, &|s| {
                let _ = tx.send(Event::Line(s.to_owned()));
                ctx.request_repaint();
            });
            let _ = tx.send(Event::End(result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(Event::Line(s)) => {
                    if self.lines.len() == 400 {
                        self.lines.pop_front();
                    }
                    self.lines.push_back(s);
                }
                Ok(Event::End(r)) => {
                    self.worker = None;
                    self.busy_kind = None;
                    self.ready = GAMES.map(|g| self.lib.ready(g));
                    self.error = r.is_err();
                    self.status = r.err().unwrap_or_default();
                    self.read_text_options();
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.busy_kind = None;
                    self.error = true;
                    self.status = "The worker stopped unexpectedly.".into();
                }
            }
        }
    }

    fn rom(&mut self, ctx: &egui::Context) {
        let Some(source) = rfd::FileDialog::new()
            .set_title("Choose a base game")
            .add_filter("Switch game (.nup, .xci, .nsp)", &["nup", "xci", "nsp"])
            .pick_file()
        else {
            return;
        };
        if source
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("nup"))
            || crate::nup::is_nup(&source)
        {
            self.run(ctx, Action::Build { source, keys: None });
            return;
        }
        let mut dialog = rfd::FileDialog::new()
            .set_title("Choose prod.keys")
            .add_filter("Switch keys", &["keys"]);
        if let Some(p) = self.prefs.get("keys").map(PathBuf::from)
            && let Some(parent) = p.parent()
        {
            dialog = dialog.set_directory(parent);
        }
        if let Some(keys) = dialog.set_file_name("prod.keys").pick_file() {
            self.prefs
                .insert("keys".into(), keys.to_string_lossy().into_owned());
            self.save();
            self.run(
                ctx,
                Action::Build {
                    source,
                    keys: Some(keys),
                },
            );
        }
    }

    fn show_sidebar(&mut self, ctx: &egui::Context, busy: bool) {
        egui::SidePanel::left("library")
            .resizable(false)
            .exact_width(SIDEBAR_WIDTH)
            .frame(
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(16, 18))
                    .fill(BG_SIDEBAR),
            )
            .show(ctx, |ui| {
                // Brand lockup
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.tantei_icon {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(38.0)));
                        ui.add_space(4.0);
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(semibold("Tantei", 21.0).color(GOLD));
                        ui.label(
                            RichText::new("Famicom Detective Club")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(16.0);
                hairline(ui, DIVIDER);
                ui.add_space(14.0);

                // Library section header
                let ready_count = self.ready.iter().filter(|&&r| r).count();
                ui.horizontal(|ui| {
                    ui.label(semibold("LIBRARY", 10.5).color(TEXT_MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{ready_count}/{} ready", GAMES.len()))
                                .size(10.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(8.0);

                // Game list
                ui.add_enabled_ui(!busy, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    for (idx, g) in GAMES.into_iter().enumerate() {
                        let selected = self.game == g;
                        let is_ready = self.ready[idx];
                        let response = sidebar_game_row(
                            ui,
                            g.name(),
                            self.game_icons[idx].as_ref(),
                            selected,
                            is_ready,
                        );
                        if response.clicked() && !selected {
                            self.game = g;
                            self.status.clear();
                            self.lines.clear();
                            self.error = false;
                            self.read_text_options();
                        }
                    }
                });

                // Subtle footer
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new("Esc to quit  ·  F11 fullscreen")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(format!("Tantei v{}", env!("CARGO_PKG_VERSION")))
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(8.0);
                    hairline(ui, DIVIDER);
                });
            });
    }

    fn show_action_bar(&mut self, ctx: &egui::Context, ready: bool, busy: bool) {
        let profile = self.profile();
        let text_hook = self.prefs.get("text_hook").is_some_and(|v| v == "true");

        egui::TopBottomPanel::bottom("action_bar")
            .frame(
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(24, 14))
                    .fill(BG_FOOTER),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let play_enabled = ready && !busy;
                    let play_label = match self.busy_kind {
                        Some(BusyKind::Playing) => "Running…",
                        Some(BusyKind::Building) => "Building…",
                        None => "Play",
                    };
                    let mut play_resp =
                        primary_play_button(ui, play_label, play_enabled, self.busy_kind.is_some());
                    if !ready && !busy {
                        play_resp = play_resp
                            .on_disabled_hover_text("Build this game from a ROM or dump first");
                    }
                    if play_resp.clicked() && play_enabled {
                        self.run(
                            ctx,
                            Action::Launch {
                                input: profile,
                                text_hook,
                            },
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_enabled_ui(!busy, |ui| {
                            if secondary_button(ui, "Build from dump…", !ready).clicked()
                                && let Some(source) = rfd::FileDialog::new()
                                    .set_title("Choose the folder containing exefs and romfs")
                                    .pick_folder()
                            {
                                self.run(ctx, Action::Build { source, keys: None });
                            }
                            if secondary_button(ui, "Build from ROM…", !ready).clicked() {
                                self.rom(ctx);
                            }
                        });
                    });
                });
            });
    }

    fn show_main(&mut self, ctx: &egui::Context, idx: usize, ready: bool, busy: bool) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(24, 22))
                    .fill(BG_MAIN),
            )
            .show(ctx, |ui| {
                // Hero header
                ui.horizontal(|ui| {
                    icon_plinth(ui, self.game_icons[idx].as_ref(), 56.0, 42.0);
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 5.0;
                        ui.add_space(1.0);
                        ui.label(semibold(self.game.name(), 22.0).color(TEXT_PRIMARY));
                        status_pill(ui, ready, self.busy_kind);
                    });
                });

                ui.add_space(14.0);

                // Error or notice banner
                if !self.status.is_empty() {
                    let dismiss = notice_banner(ui, &self.status, self.error, !busy);
                    if dismiss {
                        self.status.clear();
                        self.error = false;
                    }
                    ui.add_space(12.0);
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if !ready {
                            egui::Frame::new()
                                .fill(WARN_BG)
                                .stroke(Stroke::new(1.0_f32, WARN_BORDER))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(16, 12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        semibold("Build required", 13.0).color(WARN_TEXT),
                                    );
                                    ui.add_space(3.0);
                                    ui.label(
                                        RichText::new(
                                            "Choose Build from ROM… (.nup, or .xci/.nsp with prod.keys) or Build from dump… (a folder with exefs and romfs) below.",
                                        )
                                        .size(12.0)
                                        .color(TEXT_SECONDARY),
                                    );
                                });
                            ui.add_space(12.0);
                        }

                        // Settings card
                        egui::Frame::new()
                            .fill(BG_CARD)
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(16, 12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add_enabled_ui(!busy, |ui| {
                                    if self.text_controls(ui) {
                                        card_divider(ui);
                                    }

                                    // Controls row
                                    let mut p = self.profile();
                                    let old = p;
                                    settings_row(ui, "Controls", p.info().2, COMBO_WIDTH, |ui| {
                                        egui::ComboBox::from_id_salt("profile")
                                            .width(COMBO_WIDTH)
                                            .selected_text(p.info().1)
                                            .show_ui(ui, |ui| {
                                                for v in
                                                    [Profile::Desktop, Profile::Touch, Profile::Classic]
                                                {
                                                    ui.selectable_value(&mut p, v, v.info().1);
                                                }
                                            });
                                    });
                                    if old != p {
                                        self.prefs
                                            .insert(self.game.slug().into(), p.info().0.into());
                                        self.save();
                                    }

                                    card_divider(ui);

                                    // WebSocket dialogue streaming row
                                    let mut text_hook =
                                        self.prefs.get("text_hook").is_some_and(|v| v == "true");
                                    settings_row(
                                        ui,
                                        "Stream dialogue over WebSocket",
                                        "Send live UTF-8 dialogue lines to a local text client",
                                        44.0,
                                        |ui| {
                                            if toggle_switch(ui, &mut text_hook).changed() {
                                                self.prefs.insert(
                                                    "text_hook".into(),
                                                    text_hook.to_string(),
                                                );
                                                self.save();
                                            }
                                        },
                                    );

                                    if text_hook {
                                        ui.add_space(6.0);
                                        let copied = is_active_timer(
                                            ctx,
                                            &mut self.copied_url_until,
                                        );
                                        egui::Frame::new()
                                            .fill(BG_LOG)
                                            .stroke(Stroke::new(1.0_f32, DIVIDER))
                                            .corner_radius(CornerRadius::same(6))
                                            .inner_margin(Margin::symmetric(12, 6))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        RichText::new("Endpoint")
                                                            .size(11.5)
                                                            .color(TEXT_MUTED),
                                                    );
                                                    ui.add_space(4.0);
                                                    ui.label(
                                                        RichText::new(crate::hook::URL)
                                                            .monospace()
                                                            .size(12.0)
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            let btn_label = if copied {
                                                                RichText::new("Copied")
                                                                    .size(11.5)
                                                                    .color(READY_TEXT)
                                                            } else {
                                                                RichText::new("Copy")
                                                                    .size(11.5)
                                                                    .color(TEXT_PRIMARY)
                                                            };
                                                            let btn = egui::Button::new(btn_label)
                                                                .fill(if copied {
                                                                    READY_BG
                                                                } else {
                                                                    BG_CARD
                                                                })
                                                                .stroke(Stroke::new(
                                                                    1.0_f32,
                                                                    if copied {
                                                                        READY_BORDER
                                                                    } else {
                                                                        BORDER
                                                                    },
                                                                ))
                                                                .corner_radius(CornerRadius::same(5))
                                                                .min_size(vec2(58.0, 24.0));
                                                            if ui
                                                                .add(btn)
                                                                .on_hover_cursor(
                                                                    CursorIcon::PointingHand,
                                                                )
                                                                .on_hover_text(
                                                                    "Copy WebSocket address",
                                                                )
                                                                .clicked()
                                                            {
                                                                ctx.copy_text(
                                                                    crate::hook::URL.to_owned(),
                                                                );
                                                                self.copied_url_until = Some(
                                                                    Instant::now() + COPY_FEEDBACK,
                                                                );
                                                                ctx.request_repaint_after(
                                                                    COPY_FEEDBACK,
                                                                );
                                                            }
                                                        },
                                                    );
                                                });
                                            });
                                    }
                                });
                            });

                        // Activity / Build output console
                        if !self.lines.is_empty() {
                            ui.add_space(14.0);
                            let copied_log = is_active_timer(ctx, &mut self.copied_log_until);
                            egui::Frame::new()
                                .fill(BG_LOG)
                                .stroke(Stroke::new(1.0_f32, BORDER))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            semibold("Output", 11.5).color(TEXT_SECONDARY),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if !busy
                                                    && compact_ghost_button(ui, "Clear", false)
                                                        .clicked()
                                                {
                                                    self.lines.clear();
                                                }
                                                if compact_ghost_button(
                                                    ui,
                                                    if copied_log { "Copied" } else { "Copy" },
                                                    copied_log,
                                                )
                                                .clicked()
                                                {
                                                    let joined: String = self
                                                        .lines
                                                        .iter()
                                                        .cloned()
                                                        .collect::<Vec<_>>()
                                                        .join("\n");
                                                    ctx.copy_text(joined);
                                                    self.copied_log_until =
                                                        Some(Instant::now() + COPY_FEEDBACK);
                                                    ctx.request_repaint_after(COPY_FEEDBACK);
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(6.0);
                                    hairline(ui, DIVIDER);
                                    ui.add_space(6.0);
                                    egui::ScrollArea::vertical()
                                        .id_salt("output-log")
                                        .max_height(145.0)
                                        .stick_to_bottom(true)
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            for line in &self.lines {
                                                ui.label(
                                                    RichText::new(line)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                            }
                                        });
                                });
                        }
                    });
            });
    }
}

impl eframe::App for Launcher {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        let busy = self.worker.is_some();
        if busy && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.error = false;
            self.status = "Close the game or let the build finish before closing Tantei.".into();
        }
        let idx = GAMES.iter().position(|&g| g == self.game).unwrap();
        let ready = self.ready[idx];

        self.show_sidebar(ctx, busy);
        self.show_action_bar(ctx, ready, busy);
        self.show_main(ctx, idx, ready, busy);
    }
}

fn is_active_timer(ctx: &egui::Context, until: &mut Option<Instant>) -> bool {
    if let Some(deadline) = *until {
        let now = Instant::now();
        if now < deadline {
            ctx.request_repaint_after(deadline - now);
            return true;
        }
        *until = None;
    }
    false
}

fn hairline(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, color));
}

fn card_divider(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    hairline(ui, DIVIDER);
    ui.add_space(4.0);
}

fn settings_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    control_width: f32,
    control: impl FnOnce(&mut egui::Ui),
) {
    let gap = 16.0;
    let total_w = ui.available_width();
    let left_w = (total_w - control_width - gap).max(140.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.vertical(|ui| {
            ui.set_width(left_w);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(semibold(title, 13.0).color(TEXT_PRIMARY));
            ui.add(
                egui::Label::new(RichText::new(description).size(11.5).color(TEXT_SECONDARY))
                    .wrap(),
            );
        });
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            vec2(control_width, 0.0),
            Layout::top_down(Align::Max),
            |ui| {
                ui.add_space(3.0);
                control(ui);
            },
        );
    });
}

fn sidebar_game_row(
    ui: &mut egui::Ui,
    title: &str,
    icon: Option<&TextureHandle>,
    selected: bool,
    ready: bool,
) -> Response {
    let desired = vec2(ui.available_width(), 46.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = response.hovered() && ui.is_enabled();

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = CornerRadius::same(8);

        let bg = if selected {
            GOLD_TINT
        } else if hovered {
            Color32::from_rgb(30, 35, 42)
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect, radius, bg);
        }
        if selected {
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(1.0_f32, GOLD_TINT_BORDER),
                StrokeKind::Inside,
            );
            let bar = Rect::from_min_size(
                pos2(rect.left() + 2.0, rect.center().y - 11.0),
                vec2(3.0, 22.0),
            );
            painter.rect_filled(bar, CornerRadius::same(2), GOLD);
        }

        let icon_center = pos2(rect.left() + 26.0, rect.center().y);
        if let Some(tex) = icon {
            let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(26.0));
            painter.image(
                tex.id(),
                icon_rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        let text_left = rect.left() + 47.0;
        let dot_center = pos2(rect.right() - 14.0, rect.center().y);
        let text_color = if selected {
            TEXT_PRIMARY
        } else if hovered {
            Color32::from_rgb(228, 226, 220)
        } else {
            Color32::from_rgb(194, 200, 210)
        };
        let font = FontId::new(
            13.0,
            if selected {
                semibold_family()
            } else {
                FontFamily::Proportional
            },
        );
        let max_text_w = (dot_center.x - 10.0 - text_left).max(40.0);
        let galley = painter.layout(title.to_owned(), font, text_color, max_text_w);
        let text_pos = pos2(text_left, rect.center().y - galley.size().y * 0.5);
        painter.galley(text_pos, galley, text_color);

        if ready {
            painter.circle_filled(dot_center, 3.5, READY_DOT);
        } else {
            painter.circle_stroke(dot_center, 3.5, Stroke::new(1.4_f32, TEXT_MUTED));
        }
    }

    let tip = if ready {
        "Ready to play"
    } else {
        "Not installed yet"
    };
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip)
}

fn icon_plinth(ui: &mut egui::Ui, icon: Option<&TextureHandle>, outer: f32, inner: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(outer), Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = CornerRadius::same(12);
        painter.rect_filled(rect, radius, BG_SIDEBAR);
        painter.rect_stroke(rect, radius, Stroke::new(1.0_f32, BORDER), StrokeKind::Inside);
        if let Some(tex) = icon {
            let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(inner));
            painter.image(
                tex.id(),
                icon_rect,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
}

fn status_pill(ui: &mut egui::Ui, ready: bool, busy: Option<BusyKind>) {
    let (bg, border, text_color, dot_color, label) = match busy {
        Some(BusyKind::Playing) => (WARN_BG, WARN_BORDER, GOLD, None, "Game running"),
        Some(BusyKind::Building) => (WARN_BG, WARN_BORDER, GOLD, None, "Building…"),
        None if ready => (READY_BG, READY_BORDER, READY_TEXT, Some(READY_DOT), "Ready to play"),
        None => (WARN_BG, WARN_BORDER, WARN_TEXT, Some(WARN_DOT), "Not installed"),
    };

    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if let Some(color) = dot_color {
                    let (r, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.0, color);
                } else {
                    ui.add(egui::Spinner::new().size(11.0).color(GOLD));
                }
                ui.label(semibold(label, 11.5).color(text_color));
            });
        });
}

fn notice_banner(ui: &mut egui::Ui, message: &str, is_error: bool, dismissible: bool) -> bool {
    let mut dismissed = false;
    let (bg, border, fg) = if is_error {
        (ERR_BG, ERR_BORDER, ERR_TEXT)
    } else {
        (WARN_BG, WARN_BORDER, WARN_TEXT)
    };
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let total_w = ui.available_width();
            let close_w = if dismissible { 24.0 } else { 0.0 };
            let text_w = (total_w - close_w - 8.0).max(120.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    vec2(text_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(message).size(12.0).color(fg)).wrap(),
                        );
                    },
                );
                if dismissible {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let btn = egui::Button::new(RichText::new("×").size(14.0).color(fg))
                            .frame(false)
                            .min_size(vec2(20.0, 20.0));
                        if ui
                            .add(btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Dismiss")
                            .clicked()
                        {
                            dismissed = true;
                        }
                    });
                }
            });
        });
    dismissed
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> Response {
    let size = vec2(38.0, 21.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, "")
    });

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let painter = ui.painter();
        let radius = rect.height() * 0.5;
        let enabled = ui.is_enabled();

        let off_fill = Color32::from_rgb(44, 50, 60);
        let on_fill = if enabled {
            if response.hovered() {
                GOLD_HOVER
            } else {
                GOLD
            }
        } else {
            Color32::from_rgb(95, 84, 62)
        };
        let track_fill = lerp_color(off_fill, on_fill, how_on);
        let track_stroke = if *on {
            Stroke::NONE
        } else {
            Stroke::new(
                1.0_f32,
                if response.hovered() && enabled {
                    BORDER_HOVER
                } else {
                    BORDER
                },
            )
        };

        painter.rect_filled(rect, radius, track_fill);
        if track_stroke != Stroke::NONE {
            painter.rect_stroke(rect, radius, track_stroke, StrokeKind::Inside);
        }

        let pad = 3.0;
        let knob_r = radius - pad;
        let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let knob_color = if *on {
            TEXT_ON_GOLD
        } else if enabled {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        };
        painter.circle_filled(pos2(knob_x, rect.center().y), knob_r, knob_color);
    }

    if ui.is_enabled() {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn primary_play_button(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    busy: bool,
) -> Response {
    let size = vec2(128.0, 38.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = CornerRadius::same(8);

        let (fill, fg, stroke) = if enabled {
            let bg = if response.is_pointer_button_down_on() {
                GOLD_ACTIVE
            } else if response.hovered() {
                GOLD_HOVER
            } else {
                GOLD
            };
            (bg, TEXT_ON_GOLD, Stroke::new(1.0_f32, Color32::from_white_alpha(38)))
        } else {
            (
                Color32::from_rgb(44, 48, 56),
                TEXT_MUTED,
                Stroke::new(1.0_f32, BORDER),
            )
        };

        painter.rect_filled(rect, radius, fill);
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);

        let font = FontId::new(14.0, semibold_family());
        let galley = painter.layout_no_wrap(label.to_owned(), font, fg);

        if busy {
            let text_pos = pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            );
            painter.galley(text_pos, galley, fg);
        } else {
            let tri_w = 9.0;
            let tri_h = 11.0;
            let gap = 7.0;
            let content_w = tri_w + gap + galley.size().x;
            let start_x = rect.center().x - content_w * 0.5;
            let cy = rect.center().y;

            let triangle = vec![
                pos2(start_x, cy - tri_h * 0.5),
                pos2(start_x + tri_w, cy),
                pos2(start_x, cy + tri_h * 0.5),
            ];
            painter.add(Shape::convex_polygon(triangle, fg, Stroke::NONE));

            let text_pos = pos2(start_x + tri_w + gap, cy - galley.size().y * 0.5);
            painter.galley(text_pos, galley, fg);
        }
    }

    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn secondary_button(ui: &mut egui::Ui, label: &str, emphasize: bool) -> Response {
    let (fill, stroke, text_color) = if emphasize {
        (GOLD_TINT, Stroke::new(1.0_f32, GOLD_TINT_BORDER), GOLD)
    } else {
        (BG_CARD, Stroke::new(1.0_f32, BORDER), TEXT_PRIMARY)
    };
    let button = egui::Button::new(semibold(label, 12.5).color(text_color))
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(7))
        .min_size(vec2(0.0, 34.0));
    let response = ui.add(button);
    if ui.is_enabled() {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn compact_ghost_button(ui: &mut egui::Ui, label: &str, success: bool) -> Response {
    let color = if success { READY_TEXT } else { TEXT_SECONDARY };
    let button = egui::Button::new(RichText::new(label).size(11.0).color(color))
        .fill(if success { READY_BG } else { BG_CARD })
        .stroke(Stroke::new(1.0_f32, if success { READY_BORDER } else { DIVIDER }))
        .corner_radius(CornerRadius::same(5))
        .min_size(vec2(48.0, 22.0));
    ui.add(button).on_hover_cursor(CursorIcon::PointingHand)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

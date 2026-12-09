//! LarpCity — Morphberry build launcher.
//!
//! One self-contained exe: presets and options for the Morphberry build of LarpCity,
//! written to `launcher.toml` beside it, and a Play button that starts `larp.exe run`
//! with them. Fonts: Inter (SIL OFL 1.1, `assets/fonts/Inter-LICENSE.txt`); icons:
//! Phosphor via `egui-phosphor` (MIT).
//!
//! Flags: `--page <home|performance|upscaling|display|nr|controls|picture|memory|advanced|tools>`
//! opens a page; `--preset <morphberry|balanced|low-end>` applies a preset at start.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod config;
mod options;
mod pad;
mod play;
mod system;
mod tools;
mod ui;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align, Color32, FontId, Layout, RichText, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

use config::{AfterPlay, Config};
use options::{Group, Hardware, Kind, OPTIONS, Opt, Preset, Values};
use system::BuildInfo;
use ui::{ACCENT, ACCENT_2, BORDER, DIM, ERR, FAINT, OK, SURFACE, TEXT, WARN};

const TITLE: &str = "LarpCity — Morphberry build";
const SUBTITLE: &str = "v1.3.0 with Morphberry's stutter, memory and texture fixes";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Home,
    Group(Group),
    Tools,
}

/// LB / RB: the previous or next page in the sidebar's order.
fn step_page(page: Page, by: i32) -> Page {
    let all: Vec<Page> = std::iter::once(Page::Home).chain(Group::ALL.iter().map(|g| Page::Group(*g))).chain([Page::Tools]).collect();
    let i = all.iter().position(|p| *p == page).unwrap_or(0) as i32;
    all[(i + by).rem_euclid(all.len() as i32) as usize]
}

impl Page {
    fn from_arg(s: &str) -> Option<Page> {
        Some(match s {
            "home" => Page::Home,
            "performance" => Page::Group(Group::Performance),
            "upscaling" => Page::Group(Group::Upscaling),
            "display" => Page::Group(Group::Display),
            "nr" => Page::Group(Group::NeuralRendering),
            "controls" => Page::Group(Group::Controls),
            "picture" => Page::Group(Group::Picture),
            "memory" => Page::Group(Group::Memory),
            "advanced" => Page::Group(Group::Advanced),
            "tools" => Page::Tools,
            _ => return None,
        })
    }
}

fn group_icon(g: Group) -> &'static str {
    match g {
        Group::Performance => icon::LIGHTNING,
        Group::Upscaling => icon::ARROWS_OUT,
        Group::Display => icon::MONITOR,
        Group::NeuralRendering => icon::SPARKLE,
        Group::Controls => icon::GAME_CONTROLLER,
        Group::Picture => icon::CLOUD_SUN,
        Group::Memory => icon::MEMORY,
        Group::Advanced => icon::SLIDERS_HORIZONTAL,
    }
}

fn preset_icon(p: Preset) -> &'static str {
    match p {
        Preset::Morphberry => icon::ROCKET_LAUNCH,
        Preset::Balanced => icon::SCALES,
        Preset::LowEnd => icon::FEATHER,
    }
}

struct Toast {
    text: String,
    color: Color32,
    until: f64,
}

struct App {
    cfg: Config,
    page: Page,
    hw: Hardware,
    build: Arc<Mutex<Option<BuildInfo>>>,
    build_for: Option<PathBuf>,
    job: tools::Job,
    toasts: Vec<Toast>,
    dirty_at: Option<f64>,
    save_error: Option<String>,
    new_profile: String,
    show_env: bool,
    /// The game this launcher started and waits for (when `wait_for_game` is on).
    game: Arc<Mutex<GameRun>>,
    /// Controller input, and Play's focus on the first frame.
    pad: pad::Poller,
    pad_quit: bool,
    pad_play: bool,
    focus_play: bool,
    /// `--screenshot <png>` (not on Windows): save the window after it settles, then exit.
    screenshot: Option<(PathBuf, u32)>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        ui::install(&cc.egui_ctx);
        let hw = system::hardware();
        let loaded = Config::load_from(&Config::path());
        let first_run = loaded.is_none();
        let mut cfg = loaded.unwrap_or_default();
        let mut page = Page::Home;
        let mut args = std::env::args().skip(1);
        let mut preset_arg = None;
        let mut screenshot = None;
        while let Some(a) = args.next() {
            match a.as_str() {
                "--screenshot" if cfg!(not(windows)) => screenshot = args.next().map(|p| (PathBuf::from(p), 0)),
                "--page" => page = args.next().and_then(|p| Page::from_arg(&p)).unwrap_or(page),
                "--preset" => preset_arg = args.next().and_then(|p| Preset::from_key(&p)),
                _ => {}
            }
        }
        let mut dirty_at = None;
        if let Some(p) = preset_arg.or_else(|| first_run.then_some(Preset::Morphberry)) {
            options::apply_preset(&mut cfg.options, p);
            cfg.launcher.profile.clear();
            dirty_at = Some(0.0);
        }
        let check_ids = cfg!(debug_assertions) || screenshot.is_some();
        cc.egui_ctx.options_mut(|o| o.warn_on_id_clash = check_ids);
        App {
            cfg,
            page,
            hw,
            build: Arc::new(Mutex::new(None)),
            build_for: None,
            job: Arc::default(),
            toasts: Vec::new(),
            dirty_at,
            save_error: None,
            new_profile: String::new(),
            show_env: false,
            game: Arc::default(),
            pad: pad::Poller::default(),
            pad_quit: false,
            pad_play: false,
            focus_play: true,
            screenshot,
        }
    }

    fn exe(&self) -> PathBuf {
        system::larp_exe(&self.cfg.launcher.larp_exe)
    }

    fn root(&self) -> PathBuf {
        system::larp_root(&self.exe())
    }

    fn game_exe(&self) -> Option<PathBuf> {
        system::game_dir(&self.cfg.launcher.game_dir, &self.root()).map(|d| d.join(system::GAME_EXE))
    }

    fn base_env(&self) -> Vec<(String, String)> {
        system::base_env(&self.root())
    }

    fn changed(&mut self, now: f64) {
        self.dirty_at = Some(now);
    }

    fn toast(&mut self, now: f64, text: impl Into<String>, color: Color32) {
        self.toasts.push(Toast { text: text.into(), color, until: now + 5.0 });
    }

    fn save_if_due(&mut self, now: f64) {
        if let Some(t) = self.dirty_at
            && now - t > 0.35
        {
            self.save_now();
        }
    }

    fn save_now(&mut self) {
        self.dirty_at = None;
        self.save_error = self.cfg.save_to(&Config::path()).err().map(|e| e.to_string());
    }

    fn refresh_build(&mut self, ctx: &egui::Context) {
        let exe = self.exe();
        if self.build_for.as_ref() == Some(&exe) {
            return;
        }
        self.build_for = Some(exe.clone());
        let slot = self.build.clone();
        let ctx = ctx.clone();
        *slot.lock().unwrap() = None;
        std::thread::spawn(move || {
            let info = system::build_info(&exe);
            *slot.lock().unwrap() = Some(info);
            ctx.request_repaint();
        });
    }

    fn active_label(&self) -> String {
        match options::matching_preset(&self.cfg.options) {
            Some(p) => p.title().to_string(),
            None if !self.cfg.launcher.profile.is_empty()
                && self.cfg.profiles.get(&self.cfg.launcher.profile) == Some(&options::tunables(&self.cfg.options)) =>
            {
                self.cfg.launcher.profile.clone()
            }
            None => "Custom".to_string(),
        }
    }

    fn play(&mut self, ctx: &egui::Context, now: f64) {
        if let Some(pid) = self.running_pid() {
            self.toast(now, format!("The game started from here is still running (pid {pid})."), WARN);
            return;
        }
        self.save_now();
        match play::start(&self.cfg) {
            Ok(started) => {
                for n in started.notes {
                    match n {
                        play::Note::Ok(t) => self.toast(now, t, OK),
                        play::Note::Warn(t) => self.toast(now, t, WARN),
                    }
                }
                let l = &self.cfg.launcher;
                let wait = l.wait_for_game;
                if wait {
                    wait_for_exit(started.launched.game, self.game.clone(), ctx.clone(), l.exit_after_game);
                }
                match l.after_play {
                    AfterPlay::Minimise => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                    // Waiting: stay (minimised) until the game exits.
                    AfterPlay::Close if wait => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                    AfterPlay::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    AfterPlay::Stay => {}
                }
            }
            Err(e) => {
                if e.starts_with("Game folder") {
                    self.page = Page::Group(Group::Advanced);
                }
                self.toast(now, e, ERR);
            }
        }
    }

    fn running_pid(&self) -> Option<u32> {
        self.game.lock().unwrap().pid
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.dirty_at.is_some() {
            self.save_now();
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // A screenshot run keeps painting even when the window is covered or the screen is off.
        if self.screenshot.as_ref().is_some_and(|(_, f)| *f != u32::MAX) {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    /// The controller as keys: D-pad / stick = arrows (egui moves focus), A = Enter (presses
    /// the focused control), B = quit, LB / RB = previous / next page, Start = Play. Only
    /// while the launcher has focus.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let now = raw.time.unwrap_or(0.0);
        if !raw.focused {
            return;
        }
        for act in self.pad.poll(now) {
            let key = match act {
                pad::Action::Up => egui::Key::ArrowUp,
                pad::Action::Down => egui::Key::ArrowDown,
                pad::Action::Left => egui::Key::ArrowLeft,
                pad::Action::Right => egui::Key::ArrowRight,
                pad::Action::A => egui::Key::Enter,
                pad::Action::B => {
                    self.pad_quit = true;
                    continue;
                }
                pad::Action::Start => {
                    self.pad_play = true;
                    continue;
                }
                pad::Action::Lb | pad::Action::Rb => {
                    self.page = step_page(self.page, if act == pad::Action::Rb { 1 } else { -1 });
                    continue;
                }
            };
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        self.refresh_build(&ctx);
        self.save_if_due(now);
        if self.dirty_at.is_some() {
            ctx.request_repaint_after_secs(0.4);
        }

        self.sidebar(ui);
        self.status_bar(ui);
        egui::CentralPanel::no_frame().show(ui, |ui| {
            ui::page_background(ui.painter(), ui.max_rect());
            self.hero(ui, now);
            egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(("page", format!("{:?}", self.page))).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 28, right: 28, top: 4, bottom: 28 }).show(ui, |ui| {
                    ui.set_max_width(ui.available_width());
                    match self.page {
                        Page::Home => self.home(ui, now),
                        Page::Group(g) => self.group_page(ui, g, now),
                        Page::Tools => self.tools_page(ui, now),
                    }
                });
            });
        });
        self.toasts_ui(&ctx, now);
        self.maybe_screenshot(&ctx);
    }
}

impl App {
    #[cfg(not(windows))]
    fn maybe_screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, frames)) = self.screenshot.as_mut() else { return };
        if *frames == u32::MAX {
            return;
        }
        *frames += 1;
        let built = self.build.lock().unwrap().is_some();
        ctx.request_repaint();
        if *frames >= 45 && built {
            *frames = u32::MAX;
            let path = path.clone();
            ctx.request_screenshot(move |img| {
                let file = std::fs::File::create(&path).expect("screenshot file");
                let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width() as u32, img.height() as u32);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut w = enc.write_header().expect("png header");
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                w.write_image_data(&bytes).expect("png data");
                drop(w);
                std::process::exit(0);
            });
        }
    }

    #[cfg(windows)]
    fn maybe_screenshot(&mut self, _ctx: &egui::Context) {}
}

// ----------------------------------------------------------------------------- layout

impl App {
    fn sidebar(&mut self, ui: &mut Ui) {
        egui::Panel::left("nav")
            .exact_size(236.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(ui::SIDEBAR).inner_margin(egui::Margin::symmetric(14, 18)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::hover());
                    ui::brand_mark(ui.painter(), r);
                    ui.vertical(|ui| {
                        ui.add_space(-1.0);
                        ui.label(RichText::new("LarpCity").font(FontId::new(17.0, ui::display())).color(TEXT));
                        ui.label(RichText::new("Morphberry build").size(11.5).color(DIM));
                    });
                });
                ui.add_space(18.0);
                self.nav_item(ui, Page::Home, icon::HOUSE, "Presets", None);
                ui.add_space(10.0);
                ui.label(ui::small("OPTIONS"));
                ui.add_space(2.0);
                for g in Group::ALL {
                    let set = OPTIONS
                        .iter()
                        .filter(|o| o.group == g && !o.machine && self.cfg.options.contains_key(o.id))
                        .count();
                    let short = match g {
                        Group::Performance => "Performance",
                        Group::Upscaling => "Upscaling & FG",
                        Group::Display => "Display & HDR",
                        Group::NeuralRendering => "DLSS 5 NR",
                        Group::Controls => "Controls",
                        Group::Picture => "Picture & world",
                        Group::Memory => "Memory & quality",
                        Group::Advanced => "Advanced",
                    };
                    self.nav_item(ui, Page::Group(g), group_icon(g), short, (set > 0).then_some(set));
                }
                ui.add_space(10.0);
                ui.label(ui::small("SETUP"));
                ui.add_space(2.0);
                self.nav_item(ui, Page::Tools, icon::WRENCH, "Tools", None);

                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let active = self.active_label();
                    egui::Frame::new()
                        .fill(SURFACE)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(12)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(ui::small("ACTIVE SETUP"));
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(icon::STACK).color(ACCENT).size(16.0));
                                ui.label(ui::strong(active));
                            });
                        });
                });
            });
    }

    fn nav_item(&mut self, ui: &mut Ui, page: Page, glyph: &str, label: &str, badge: Option<usize>) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let sel = self.page == page;
        let t = ui.ctx().animate_bool_responsive(resp.id, sel || resp.hovered());
        let p = ui.painter();
        if sel {
            p.rect_filled(rect, 10, ui::lerp_color(ui::SIDEBAR, ACCENT, 0.16));
            let bar = egui::Rect::from_min_size(pos2(rect.left(), rect.top() + 9.0), vec2(3.0, rect.height() - 18.0));
            ui::gradient_rect(p, bar, 1.5, ACCENT, ACCENT_2);
        } else if t > 0.0 {
            p.rect_filled(rect, 10, ui::SURFACE.gamma_multiply(t));
        }
        let fg = if sel { TEXT } else { ui::lerp_color(DIM, TEXT, t) };
        p.text(pos2(rect.left() + 16.0, rect.center().y), egui::Align2::LEFT_CENTER, glyph, FontId::proportional(17.0), if sel { ACCENT } else { fg });
        p.text(pos2(rect.left() + 42.0, rect.center().y), egui::Align2::LEFT_CENTER, label, FontId::new(13.5, if sel { ui::semibold() } else { egui::FontFamily::Proportional }), fg);
        if let Some(n) = badge {
            let c = pos2(rect.right() - 18.0, rect.center().y);
            p.circle_filled(c, 9.0, ui::lerp_color(ui::SIDEBAR, ACCENT, 0.35));
            p.text(c, egui::Align2::CENTER_CENTER, n.to_string(), FontId::new(10.5, ui::semibold()), TEXT);
        }
        if resp.clicked() {
            self.page = page;
        }
    }

    fn hero(&mut self, ui: &mut Ui, now: f64) {
        let h = 220.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        ui::hero_background(&painter, rect, now);

        let build = self.build.lock().unwrap().clone();
        let running = self.game.lock().unwrap().pid;
        let ready = running.is_none() && self.exe().is_file() && self.game_exe().is_some_and(|g| g.is_file());

        // Left: title and chips.
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(pos2(rect.left() + 32.0, rect.top() + 34.0), pos2(rect.right() - 300.0, rect.bottom() - 20.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        let lp = left.painter().clone();
        let x0 = rect.left() + 32.0;
        ui::shadowed_text(&lp, pos2(x0, rect.top() + 30.0), egui::Align2::LEFT_TOP, "LAUNCHER", FontId::new(12.0, ui::semibold()), Color32::from_rgb(0xFF, 0xD6, 0xEC));
        ui::shadowed_text(&lp, pos2(x0, rect.top() + 48.0), egui::Align2::LEFT_TOP, TITLE, FontId::new(34.0, ui::display()), Color32::WHITE);
        ui::shadowed_text(&lp, pos2(x0, rect.top() + 92.0), egui::Align2::LEFT_TOP, SUBTITLE, FontId::new(14.0, egui::FontFamily::Proportional), Color32::from_rgb(0xFF, 0xEA, 0xF4));
        left.add_space(96.0);
        left.horizontal(|ui| {
            let glass = Color32::from_rgba_unmultiplied(0x1E, 0x08, 0x2C, 150);
            ui::chip(ui, &format!("{}  {}", icon::STACK, self.active_label()), TEXT, glass);
            let set = OPTIONS.iter().filter(|o| !o.machine && self.cfg.options.contains_key(o.id)).count();
            ui::chip(ui, &format!("{}  {set} options set", icon::SLIDERS_HORIZONTAL), TEXT, glass);
            match self.game_exe() {
                Some(g) if g.is_file() => ui::chip(ui, &format!("{}  Game found", icon::CHECK_CIRCLE), ui::CYAN, glass),
                _ => ui::chip(ui, &format!("{}  Game folder not set", icon::WARNING), WARN, glass),
            };
        });

        // Right: Play.
        let pr = egui::Rect::from_min_size(pos2(rect.right() - 290.0, rect.top() + 66.0), vec2(240.0, 64.0));
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(pr.expand2(vec2(0.0, 40.0))).layout(Layout::top_down(Align::Center)));
        right.add_space(40.0);
        let resp = ui::play_button(&mut right, vec2(240.0, 64.0), if running.is_some() { "RUNNING" } else { "PLAY" }, ready);
        // Play has the focus on start: Enter or the controller's A plays.
        if std::mem::take(&mut self.focus_play) {
            resp.request_focus();
        }
        let resp = if ready {
            resp.on_hover_text("Start larp.exe with these options")
        } else if let Some(pid) = running {
            resp.on_hover_text(format!("The game is running (pid {pid}); the launcher waits for it to exit"))
        } else {
            resp.on_hover_text("larp.exe or the game folder is missing: see Advanced → Folders")
        };
        right.add_space(8.0);
        let line = match &build {
            None => "reading larp.exe …".to_string(),
            Some(b) if !b.found => "larp.exe not found".to_string(),
            Some(b) => format!("larp.exe · {}", b.sha.clone().unwrap_or_default()),
        };
        let lr = right.available_rect_before_wrap();
        ui::shadowed_text(right.painter(), pos2(lr.center().x, lr.top()), egui::Align2::CENTER_TOP, &line, FontId::new(11.5, ui::semibold()), Color32::from_rgb(0xFF, 0xEA, 0xF4));
        if resp.clicked() || std::mem::take(&mut self.pad_play) {
            self.play(ui.ctx(), now);
        }
        if std::mem::take(&mut self.pad_quit) && running.is_none() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let ended = self.game.lock().unwrap().ended.take();
        if let Some(text) = ended {
            self.toast(now, text, OK);
        }
        ui.ctx().request_repaint_after_secs(1.0 / 30.0);
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("status")
            .exact_size(30.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(ui::SIDEBAR).inner_margin(egui::Margin::symmetric(16, 0)).stroke(Stroke::new(1.0, BORDER)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let build = self.build.lock().unwrap().clone();
                    let (dot, text) = match &build {
                        None => (FAINT, "larp.exe: reading…".to_string()),
                        Some(b) if !b.found => (ERR, "larp.exe not found".to_string()),
                        Some(b) => (
                            OK,
                            format!(
                                "{}  ·  sha256 {}",
                                b.note.clone().unwrap_or_else(|| "larp.exe (no BUILD.txt)".into()),
                                b.sha.clone().unwrap_or_default()
                            ),
                        ),
                    };
                    ui.label(RichText::new("●").color(dot).size(10.0));
                    ui.label(RichText::new(text).size(11.5).color(DIM));
                    ui.add_space(12.0);
                    ui.label(RichText::new(icon::GRAPHICS_CARD).color(FAINT));
                    let gpu = self.hw.gpu.clone().unwrap_or_else(|| "GPU unknown".into());
                    let vram = self.hw.vram.map(|v| format!("{} VRAM", system::gib(v))).unwrap_or_else(|| "VRAM shared".into());
                    let ram = self.hw.ram.map(|v| format!("{} RAM", system::gib(v))).unwrap_or_else(|| "RAM unknown".into());
                    ui.label(RichText::new(format!("{gpu}  ·  {vram}  ·  {ram}")).size(11.5).color(DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        match (&self.save_error, self.dirty_at) {
                            (Some(e), _) => ui.label(RichText::new(format!("{}  not saved: {e}", icon::WARNING)).size(11.5).color(ERR)),
                            (None, Some(_)) => ui.label(RichText::new("saving…").size(11.5).color(FAINT)),
                            (None, None) => ui.label(RichText::new(format!("{}  launcher.toml", icon::FLOPPY_DISK)).size(11.5).color(FAINT)),
                        }
                        .on_hover_text(Config::path().display().to_string());
                    });
                });
            });
    }

    fn toasts_ui(&mut self, ctx: &egui::Context, now: f64) {
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("larp-launcher-toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-20.0, -44.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for t in &self.toasts {
                    egui::Frame::new()
                        .fill(ui::SURFACE_HI)
                        .stroke(Stroke::new(1.0, t.color.gamma_multiply(0.6)))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .shadow(egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(120) })
                        .show(ui, |ui| {
                            ui.set_max_width(420.0);
                            ui.label(RichText::new(&t.text).color(TEXT));
                        });
                    ui.add_space(6.0);
                }
            });
        ctx.request_repaint_after_secs(0.5);
    }
}

// ----------------------------------------------------------------------------- pages

impl App {
    fn home(&mut self, ui: &mut Ui, now: f64) {
        ui::heading(ui, icon::STACK, "Presets", "Pick a starting point. Every option stays editable; any change makes it Custom.");
        let suggested = options::suggest(&self.hw);
        let active = options::matching_preset(&self.cfg.options);
        let mut apply = None;
        ui.columns(2, |cols| {
            for (i, p) in Preset::ALL.into_iter().enumerate() {
                let ui = &mut cols[i % 2];
                if preset_card(ui, p, active == Some(p), suggested == p) {
                    apply = Some(p);
                }
                ui.add_space(12.0);
            }
            self.custom_card(&mut cols[1], active.is_none(), now);
        });
        if let Some(p) = apply {
            options::apply_preset(&mut self.cfg.options, p);
            self.cfg.launcher.profile.clear();
            self.changed(now);
            self.toast(now, format!("{} preset applied", p.title()), ACCENT);
        }

        ui.add_space(14.0);
        ui.columns(2, |cols| {
            self.pc_card(&mut cols[0], suggested);
            self.env_card(&mut cols[1], now);
        });
    }

    fn custom_card(&mut self, ui: &mut Ui, active: bool, now: f64) {
        let frame = if active { ui::card_active() } else { ui::card() };
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(150.0);
            ui.horizontal(|ui| {
                icon_bubble(ui, icon::USER_CIRCLE_GEAR);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Custom & profiles").font(FontId::new(17.0, ui::display())).color(TEXT));
                        if active {
                            ui::chip(ui, "ACTIVE", Color32::WHITE, ACCENT);
                        }
                    });
                    ui.label(ui::dim("Your own mix. Save it as a profile to come back to it."));
                });
            });
            ui.add_space(8.0);
            let mut load = None;
            let mut delete = None;
            for name in self.cfg.profiles.keys() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::BOOKMARK_SIMPLE).color(FAINT));
                    ui.label(RichText::new(name).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button(icon::TRASH).on_hover_text("Delete this profile").clicked() {
                            delete = Some(name.clone());
                        }
                        if ui.small_button("Load").clicked() {
                            load = Some(name.clone());
                        }
                    });
                });
            }
            if self.cfg.profiles.is_empty() {
                ui.label(ui::small("No saved profiles yet."));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_profile).hint_text("Profile name").desired_width(170.0));
                let can = !self.new_profile.trim().is_empty();
                if ui.add_enabled(can, egui::Button::new(format!("{}  Save current", icon::FLOPPY_DISK))).clicked() {
                    let name = self.new_profile.trim().to_string();
                    self.cfg.profiles.insert(name.clone(), options::tunables(&self.cfg.options));
                    self.cfg.launcher.profile = name.clone();
                    self.new_profile.clear();
                    self.changed(now);
                    self.toast(now, format!("Profile \"{name}\" saved"), OK);
                }
            });
            if let Some(name) = load
                && let Some(values) = self.cfg.profiles.get(&name).cloned()
            {
                self.cfg.options.retain(|k, _| options::find(k).is_some_and(|o| o.machine));
                self.cfg.options.extend(values);
                self.cfg.launcher.profile = name.clone();
                self.changed(now);
                self.toast(now, format!("Profile \"{name}\" loaded"), ACCENT);
            }
            if let Some(name) = delete {
                self.cfg.profiles.remove(&name);
                self.changed(now);
            }
        });
    }

    fn pc_card(&self, ui: &mut Ui, suggested: Preset) {
        ui::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(150.0);
            ui.horizontal(|ui| {
                icon_bubble(ui, icon::CPU);
                ui.label(RichText::new("This PC").font(FontId::new(17.0, ui::display())).color(TEXT));
            });
            ui.add_space(6.0);
            let row = |ui: &mut Ui, k: &str, v: String| {
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(70.0, 18.0), egui::Label::new(ui::dim(k)));
                    ui.label(RichText::new(v).color(TEXT));
                });
            };
            row(ui, "GPU", self.hw.gpu.clone().unwrap_or_else(|| "unknown".into()));
            row(ui, "VRAM", self.hw.vram.map(system::gib).unwrap_or_else(|| "shared / unknown".into()));
            row(ui, "RAM", self.hw.ram.map(system::gib).unwrap_or_else(|| "unknown".into()));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::LIGHTBULB).color(OK));
                ui.label(RichText::new(format!("Suggested: {}", suggested.title())).color(OK));
            });
        });
    }

    fn env_card(&mut self, ui: &mut Ui, now: f64) {
        let env = options::env_for(&self.cfg.options, &self.base_env());
        let game = self.game_exe().map(|g| g.to_string_lossy().into_owned()).unwrap_or_else(|| "<game folder>\\game_scarlett_master.exe".into());
        let args = options::args_for(&self.cfg.options, &game);
        ui::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(150.0);
            ui.horizontal(|ui| {
                icon_bubble(ui, icon::TERMINAL_WINDOW);
                ui.label(RichText::new("What Play runs").font(FontId::new(17.0, ui::display())).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button(format!("{}  Copy as PowerShell", icon::COPY)).clicked() {
                        let mut s = String::new();
                        for (k, v) in &env {
                            s.push_str(&format!("$env:{k} = '{}'\n", v.replace('\'', "''")));
                        }
                        let exe = self.exe();
                        s.push_str(&format!("& '{}' {}\n", exe.display(), args.iter().map(|a| format!("'{a}'")).collect::<Vec<_>>().join(" ")));
                        ui.ctx().copy_text(s);
                        self.toast(now, "Copied a PowerShell launch block", ACCENT);
                    }
                    let label = if self.show_env { "Hide" } else { "Show all" };
                    if ui.small_button(label).clicked() {
                        self.show_env = !self.show_env;
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new(format!("larp.exe {}", args.join(" "))).monospace().size(11.5).color(DIM));
            let ours: Vec<_> = env.iter().filter(|(k, _)| options::find(k).is_some_and(|o| !o.machine)).collect();
            ui.label(ui::small(format!("{} variables of ours, {} folders; all other LARP_* are cleared", ours.len(), env.len() - ours.len())));
            let list: Vec<_> = if self.show_env { env.iter().collect() } else { ours.into_iter().take(6).collect() };
            for (k, v) in list {
                ui.label(RichText::new(format!("{k}={v}")).monospace().size(11.5).color(ui::lerp_color(DIM, TEXT, 0.4)));
            }
        });
    }

    fn group_page(&mut self, ui: &mut Ui, g: Group, now: f64) {
        ui::heading(ui, group_icon(g), g.title(), g.blurb());
        let ids: Vec<&'static Opt> = OPTIONS.iter().filter(|o| o.group == g && !(g == Group::Advanced && o.machine)).collect();
        let mut changed = false;
        ui::card().inner_margin(egui::Margin::symmetric(20, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (i, o) in ids.iter().enumerate() {
                if i > 0 {
                    let r = ui.available_rect_before_wrap();
                    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, BORDER));
                }
                changed |= option_row(ui, o, &mut self.cfg.options);
            }
        });
        if g == Group::Advanced {
            ui.add_space(16.0);
            changed |= self.folders_card(ui);
        }
        if changed {
            self.changed(now);
        }
    }

    fn folders_card(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::FOLDER_OPEN).size(18.0).color(ACCENT));
            ui.label(RichText::new("Folders & launch").font(FontId::new(19.0, ui::display())).color(TEXT));
        });
        ui.label(ui::dim("Per machine: kept when you switch presets or profiles."));
        ui.add_space(6.0);
        ui::card().inner_margin(egui::Margin::symmetric(20, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let exe_default = system::larp_exe("");
            changed |= path_row(
                ui,
                "larp.exe",
                "The larp.exe to start. Empty = beside the launcher, or bin\\larp.exe under it.",
                &mut self.cfg.launcher.larp_exe,
                false,
                &exe_default.display().to_string(),
            );
            sep(ui);
            let root = self.root();
            let from_file = system::game_dir("", &root).map(|p| p.display().to_string()).unwrap_or_else(|| "not set (no game-dir.txt)".into());
            changed |= path_row(
                ui,
                "Game folder",
                "The unpacked game folder holding game_scarlett_master.exe. Empty = game-dir.txt in the Larp folder.",
                &mut self.cfg.launcher.game_dir,
                true,
                &from_file,
            );
            for o in OPTIONS.iter().filter(|o| o.machine && o.group == Group::Advanced) {
                sep(ui);
                changed |= option_row(ui, o, &mut self.cfg.options);
            }
            sep(ui);
            ui.add_space(8.0);
            ui.push_id("start-in-exe-folder", |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(ui::strong("Start in larp.exe's folder"));
                        ui.label(ui::dim("On: the working folder is larp.exe's own folder (as our play script does). Off: the Larp folder."));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::switch(ui, &mut self.cfg.launcher.start_in_exe_folder).changed() {
                            changed = true;
                        }
                    });
                });
            });
            let l = &mut self.cfg.launcher;
            for (id, flag, title, what) in [
                ("backup-before-play", &mut l.backup_saves_before_play, "Back up saves before every Play",
                 "Copies <data>\\7952987A\\saves to <Larp folder>\\save-backups\\<date-time> and keeps the last 10. If the copy fails, the game does not start."),
                ("refuse-if-running", &mut l.refuse_if_running, "Refuse if larp is already running",
                 "Play does nothing while a process with larp.exe's name is open."),
                ("wait-for-game", &mut l.wait_for_game, "Wait for the game to exit",
                 "The launcher stays open (minimised) until the game closes, so Steam keeps the session and Steam Input stays on."),
                ("exit-after-game", &mut l.exit_after_game, "Exit when the game exits",
                 "Then the launcher closes too, so Steam ends the session with the game."),
            ] {
                sep(ui);
                ui.add_space(8.0);
                ui.push_id(id, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(ui::strong(title));
                            ui.label(ui::dim(what));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui::switch(ui, flag).changed() {
                                changed = true;
                            }
                        });
                    });
                });
                ui.add_space(8.0);
            }
            sep(ui);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(ui::strong("After Play"));
                    ui.label(ui::dim("What the launcher does once the game has started."));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let all = [AfterPlay::Minimise, AfterPlay::Close, AfterPlay::Stay];
                    let sel = all.iter().position(|a| *a == self.cfg.launcher.after_play);
                    if let Some(i) = ui::segmented(ui, &["Minimise", "Close", "Stay open"], sel) {
                        self.cfg.launcher.after_play = all[i];
                        changed = true;
                    }
                });
            });
            ui.add_space(8.0);
        });
        changed
    }

    fn tools_page(&mut self, ui: &mut Ui, now: f64) {
        ui::heading(ui, icon::WRENCH, "Tools", "One-time setup and housekeeping.");
        let exe = self.exe();
        let root = self.root();
        let data = options::env_for(&self.cfg.options, &self.base_env())
            .into_iter()
            .find(|(k, _)| k == "LARP_DATA_DIR")
            .map(|(_, v)| PathBuf::from(v))
            .unwrap_or_else(|| root.join("data"));
        let job = self.job.lock().unwrap().clone();
        let ctx = ui.ctx().clone();

        ui.columns(3, |cols| {
            tool_card(&mut cols[0], icon::GRAPHICS_CARD, "NVIDIA shader cache", "Sets the driver's shader heap for larp.exe so the game does not stop with 0x887A0005. Asks for administrator rights.", |ui| {
                let mut go = None;
                ui.horizontal(|ui| {
                    if ui.add_enabled(!job.running, accent_button("Set to 2048 MB")).clicked() {
                        go = Some(2048);
                    }
                    if ui.add_enabled(!job.running, egui::Button::new("1024 MB")).on_hover_text("For 8-10 GB cards").clicked() {
                        go = Some(1024);
                    }
                });
                if let Some(mb) = go {
                    tools::nv_profile(self.job.clone(), ctx.clone(), exe.clone(), mb, false);
                }
                if job.wants_admin && !job.running && ui.add(egui::Button::new(format!("{}  Retry as administrator", icon::SHIELD_CHECK))).clicked() {
                    tools::nv_profile(self.job.clone(), ctx.clone(), exe.clone(), if job.title.contains("1024") { 1024 } else { 2048 }, true);
                }
            });
            tool_card(&mut cols[1], icon::ARCHIVE, "Back up saves", "Copies the Larp data folder (saves and settings) to backups\\data-<date-time>. Close the game first.", |ui| {
                if ui.add_enabled(!job.running, accent_button("Back up now")).clicked() {
                    tools::backup_saves(self.job.clone(), ctx.clone(), data.clone(), root.clone());
                }
                ui.label(ui::small(data.display().to_string()));
            });
            tool_card(&mut cols[2], icon::FOLDER_OPEN, "Folders & logs", "play.log and the launcher's own logs live in the logs folder.", |ui| {
                let mut open = None;
                ui.horizontal_wrapped(|ui| {
                    if ui.add(accent_button("Open logs folder")).clicked() {
                        open = Some(root.join("logs"));
                    }
                    if ui.button("Larp folder").clicked() {
                        open = Some(root.clone());
                    }
                    if ui.button("Backups").clicked() {
                        open = Some(root.join("backups"));
                    }
                });
                if let Some(p) = open
                    && let Err(e) = tools::open_folder(&p)
                {
                    self.toasts.push(Toast { text: format!("Could not open {}: {e}", p.display()), color: ERR, until: now + 5.0 });
                }
            });
        });

        if job.running || job.ok.is_some() {
            ui.add_space(14.0);
            ui::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (glyph, color, state) = match (job.running, job.ok) {
                        (true, _) => (icon::HOURGLASS_MEDIUM, WARN, "running"),
                        (false, Some(true)) => (icon::CHECK_CIRCLE, OK, "done"),
                        _ => (icon::X_CIRCLE, ERR, "failed"),
                    };
                    ui.label(RichText::new(glyph).color(color).size(18.0));
                    ui.label(ui::strong(&job.title));
                    ui::chip(ui, state, color, color.gamma_multiply(0.15));
                    if job.running {
                        ui.spinner();
                    }
                });
                if !job.output.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(8).inner_margin(10).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(job.output.trim_end()).monospace().size(12.0).color(TEXT));
                    });
                }
            });
        }
    }
}

// ----------------------------------------------------------------------------- pieces

fn accent_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).font(FontId::new(13.0, ui::semibold()))).fill(ACCENT)
}

fn sep(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, BORDER));
}

fn icon_bubble(ui: &mut Ui, glyph: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 10, ui::lerp_color(SURFACE, ACCENT, 0.18));
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, glyph, FontId::proportional(19.0), ui::lerp_color(ACCENT, Color32::WHITE, 0.25));
}

fn tool_card(ui: &mut Ui, glyph: &str, title: &str, about: &str, body: impl FnOnce(&mut Ui)) {
    ui::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(170.0);
        ui.horizontal(|ui| {
            icon_bubble(ui, glyph);
            ui.label(RichText::new(title).font(FontId::new(16.0, ui::display())).color(TEXT));
        });
        ui.add_space(4.0);
        ui.label(ui::dim(about));
        ui.add_space(8.0);
        body(ui);
    });
}

fn preset_card(ui: &mut Ui, p: Preset, active: bool, suggested: bool) -> bool {
    ui.push_id(("preset", p.key()), |ui| preset_card_inner(ui, p, active, suggested)).inner
}

fn preset_card_inner(ui: &mut Ui, p: Preset, active: bool, suggested: bool) -> bool {
    let frame = if active { ui::card_active() } else { ui::card() };
    let inner = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(150.0);
        ui.horizontal(|ui| {
            icon_bubble(ui, preset_icon(p));
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(p.title()).font(FontId::new(17.0, ui::display())).color(TEXT));
                    if active {
                        ui::chip(ui, "ACTIVE", Color32::WHITE, ACCENT);
                    }
                    if suggested {
                        ui::chip(ui, "SUGGESTED FOR THIS PC", ui::CYAN, ui::CYAN.gamma_multiply(0.14));
                    }
                });
                ui.label(RichText::new(p.tagline()).size(12.0).color(ui::lerp_color(ACCENT, Color32::WHITE, 0.35)));
            });
        });
        ui.add_space(6.0);
        ui.label(ui::dim(p.about()));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for tag in preset_tags(p) {
                ui::chip(ui, &tag, ui::lerp_color(DIM, TEXT, 0.4), ui::CONTROL);
            }
        });
    });
    let resp = ui.interact(inner.response.rect, ui.scope_id().with(("preset", p.key())), egui::Sense::click());
    if resp.hovered() && !active {
        ui.painter().rect_stroke(inner.response.rect, ui::R_CARD, Stroke::new(1.0, ui::lerp_color(BORDER, ACCENT, 0.6)), egui::StrokeKind::Inside);
    }
    if resp.has_focus() {
        ui::focus_ring(ui, inner.response.rect, f32::from(ui::R_CARD));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Apply this preset").clicked()
}

fn preset_tags(p: Preset) -> Vec<String> {
    let v = p.values();
    let mut tags = Vec::new();
    if let Some(r) = v.get("LARP_RESOLUTION") {
        tags.push(match r.as_str() {
            "3840x2160" => "4K".into(),
            "1920x1080" => "1080p".into(),
            other => other.to_string(),
        });
    }
    if let Some(s) = v.get("LARP_UPSCALER_SCALE") {
        tags.push(format!("{} {s}", v.get("LARP_UPSCALER").map(|u| u.to_uppercase()).unwrap_or_else(|| "Upscale".into())));
    }
    match v.get("LARP_FRAME_GENERATION").map(String::as_str) {
        Some("off") | None => tags.push("No FG".into()),
        Some(fg) => tags.push(format!("FG {fg}")),
    }
    if v.contains_key("LARP_HDR") {
        tags.push("HDR".into());
    }
    if v.get("LARP_DLSS_NR").map(String::as_str) == Some("1") {
        tags.push("DLSS 5 NR".into());
    }
    if v.contains_key("LARP_PIPELINE_DROP_GRACE_MS") {
        tags.push("Stutter fixes".into());
    }
    if let Some(c) = v.get("--console") {
        tags.push(if c == "series-s" { "Series S".into() } else { "Series X".into() });
    }
    if let Some(b) = v.get("--stream-budget") {
        tags.push(format!("Stream {b} MB"));
    }
    tags
}

fn tooltip(ui: &mut Ui, o: &Opt) {
    ui.label(RichText::new(o.label).font(FontId::new(14.0, ui::semibold())).color(TEXT));
    ui.label(RichText::new(o.what).color(TEXT));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Cost").color(WARN).font(FontId::new(12.0, ui::semibold())));
        ui.label(RichText::new(o.cost).color(DIM));
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Recommended").color(OK).font(FontId::new(12.0, ui::semibold())));
        ui.label(RichText::new(o.rec).color(DIM));
    });
    ui.add_space(4.0);
    let sets = if o.id.starts_with("--") { format!("larp.exe run … {} <value>", o.id) } else { format!("{}=<value>", o.id) };
    ui.label(RichText::new(sets).monospace().size(11.0).color(FAINT));
    ui.label(RichText::new(format!("Read by {}", o.src)).size(10.5).color(FAINT));
}

/// One option: label, chips, control on the right, description under it.
fn option_row(ui: &mut Ui, o: &Opt, values: &mut Values) -> bool {
    ui.push_id(("opt", o.id), |ui| option_row_inner(ui, o, values)).inner
}

/// How a value reads in the UI.
fn value_label(o: &Opt, v: Option<&str>) -> String {
    match o.kind {
        Kind::Switch { on, .. } => if v == on { "On" } else { "Off" }.to_string(),
        Kind::Choice(list) => list.iter().find(|(_, x)| *x == v).map(|(l, _)| l.to_string()).unwrap_or_else(|| v.unwrap_or("not set").to_string()),
        Kind::Number { unit, unset, .. } => v.map(|v| format!("{v} {unit}").trim().to_string()).unwrap_or_else(|| unset.to_string()),
        Kind::Path { .. } => v.unwrap_or("default").to_string(),
    }
}

fn option_row_inner(ui: &mut Ui, o: &Opt, values: &mut Values) -> bool {
    let mut changed = false;
    let enabled = o.needs.is_none_or(|n| values.contains_key(n));
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let set = values.contains_key(o.id);
        let (dot, _) = ui.allocate_exact_size(vec2(6.0, 6.0), egui::Sense::hover());
        if set {
            ui.painter().circle_filled(dot.center(), 3.0, ACCENT);
        }
        let label = ui.add(egui::Label::new(ui::strong(o.label)).sense(egui::Sense::hover()));
        label.on_hover_ui(|ui| tooltip(ui, o));
        let info = ui.label(RichText::new(icon::INFO).color(FAINT).size(15.0));
        info.on_hover_ui(|ui| tooltip(ui, o));
        if o.preview {
            ui::chip(ui, "SEPARATE BUILD", WARN, WARN.gamma_multiply(0.14));
        }
        if !o.machine {
            let ours = Preset::Morphberry.values().get(o.id).cloned();
            let cur = values.get(o.id).cloned();
            let is_ours = match o.kind {
                Kind::Switch { on, .. } => (cur.as_deref() == on) == (ours.as_deref() == on),
                _ => cur == ours,
            };
            if is_ours {
                ui::chip(ui, &format!("{}  Morphberry default", icon::SUN_HORIZON), ui::ACCENT, ui::ACCENT.gamma_multiply(0.16))
                    .on_hover_text("This is the value of our Morphberry preset (what we play with).");
            } else {
                let label = value_label(o, ours.as_deref());
                let r = ui::chip(ui, &format!("Morphberry: {label}"), FAINT, ui::CONTROL)
                    .interact(egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Click to set our Morphberry value");
                if r.clicked() {
                    set_value(values, o.id, ours.as_deref());
                    changed = true;
                }
            }
        }
        if !enabled && let Some(n) = o.needs.and_then(options::find) {
            ui::chip(ui, &format!("needs {}", n.label), FAINT, ui::CONTROL);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                changed = control(ui, o, values);
            });
        });
    });
    ui.add(egui::Label::new(RichText::new(o.what).size(12.5).color(DIM)).wrap());
    ui.add_space(10.0);
    changed
}

fn set_value(values: &mut Values, id: &str, v: Option<&str>) {
    match v {
        Some(v) => {
            values.insert(id.to_string(), v.to_string());
        }
        None => {
            values.remove(id);
        }
    }
}

fn control(ui: &mut Ui, o: &Opt, values: &mut Values) -> bool {
    let cur = values.get(o.id).cloned();
    match o.kind {
        Kind::Switch { on, off } => {
            let mut is_on = cur.as_deref() == on;
            if ui::switch(ui, &mut is_on).changed() {
                set_value(values, o.id, if is_on { on } else { off });
                return true;
            }
            ui.label(RichText::new(if is_on { "On" } else { "Off" }).size(12.0).color(if is_on { TEXT } else { FAINT }));
            false
        }
        Kind::Choice(list) => {
            let sel = list.iter().position(|(_, v)| v.as_deref() == cur.as_deref());
            let chars: usize = list.iter().map(|(l, _)| l.len()).sum();
            if list.len() <= 4 && chars <= 34 {
                // One allocation, so it sits at the right edge of the right-to-left row.
                let labels: Vec<&str> = list.iter().map(|(l, _)| *l).collect();
                let picked = ui::segmented(ui, &labels, sel);
                if let Some(i) = picked
                    && Some(i) != sel
                {
                    set_value(values, o.id, list[i].1);
                    return true;
                }
                false
            } else {
                let text = sel.map(|i| list[i].0).unwrap_or("(other)");
                let mut picked = None;
                egui::ComboBox::from_id_salt(o.id).selected_text(text).width(210.0).show_ui(ui, |ui| {
                    for (i, (l, _)) in list.iter().enumerate() {
                        if ui.selectable_label(sel == Some(i), *l).clicked() {
                            picked = Some(i);
                        }
                    }
                });
                if let Some(i) = picked
                    && Some(i) != sel
                {
                    set_value(values, o.id, list[i].1);
                    return true;
                }
                false
            }
        }
        Kind::Number { min, max, step, decimals, unit, unset } => {
            let mut changed = false;
            let is_unset = cur.is_none();
            let chip = egui::Button::new(RichText::new(unset).size(12.0).color(if is_unset { Color32::WHITE } else { DIM }))
                .fill(if is_unset { ACCENT } else { ui::CONTROL })
                .corner_radius(99)
                .min_size(vec2(54.0, 24.0));
            if ui.add(chip).on_hover_text("Not set: larp's default").clicked() && !is_unset {
                values.remove(o.id);
                changed = true;
            }
            let mut v = cur.as_deref().and_then(|s| s.parse::<f64>().ok()).unwrap_or(min);
            let shown = if is_unset { "—".to_string() } else { format!("{} {unit}", options::format_number(v, decimals)) };
            ui.add_sized(vec2(78.0, 24.0), egui::Label::new(RichText::new(shown.trim()).font(FontId::new(13.5, ui::semibold())).color(if is_unset { FAINT } else { TEXT })));
            let r = ui.add(egui::Slider::new(&mut v, min..=max).step_by(step).show_value(false));
            if r.changed() {
                values.insert(o.id.to_string(), options::format_number(v, decimals));
                changed = true;
            }
            changed
        }
        Kind::Path { folder } => {
            let mut s = cur.clone().unwrap_or_default();
            let mut changed = false;
            if ui.small_button(icon::X).on_hover_text("Clear (use the default)").clicked() && cur.is_some() {
                values.remove(o.id);
                return true;
            }
            if ui.small_button(format!("{}  Browse", icon::FOLDER_OPEN)).clicked() {
                let picked = if folder { rfd::FileDialog::new().pick_folder() } else { rfd::FileDialog::new().pick_file() };
                if let Some(p) = picked {
                    values.insert(o.id.to_string(), p.display().to_string());
                    return true;
                }
            }
            if ui.add(egui::TextEdit::singleline(&mut s).hint_text("Default").desired_width(280.0)).changed() {
                set_value(values, o.id, (!s.trim().is_empty()).then_some(s.as_str()));
                changed = true;
            }
            changed
        }
    }
}

fn path_row(ui: &mut Ui, label: &str, about: &str, value: &mut String, folder: bool, default: &str) -> bool {
    ui.push_id(("path", label.to_string()), |ui| path_row_inner(ui, label, about, value, folder, default)).inner
}

fn path_row_inner(ui: &mut Ui, label: &str, about: &str, value: &mut String, folder: bool, default: &str) -> bool {
    let mut changed = false;
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.add_space(14.0);
        ui.label(ui::strong(label));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button(icon::X).on_hover_text("Clear (use the default)").clicked() && !value.is_empty() {
                value.clear();
                changed = true;
            }
            if ui.small_button(format!("{}  Browse", icon::FOLDER_OPEN)).clicked() {
                let picked = if folder {
                    rfd::FileDialog::new().pick_folder()
                } else {
                    rfd::FileDialog::new().add_filter("larp.exe", &["exe"]).pick_file()
                };
                if let Some(p) = picked {
                    *value = p.display().to_string();
                    changed = true;
                }
            }
            if ui.add(egui::TextEdit::singleline(value).hint_text(default).desired_width(280.0)).changed() {
                changed = true;
            }
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.add(egui::Label::new(RichText::new(about).size(12.5).color(DIM)).wrap());
    });
    ui.add_space(10.0);
    changed
}

/// The game started from this launcher, while it runs; then how it ended.
#[derive(Default)]
struct GameRun {
    pid: Option<u32>,
    ended: Option<String>,
}

/// Holds the launcher open until the game exits (Steam keeps the session and the Steam
/// Input config), then exits too (`exit_after_game`) or restores the window.
fn wait_for_exit(game: tools::Game, run: Arc<Mutex<GameRun>>, ctx: egui::Context, exit_after: bool) {
    run.lock().unwrap().pid = Some(game.id());
    std::thread::spawn(move || {
        let status = game.wait();
        {
            let mut g = run.lock().unwrap();
            g.pid = None;
            g.ended = Some(match &status {
                Ok(code) => format!("The game exited (code {code})."),
                Err(e) => format!("Lost track of the game: {e}"),
            });
        }
        ctx.send_viewport_cmd(if exit_after { egui::ViewportCommand::Close } else { egui::ViewportCommand::Minimized(false) });
        ctx.request_repaint();
        // A minimised eframe window may not run a frame, so tell the window directly too.
        system::wake_own_window(exit_after);
        if exit_after {
            // Settings were saved at Play; if the window still has not closed, go anyway.
            std::thread::sleep(std::time::Duration::from_secs(5));
            std::process::exit(status.unwrap_or(1));
        }
    });
}

/// `--print-launch <launcher.toml>` (Mac / Linux only): print what Play would start, for
/// diffing a config against a script. Starts nothing.
fn print_launch(toml: &str) -> ! {
    let Some(cfg) = Config::load_from(std::path::Path::new(toml)) else {
        eprintln!("cannot read {toml}");
        std::process::exit(2);
    };
    let plan = play::LaunchPlan::of(&cfg);
    println!("EXE\t{}", plan.exe.display());
    println!("WORKDIR\t{}", plan.work_dir.display());
    println!("LOGS\t{}", plan.logs.display());
    println!("DATA\t{}", plan.data_dir().display());
    println!("SAVES\t{}", tools::saves_dir(&plan.data_dir()).display());
    println!("BACKUPS\t{}", tools::backups_dir(&plan.root).display());
    for a in &plan.args {
        println!("ARG\t{a}");
    }
    for (k, v) in &plan.env {
        println!("ENV\t{k}\t{v}");
    }
    std::process::exit(0);
}

/// The settings `--play` uses: launcher.toml, or Morphberry on a first start.
fn saved_config() -> Config {
    Config::load_from(&Config::path()).unwrap_or_else(|| {
        let mut cfg = Config::default();
        options::apply_preset(&mut cfg.options, Preset::Morphberry);
        cfg
    })
}

/// `--play`: no window. The same checks and backup as the Play button, then wait for the
/// game and exit with its code (Steam sees one session from start to exit).
fn play_now() -> ! {
    match play::start(&saved_config()) {
        Ok(started) => std::process::exit(started.launched.game.wait().unwrap_or(1)),
        Err(e) => {
            system::message_box(TITLE, &e);
            std::process::exit(1);
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if cfg!(not(windows)) && args.len() == 3 && args[1] == "--print-launch" {
        print_launch(&args[2]);
    }
    if args.iter().skip(1).any(|a| a == "--play") {
        play_now();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([1040.0, 680.0])
            .with_icon(ui::window_icon()),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(TITLE, options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

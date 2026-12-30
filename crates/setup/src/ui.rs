//! Oberfläche im Stil des App-Icons: dunkles Fenster, Limettengrün, schräge Kanten.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Key, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};
use i18n::Language;

use crate::files::{self, Error};
use crate::payload::Payload;
use crate::user::{Env, Options, APP};
use crate::win;

const SIZE: Vec2 = vec2(700.0, 480.0);
const BG: Color32 = Color32::from_rgb(0x19, 0x1b, 0x16);
const CARD: Color32 = Color32::from_rgb(0x23, 0x26, 0x1f);
const CARD_HOVER: Color32 = Color32::from_rgb(0x2a, 0x2e, 0x24);
const FIELD: Color32 = Color32::from_rgb(0x11, 0x13, 0x0f);
const LINE: Color32 = Color32::from_rgb(0x44, 0x4a, 0x39);
const FOOT: Color32 = Color32::from_rgb(0x20, 0x23, 0x1c);
const TILE: Color32 = Color32::from_rgb(0x3e, 0x4f, 0x0d);
const LIME: Color32 = Color32::from_rgb(0xb3, 0xe0, 0x2d);
const LIME_HOVER: Color32 = Color32::from_rgb(0xc4, 0xee, 0x48);
const ON_LIME: Color32 = Color32::from_rgb(0x20, 0x2a, 0x05);
const TEXT: Color32 = Color32::from_rgb(0xec, 0xee, 0xe6);
const WEAK: Color32 = Color32::from_rgb(0xb4, 0xb9, 0xa8);
const ERROR: Color32 = Color32::from_rgb(0xff, 0x9a, 0x86);
const BAR: f32 = 36.0;
const FOOTER: f32 = 60.0;
const SIDE: f32 = 206.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Welcome,
    Location,
    Options,
    Blender,
    Install,
    Done,
    // Deinstaller
    Remove,
    Removing,
    Removed,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Welcome => t!("Welcome##setup"),
            Page::Location => t!("Location##setup"),
            Page::Options => t!("Options"),
            Page::Blender => t!("Blender"),
            Page::Install => t!("Installation##setup"),
            Page::Done | Page::Removed => t!("Done"),
            Page::Remove => t!("Selection##setup"),
            Page::Removing => t!("Removal##setup"),
        }
    }
}

type Outcome = Result<Vec<String>, Error>;

struct Setup {
    env: Env,
    options: Options,
    dir: String,
    payload: Option<Arc<Payload>>,
    page: Page,
    job: Option<Receiver<Outcome>>,
    error: Option<String>,
    notes: Vec<String>,
    launch: bool,
    addons: bool,
    user_files: bool,
    has_addons: bool,
    shots: Option<Shots>,
}

struct Shots {
    dir: PathBuf,
    left: Vec<(Language, Page)>,
    wait: u8,
    requested: bool,
}

pub fn install(env: Env, options: Options, payload: Payload) -> Result<(), String> {
    let mut s = Setup::new(env, options, Page::Welcome);
    s.payload = Some(Arc::new(payload));
    s.run()
}

pub fn uninstall(env: Env, dir: PathBuf) -> Result<(), String> {
    let mut options = Options::new(&env);
    options.dir = dir;
    Setup::new(env, options, Page::Remove).run()
}

/// Bilder aller Seiten in beiden Sprachen, ohne etwas zu installieren.
pub fn shots(env: Env, dir: &Path, payload: Option<Payload>) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let options = Options::new(&env);
    let mut s = Setup::new(env, options, Page::Welcome);
    s.payload = payload.map(Arc::new);
    s.has_addons = true;
    s.addons = true;
    let pages = [Page::Welcome, Page::Location, Page::Options, Page::Blender, Page::Install, Page::Done, Page::Remove, Page::Removing, Page::Removed];
    let left = [Language::English, Language::German].into_iter().flat_map(|l| pages.iter().rev().map(move |p| (l, *p))).collect();
    s.shots = Some(Shots { dir: dir.to_path_buf(), left, wait: 0, requested: false });
    s.run()
}

impl Setup {
    fn new(env: Env, options: Options, page: Page) -> Setup {
        let has_addons = !env.installed_addons().is_empty();
        Setup {
            dir: options.dir.display().to_string(),
            env,
            options,
            payload: None,
            page,
            job: None,
            error: None,
            notes: Vec::new(),
            launch: true,
            addons: has_addons,
            user_files: false,
            has_addons,
            shots: None,
        }
    }

    fn run(self) -> Result<(), String> {
        let mut viewport = egui::ViewportBuilder::default().with_title(t!("{APP} Setup")).with_inner_size(SIZE).with_resizable(false).with_decorations(false).with_icon(egui::IconData::default());
        if self.shots.is_some() {
            viewport = viewport.with_active(false).with_taskbar(false).with_position([-20000.0, -20000.0]);
        }
        let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Wgpu, centered: self.shots.is_none(), ..Default::default() };
        let start = move |cc: &eframe::CreationContext<'_>| -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> {
            style(&cc.egui_ctx);
            win::round_corners(cc);
            win::set_class_icon(cc);
            Ok(Box::new(self))
        };
        eframe::run_native(APP, options, Box::new(start)).map_err(|e| e.to_string())
    }

    fn uninstaller(&self) -> bool {
        matches!(self.page, Page::Remove | Page::Removing | Page::Removed)
    }

    fn steps(&self) -> Vec<Page> {
        if self.uninstaller() {
            return vec![Page::Remove, Page::Removing, Page::Removed];
        }
        let mut s = vec![Page::Welcome, Page::Location, Page::Options, Page::Blender, Page::Install, Page::Done];
        if self.options.blenders.is_empty() {
            s.retain(|p| *p != Page::Blender);
        }
        s
    }

    fn turn(&mut self, by: isize) {
        let steps = self.steps();
        let i = steps.iter().position(|p| *p == self.page).unwrap_or(0) as isize;
        self.page = steps[(i + by).clamp(0, steps.len() as isize - 1) as usize];
        self.error = None;
    }

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let (env, options, payload, ctx) = (self.env.clone(), self.options.clone(), self.payload.clone(), ctx.clone());
        let (addons, user_files) = (self.addons, self.user_files);
        self.error = None;
        self.job = Some(rx);
        std::thread::spawn(move || {
            let result = match payload {
                Some(p) => crate::install(&env, &options, &p),
                None => crate::uninstall(&env, &options.dir, addons, user_files),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.job else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return ctx.request_repaint_after(Duration::from_millis(60)),
            Err(_) => Err(std::io::Error::other(t!("Unexpected error ({})", "panic")).into()),
        };
        self.job = None;
        match result {
            Ok(notes) => {
                self.notes = notes;
                self.turn(1);
            }
            Err(e) => self.error = Some(message(&e)),
        }
    }

    /// Prüft den Ordner der Seite „Speicherort“.
    fn check_dir(&mut self) -> bool {
        let text = self.dir.trim().trim_end_matches(['\\', '/']);
        let dir = PathBuf::from(text);
        let invalid = text.chars().skip(2).any(|c| "<>:\"|?*".contains(c));
        if !dir.is_absolute() || invalid || dir.parent().is_none() {
            self.error = Some(t!("Please enter a full path such as C:\\Program Files\\Better GE.").into());
            return false;
        }
        // Nicht zwischen fremde Dateien installieren.
        let foreign = std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) && !dir.join(files::LIST).exists() && !dir.join(files::EXE).exists();
        self.options.dir = if foreign && dir.file_name().is_none_or(|n| n != APP) { dir.join(APP) } else { dir };
        self.dir = self.options.dir.display().to_string();
        true
    }

    fn primary(&mut self, ctx: &egui::Context) {
        match self.page {
            Page::Location => {
                if self.check_dir() {
                    self.turn(1);
                }
            }
            Page::Install | Page::Removing => self.start(ctx),
            Page::Done => {
                if self.launch {
                    let _ = std::process::Command::new(self.options.dir.join(files::EXE)).current_dir(&self.options.dir).spawn();
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Page::Removed => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {
                self.turn(1);
                if matches!(self.page, Page::Install | Page::Removing) {
                    self.start(ctx);
                }
            }
        }
    }

    // -------------------------------------------------------------- Rahmen

    fn title_bar(&mut self, ui: &mut Ui, rect: Rect) {
        let drag = ui.interact(rect, ui.id().with("title"), Sense::click_and_drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        ui.painter().text(rect.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, t!("{APP} Setup"), FontId::proportional(12.5), WEAK);
        let button = |ui: &mut Ui, i: f32, name: &str| {
            let r = Rect::from_min_size(rect.right_top() - vec2(44.0 * (i + 1.0), 0.0), vec2(44.0, BAR));
            let resp = ui.interact(r, ui.id().with(name), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r, 0.0, CARD_HOVER);
            }
            (r.center(), resp)
        };
        let stroke = Stroke::new(1.3, WEAK);
        let (c, minimize) = button(ui, 1.0, t!("Minimize"));
        ui.painter().line_segment([c - vec2(5.0, 0.0), c + vec2(5.0, 0.0)], stroke);
        if minimize.clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if self.busy() {
            return;
        }
        let (c, close) = button(ui, 0.0, t!("Close"));
        ui.painter().line_segment([c - vec2(4.5, 4.5), c + vec2(4.5, 4.5)], stroke);
        ui.painter().line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], stroke);
        if close.clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn side(&self, ui: &Ui, rect: Rect) {
        let p = ui.painter().with_clip_rect(rect);
        // Fläche des Icons: oben rechts rund, nach links unten geneigt
        let (top, bottom, right, radius, slant) = (rect.top(), rect.bottom(), rect.right() - 2.0, 62.0, 0.125);
        let shear = |q: Pos2| pos2(q.x - (q.y - top) * slant, q.y);
        let mut points = vec![pos2(rect.left() - 90.0, top)];
        points.extend((0..=24).map(|i| {
            let a = std::f32::consts::FRAC_PI_2 * i as f32 / 24.0;
            shear(pos2(right - radius + radius * a.sin(), top + radius - radius * a.cos()))
        }));
        points.extend([shear(pos2(right, bottom)), pos2(rect.left() - 90.0, bottom)]);
        p.add(Shape::convex_polygon(points, TILE, Stroke::NONE));
        logo(&p, Rect::from_min_size(rect.min + vec2(24.0, 22.0), Vec2::splat(92.0)));

        let steps = self.steps();
        let now = steps.iter().position(|s| *s == self.page).unwrap_or(0);
        for (i, s) in steps.iter().enumerate() {
            let y = rect.top() + 146.0 + i as f32 * 29.0;
            let c = pos2(rect.left() + 31.0, y);
            let mark = [vec2(-3.5, -5.0), vec2(5.5, -5.0), vec2(3.5, 5.0), vec2(-5.5, 5.0)].map(|v| c + v).to_vec();
            let (fill, line, text) = match i.cmp(&now) {
                std::cmp::Ordering::Less => (LIME, LIME, Color32::from_rgb(0xd5, 0xde, 0xbb)),
                std::cmp::Ordering::Equal => (LIME, LIME, Color32::WHITE),
                std::cmp::Ordering::Greater => (Color32::TRANSPARENT, Color32::from_rgb(0x9a, 0xab, 0x66), Color32::from_rgb(0xc0, 0xcb, 0x9f)),
            };
            p.add(Shape::convex_polygon(mark, fill, Stroke::new(1.4, line)));
            p.text(pos2(c.x + 16.0, y), Align2::LEFT_CENTER, s.title(), if i == now { bold(13.5) } else { FontId::proportional(13.5) }, text);
        }
    }

    fn footer(&mut self, ui: &mut Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 0.0, FOOT);
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, Color32::from_rgb(0x30, 0x34, 0x2a)));
        if self.busy() || (self.shots.is_some() && matches!(self.page, Page::Install | Page::Removing)) {
            return;
        }
        let ctx = ui.ctx().clone();
        let next = match self.page {
            Page::Blender => t!("Install##setup"),
            Page::Options if self.options.blenders.is_empty() => t!("Install##setup"),
            Page::Done => t!("Finish##setup"),
            Page::Removed => t!("Close"),
            Page::Remove => t!("Uninstall"),
            Page::Install | Page::Removing => t!("Try again"),
            _ => t!("Next##setup"),
        };
        let back = match self.page {
            Page::Welcome | Page::Remove | Page::Removing => Some(t!("Cancel")),
            Page::Done | Page::Removed => None,
            _ => Some(t!("Back")),
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(20.0, 13.0))).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let enter = ctx.input(|i| i.key_pressed(Key::Enter)) && ctx.memory(|m| m.focused().is_none());
            if button(ui, next, true).clicked() || enter {
                self.primary(&ctx);
            }
            if back.is_some_and(|b| button(ui, b, false).clicked()) {
                match self.page {
                    Page::Welcome | Page::Remove | Page::Removing => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    // nach einem Fehler zum Speicherort, dort liegt meist die Lösung
                    Page::Install => {
                        self.page = Page::Location;
                        self.error = None;
                    }
                    _ => self.turn(-1),
                }
            }
        });
    }

    // -------------------------------------------------------------- Seiten

    fn content(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        match self.page {
            Page::Welcome => {
                heading(ui, t!("Welcome to {APP}"), t!("The editor for your Farming Simulator maps, vehicles and buildings."));
                ui.label(t!("Language"));
                ui.horizontal(|ui| {
                    for l in [Language::German, Language::English] {
                        if button(ui, l.name(), self.options.language == l).clicked() {
                            self.options.language = l;
                            i18n::set_language(l);
                        }
                    }
                });
            }
            Page::Location => {
                heading(ui, t!("Where should it be installed?"), t!("For the default folder, Windows asks once for administrator rights."));
                let label = ui.label(t!("Program folder"));
                ui.horizontal(|ui| {
                    let width = ui.available_width() - 118.0;
                    let edit = egui::TextEdit::singleline(&mut self.dir).desired_width(width).margin(vec2(10.0, 8.0)).background_color(FIELD);
                    if ui.add(edit).labelled_by(label.id).changed() {
                        self.error = None;
                    }
                    if button(ui, t!("Change…##setup"), false).clicked() {
                        let start = Path::new(&self.dir).ancestors().find(|a| a.is_dir()).unwrap_or(Path::new("C:\\")).to_path_buf();
                        if let Some(d) = rfd::FileDialog::new().set_directory(start).pick_folder() {
                            self.dir = if d.join(files::LIST).exists() || d.file_name().is_some_and(|n| n == APP) { d } else { d.join(APP) }.display().to_string();
                            self.error = None;
                        }
                    }
                });
                if let Some(p) = &self.payload {
                    small(ui, t!("Required space: {} MB", p.unpacked.div_ceil(1_000_000)));
                }
                ui.add_space(6.0);
                small(ui, t!("Your scripts, icons and assets are stored separately in {}", self.env.user_dir().display()));
                self.error_text(ui);
            }
            Page::Options => {
                heading(ui, t!("Options"), t!("You can change both later."));
                check(ui, &mut self.options.desktop, t!("Desktop shortcut"), "");
                check(ui, &mut self.options.i3d, t!("Open i3d files with {APP}"), t!("If another program is set in Windows, you confirm the change at the end."));
            }
            Page::Blender => {
                heading(ui, t!("Blender add-on"), t!("Which versions should get the add-on?"));
                let several = self.options.blenders.len() > 4;
                egui::ScrollArea::vertical().max_height(208.0).show(ui, |ui| {
                    if several {
                        ui.set_max_width(ui.available_width() - 12.0);
                    }
                    for (b, on) in &mut self.options.blenders {
                        check(ui, on, &b.name(), "");
                    }
                });
                small(ui, t!("The add-on is also in the program folder as a ZIP file, so you can install it later."));
            }
            Page::Install => {
                if self.error.is_some() {
                    heading(ui, t!("Installation failed"), t!("You can try again or choose another folder."));
                    return self.error_text(ui);
                }
                let total = self.payload.as_ref().map_or(0, |p| p.unpacked);
                let part = match total {
                    _ if self.shots.is_some() => 0.62,
                    0 => 0.0,
                    t => files::unpacked(&self.options.dir) as f32 / t as f32,
                };
                // Nach dem Entpacken ist der Zwischenordner wieder weg: Der Balken geht nie zurück.
                let id = ui.id().with("progress");
                let done = ui.data_mut(|d| {
                    let v = d.get_temp_mut_or(id, 0.0f32);
                    *v = v.max(part.min(1.0));
                    *v
                });
                let text = if done >= 0.99 { t!("Setting up shortcuts and add-ons.") } else { t!("Copying files.") };
                heading(ui, t!("Installing…##setup"), text);
                progress(ui, done * 0.92);
            }
            Page::Done => {
                heading(ui, t!("{APP} is ready"), t!("The installation is complete."));
                check(ui, &mut self.launch, t!("Start {APP} now"), "");
                if self.options.i3d && self.env.needs_confirmation() {
                    small(ui, t!("Another program is set for i3d files in Windows. Confirm {APP} there:"));
                    if button(ui, t!("Open Windows settings"), false).clicked() {
                        win::open("ms-settings:defaultapps?registeredAppUser=Better%20GE");
                    }
                }
                self.notes(ui);
            }
            Page::Remove => {
                heading(ui, t!("Uninstall {APP}"), self.options.dir.display().to_string());
                if self.has_addons {
                    check(ui, &mut self.addons, t!("Remove the Blender add-on"), "");
                }
                let dir = self.env.user_dir().display().to_string();
                check(ui, &mut self.user_files, t!("Also delete my own files"), t!("Settings, scripts, icons and assets in {dir}. This cannot be undone."));
            }
            Page::Removing => {
                if self.error.is_some() {
                    heading(ui, t!("Uninstalling failed"), t!("You can try again."));
                    return self.error_text(ui);
                }
                heading(ui, t!("Uninstalling…"), t!("Removing files."));
                progress(ui, 0.5);
            }
            Page::Removed => {
                let kept = if self.user_files { t!("Your own files were deleted as well.") } else { t!("Your own files are still there.") };
                heading(ui, t!("{APP} was uninstalled"), kept);
                self.notes(ui);
            }
        }
    }

    fn error_text(&self, ui: &mut Ui) {
        if let Some(e) = &self.error {
            ui.add_space(4.0);
            ui.colored_label(ERROR, e);
        }
    }

    fn notes(&self, ui: &mut Ui) {
        egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
            for n in &self.notes {
                small(ui, n);
            }
        });
    }

    // -------------------------------------------------------------- Bilder

    fn shoot(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shots else { return };
        ctx.request_repaint();
        let image = ctx.input(|i| i.raw.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some(image) = image {
            if let Some((l, p)) = s.left.pop() {
                let file = s.dir.join(format!("{}-{}-{p:?}.png", l.code(), p as u8 + 1));
                if let Err(e) = save_png(&file, &image) {
                    eprintln!("{}: {e}", file.display());
                }
            }
            (s.wait, s.requested) = (0, false);
        }
        let Some(&(language, page)) = s.left.last() else { return ctx.send_viewport_cmd(egui::ViewportCommand::Close) };
        s.wait = s.wait.saturating_add(1);
        if s.wait > 6 && !s.requested {
            s.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        i18n::set_language(language);
        self.options.language = language;
        self.page = page;
    }
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl Setup {
    fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.shoot(&ctx);
        self.poll(&ctx);
        if self.busy() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let full = ctx.content_rect();
        ui.painter().rect_filled(full, 0.0, BG);
        let bar = Rect::from_min_size(full.min, vec2(full.width(), BAR));
        let foot = Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER), full.max);
        let middle = Rect::from_min_max(bar.left_bottom(), foot.right_top());
        self.side(ui, Rect::from_min_size(middle.min, vec2(SIDE, middle.height())));
        self.title_bar(ui, bar);
        let page = Rect::from_min_max(middle.min + vec2(SIDE + 22.0, 22.0), middle.max - vec2(30.0, 6.0));
        ui.scope_builder(egui::UiBuilder::new().id_salt(self.page as u8).max_rect(page), |ui| self.content(ui));
        self.footer(ui, foot);
        ui.painter().rect_stroke(full, 8.0, Stroke::new(1.0, Color32::from_rgb(0x34, 0x38, 0x2c)), StrokeKind::Inside);
    }
}

fn message(e: &Error) -> String {
    const CANCELLED: i32 = 1223;
    match e {
        Error::Running => t!("{APP} is still running. Please close it and try again.").to_string(),
        Error::Io(e) if e.raw_os_error() == Some(CANCELLED) => t!("Without administrator rights, this folder cannot be changed.").into(),
        Error::Io(e) => e.to_string(),
    }
}

// ------------------------------------------------------------------ Bausteine

fn bold(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("bold".into()))
}

/// Schrift von Windows; fehlt sie, bleibt die von egui.
fn style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    let mut fallback = fonts.families[&egui::FontFamily::Proportional].clone();
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-bold", "segoeuib.ttf")] {
        if let Ok(bytes) = std::fs::read(windows.join(file)) {
            fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
            fallback.insert(0, name.into());
            if name == "segoe" {
                fonts.families.insert(egui::FontFamily::Proportional, fallback.clone());
            }
        }
    }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), fallback);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        for size in [egui::TextStyle::Body, egui::TextStyle::Button] {
            s.text_styles.insert(size, FontId::proportional(14.0));
        }
        let v = &mut s.visuals;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = TILE;
        v.selection.stroke = Stroke::new(1.0, LIME);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            w.bg_stroke = Stroke::new(1.0, LINE);
            w.corner_radius = CornerRadius::same(6);
        }
        s.interaction.selectable_labels = false;
    });
}

fn heading(ui: &mut Ui, title: impl Into<String>, text: impl Into<String>) {
    ui.label(egui::RichText::new(title).font(bold(23.0)).color(Color32::WHITE));
    ui.label(egui::RichText::new(text).color(WEAK));
    ui.add_space(12.0);
}

fn small(ui: &mut Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text).size(12.5).color(WEAK));
}

fn button(ui: &mut Ui, text: &str, primary: bool) -> egui::Response {
    let font = if primary { bold(14.0) } else { FontId::proportional(14.0) };
    let color = if primary { ON_LIME } else { TEXT };
    let galley = ui.painter().layout_no_wrap(text.into(), font, color);
    let (rect, r) = ui.allocate_exact_size(vec2((galley.size().x + 32.0).max(108.0), 34.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let fill = match (primary, r.hovered()) {
        (true, false) => LIME,
        (true, true) => LIME_HOVER,
        (false, false) => Color32::from_rgb(0x2c, 0x30, 0x26),
        (false, true) => Color32::from_rgb(0x39, 0x3e, 0x31),
    };
    ui.painter().rect(rect, 6.0, fill, if primary { Stroke::NONE } else { Stroke::new(1.0, LINE) }, StrokeKind::Inside);
    focus(ui, rect, &r);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn focus(ui: &Ui, rect: Rect, r: &egui::Response) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(3.0), 8.0, Stroke::new(1.5, LIME), StrokeKind::Inside);
    }
}

/// Karte mit Haken, Überschrift und kleiner Erklärung.
fn check(ui: &mut Ui, on: &mut bool, title: impl AsRef<str>, hint: impl AsRef<str>) {
    let (title, hint) = (title.as_ref(), hint.as_ref());
    let width = ui.available_width();
    let text = width - 58.0;
    let title_galley = ui.painter().layout(title.into(), FontId::proportional(14.0), TEXT, text);
    let hint_galley = (!hint.is_empty()).then(|| ui.painter().layout(hint.into(), FontId::proportional(12.5), WEAK, text));
    let height = 24.0 + title_galley.size().y + hint_galley.as_ref().map_or(0.0, |g| g.size().y + 2.0);
    let (rect, r) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if r.clicked() {
        *on = !*on;
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, title));
    let p = ui.painter();
    p.rect(rect, 8.0, if r.hovered() { CARD_HOVER } else { CARD }, Stroke::new(1.0, if *on { Color32::from_rgb(0x6d, 0x87, 0x22) } else { Color32::from_rgb(0x34, 0x38, 0x2c) }), StrokeKind::Inside);
    focus(ui, rect, &r);
    let mark = Rect::from_center_size(pos2(rect.left() + 23.0, rect.top() + 12.0 + title_galley.size().y / 2.0), Vec2::splat(18.0));
    p.rect(mark, 4.0, if *on { LIME } else { FIELD }, Stroke::new(1.0, if *on { LIME } else { Color32::from_rgb(0x6b, 0x72, 0x5c) }), StrokeKind::Inside);
    if *on {
        let c = mark.center();
        p.add(Shape::line(vec![c + vec2(-4.5, 0.2), c + vec2(-1.3, 3.6), c + vec2(4.8, -3.6)], Stroke::new(2.2, ON_LIME)));
    }
    let at = pos2(rect.left() + 44.0, rect.top() + 12.0);
    let below = at + vec2(0.0, title_galley.size().y + 2.0);
    p.galley(at, title_galley, TEXT);
    if let Some(g) = hint_galley {
        p.galley(below, g, WEAK);
    }
}

fn progress(ui: &mut Ui, part: f32) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, t!("Progress")));
    let shape = |w: f32, color| {
        let (l, x, s) = (rect.left(), rect.left() + w, 2.5);
        Shape::convex_polygon(vec![pos2(l + s, rect.top()), pos2(x + s, rect.top()), pos2(x - s, rect.bottom()), pos2(l - s, rect.bottom())], color, Stroke::NONE)
    };
    ui.painter().add(shape(rect.width(), Color32::from_rgb(0x2c, 0x30, 0x26)));
    let part = ui.ctx().animate_value_with_time(r.id, part, 0.25);
    if part > 0.01 {
        ui.painter().add(shape(rect.width() * part, LIME));
    }
}

/// Das App-Icon (`crates/app/assets/icon/betterGE.svg`) mit dunkler Kachel, damit es auf der grünen Fläche steht.
fn logo(p: &egui::Painter, rect: Rect) {
    let k = rect.width() / 256.0;
    let at = |x: f32, y: f32| rect.min + vec2(x - 0.17 * y + 45.0, y) * k;
    let bezier = |out: &mut Vec<Pos2>, a: (f32, f32), c: (f32, f32), b: (f32, f32)| {
        for i in 0..=16 {
            let t = i as f32 / 16.0;
            let f = |a: f32, c: f32, b: f32| (1.0 - t) * (1.0 - t) * a + 2.0 * t * (1.0 - t) * c + t * t * b;
            out.push(at(f(a.0, c.0, b.0), f(a.1, c.1, b.1)));
        }
    };
    let mut tile = Vec::new();
    bezier(&mut tile, (0.0, 88.0), (0.0, 18.0), (70.0, 18.0));
    bezier(&mut tile, (194.0, 18.0), (208.0, 18.0), (208.0, 32.0));
    bezier(&mut tile, (208.0, 168.0), (208.0, 238.0), (138.0, 238.0));
    bezier(&mut tile, (14.0, 238.0), (0.0, 238.0), (0.0, 224.0));
    p.add(Shape::convex_polygon(tile, BG, Stroke::NONE));
    let mut g = vec![at(88.0, 95.5)];
    bezier(&mut g, (88.0, 87.0), (88.0, 71.0), (72.0, 71.0));
    bezier(&mut g, (54.0, 71.0), (38.0, 71.0), (38.0, 87.0));
    bezier(&mut g, (38.0, 169.0), (38.0, 185.0), (54.0, 185.0));
    bezier(&mut g, (72.0, 185.0), (88.0, 185.0), (88.0, 169.0));
    bezier(&mut g, (88.0, 151.0), (88.0, 135.0), (72.0, 135.0));
    g.push(at(61.5, 135.0));
    let stroke = Stroke::new(25.0 * k, LIME);
    p.add(Shape::line(g, stroke));
    // E aus Flächen, damit die Ecken scharf bleiben
    let bar = |x0: f32, y0: f32, x1: f32, y1: f32| {
        p.add(Shape::convex_polygon(vec![at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)], LIME, Stroke::NONE));
    };
    bar(118.5, 58.5, 143.5, 197.5);
    bar(118.5, 58.5, 184.0, 83.5);
    bar(118.5, 115.5, 179.0, 140.5);
    bar(118.5, 172.5, 184.0, 197.5);
}

fn save_png(path: &Path, image: &egui::ColorImage) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), image.size[0] as u32, image.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
    enc.write_header().and_then(|mut w| w.write_image_data(&bytes)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::tests::write_setup;

    /// Einen Frame zeichnen, auf Wunsch mit Enter.
    fn frame(ctx: &egui::Context, s: &mut Setup, enter: bool) {
        let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)), ..Default::default() };
        if enter {
            input.events.push(egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() });
        }
        let _ = ctx.run_ui(input, |ui| s.show(ui));
    }

    fn finish(ctx: &egui::Context, s: &mut Setup) {
        for _ in 0..500 {
            frame(ctx, s, false);
            if !s.busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("hängt auf {:?}", s.page);
    }

    #[test]
    fn enter_leads_through_install_and_uninstall() {
        let root = std::env::temp_dir().join(format!("betterGE-ui-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (env, exe) = (Env::sandbox(&root), root.join("setup.exe"));
        write_setup(&exe, &[(files::EXE, "1"), ("scripts/a.py", "a")]);
        let mut options = Options::new(&env);
        options.blenders.clear();
        let mut s = Setup::new(env.clone(), options, Page::Welcome);
        s.payload = Payload::open(&exe).unwrap().map(Arc::new);
        let ctx = egui::Context::default();
        style(&ctx);
        frame(&ctx, &mut s, false);

        frame(&ctx, &mut s, true);
        assert_eq!(s.page, Page::Location);
        s.dir = "Better GE".into();
        frame(&ctx, &mut s, true);
        assert!(s.page == Page::Location && s.error.is_some(), "unvollständiger Pfad");
        // Ordner mit fremden Dateien bekommt einen Unterordner
        s.dir = root.display().to_string();
        frame(&ctx, &mut s, true);
        assert_eq!((s.page, &s.options.dir), (Page::Options, &root.join(APP)));
        frame(&ctx, &mut s, true);
        assert_eq!(s.page, Page::Install, "ohne Blender keine Blender-Seite");
        finish(&ctx, &mut s);
        assert_eq!((s.page, &s.error, s.notes.len()), (Page::Done, &None, 0));
        assert_eq!(env.installed(), Some(root.join(APP)));

        let mut s = Setup::new(env.clone(), Options::new(&env), Page::Remove);
        assert!(!s.user_files);
        frame(&ctx, &mut s, true);
        finish(&ctx, &mut s);
        assert_eq!((s.page, s.notes.len()), (Page::Removed, 0));
        assert!(!root.join(APP).exists() && env.installed().is_none() && env.user_dir().is_dir());
        env.drop_sandbox();
        std::fs::remove_dir_all(root).unwrap();
    }
}

//! Fenster „Icons“: Shop-Bild und Mod-Icon aus der offenen i3d, mit Vorschau. Gezeichnet und gespeichert wird in
//! [`crate::icons`].

mod vehicle_toolkit;
use std::path::{Path, PathBuf};
pub use vehicle_toolkit::vehicle_toolkit;

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::icon::{Backdrop, IconFile, IconJob, IconKind, IconOptions, SIZES};
use scene::NodeId;

use super::widgets::{form_row, group, Background, Message, FOOTER_BUTTON};
use super::OpenMap;
use crate::dialog::bar;
use crate::icons::{IconSettings, Writer};
use crate::theme::Theme;

/// Gemeinsame Beschriftungsspalte.
const LABEL: f32 = 128.0;

/// Woher die Vorschläge für das Ziel stammen; ändert sich mit der offenen i3d.
#[derive(Default)]
struct Targets {
    scene: Option<PathBuf>,
    files: Background<Vec<IconFile>>,
}

#[derive(Default)]
pub struct IconsState {
    pub settings: IconSettings,
    /// Nur die Auswahl zeichnen.
    pub only_selection: bool,
    /// Fenster wurde in diesem Bild gezeichnet.
    pub shown: bool,
    /// Szene, Materialien oder Texturen haben sich seit der Vorschau geändert.
    pub scene_changed: bool,
    /// „Aktualisieren“ gedrückt.
    pub refresh: bool,
    pub was_ready: bool,
    /// Der nächste Auftrag wurde einmal klein gezeichnet, seine Texturen werden in voller Schärfe geladen.
    pub primed: bool,
    /// Texturen sind für ein Icon in voller Schärfe geladen; ohne Fenster und Aufträge wieder freigeben.
    pub holds_textures: bool,
    /// Einstellungen und Nodes der gezeigten Vorschau.
    pub last: Option<(IconOptions, Vec<NodeId>)>,
    pub preview: Option<egui::TextureHandle>,
    /// Nichts Sichtbares zu zeichnen.
    pub empty: bool,
    /// Frühester Zeitpunkt der nächsten Vorschau ohne Zutun des Nutzers.
    pub next: f64,
    /// Unveränderliche Aufträge mit der jeweiligen Shop-Quelle.
    pub save: Vec<(IconJob, Option<IconFile>)>,
    pub cache: crate::icons::ShopCache,
    pub shop: Option<IconFile>,
    pub configs: std::collections::HashMap<PathBuf, std::sync::Arc<crate::vehicle::Config>>,
    vehicle_started: bool,
    /// Vorschau der gewählten Konfiguration am offenen Modell.
    pub live: crate::vehicle::live::Live,
    /// Auftrag aus `ge.setConfigPreview`, wartet auf die Suche nach Shop-Einträgen.
    pub request: Option<scripting::ConfigPreview>,
    /// Radkatalog des Basegames, `None` = noch nicht geladen.
    catalog: Option<std::sync::Arc<crate::vehicle::Catalog>>,
    /// XML, die sich nicht laden ließ.
    broken: Option<PathBuf>,
    batch: bool,
    turntable: bool,
    frames: usize,
    pub jobs: Vec<IconJob>,
    pub writer: Writer,
    pub status: Message,
    targets: Targets,
    /// Selbst gewähltes Ziel je Art; `None` = Vorschlag.
    chosen: [Option<PathBuf>; 2],
    /// Rückfrage: Diese Dateien gibt es schon.
    confirm: Option<Vec<(PathBuf, bool)>>,
}

impl IconsState {
    pub fn new(settings: IconSettings) -> Self {
        Self { settings, ..Default::default() }
    }

    /// Zu zeichnende Nodes, leer = ganze i3d.
    pub fn nodes(&self, o: &OpenMap) -> Vec<NodeId> {
        if self.only_selection && self.shop.is_none() {
            o.map.top_level(o.map.selection.nodes())
        } else {
            Vec::new()
        }
    }

    fn chosen(&mut self) -> &mut Option<PathBuf> {
        &mut self.chosen[(self.settings.kind == IconKind::Mod) as usize]
    }
}

/// Ganze Datei oder Auswahl? Eine Map als Ganzes ergibt kein Icon.
fn needs_selection(st: &IconsState, o: &OpenMap) -> bool {
    st.shop.is_none() && st.only_selection && o.map.selection.nodes().is_empty()
}

fn sources(ui: &egui::Ui, st: &mut IconsState, o: &OpenMap) {
    let scene = o.map.path().map(Path::to_path_buf);
    if st.targets.scene != scene {
        st.targets = Targets { scene: scene.clone(), ..Default::default() };
        st.chosen = [None, None];
        st.save.clear();
        st.shop = None;
        st.configs.clear();
        st.vehicle_started = false;
        st.last = None;
        st.preview = None;
        st.empty = false;
        st.confirm = None;
        st.only_selection = o.map.terrain_node().is_some();
        if let Some(p) = scene {
            let paths = o.map.path_config().clone();
            st.targets.files.start("icon-targets", move || scene::icon::project_icons(&p, &paths));
        }
    }
    st.targets.files.poll(ui.ctx());
}

pub fn ui(ui: &mut egui::Ui, st: &mut IconsState, open: Option<&mut OpenMap>, theme: &Theme) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new(t!("No I3D loaded")).weak()));
        return;
    };
    st.shown = true;
    sources(ui, st, o);
    egui::Panel::bottom("icons_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, o, theme));
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            group(ui, theme, t!("Preview"), |ui| preview_group(ui, st, o, theme));
            group(ui, theme, t!("Subject"), |ui| subject_group(ui, st));
            pose_group(ui,st,theme);
            group(ui, theme, t!("Camera"), |ui| {
                let v = st.settings.options_mut();
                number(ui, t!("Rotation Y (°)"), t!("Like CAMERA_Y_ROT in the GIANTS Icon Generator. −226 shows the object diagonally from the front, the front on the left of the image."), &mut v.camera_y, 0.5, -360.0..=360.0);
                number(ui, t!("Tilt X (°)"), t!("Like CAMERA_X_ROT. Negative values look from above."), &mut v.camera_x, 0.2, -89.0..=89.0);
                number(ui, t!("Field of view (°)"), t!("Small values look like a telephoto lens, large ones emphasize what is in front. The size in the image stays the same."), &mut v.fov, 0.2, 2.0..=100.0);
            });
            group(ui, theme, t!("Light and shadow"), |ui| {
                let v = st.settings.options_mut();
                number(ui, t!("Brightness"), t!("1 matches daylight in the viewport, 1.2 the shop images of the base game."), &mut v.light, 0.01, 0.0..=10.0);
                number(ui, t!("Light from the right (°)"), t!("Relative to the camera, so the visible side stays bright when rotating. Negative: from the left."), &mut v.light_side, 1.0, -180.0..=180.0);
                number(ui, t!("Light height (°)"), t!("The lower the light, the longer the shadow."), &mut v.light_height, 0.5, 5.0..=90.0);
                ui.checkbox(&mut v.shadows, t!("Shadows"));
                let on = v.shadows;
                ui.add_enabled_ui(on, |ui| {
                    number(ui, t!("Ground shadow (%)"), t!("Opacity below the object. 20 % in the base game."), &mut v.shadow_strength, 0.5, 0.0..=100.0);
                });
            });
            group(ui, theme, t!("Position in the image"), |ui| {
                let v = st.settings.options_mut();
                number(ui, t!("Margin (%)"), t!("Free space left, right and above. The shadow counts too."), &mut v.margin, 0.1, 0.0..=45.0);
                form_row(ui, LABEL, t!("Offset (%)"), t!("To the right and up, as a share of the image width."), |ui| {
                    let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    for (v, prefix) in v.offset.iter_mut().zip(["X ", "Y "]) {
                        ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(v).prefix(prefix).speed(0.1).range(-100.0..=100.0).max_decimals(1));
                    }
                });
                ui.checkbox(&mut v.center, t!("Center vertically")).on_hover_text(t!("Common for the mod icon. Shop images stand at the bottom edge of the image."));
                ui.checkbox(&mut v.auto_height, t!("Automatic height"))
                    .on_hover_text(t!("Puts the ground below the lowest visible point. Off: the ground is at the height of the origin and hides everything below, such as the foundation of buildings."));
            });
            group(ui, theme, t!("Output"), |ui| output_group(ui, st, o, theme));
        });
    });
}

fn number(ui: &mut egui::Ui, label: &str, hint: &str, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>) {
    form_row(ui, LABEL, label, hint, |ui| {
        let size = [ui.available_width(), ui.spacing().interact_size.y];
        ui.add_sized(size, egui::DragValue::new(v).speed(speed).range(range).max_decimals(2)).on_hover_text(hint);
    });
}

fn choice<T: Clone + PartialEq>(ui: &mut egui::Ui, label: &str, hint: &str, v: &mut T, all: &[T], name: impl Fn(&T) -> String) {
    form_row(ui, LABEL, label, hint, |ui| {
        egui::ComboBox::from_id_salt(("icons", label)).width(ui.available_width()).truncate().selected_text(name(v)).show_ui(ui, |ui| {
            for x in all {
                ui.selectable_value(v, x.clone(), name(x));
            }
        });
    });
}

/// Schachbrett hinter durchsichtigen Bildern.
fn checkerboard(ui: &egui::Ui, rect: egui::Rect) {
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 0.0, egui::Color32::from_gray(150));
    let n = (rect.width() / 12.0).ceil() as i32;
    for y in 0..n {
        for x in (y % 2..n).step_by(2) {
            let min = rect.min + vec2(x as f32, y as f32) * 12.0;
            painter.rect_filled(egui::Rect::from_min_size(min, vec2(12.0, 12.0)), 0.0, egui::Color32::from_gray(176));
        }
    }
}

fn preview_group(ui: &mut egui::Ui, st: &IconsState, o: &OpenMap, theme: &Theme) {
    let side = ui.available_width().min(360.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(side, side), egui::Sense::hover());
        let text = if needs_selection(st, o) {
            Some(t!("Select objects in the viewport or scenegraph"))
        } else if st.empty {
            Some(t!("Nothing visible to draw"))
        } else {
            st.preview.is_none().then_some(t!("Drawing preview …"))
        };
        if let (None, Some(t)) = (text, &st.preview) {
            checkerboard(ui, rect);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(t.id(), rect, uv, egui::Color32::WHITE);
        } else {
            ui.painter().rect_filled(rect, theme.compact_radius(), theme.bg_input.c());
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text.unwrap_or_default(),
                egui::FontId::proportional(theme.font_size),
                theme.text_weak.c(),
            );
        }
    });
}

fn pose_group(ui: &mut egui::Ui, st: &mut IconsState, theme: &Theme) {
    let Some(config) = st.shop.as_ref().and_then(|f| st.configs.get_mut(&f.xml)) else { return };
    let controls = config.controls();
    if !controls.pipe && !controls.fold {
        return;
    }
    let mut pose = config.pose;
    let slider = |ui: &mut egui::Ui, label: &str, value: &mut f32| {
        form_row(ui, LABEL, label, t!("0 % is the transport position, 100 % the working position."), |ui| {
            let mut percent = *value * 100.;
            ui.spacing_mut().slider_width = (ui.available_width() - 66.).max(40.);
            if ui.add(egui::Slider::new(&mut percent, 0.0..=100.0).suffix(" %").fixed_decimals(0)).changed() {
                *value = percent / 100.;
            }
        });
    };
    ui.add_enabled_ui(st.save.is_empty(), |ui| {
        group(ui, theme, t!("Fold positions"), |ui| {
            if controls.fold {
                slider(ui, t!("Unfold"), &mut pose.fold);
            }
            if controls.pipe {
                slider(ui, t!("Unfold pipe"), &mut pose.pipe);
            }
            if let Some((lo, hi)) = controls.yaw {
                ui.add_enabled_ui(pose.pipe > 0., |ui| {
                    number(ui, t!("Rotate pipe (°)"), t!("Swivel range from the vehicle XML."), &mut pose.yaw, 0.5, lo..=hi);
                });
            }
        });
    });
    if pose != config.pose {
        std::sync::Arc::make_mut(config).pose = pose;
        st.last = None;
        st.empty = false;
        st.confirm = None;
    }
}

fn subject_group(ui: &mut egui::Ui, st: &mut IconsState) {
    let before = st.settings.kind;
    choice(ui, t!("Kind"), t!("Each kind has its own settings."), &mut st.settings.kind, &IconKind::ALL, |k| k.label().into());
    if st.settings.kind != before {
        st.confirm = None;
        st.batch = false;
        st.last = None;
        st.empty = false;
    }
    let entries = shop_entries(st);
    if !entries.is_empty() || st.shop.is_some() {
        let old = st.shop.clone();
        let mut xml = old.is_some();
        ui.checkbox(&mut xml, t!("Load from shop XML"))
            .on_hover_text(t!("Uses the saved I3D and the choice from the config preview. Changes in the editor are ignored."));
        if xml {
            let item = st.shop.get_or_insert_with(|| entries[0].clone());
            choice(ui, t!("Shop XML"), t!("Preview of the saved entry."), item, &entries, |f| {
                f.xml.file_name().unwrap_or_default().to_string_lossy().into_owned()
            });
            if let Some(config) = st.configs.get(&item.xml) {
                let selected = config.groups.iter().filter(|g| g.selected != g.default).count();
                ui.label(t!("Config preview · {selected} different setting(s)"));
            }
            ui.add_enabled_ui(st.settings.kind == IconKind::Store && entries.len() > 1, |ui| {
                ui.checkbox(&mut st.batch, t!("Save all {} shop entries", entries.len()));
            });
        } else {
            st.shop = None;
        }
        if old != st.shop {
            st.last = None;
            st.empty = false;
            st.chosen[0] = None;
            st.confirm = None;
        }
    }
    ui.add_enabled_ui(st.shop.is_none(), |ui| {
        choice(
            ui,
            t!("Object"),
            t!("Hidden objects, collisions and triggers never appear in the image. LOD levels: always the nearest."),
            &mut st.only_selection,
            &[false, true],
            |s| (if *s { t!("Selection") } else { t!("Whole i3d") }).into(),
        );
    });
    if st.settings.kind == IconKind::Mod {
        let opt = st.settings.options_mut();
        form_row(ui, LABEL, t!("Label"), t!("White text on a dark strip at the bottom edge."), |ui| {
            ui.add(egui::TextEdit::singleline(&mut opt.caption).char_limit(64).desired_width(f32::INFINITY));
        });
        ui.add_enabled_ui(st.only_selection && st.shop.is_none(), |ui| {
            ui.checkbox(&mut opt.grid, t!("Selection as grid")).on_hover_text(t!("Fit each selected object individually. Up to 36 objects."));
        });
    }
    let preset = IconOptions::preset(st.settings.kind);
    if ui.add_enabled(*st.settings.options() != preset, egui::Button::new(t!("Reset settings"))).on_hover_text(t!("Defaults of this kind")).clicked() {
        *st.settings.options_mut() = preset;
    }
}

fn output_group(ui: &mut egui::Ui, st: &mut IconsState, o: &OpenMap, theme: &Theme) {
    if st.settings.kind == IconKind::Store {
        ui.checkbox(&mut st.turntable, t!("360° series")).on_hover_text(t!("Numbered single images starting at the current rotation, without a duplicate last image."));
        if st.frames == 0 {
            st.frames = 30;
        }
        ui.add_enabled_ui(st.turntable, |ui| {
            form_row(ui, LABEL, t!("Images"), t!("Spread evenly over one rotation."), |ui| {
                ui.add_sized([ui.available_width(), ui.spacing().interact_size.y], egui::DragValue::new(&mut st.frames).range(2..=360));
            });
        });
    }
    let sizes = |n: &u32| format!("{n} × {n}");
    let v = st.settings.options_mut();
    choice(ui, t!("Render size (px)"), t!("Is scaled down afterwards. The larger, the smoother the edges."), &mut v.render_size, &SIZES, sizes);
    choice(ui, t!("Image size (px)"), t!("512 in the base game. The preview shows at most 1024."), &mut v.size, &SIZES, sizes);
    v.render_size = v.render_size.max(v.size);
    let kinds = [Backdrop::Transparent, Backdrop::BaseMod, color_of(&v.backdrop), image_of(&v.backdrop)];
    choice(ui, t!("Background"), t!("Shop images are transparent. Mod icons usually have an opaque background."), &mut v.backdrop, &kinds, |b| {
        match b {
            Backdrop::BaseMod => t!("Base mod icon"),
            Backdrop::Transparent => t!("Transparent"),
            Backdrop::Color(_) => t!("Color"),
            Backdrop::Image(_) => t!("Image"),
        }
        .into()
    });
    match &mut v.backdrop {
        Backdrop::Transparent | Backdrop::BaseMod => {}
        Backdrop::Color(c) => {
            form_row(ui, LABEL, t!("Color"), t!("Slightly brighter towards the center."), |ui| ui.color_edit_button_srgb(c));
        }
        Backdrop::Image(p) => {
            let picked = file_row(ui, t!("Image file"), t!("PNG or DDS, stretched to the icon."), p, t!("No image chosen"), theme, || {
                let d = crate::file_dialog::FileDialog::new().add_filter(t!("Image"), &["png", "dds"]).set_title(t!("Choose background image"));
                d.pick_file()
            });
            if let Some(f) = picked {
                *p = f;
            }
        }
    }
    ui.horizontal(|ui| {
        ui.checkbox(&mut v.dds, "DDS").on_hover_text(t!("Format of the game: transparent BC7, opaque DXT1."));
        ui.checkbox(&mut v.png, "PNG").on_hover_text(t!("For further editing, placed next to the DDS. The game only reads the DDS."));
    });
    let target = target(st, o);
    let from_xml = st.chosen().is_none() && proposals(st).next().is_some();
    let hint = if from_xml { t!("From the XML of the mod.") } else { t!("No XML names this icon. Enter the path in the shop XML or modDesc.xml afterwards.") };
    let batch = st.shop.is_some() && st.batch;
    let picked = ui.add_enabled_ui(!batch, |ui| file_row(ui, t!("File"), hint, &target, "", theme, || pick_target(&target))).inner;
    if batch {
        ui.label(t!("Each image is saved at the target of its shop XML."));
    }
    if picked.is_some() {
        *st.chosen() = picked;
        st.confirm = None;
    }
    let others: Vec<PathBuf> = proposals(st).map(|f| f.path.clone()).collect();
    if others.len() > 1 {
        let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut current = target.clone();
        choice(ui, t!("Shop entry"), t!("Several shop XMLs sell this i3d. Each entry has its own image."), &mut current, &others, name);
        if current != target {
            *st.chosen() = Some(current);
            st.confirm = None;
        }
    }
}

fn color_of(b: &Backdrop) -> Backdrop {
    match b {
        Backdrop::Color(_) => b.clone(),
        _ => Backdrop::Color([30, 44, 56]),
    }
}

fn image_of(b: &Backdrop) -> Backdrop {
    match b {
        Backdrop::Image(_) => b.clone(),
        _ => Backdrop::Image(PathBuf::new()),
    }
}

/// Zeile mit Dateiname und Auswahlknopf.
fn file_row(ui: &mut egui::Ui, label: &str, hint: &str, path: &Path, none: &str, theme: &Theme, pick: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    form_row(ui, LABEL, label, hint, |ui| {
        let h = ui.spacing().interact_size.y;
        let name = path.file_name().map_or(none.to_string(), |n| n.to_string_lossy().into_owned());
        let color = if path.as_os_str().is_empty() { theme.text_weak.c() } else { theme.text.c() };
        let w = ui.available_width() - 34.0 - ui.spacing().item_spacing.x;
        ui.add_sized([w, h], egui::Label::new(RichText::new(name).color(color)).truncate()).on_hover_text(format!("{}\n{hint}", path.display()));
        ui.add_sized([34.0, h], egui::Button::new(icons::FOLDER_OPEN)).on_hover_text(t!("Choose file")).clicked().then(pick)?
    })
}

fn shop_entries(st: &IconsState) -> Vec<IconFile> {
    st.targets.files.get().map(|list| list.iter().filter(|f| f.kind == IconKind::Store).cloned().collect()).unwrap_or_default()
}

fn proposals(st: &IconsState) -> impl Iterator<Item = IconFile> + '_ {
    let kind = st.settings.kind;
    st.targets.files.get().into_iter().flat_map(|f| f.as_ref().clone()).filter(move |f| {
        f.kind == kind
            && (kind == IconKind::Mod
                || match &st.shop {
                    Some(item) => item == f,
                    None => st.targets.scene.as_ref().is_some_and(|p| *p == f.source || p.to_string_lossy().eq_ignore_ascii_case(&f.source.to_string_lossy())),
                })
    })
}

fn target(st: &mut IconsState, o: &OpenMap) -> PathBuf {
    let kind = st.settings.kind;
    let proposal = match (&st.shop, kind) {
        (Some(shop), IconKind::Store) => Some(shop.path.clone()),
        _ => proposals(st).next().map(|f| f.path),
    };
    st.chosen().clone().or(proposal).unwrap_or_else(|| scene::icon::suggested_file(o.map.path(), kind))
}

fn pick_target(current: &Path) -> Option<PathBuf> {
    let mut d = crate::file_dialog::FileDialog::new().add_filter("DDS", &["dds"]).add_filter("PNG", &["png"]).set_title(t!("Save icon as"));
    if let Some(dir) = current.parent() {
        d = crate::file_dialog::with_dir(d, dir);
    }
    if let Some(name) = current.file_name() {
        d = d.set_file_name(name.to_string_lossy());
    }
    d.save_file()
}

fn footer(ui: &mut egui::Ui, st: &mut IconsState, o: &OpenMap, theme: &Theme) {
    let target = target(st, o);
    let count = if st.settings.kind == IconKind::Store && st.turntable { st.frames.max(2) } else { 1 };
    let plan = |st: &IconsState| -> Vec<(IconJob, Option<IconFile>)> {
        if st.shop.is_some() && st.batch {
            shop_entries(st)
                .into_iter()
                .flat_map(|f| crate::icons::series(&f.path, vec![], st.settings.options(), count).into_iter().map(move |j| (j, Some(f.clone()))))
                .collect()
        } else {
            crate::icons::series(&target, st.nodes(o), st.settings.options(), count).into_iter().map(|j| (j, st.shop.clone())).collect()
        }
    };
    let outputs = |jobs: &[(IconJob, Option<IconFile>)]| jobs.iter().flat_map(|(j, _)| IconJob::outputs(&j.path, &j.options)).collect::<Vec<_>>();
    if !st.save.is_empty() {
        ui.label(t!("{} image(s) left to draw", st.save.len()));
        if ui.button(t!("Cancel")).clicked() {
            st.save.clear();
            st.primed = false;
        }
        return;
    }
    let protected = if st.batch && st.shop.is_some() {
        shop_entries(st).iter().any(|f| o.map.path_config().is_protected(&f.path))
    } else {
        o.map.path_config().is_protected(&target)
    };
    let button = |text: &str| egui::Button::new(text.to_string()).min_size(vec2(FOOTER_BUTTON, 0.0));
    let primary = |text: &str| theme.primary_button(text).min_size(vec2(FOOTER_BUTTON, 0.0));
    if protected || needs_selection(st, o) || st.confirm.as_ref().is_some_and(|p| *p != outputs(&plan(st))) {
        st.confirm = None;
    }
    if let Some(files) = &st.confirm {
        let mut jobs = plan(st);
        let old: Vec<String> = files.iter().filter(|f| f.0.exists()).map(|f| f.0.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
        ui.label(
            RichText::new(t!("{} {} already exists. Overwrite?",
                icons::WARNING,
                if old.len() > 2 { t!("{} files", old.len()) } else { old.join(t!(" and ")) }
            ))
            .small()
            .color(theme.warn.c()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(primary(t!("Overwrite"))).clicked() {
                for (job, _) in &mut jobs {
                    job.overwrite = true;
                }
                st.save = jobs;
                st.confirm = None;
            }
            if ui.add(button(t!("Cancel"))).clicked() {
                st.confirm = None;
            }
        });
        return;
    }
    let hint = if protected {
        t!("Target is in the base game and write-protected: choose another file.")
    } else if st.writer.busy() {
        t!("Saving …")
    } else if st.shop.is_some() {
        t!("Shop XML uses the saved state of the mod.")
    } else {
        t!("Visible objects from the editor.")
    };
    if protected {
        let color = if protected { theme.warn.c() } else { theme.text_weak.c() };
        ui.add(egui::Label::new(RichText::new(hint).small().color(color)).truncate());
    } else {
        st.status.show_in_footer(ui, theme, hint);
    }
    // Schmal angedockt passen Option und Knöpfe nicht nebeneinander.
    let narrow = ui.available_width() < 2.0 * FOOTER_BUTTON + 140.0;
    let live = |ui: &mut egui::Ui, on: &mut bool| ui.checkbox(on, t!("Live preview")).on_hover_text(t!("Off: redraw only with “Refresh”."));
    if narrow {
        live(ui, &mut st.settings.live);
    }
    ui.horizontal(|ui| {
        if !narrow {
            live(ui, &mut st.settings.live);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let enabled = st.settings.options().dds || st.settings.options().png;
            let ready = enabled && !protected && !st.empty && !needs_selection(st, o) && !st.writer.busy();
            let why = if !enabled { t!("Check DDS or PNG") } else { t!("Not possible at the moment") };
            if ui.add_enabled(ready, primary(t!("Save"))).on_hover_text(target.display().to_string()).on_disabled_hover_text(why).clicked() {
                let jobs = plan(st);
                let files = outputs(&jobs);
                let mut unique = std::collections::HashSet::new();
                if files.iter().any(|(p, _)| !unique.insert(p.to_string_lossy().to_lowercase())) {
                    st.status.fail(t!("Several entries have the same target. Please save them individually.").to_string());
                    return;
                }
                if files.iter().any(|f| f.0.exists()) {
                    st.confirm = Some(files);
                } else {
                    st.save = jobs;
                }
            }
            if ui.add_enabled(!st.settings.live || st.shop.is_some(), button(t!("Refresh"))).clicked() {
                st.refresh = true;
            }
        });
    });
}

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
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    st.shown = true;
    sources(ui, st, o);
    egui::Panel::bottom("icons_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, o, theme));
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            group(ui, theme, "Vorschau", |ui| preview_group(ui, st, o, theme));
            group(ui, theme, "Motiv", |ui| subject_group(ui, st));
            pose_group(ui,st,theme);
            group(ui, theme, "Kamera", |ui| {
                let v = st.settings.options_mut();
                number(ui, "Drehung Y (°)", "Wie CAMERA_Y_ROT im GIANTS Icon Generator. −226 zeigt das Objekt schräg von vorn, die Front im Bild links.", &mut v.camera_y, 0.5, -360.0..=360.0);
                number(ui, "Neigung X (°)", "Wie CAMERA_X_ROT. Negative Werte blicken von oben.", &mut v.camera_x, 0.2, -89.0..=89.0);
                number(ui, "Öffnungswinkel (°)", "Kleine Werte wirken wie ein Teleobjektiv, große betonen, was vorne liegt. Die Größe im Bild bleibt gleich.", &mut v.fov, 0.2, 2.0..=100.0);
            });
            group(ui, theme, "Licht und Schatten", |ui| {
                let v = st.settings.options_mut();
                number(ui, "Helligkeit", "1 entspricht dem Tageslicht im Viewport, 1,2 den Shop-Bildern des Basegames.", &mut v.light, 0.01, 0.0..=10.0);
                number(ui, "Licht von rechts (°)", "Relativ zur Kamera, damit die sichtbare Seite beim Drehen hell bleibt. Negativ: von links.", &mut v.light_side, 1.0, -180.0..=180.0);
                number(ui, "Lichthöhe (°)", "Je tiefer das Licht, desto länger der Schatten.", &mut v.light_height, 0.5, 5.0..=90.0);
                ui.checkbox(&mut v.shadows, "Schatten");
                let on = v.shadows;
                ui.add_enabled_ui(on, |ui| {
                    number(ui, "Bodenschatten (%)", "Deckkraft unter dem Objekt. Im Basegame 20 %.", &mut v.shadow_strength, 0.5, 0.0..=100.0);
                });
            });
            group(ui, theme, "Lage im Bild", |ui| {
                let v = st.settings.options_mut();
                number(ui, "Rand (%)", "Freier Platz links, rechts und oben. Der Schatten zählt mit.", &mut v.margin, 0.1, 0.0..=45.0);
                form_row(ui, LABEL, "Verschiebung (%)", "Nach rechts und nach oben, in Anteilen der Bildbreite.", |ui| {
                    let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    for (v, prefix) in v.offset.iter_mut().zip(["X ", "Y "]) {
                        ui.add_sized([w, ui.spacing().interact_size.y], egui::DragValue::new(v).prefix(prefix).speed(0.1).range(-100.0..=100.0).max_decimals(1));
                    }
                });
                ui.checkbox(&mut v.center, "In der Höhe zentrieren").on_hover_text("Üblich beim Mod-Icon. Shop-Bilder stehen am unteren Bildrand.");
                ui.checkbox(&mut v.auto_height, "Automatische Höhe")
                    .on_hover_text("Legt den Boden unter den tiefsten sichtbaren Punkt. Aus: Der Boden liegt auf der Höhe des Ursprungs und verdeckt alles darunter, bei Gebäuden das Fundament.");
            });
            group(ui, theme, "Ausgabe", |ui| output_group(ui, st, o, theme));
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
            Some("Objekte im Viewport oder Scenegraph auswählen")
        } else if st.empty {
            Some("Nichts Sichtbares zum Zeichnen")
        } else {
            st.preview.is_none().then_some("Vorschau wird gezeichnet …")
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
        form_row(ui, LABEL, label, "0 % ist die Transportstellung, 100 % die Arbeitsstellung.", |ui| {
            let mut percent = *value * 100.;
            ui.spacing_mut().slider_width = (ui.available_width() - 66.).max(40.);
            if ui.add(egui::Slider::new(&mut percent, 0.0..=100.0).suffix(" %").fixed_decimals(0)).changed() {
                *value = percent / 100.;
            }
        });
    };
    ui.add_enabled_ui(st.save.is_empty(), |ui| {
        group(ui, theme, "Klappstellungen", |ui| {
            if controls.fold {
                slider(ui, "Ausklappen", &mut pose.fold);
            }
            if controls.pipe {
                slider(ui, "Rohr ausklappen", &mut pose.pipe);
            }
            if let Some((lo, hi)) = controls.yaw {
                ui.add_enabled_ui(pose.pipe > 0., |ui| {
                    number(ui, "Rohr drehen (°)", "Schwenkbereich aus der Fahrzeug-XML.", &mut pose.yaw, 0.5, lo..=hi);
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
    choice(ui, "Art", "Jede Art hat eigene Einstellungen.", &mut st.settings.kind, &IconKind::ALL, |k| k.label().into());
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
        ui.checkbox(&mut xml, "Aus Shop-XML laden")
            .on_hover_text("Verwendet die gespeicherte I3D und die Auswahl aus der Config-Preview. Änderungen im Editor bleiben unberücksichtigt.");
        if xml {
            let item = st.shop.get_or_insert_with(|| entries[0].clone());
            choice(ui, "Shop-XML", "Vorschau des gespeicherten Eintrags.", item, &entries, |f| {
                f.xml.file_name().unwrap_or_default().to_string_lossy().into_owned()
            });
            if let Some(config) = st.configs.get(&item.xml) {
                let selected = config.groups.iter().filter(|g| g.selected != g.default).count();
                ui.label(format!("Config-Preview · {selected} abweichende Einstellung(en)"));
            }
            ui.add_enabled_ui(st.settings.kind == IconKind::Store && entries.len() > 1, |ui| {
                ui.checkbox(&mut st.batch, format!("Alle {} Shop-Einträge speichern", entries.len()));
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
            "Objekt",
            "Ausgeblendetes, Kollisionen und Trigger erscheinen nie im Bild. LOD-Stufen: immer die nächste.",
            &mut st.only_selection,
            &[false, true],
            |s| (if *s { "Auswahl" } else { "Ganze i3d" }).into(),
        );
    });
    if st.settings.kind == IconKind::Mod {
        let opt = st.settings.options_mut();
        form_row(ui, LABEL, "Beschriftung", "Weißer Text auf einem dunklen Streifen am unteren Rand.", |ui| {
            ui.add(egui::TextEdit::singleline(&mut opt.caption).char_limit(64).desired_width(f32::INFINITY));
        });
        ui.add_enabled_ui(st.only_selection && st.shop.is_none(), |ui| {
            ui.checkbox(&mut opt.grid, "Auswahl im Raster").on_hover_text("Jedes ausgewählte Objekt einzeln einpassen. Bis zu 36 Objekte.");
        });
    }
    let preset = IconOptions::preset(st.settings.kind);
    if ui.add_enabled(*st.settings.options() != preset, egui::Button::new("Einstellungen zurücksetzen")).on_hover_text("Vorgaben dieser Art").clicked() {
        *st.settings.options_mut() = preset;
    }
}

fn output_group(ui: &mut egui::Ui, st: &mut IconsState, o: &OpenMap, theme: &Theme) {
    if st.settings.kind == IconKind::Store {
        ui.checkbox(&mut st.turntable, "360°-Serie").on_hover_text("Nummerierte Einzelbilder ab der aktuellen Drehung, ohne doppeltes Schlussbild.");
        if st.frames == 0 {
            st.frames = 30;
        }
        ui.add_enabled_ui(st.turntable, |ui| {
            form_row(ui, LABEL, "Bilder", "Gleichmäßig über eine Drehung verteilt.", |ui| {
                ui.add_sized([ui.available_width(), ui.spacing().interact_size.y], egui::DragValue::new(&mut st.frames).range(2..=360));
            });
        });
    }
    let sizes = |n: &u32| format!("{n} × {n}");
    let v = st.settings.options_mut();
    choice(ui, "Rendergröße (px)", "Wird danach verkleinert. Je größer, desto glatter die Kanten.", &mut v.render_size, &SIZES, sizes);
    choice(ui, "Bildgröße (px)", "Im Basegame 512. Die Vorschau zeigt höchstens 1024.", &mut v.size, &SIZES, sizes);
    v.render_size = v.render_size.max(v.size);
    let kinds = [Backdrop::Transparent, Backdrop::BaseMod, color_of(&v.backdrop), image_of(&v.backdrop)];
    choice(ui, "Hintergrund", "Shop-Bilder sind durchsichtig. Mod-Icons haben üblicherweise einen deckenden Hintergrund.", &mut v.backdrop, &kinds, |b| {
        match b {
            Backdrop::BaseMod => "Basis-Mod-Icon",
            Backdrop::Transparent => "Durchsichtig",
            Backdrop::Color(_) => "Farbe",
            Backdrop::Image(_) => "Bild",
        }
        .into()
    });
    match &mut v.backdrop {
        Backdrop::Transparent | Backdrop::BaseMod => {}
        Backdrop::Color(c) => {
            form_row(ui, LABEL, "Farbe", "Zur Mitte hin etwas heller.", |ui| ui.color_edit_button_srgb(c));
        }
        Backdrop::Image(p) => {
            let picked = file_row(ui, "Bilddatei", "PNG oder DDS, wird auf das Icon gestreckt.", p, "Kein Bild gewählt", theme, || {
                let d = crate::file_dialog::FileDialog::new().add_filter("Bild", &["png", "dds"]).set_title("Hintergrundbild wählen");
                d.pick_file()
            });
            if let Some(f) = picked {
                *p = f;
            }
        }
    }
    ui.horizontal(|ui| {
        ui.checkbox(&mut v.dds, "DDS").on_hover_text("Format des Spiels: durchsichtig BC7, deckend DXT1.");
        ui.checkbox(&mut v.png, "PNG").on_hover_text("Zum Weiterbearbeiten, liegt neben der DDS. Das Spiel liest nur die DDS.");
    });
    let target = target(st, o);
    let from_xml = st.chosen().is_none() && proposals(st).next().is_some();
    let hint = if from_xml { "Aus der XML des Mods." } else { "Keine XML nennt dieses Icon. Den Pfad danach in Shop-XML bzw. modDesc.xml eintragen." };
    let batch = st.shop.is_some() && st.batch;
    let picked = ui.add_enabled_ui(!batch, |ui| file_row(ui, "Datei", hint, &target, "", theme, || pick_target(&target))).inner;
    if batch {
        ui.label("Jedes Bild wird am Ziel seiner Shop-XML gespeichert.");
    }
    if picked.is_some() {
        *st.chosen() = picked;
        st.confirm = None;
    }
    let others: Vec<PathBuf> = proposals(st).map(|f| f.path.clone()).collect();
    if others.len() > 1 {
        let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut current = target.clone();
        choice(ui, "Shop-Eintrag", "Mehrere Shop-XMLs verkaufen diese i3d. Jeder Eintrag hat sein eigenes Bild.", &mut current, &others, name);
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
        ui.add_sized([34.0, h], egui::Button::new(icons::FOLDER_OPEN)).on_hover_text("Datei wählen").clicked().then(pick)?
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
    let mut d = crate::file_dialog::FileDialog::new().add_filter("DDS", &["dds"]).add_filter("PNG", &["png"]).set_title("Icon speichern unter");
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
        ui.label(format!("Noch {} Bild(er) zu zeichnen", st.save.len()));
        if ui.button("Abbrechen").clicked() {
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
            RichText::new(format!(
                "{} {} gibt es schon. Überschreiben?",
                icons::WARNING,
                if old.len() > 2 { format!("{} Dateien", old.len()) } else { old.join(" und ") }
            ))
            .small()
            .color(theme.warn.c()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(primary("Überschreiben")).clicked() {
                for (job, _) in &mut jobs {
                    job.overwrite = true;
                }
                st.save = jobs;
                st.confirm = None;
            }
            if ui.add(button("Abbrechen")).clicked() {
                st.confirm = None;
            }
        });
        return;
    }
    let hint = if protected {
        "Ziel liegt im Basegame und ist schreibgeschützt: andere Datei wählen."
    } else if st.writer.busy() {
        "Wird gespeichert …"
    } else if st.shop.is_some() {
        "Shop-XML verwendet den gespeicherten Stand des Mods."
    } else {
        "Sichtbare Objekte aus dem Editor."
    };
    if protected {
        let color = if protected { theme.warn.c() } else { theme.text_weak.c() };
        ui.add(egui::Label::new(RichText::new(hint).small().color(color)).truncate());
    } else {
        st.status.show_in_footer(ui, theme, hint);
    }
    // Schmal angedockt passen Option und Knöpfe nicht nebeneinander.
    let narrow = ui.available_width() < 2.0 * FOOTER_BUTTON + 140.0;
    let live = |ui: &mut egui::Ui, on: &mut bool| ui.checkbox(on, "Live-Vorschau").on_hover_text("Aus: nur mit „Aktualisieren“ neu zeichnen.");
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
            let why = if !enabled { "DDS oder PNG ankreuzen" } else { "Zurzeit nicht möglich" };
            if ui.add_enabled(ready, primary("Speichern")).on_hover_text(target.display().to_string()).on_disabled_hover_text(why).clicked() {
                let jobs = plan(st);
                let files = outputs(&jobs);
                let mut unique = std::collections::HashSet::new();
                if files.iter().any(|(p, _)| !unique.insert(p.to_string_lossy().to_lowercase())) {
                    st.status.fail("Mehrere Einträge haben dasselbe Ziel. Bitte einzeln speichern.".to_string());
                    return;
                }
                if files.iter().any(|f| f.0.exists()) {
                    st.confirm = Some(files);
                } else {
                    st.save = jobs;
                }
            }
            if ui.add_enabled(!st.settings.live || st.shop.is_some(), button("Aktualisieren")).clicked() {
                st.refresh = true;
            }
        });
    });
}

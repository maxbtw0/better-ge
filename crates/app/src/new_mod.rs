//! Dialog „Neuer Mod aus Spielinhalt“: Fahrzeug oder Gebäude des Basegames wählen und als eigenen Mod anlegen.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, vec2};
use egui_phosphor::regular as icons;
use scene::asset_catalog::{self, Asset, ObjectKind};
use scene::new_mod::{self, Created, NewMod};
use scene::PathConfig;
use serde::{Deserialize, Serialize};

use crate::dialog::{bar, dialog, Kind};
use crate::panels::widgets::{self, Background, Message, Thumb, Thumbs, FOOTER_BUTTON};
use crate::theme::Theme;

const LABEL: f32 = 110.0;
const ROW: f32 = 46.0;

/// Eingaben, die beim nächsten Mod wieder gelten.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewModSettings {
    pub folder: PathBuf,
    pub author: String,
    /// Texturen in den Mod kopieren.
    pub textures: bool,
}

impl Default for NewModSettings {
    fn default() -> Self {
        let documents = dirs::document_dir().unwrap_or_default();
        let mods = documents.join("My Games").join("FarmingSimulator2025").join("mods");
        Self { folder: if mods.is_dir() { mods } else { documents }, author: String::new(), textures: true }
    }
}

pub enum Action {
    Close,
    /// Der fertige Mod; die Einstellungen sollen gespeichert werden.
    Open(PathBuf),
}

pub struct Dialog {
    pub settings: NewModSettings,
    assets: Background<Arc<Vec<Asset>>>,
    kind: ObjectKind,
    group: String,
    search: String,
    selected: Option<Asset>,
    title: String,
    name: String,
    thumbs: Thumbs,
    job: Background<Result<Created, String>>,
    running: bool,
    status: Message,
    pos: Option<egui::Pos2>,
}

impl Dialog {
    pub fn new(settings: NewModSettings, paths: &PathConfig) -> Self {
        let mut assets = Background::default();
        let paths = paths.clone();
        assets.start("asset-list", move || asset_catalog::basegame(&paths));
        Self {
            settings,
            assets,
            kind: ObjectKind::Vehicle,
            group: String::new(),
            search: String::new(),
            selected: None,
            title: String::new(),
            name: String::new(),
            thumbs: Thumbs::default(),
            job: Background::default(),
            running: false,
            status: Message::default(),
            pos: None,
        }
    }

    fn select(&mut self, asset: &Asset) {
        self.title = asset.name.clone();
        self.name = asset.xml.as_deref().map(new_mod::suggested_name).unwrap_or_default();
        self.selected = Some(asset.clone());
        self.status = Message::default();
    }

    /// Was dem Anlegen noch im Weg steht.
    fn problem(&self) -> Option<String> {
        if self.selected.is_none() {
            return Some(t!("Choose a vehicle or building").into());
        }
        if let Err(e) = new_mod::check_name(&self.name) {
            return Some(e.into());
        }
        None
    }

    /// Fragt den Speicherort ab und legt den Mod dort an.
    fn choose_folder(&mut self, paths: &PathConfig) {
        let picker = crate::file_dialog::FileDialog::new().set_title(t!("Choose location for {}", self.name));
        if let Some(folder) = crate::file_dialog::with_dir(picker, &self.settings.folder).pick_folder() {
            self.create_in(folder, paths);
        }
    }

    fn create_in(&mut self, folder: PathBuf, paths: &PathConfig) {
        if folder.join(&self.name).exists() {
            self.status.fail(t!("There is already a folder {} at this location", self.name));
            return;
        }
        self.settings.folder = folder;
        self.create(paths);
    }

    fn create(&mut self, paths: &PathConfig) {
        let Some(xml) = self.selected.as_ref().and_then(|a| a.xml.clone()) else { return };
        let spec = NewMod {
            xml,
            folder: self.settings.folder.clone(),
            name: self.name.clone(),
            title: self.title.clone(),
            author: self.settings.author.clone(),
            textures: self.settings.textures,
        };
        let paths = paths.clone();
        self.job = Background::default();
        self.job.start("new-mod", move || new_mod::create(&spec, &paths).map_err(|e| e.to_string()));
        self.running = true;
        self.status = Message::default();
    }

    pub fn show(&mut self, ctx: &egui::Context, paths: &PathConfig, theme: &Theme) -> Option<Action> {
        self.assets.poll(ctx);
        self.job.poll(ctx);
        if let Some(result) = self.job.get().filter(|_| self.running) {
            self.running = false;
            match &*result {
                Ok(made) => {
                    tracing::info!(success = true, "{}", t!("Mod created, {} texture(s) copied: {}", made.textures, made.dir.display()));
                    if !made.missing.is_empty() {
                        tracing::warn!("{}", t!("{} texture(s) are already missing in the base game: {}", made.missing.len(), made.missing.join(", ")));
                    }
                    return Some(Action::Open(made.scene.clone()));
                }
                Err(e) => self.status.fail(t!("Mod not created: {e}")),
            }
        }
        let mut pos = self.pos;
        let title = t!("New mod from game content");
        let (cancel, close) = dialog(ctx, "new-mod", title, vec2(480.0, 720.0), &mut pos, Kind::Modal { dim: true }, theme, |ui| self.content(ui, paths, theme));
        self.pos = pos;
        ((cancel || close) && !self.running).then_some(Action::Close)
    }

    fn content(&mut self, ui: &mut egui::Ui, paths: &PathConfig, theme: &Theme) -> bool {
        let mut cancel = false;
        egui::Panel::bottom(egui::Id::new("new-mod-footer")).frame(bar(theme)).show(ui, |ui| cancel = self.footer(ui, paths, theme));
        let margin = egui::Margin { left: 12, right: 12, top: 10, bottom: 10 };
        egui::Panel::bottom(egui::Id::new("new-mod-form")).show_separator_line(false).frame(egui::Frame::new().inner_margin(margin)).show(ui, |ui| {
            ui.add_enabled_ui(!self.running, |ui| self.form(ui, theme));
        });
        egui::Frame::new().inner_margin(egui::Margin { bottom: 0, ..margin }).show(ui, |ui| {
            ui.add_enabled_ui(!self.running, |ui| {
                widgets::group(ui, theme, t!("Template"), |ui| self.template(ui, paths, theme));
            });
        });
        cancel
    }

    fn template(&mut self, ui: &mut egui::Ui, paths: &PathConfig, theme: &Theme) {
        let gap = ui.spacing().item_spacing.x;
        let size = vec2((ui.available_width() - gap) / 2.0, ui.spacing().interact_size.y + 2.0);
        ui.horizontal(|ui| {
            for (kind, label) in [(ObjectKind::Vehicle, t!("Vehicles and implements")), (ObjectKind::Building, t!("Buildings and placeables"))] {
                if ui.add(egui::Button::selectable(self.kind == kind, label).min_size(size)).clicked() && self.kind != kind {
                    self.kind = kind;
                    self.group.clear();
                }
            }
        });
        let list = self.assets.get();
        let all: Vec<&Asset> = list.iter().flat_map(|l| l.iter()).filter(|a| a.kind == Some(self.kind)).collect();
        // Fahrzeuge nach Gruppe, Gebäude haben mehrere Kategorien mit eigenen Gruppen.
        let place = |a: &Asset| if self.kind == ObjectKind::Vehicle || a.group.is_empty() { a.group.clone() } else { format!("{} › {}", a.category, a.group) };
        let groups: std::collections::BTreeSet<String> = all.iter().map(|a| place(a)).filter(|g| !g.is_empty()).collect();
        let mut group = self.group.clone();
        widgets::form_row(ui, LABEL, t!("Category"), "", |ui| {
            let text = if group.is_empty() { t!("All") } else { &group };
            egui::ComboBox::from_id_salt("new-mod-group").width(ui.available_width()).truncate().selected_text(text.to_string()).show_ui(ui, |ui| {
                ui.selectable_value(&mut group, String::new(), t!("All"));
                for g in groups {
                    ui.selectable_value(&mut group, g.clone(), g);
                }
            });
        });
        widgets::form_row(ui, LABEL, t!("Search"), "", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(t!("e.g. Fendt, plow or barn")).desired_width(f32::INFINITY));
        });
        let shown: Vec<&Asset> = all.into_iter().filter(|a| (group.is_empty() || place(a) == group) && a.matches(&self.search)).collect();
        if shown.is_empty() {
            let text = match &list {
                None => t!("Reading game content …"),
                Some(l) if l.is_empty() => t!("No game files found. The game folder is set in the settings."),
                _ => t!("Nothing found"),
            };
            ui.centered_and_justified(|ui| ui.label(egui::RichText::new(text).color(theme.text_weak.c())));
        }
        let mut chosen = None;
        ui.spacing_mut().item_spacing.y = 2.0;
        // Neue Auswahl oder Suche: wieder oben beginnen.
        let id = ("new-mod-list", self.kind == ObjectKind::Vehicle, &group, &self.search);
        egui::ScrollArea::vertical().id_salt(id).min_scrolled_height(0.0).auto_shrink([false, false]).show_rows(ui, ROW, shown.len(), |ui, range| {
            for a in &shown[range] {
                let selected = self.selected.as_ref().is_some_and(|s| s.xml == a.xml);
                if row(ui, &mut self.thumbs, a, &place(a), selected, paths, theme) {
                    chosen = Some((*a).clone());
                }
            }
        });
        self.group = group;
        if let Some(a) = chosen {
            self.select(&a);
        }
    }

    fn form(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        widgets::group(ui, theme, t!("Mod"), |ui| {
            let text = |ui: &mut egui::Ui, label: &str, hint: &str, value: &mut String| {
                widgets::form_row(ui, LABEL, label, hint, |ui| ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY)));
            };
            text(ui, t!("Title"), t!("Name in the mod list of the game"), &mut self.title);
            text(ui, t!("Folder name"), t!("Identifier of the mod in the game. Savegames remember this name, later changes break the link."), &mut self.name);
            text(ui, t!("Author"), "", &mut self.settings.author);
            ui.checkbox(&mut self.settings.textures, t!("Copy textures into the mod"))
                .on_hover_text(t!("On: all textures are in the textures folder and can be changed. Off: the mod stays small and uses the base game textures."));
        });
    }

    fn footer(&mut self, ui: &mut egui::Ui, paths: &PathConfig, theme: &Theme) -> bool {
        let problem = self.problem();
        let mut cancel = false;
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = theme.primary_button(t!("Create mod …")).min_size(vec2(FOOTER_BUTTON, 0.0));
            if ui.add_enabled(problem.is_none() && !self.running, button).clicked() {
                self.choose_folder(paths);
            }
            cancel = ui.add_enabled(!self.running, egui::Button::new(t!("Cancel")).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let hint = if self.running { t!("Copying files …").into() } else { problem.unwrap_or_default() };
                self.status.show_in_footer(ui, theme, &hint);
            });
        });
        cancel
    }
}

/// Zeile der Vorlagenliste mit Bild, Name und Gruppe; `true` bei Klick.
fn row(ui: &mut egui::Ui, thumbs: &mut Thumbs, asset: &Asset, place: &str, selected: bool, paths: &PathConfig, theme: &Theme) -> bool {
    let (rect, resp) = widgets::list_row(ui, ROW, selected, egui::Color32::TRANSPARENT, theme);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &asset.name));
    let image = egui::Rect::from_center_size(egui::pos2(rect.left() + 4.0 + ROW / 2.0, rect.center().y), egui::Vec2::splat(ROW - 4.0));
    let (file, store, paths) = (asset.file.clone(), asset.image.clone(), paths.clone());
    let load = move |_: &Path| store.and_then(|p| crate::asset_preview::image(&p)).or_else(|| crate::asset_preview::render(&file, &paths));
    match thumbs.get(ui.ctx(), asset.xml.as_deref().unwrap_or(&asset.file), load) {
        Thumb::Ready(id) => {
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            ui.painter().image(id, image, uv, egui::Color32::WHITE);
        }
        state => {
            let icon = if state == Thumb::Pending { icons::HOURGLASS } else { icons::CUBE };
            ui.painter().text(image.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(20.0), theme.text_weak.c());
        }
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let x = image.right() + 10.0;
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    painter.text(egui::pos2(x, rect.center().y - 1.0), egui::Align2::LEFT_BOTTOM, &asset.name, body, theme.text.c());
    let file = asset.xml.as_deref().and_then(Path::file_name).unwrap_or_default().to_string_lossy();
    let sub = if place.is_empty() { file.into_owned() } else { format!("{place} · {file}") };
    painter.text(egui::pos2(x, rect.center().y + 1.0), egui::Align2::LEFT_TOP, sub, small, theme.text_weak.c());
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_mod_folder_is_reported_and_keeps_the_remembered_location() {
        let base = std::env::temp_dir().join(format!("betterge-new-mod-{}", std::process::id()));
        std::fs::create_dir_all(base.join("FS25_test")).unwrap();
        let settings = NewModSettings { folder: "bisher".into(), author: String::new(), textures: true };
        let mut d = Dialog::new(settings.clone(), &PathConfig::default());
        d.name = "FS25_test".into();
        d.create_in(base.clone(), &PathConfig::default());
        std::fs::remove_dir_all(&base).unwrap();
        assert!(!d.running);
        assert!(matches!(&d.status.0, Some((false, text)) if text.contains("FS25_test")));
        assert_eq!(d.settings, settings);
    }
}

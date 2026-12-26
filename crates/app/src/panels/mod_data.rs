//! Mod-Daten (Fenster → Mod-Daten): `modDesc.xml` des offenen Mods mit Texten je Sprache, Shop-Einträgen und Maps, dazu
//! eine schnelle Prüfung der Dateiverweise, das Packen als ZIP und der GIANTS TestRunner. Logik in `scene::mod_data`, hier nur UI.

mod test_run;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::mod_data::check::{Finding, Severity};
use scene::mod_data::pack::PackReport;
use scene::mod_data::{self as md, L10n, StoreItem, Xml, LANGUAGES, MAP_FILES};
use scene::{MapDocument, NodeId, SceneError};

use super::widgets::{self, group, Message, Thumb, Thumbs, FOOTER_BUTTON};
use crate::dialog::bar;
use crate::file_dialog::FileDialog;
use crate::theme::Theme;

const LABEL_WIDTH: f32 = 112.0;

/// Arbeit in einem eigenen Thread mit Fortschritt und Abbruch.
pub struct Job<T> {
    rx: Receiver<T>,
    pub done: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
    pub cancel: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    pub fn spawn(name: &str, ctx: &egui::Context, work: impl FnOnce(&AtomicUsize, &AtomicUsize, &AtomicBool) -> T + Send + 'static) -> Option<Job<T>> {
        let (tx, rx) = channel();
        let (done, total, cancel) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (d, t, c, ctx) = (done.clone(), total.clone(), cancel.clone(), ctx.clone());
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _ = tx.send(work(&d, &t, &c));
                ctx.request_repaint();
            })
            .ok()?;
        Some(Job { rx, done, total, cancel })
    }

    /// Ergebnis, sobald es da ist. `Some(None)`: Der Thread ist abgestürzt.
    pub fn poll(&self) -> Option<Option<T>> {
        match self.rx.try_recv() {
            Ok(v) => Some(Some(v)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

/// Nachfrage über der Fußleiste.
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Pack,
}

#[derive(Default)]
pub struct ModDataState {
    /// i3d, zu der die Mod-Daten gesucht wurden.
    opened_for: Option<Option<PathBuf>>,
    language: String,
    item: Option<NodeId>,
    map: Option<NodeId>,
    /// Text des Felds mit Fokus. Die XML bekommt jede Änderung sofort, der Puffer behält z. B. Leerzeichen am Ende.
    edit: Option<(egui::Id, String)>,
    /// Zählt Eingaben: Jedes Betreten eines Felds ist ein eigener Undo-Schritt.
    session: u64,
    /// Texte zu `$l10n_…`, neu geladen, sobald sich die modDesc ändert.
    l10n: Option<((usize, usize), L10n)>,
    checking: Option<Job<Result<Vec<Finding>, SceneError>>>,
    findings: Option<Vec<Finding>>,
    packing: Option<Job<Result<PackReport, SceneError>>>,
    ask: Option<Ask>,
    pub test: test_run::TestRun,
    status: Message,
    thumbs: Thumbs,
}

impl ModDataState {
    /// Andere Map geöffnet. Laufendes Packen geht weiter.
    pub fn reset(&mut self) {
        *self = Self { packing: self.packing.take(), test: std::mem::take(&mut self.test), ..Default::default() };
    }

    fn check(&mut self, ctx: &egui::Context, map: &MapDocument) {
        let Some(m) = map.mod_data() else { return };
        let (root, unsaved) = (m.root().to_path_buf(), map.unsaved_xml_files());
        self.checking = Job::spawn("mod-check", ctx, move |_, _, _| md::check::check(&root, &unsaved));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.test.poll(ctx, &mut self.status);
        if let Some(r) = self.checking.as_ref().and_then(Job::poll) {
            self.checking = None;
            match r {
                Some(Ok(f)) => self.findings = Some(f),
                Some(Err(e)) => self.status.fail(t!("Check: {e}")),
                None => self.status.fail(t!("Check crashed")),
            }
        }
        if let Some(r) = self.packing.as_ref().and_then(Job::poll) {
            self.packing = None;
            match r {
                Some(r) => self.status.report("ZIP", r, |r| {
                    let skipped = if r.skipped.is_empty() { String::new() } else { t!(", {} skipped ({})", r.skipped.len(), r.skipped.join(", ")) };
                    t!("{} file(s), {:.1} MB{skipped}", r.files, r.bytes as f64 / 1e6)
                }),
                None => self.status.fail(t!("Packing crashed")),
            }
        }
        if self.packing.is_some() || self.checking.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

fn button(icon: &str, text: &str) -> egui::Button<'static> {
    egui::Button::new(format!("{icon} {text}"))
}

/// Textfeld zum Wert `value`: gibt bei jeder Änderung den neuen Text und die Kennung des Undo-Schritts zurück.
fn text_field(ui: &mut egui::Ui, st: &mut ModDataState, key: &str, value: &str, rows: usize, width: f32) -> Option<(String, u64)> {
    let id = ui.id().with(egui::Id::new(key));
    let mut text = match &st.edit {
        Some((e, t)) if *e == id => t.clone(),
        _ => value.to_string(),
    };
    let edit = if rows > 1 { egui::TextEdit::multiline(&mut text).desired_rows(rows) } else { egui::TextEdit::singleline(&mut text) };
    let r = ui.add(edit.id(id).desired_width(width));
    if r.gained_focus() {
        st.session += 1;
    }
    if r.has_focus() {
        st.edit = Some((id, text.clone()));
    } else if st.edit.as_ref().is_some_and(|e| e.0 == id) {
        st.edit = None;
    }
    r.changed().then(|| (text, egui::Id::new((id, st.session)).value()))
}

/// Formularzeile mit einzeiligem Textfeld.
fn text_row(ui: &mut egui::Ui, st: &mut ModDataState, label: &str, tip: &str, value: &str) -> Option<(String, u64)> {
    widgets::form_row(ui, LABEL_WIDTH, label, tip, |ui| text_field(ui, st, label, value, 1, f32::INFINITY)).map(|(t, m)| (t.trim().to_string(), m))
}

/// Textfeld für einen Dateiverweis mit Auswahl; `ext` = erlaubte Endungen.
fn file_row(ui: &mut egui::Ui, st: &mut ModDataState, map: &MapDocument, label: &str, tip: &str, value: &str, ext: &[&str]) -> Option<(String, u64)> {
    widgets::form_row(ui, LABEL_WIDTH, label, tip, |ui| {
        let width = (ui.available_width() - 40.0).max(60.0);
        let typed = text_field(ui, st, label, value, 1, width).map(|(t, m)| (t.trim().to_string(), m));
        if ui.button(icons::FOLDER_OPEN).on_hover_text(t!("Choose file in the mod folder")).clicked() {
            if let Some(v) = pick_file(st, map, label, ext) {
                st.edit = None;
                st.session += 1;
                return Some((v, st.session));
            }
        }
        typed
    })
}

/// Datei im Mod wählen; außerhalb ist nicht erlaubt, weil der Verweis sonst nur auf diesem PC gilt.
fn pick_file(st: &mut ModDataState, map: &MapDocument, title: &str, ext: &[&str]) -> Option<String> {
    let m = map.mod_data()?;
    let dialog = FileDialog::new().set_title(title).add_filter(ext.join(", "), ext);
    let file = crate::file_dialog::with_dir(dialog, m.root()).pick_file()?;
    let r = m.reference(&file);
    if r.is_none() {
        st.status.fail(t!("{} is not in the mod folder. Copy it there first.", file.display()));
    }
    r
}

/// Bilddatei zu einem Verweis (oft `.png` geschrieben, als `.dds` ausgeliefert).
fn image_file(map: &MapDocument, reference: &str) -> Option<PathBuf> {
    let path = if reference.starts_with("$data") { map.path_config().resolve(Path::new(""), reference) } else { map.mod_data()?.file(reference)? };
    [path.with_extension("dds"), path].into_iter().find(|p| p.is_file())
}

fn picture(ui: &mut egui::Ui, st: &mut ModDataState, map: &MapDocument, reference: &str) {
    let size = vec2(72.0, 72.0);
    let Some(file) = image_file(map, reference) else {
        if !reference.is_empty() {
            widgets::form_row(ui, LABEL_WIDTH, "", "", |ui| ui.label(RichText::new(t!("{} File missing", icons::WARNING)).weak()));
        }
        return;
    };
    widgets::form_row(ui, LABEL_WIDTH, "", "", |ui| match st.thumbs.get(ui.ctx(), &file, crate::asset_preview::image) {
        Thumb::Ready(t) => {
            ui.add(egui::Image::new((t, size))).on_hover_text(file.display().to_string());
        }
        Thumb::Pending => {
            ui.allocate_ui(size, |ui| ui.spinner());
        }
        Thumb::Missing => hint(ui, t!("Image not readable")),
    });
}

fn language_name(code: &str) -> String {
    match LANGUAGES.iter().find(|l| l.0 == code) {
        Some((_, name)) => format!("{} ({code})", i18n::tr(name)),
        None if code.is_empty() => t!("All languages").into(),
        None => code.to_string(),
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut ModDataState, map: Option<&mut MapDocument>, theme: &Theme) {
    let Some(map) = map else {
        ui.centered_and_justified(|ui| hint(ui, t!("No I3D loaded")));
        return;
    };
    let path = map.path().map(Path::to_path_buf);
    if st.opened_for.as_ref() != Some(&path) {
        let root = path.as_deref().and_then(scene::paths::mod_root);
        if map.mod_data().map(|m| m.root().to_path_buf()) != root {
            match map.open_mod_data() {
                Ok((_, errors)) => errors.into_iter().for_each(|e| st.status.fail(e)),
                Err(e) => st.status.fail(e.to_string()),
            }
        } else {
            // Von „Placeables der Map“ schon geladen
            map.load_store_xmls().into_iter().for_each(|e| st.status.fail(e));
        }
        st.opened_for = Some(path);
        st.findings = None;
        st.check(ui.ctx(), map);
    }
    if map.mod_data().is_none() {
        ui.centered_and_justified(|ui| match &st.status.0 {
            Some((false, e)) => {
                ui.label(RichText::new(e).color(theme.error.c()));
            }
            _ => hint(ui, t!("The I3D does not belong to a mod.\nThere is no modDesc.xml in its folder or above.")),
        });
        return;
    }
    // Nach dem Wechsel aus einem anderen Programm fremde Änderungen übernehmen
    if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
        map.refresh_xml_files();
    }
    st.poll(ui.ctx());

    egui::Panel::bottom("mod_data_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, map, theme));
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        header(ui, st, map, theme);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.push_id("general", |ui| general(ui, st, map, theme));
            ui.push_id("texts", |ui| texts(ui, st, map, theme));
            ui.push_id("store", |ui| store(ui, st, map, theme));
            ui.push_id("maps", |ui| maps(ui, st, map, theme));
            ui.push_id("check", |ui| check(ui, st, map, theme));
            ui.push_id("test", |ui| st.test.results(ui, &mut st.status, theme));
        });
    });
}

/// Dateien, die ein anderes Programm geändert hat, obwohl es hier ungespeicherte Änderungen gibt. `true`: entschieden.
pub(super) fn conflicts(ui: &mut egui::Ui, map: &mut MapDocument, status: &mut Message, theme: &Theme) -> bool {
    let mut done = false;
    for p in map.xml_conflicts() {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        ui.label(RichText::new(t!("{} {name} was changed outside, there are unsaved changes here.", icons::WARNING)).color(theme.warn.c()));
        ui.horizontal(|ui| {
            let disk = ui.button(t!("Reload file")).on_hover_text(t!("Discards your own changes to this file.")).clicked();
            let own = ui.button(t!("Keep own version")).on_hover_text(t!("The next save replaces the file.")).clicked();
            if disk || own {
                let r = map.resolve_xml_conflict(&p, disk);
                status.report(&name, r, |_| if disk { t!("reloaded").into() } else { t!("own version stays").into() });
                done = true;
            }
        });
    }
    done
}

fn header(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, theme: &Theme) {
    let Some(m) = map.mod_data() else { return };
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} {}", icons::PACKAGE, m.name())).strong()).on_hover_text(m.root().display().to_string());
        if map.xml_files_dirty() {
            ui.label(RichText::new(icons::FLOPPY_DISK).color(theme.warn.c())).on_hover_text(t!("Unsaved changes – saved with Ctrl+S"));
        }
    });
    if conflicts(ui, map, &mut st.status, theme) {
        st.edit = None;
    }
    ui.add_space(4.0);
}

/// Änderung an der modDesc, Fehler in die Statuszeile.
fn edit_desc(st: &mut ModDataState, map: &mut MapDocument, label: &str, merge: u64, f: impl FnOnce(&mut Xml) -> Result<(), SceneError>) {
    if let Err(e) = map.edit_mod_desc(label, Some(merge), f) {
        st.status.fail(format!("{label}: {e}"));
    }
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

fn general(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, theme: &Theme) {
    let Some(d) = map.mod_desc() else { return };
    let r = d.root();
    let [author, version, icon] = ["author", "version", "iconFilename"].map(|t| md::child_text(d, r, t));
    let desc_version = md::attribute(d, r, "descVersion");
    let mut multiplayer = d.find(r, "multiplayer").is_some_and(|n| md::attribute(d, n, "supported") == "true");
    group(ui, theme, t!("General"), |ui| {
        if let Some((v, m)) = text_row(ui, st, t!("Author"), "", &author) {
            edit_desc(st, map, t!("Author"), m, |d| md::set_child_text(d, d.root(), "author", &v));
        }
        if let Some((v, m)) = text_row(ui, st, "Version", t!("Four numbers like 1.0.0.0. An update in the ModHub needs a higher version."), &version) {
            edit_desc(st, map, "Version", m, |d| md::set_child_text(d, d.root(), "version", &v));
        }
        if let Some((v, m)) = text_row(ui, st, "descVersion", t!("Version of the mod format. The game rejects mods with a higher number than its own."), &desc_version) {
            edit_desc(st, map, "descVersion", m, |d| {
                md::set_attribute(d, d.root(), "descVersion", &digits(&v));
                Ok(())
            });
        }
        if let Some((v, m)) = file_row(ui, st, map, t!("Icon"), t!("Image in the mod list, 512 × 512. For a .png the game also loads the .dds with the same name."), &icon, &["dds", "png"]) {
            edit_desc(st, map, t!("Icon"), m, |d| md::set_child_text(d, d.root(), "iconFilename", &v));
        }
        picture(ui, st, map, &icon);
        if ui.checkbox(&mut multiplayer, t!("Multiplayer")).on_hover_text(t!("Unchecked, the game offers the mod only in single player.")).changed() {
            st.session += 1;
            edit_desc(st, map, t!("Multiplayer"), st.session, |d| md::set_multiplayer(d, multiplayer));
        }
    });
}

fn text_of(list: &[(String, String)], lang: &str) -> String {
    list.iter().find(|l| l.0 == lang).map(|l| l.1.clone()).unwrap_or_default()
}

fn texts(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, theme: &Theme) {
    let Some(d) = map.mod_desc() else { return };
    let (title, description) = (md::localized(d, d.root(), "title"), md::localized(d, d.root(), "description"));
    let mut languages: Vec<String> = Vec::new();
    for (l, _) in title.iter().chain(&description) {
        if !languages.contains(l) {
            languages.push(l.clone());
        }
    }
    if languages.is_empty() {
        languages.push("en".into());
    }
    if !languages.contains(&st.language) {
        st.language = [i18n::language().code(), "en"].iter().find(|l| languages.iter().any(|x| x == *l)).map_or(languages[0].clone(), |l| l.to_string());
    }
    group(ui, theme, t!("Title and description"), |ui| {
        ui.horizontal_wrapped(|ui| {
            for l in &languages {
                let label = if l.is_empty() { t!("all") } else { l };
                if ui.selectable_label(st.language == *l, label).on_hover_text(language_name(l)).clicked() {
                    st.language = l.clone();
                    st.edit = None;
                }
            }
            ui.menu_button(icons::PLUS, |ui| {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (code, _) in LANGUAGES.iter().filter(|(c, _)| !languages.iter().any(|l| l == c)) {
                        if ui.button(language_name(code)).clicked() {
                            st.session += 1;
                            edit_desc(st, map, t!("Add language"), st.session, |d| {
                                md::set_localized(d, d.root(), "title", code, Some(""))?;
                                md::set_localized(d, d.root(), "description", code, Some(""))
                            });
                            st.language = code.to_string();
                            ui.close();
                        }
                    }
                });
            })
            .response
            .on_hover_text(t!("Add language. If a language is missing, the game shows the English text."));
            let removable = languages.len() > 1 && !st.language.is_empty();
            if ui.add_enabled(removable, egui::Button::new(icons::TRASH)).on_hover_text(t!("Remove {}", language_name(&st.language))).clicked() {
                let l = st.language.clone();
                st.session += 1;
                edit_desc(st, map, t!("Remove language"), st.session, |d| {
                    md::set_localized(d, d.root(), "title", &l, None)?;
                    md::set_localized(d, d.root(), "description", &l, None)
                });
            }
        });
        let l = st.language.clone();
        ui.push_id(&l, |ui| {
            if let Some((v, m)) = text_row(ui, st, t!("Title"), "", &text_of(&title, &l)) {
                edit_desc(st, map, t!("Title"), m, |d| md::set_localized(d, d.root(), "title", &l, Some(&v)));
            }
            hint(ui, t!("Description"));
            if let Some((v, m)) = text_field(ui, st, t!("Description"), &text_of(&description, &l), 6, f32::INFINITY) {
                edit_desc(st, map, t!("Description"), m, |d| md::set_localized(d, d.root(), "description", &l, Some(&v)));
            }
        });
    });
}

/// Zeile einer Liste: Name links, Angaben rechts.
fn entry(ui: &mut egui::Ui, theme: &Theme, selected: bool, name: &str, info: &str, bad: bool) -> egui::Response {
    let (rect, resp) = widgets::list_row(ui, 22.0, selected, egui::Color32::TRANSPARENT, theme);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let right = ui.painter().with_clip_rect(rect).text(rect.right_center() - vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, info, font.clone(), theme.text_weak.c());
    let left = egui::Rect::from_min_max(rect.min, egui::pos2((right.left() - 8.0).max(rect.left() + 60.0), rect.bottom()));
    let color = if bad { theme.error.c() } else { theme.text.c() };
    ui.painter().with_clip_rect(left).text(rect.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, name, font, color);
    resp
}

/// Schaltflächen unter einer Liste. Gibt „Hinzufügen“ zurück, den Rest erledigt sie selbst.
fn list_buttons(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, selected: Option<NodeId>, index: Option<usize>, count: usize, what: &str) -> bool {
    ui.horizontal_wrapped(|ui| {
        let add = ui.add(button(icons::PLUS, t!("Add…"))).on_hover_text(t!("Create {what} with an XML from the mod folder")).clicked();
        let mut result = None;
        if ui.add_enabled(selected.is_some(), button(icons::TRASH, t!("Remove"))).on_hover_text(t!("Only removes the entry from the modDesc.xml, the files stay.")).clicked() {
            result = selected.map(|el| map.remove_mod_entry(el, &t!("Remove {what}")));
        }
        if ui.add_enabled(index.is_some_and(|i| i > 0), egui::Button::new(icons::ARROW_UP)).on_hover_text(t!("Upward")).clicked() {
            result = selected.map(|el| map.move_mod_entry(el, false));
        }
        if ui.add_enabled(index.is_some_and(|i| i + 1 < count), egui::Button::new(icons::ARROW_DOWN)).on_hover_text(t!("Downward")).clicked() {
            result = selected.map(|el| map.move_mod_entry(el, true));
        }
        if let Some(Err(e)) = result {
            st.status.fail(format!("{what}: {e}"));
        }
        add
    })
    .inner
}

fn store(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, theme: &Theme) {
    let items = map.store_items();
    let state = map.mod_desc().map_or((0, 0), |d| (d.slot_count(), d.text_len()));
    if st.l10n.as_ref().is_none_or(|l| l.0 != state) && st.edit.is_none() {
        st.l10n = Some((state, L10n::load(map)));
    }
    let l10n = st.l10n.as_ref().map(|l| l.1.clone()).unwrap_or_default();
    let index = st.item.and_then(|n| items.iter().position(|i| i.el == n));
    group(ui, theme, &t!("Shop entries ({})", items.len()), |ui| {
        if items.is_empty() {
            hint(ui, t!("No entries yet. An entry is the XML of a vehicle, building or item."));
        }
        egui::ScrollArea::vertical().id_salt("items").max_height(154.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, item) in items.iter().enumerate() {
                let data = map.store_data(item);
                let missing = item.path.as_ref().is_some_and(|p| map.mod_xml(p).is_none());
                let name = data.as_ref().and_then(|d| l10n.show(&d.name)).unwrap_or_else(|| item.xml.clone());
                let info = match &data {
                    Some(d) => format!("{} · {} €", d.category, d.price),
                    None if missing => t!("File missing").into(),
                    None => String::new(),
                };
                if entry(ui, theme, index == Some(i), &name, &info, missing).on_hover_text(&item.xml).clicked() {
                    st.item = Some(item.el);
                    st.edit = None;
                }
            }
        });
        if list_buttons(ui, st, map, st.item.filter(|_| index.is_some()), index, items.len(), t!("Shop entry")) {
            if let Some(xml) = pick_file(st, map, t!("Choose shop XML"), &["xml"]) {
                let r = map.add_store_item(&xml);
                st.status.report(t!("Shop entry"), r, |_| t!("{xml} added"));
                st.item = map.store_items().last().map(|i| i.el).or(st.item);
            }
        }
        if let Some(item) = index.map(|i| items[i].clone()) {
            ui.separator();
            ui.push_id(item.el, |ui| store_item(ui, st, map, &item, &l10n));
        }
    });
}

fn store_item(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, item: &StoreItem, l10n: &L10n) {
    if let Some((v, m)) = file_row(ui, st, map, "XML", t!("Path from the mod folder"), &item.xml, &["xml"]) {
        let el = item.el;
        edit_desc(st, map, "Shop-XML", m, |d| {
            d.set(el, "xmlFilename", &v);
            Ok(())
        });
        map.load_store_xmls().into_iter().for_each(|e| st.status.fail(e));
        return;
    }
    let Some(data) = map.store_data(item) else {
        hint(ui, match &item.path {
            None => t!("The entry belongs to the base game and cannot be edited here."),
            Some(p) if map.mod_xml(p).is_none() => t!("The XML is missing or not readable."),
            Some(_) => t!("The XML has no <storeData> section (e.g. because it extends another XML)."),
        });
        return;
    };
    let edit = |st: &mut ModDataState, map: &mut MapDocument, label: &str, merge: u64, f: &dyn Fn(&mut Xml, NodeId) -> Result<(), SceneError>| {
        if let Err(e) = map.edit_store_data(item, label, Some(merge), f) {
            st.status.fail(format!("{label}: {e}"));
        }
    };
    let names = if data.name.is_empty() { vec![(String::new(), String::new())] } else { data.name.clone() };
    for (lang, text) in &names {
        let label = if lang.is_empty() { "Name".to_string() } else { t!("Name ({lang})") };
        let shown = l10n.show(&[(String::new(), text.clone())]).filter(|s| s != text);
        let tip = shown.map_or(t!("Name in the shop. “$l10n_…” refers to a text in the language files.").to_string(), |s| t!("Text from the language files: {s}"));
        if let Some((v, m)) = text_row(ui, st, &label, &tip, text) {
            edit(st, map, t!("Shop name"), m, &|d, s| md::set_localized(d, s, "name", lang, Some(&v)));
        }
    }
    if let Some((v, m)) = text_row(ui, st, t!("Price (€)"), "", &data.price) {
        edit(st, map, t!("Price"), m, &|d, s| md::set_child_text(d, s, "price", &digits(&v)));
    }
    if let Some((v, m)) = text_row(ui, st, t!("Category"), t!("Name of the shop category, e.g. tractorsM or sheds. Separate several with spaces."), &data.category) {
        edit(st, map, t!("Category"), m, &|d, s| md::set_child_text(d, s, "category", &v));
    }
    if let Some((v, m)) = file_row(ui, st, map, t!("Image"), t!("Shop image, 512 × 512"), &data.image, &["dds", "png"]) {
        edit(st, map, t!("Shop image"), m, &|d, s| md::set_child_text(d, s, "image", &v));
    }
    picture(ui, st, map, &data.image);
}

fn maps(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, theme: &Theme) {
    let list = map.mod_maps();
    let index = st.map.and_then(|n| list.iter().position(|i| i.el == n));
    group(ui, theme, &t!("Maps ({})", list.len()), |ui| {
        for (i, m) in list.iter().enumerate() {
            let title = m.title.iter().find(|t| t.0 == i18n::language().code()).or(m.title.first()).map_or(m.id.as_str(), |t| &t.1);
            if entry(ui, theme, index == Some(i), title, &m.id, false).clicked() {
                st.map = Some(m.el);
                st.edit = None;
            }
        }
        if list_buttons(ui, st, map, st.map.filter(|_| index.is_some()), index, list.len(), "Map") {
            if let Some(xml) = pick_file(st, map, t!("Choose map XML"), &["xml"]) {
                let stem = Path::new(&xml).file_stem().unwrap_or_default().to_string_lossy();
                let id: String = stem.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                let r = map.add_mod_map(&id, &xml);
                st.status.report("Map", r, |_| t!("“{id}” added"));
                st.map = map.mod_maps().last().map(|m| m.el).or(st.map);
            }
        }
        let Some(m) = index.map(|i| list[i].clone()) else { return };
        ui.separator();
        ui.push_id(m.el, |ui| {
            let el = m.el;
            let mut attribute = |ui: &mut egui::Ui, st: &mut ModDataState, label: &str, name: &str, value: &str, file: bool| {
                let tip = if name == "id" { t!("Savegames remember the map by this ID. Do not change it once the map is published.") } else { name };
                let r = if file { file_row(ui, st, map, label, tip, value, &["xml"]) } else { text_row(ui, st, label, tip, value) };
                if let Some((v, merge)) = r {
                    edit_desc(st, map, label, merge, |d| {
                        md::set_attribute(d, el, name, &v);
                        Ok(())
                    });
                }
            };
            attribute(ui, st, t!("Id"), "id", &m.id, false);
            for ((name, label), value) in MAP_FILES.iter().zip(&m.files) {
                attribute(ui, st, i18n::tr(label), name, value, true);
            }
            for (lang, text) in &m.title {
                let label = if lang.is_empty() { t!("Title").to_string() } else { t!("Title ({lang})") };
                if let Some((v, merge)) = text_row(ui, st, &label, "", text) {
                    edit_desc(st, map, t!("Map title"), merge, |d| md::set_localized(d, el, "title", lang, Some(&v)));
                }
            }
            if let Some((v, merge)) = file_row(ui, st, map, t!("Preview image"), t!("Image in the map selection"), &m.icon, &["dds", "png"]) {
                edit_desc(st, map, t!("Preview image"), merge, |d| md::set_child_text(d, el, "iconFilename", &v));
            }
            picture(ui, st, map, &m.icon);
        });
    });
}

/// XML und HTML im Standardprogramm öffnen, alles andere im Explorer markieren (eine i3d würde sonst den GIANTS Editor starten).
pub fn open_file(path: &Path) -> std::io::Result<()> {
    if crate::background::blocked(t!("File in Explorer")) {
        return Ok(());
    }
    let native = crate::file_dialog::native_dir(path);
    let mut cmd = std::process::Command::new("explorer");
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml") || e.eq_ignore_ascii_case("html")) {
        cmd.arg(native);
    } else {
        cmd.arg("/select,").arg(native);
    }
    cmd.spawn().map(|_| ())
}

/// Ergebniszeile mit Symbol; Klick öffnet die Datei.
pub fn finding(ui: &mut egui::Ui, theme: &Theme, error: bool, text: &str, file: Option<&Path>, root: &Path) -> Option<std::io::Error> {
    let (icon, color) = if error { (icons::X_CIRCLE, theme.error.c()) } else { (icons::WARNING, theme.warn.c()) };
    let rel = file.map(|f| f.strip_prefix(root).unwrap_or(f).display().to_string());
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon).color(color));
        let mut job = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Body.resolve(ui.style());
        job.append(text, 0.0, egui::TextFormat::simple(font.clone(), theme.text.c()));
        if let Some(rel) = &rel {
            job.append(&format!("  {rel}"), 0.0, egui::TextFormat::simple(font, theme.text_weak.c()));
        }
        let sense = if file.is_some() { egui::Sense::click() } else { egui::Sense::hover() };
        let r = ui.add(egui::Label::new(job).wrap().selectable(false).sense(sense));
        let file = file?;
        r.on_hover_text(t!("Click: open file\n{}", file.display())).clicked().then(|| open_file(file).err()).flatten()
    })
    .inner
}

fn check(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, theme: &Theme) {
    let root = map.mod_data().map(|m| m.root().to_path_buf()).unwrap_or_default();
    group(ui, theme, t!("File check"), |ui| {
        ui.horizontal_wrapped(|ui| {
            let busy = st.checking.is_some();
            if ui.add_enabled(!busy, button(icons::ARROWS_CLOCKWISE, t!("Check again"))).on_hover_text(t!("Checks mod name, required entries and all file references starting from the modDesc.xml, including unsaved changes.")).clicked() {
                st.check(ui.ctx(), map);
            }
            if busy {
                ui.spinner();
            } else if let Some(f) = &st.findings {
                let errors = f.iter().filter(|f| f.severity == Severity::Error).count();
                ui.label(RichText::new(if f.is_empty() { t!("Nothing found").to_string() } else { t!("{errors} errors, {} warning(s)", f.len() - errors) }).weak());
            }
        });
        let mut failed = None;
        egui::ScrollArea::vertical().id_salt("findings").max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
            for f in st.findings.iter().flatten() {
                failed = finding(ui, theme, f.severity == Severity::Error, &f.text, f.file.as_deref(), &root).or(failed.take());
            }
        });
        if let Some(e) = failed {
            st.status.fail(t!("Open file: {e}"));
        }
    });
}

fn footer(ui: &mut egui::Ui, st: &mut ModDataState, map: &mut MapDocument, theme: &Theme) {
    let wide = |text: &str| egui::Button::new(text.to_string()).min_size(vec2(FOOTER_BUTTON, 0.0));
    if let Some(ask) = st.ask {
        let Ask::Pack = ask;
        let text = t!("There are unsaved changes. Only the saved version goes into the ZIP; save with Ctrl+S first.");
        let unsaved = map.is_modified();
        if unsaved {
            ui.label(RichText::new(format!("{} {text}", icons::WARNING)).color(theme.warn.c()));
        }
        button_row(ui, |ui| {
            let go = ui.add(theme.primary_button(if unsaved { t!("Pack anyway") } else { t!("Continue") }).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked();
            if ui.add(wide(t!("Cancel"))).clicked() {
                st.ask = None;
            }
            if go {
                st.ask = None;
                pack(ui.ctx(), st, map);
            }
        });
        return;
    }
    if let Some(job) = &st.packing {
        let (done, total) = (job.done.load(Ordering::Relaxed), job.total.load(Ordering::Relaxed));
        ui.horizontal(|ui| {
            ui.label(t!("Packing: {done} of {total} files"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(wide(t!("Cancel"))).clicked() {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            });
        });
        return;
    }
    if st.test.footer(ui, map, theme) {
        return;
    }
    st.status.show_in_footer(ui, theme, t!("Changes are written to the files with Ctrl+S."));
    button_row(ui, |ui| {
        st.test.button(ui, theme);
        let r = ui.add(wide(t!("Pack as ZIP…")));
        if r.on_hover_text(t!("Packs the mod folder. The name of the ZIP is the name of the mod in the game.")).clicked() {
            if map.is_modified() {
                st.ask = Some(Ask::Pack);
            } else {
                pack(ui.ctx(), st, map);
            }
        }
    });
}

/// Rechtsbündige Knöpfe in genau einer Zeile. Ohne `horizontal` füllt das Layout die bisherige Höhe der Leiste, die dann
/// nach einer Nachfrage nicht mehr schrumpft.
fn button_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add));
}

/// Ziel wählen und im Hintergrund packen. Eine vorhandene ZIP bestätigt der Nutzer im Dateidialog.
fn pack(ctx: &egui::Context, st: &mut ModDataState, map: &MapDocument) {
    let Some(m) = map.mod_data() else { return };
    let dialog = FileDialog::new().set_title(t!("Save mod as ZIP")).add_filter("ZIP", &["zip"]).set_file_name(format!("{}.zip", m.name()));
    let Some(target) = crate::file_dialog::with_dir(dialog, m.root().parent().unwrap_or(m.root())).save_file() else { return };
    if let Err(e) = scene::new_mod::check_name(&target.file_stem().unwrap_or_default().to_string_lossy()) {
        return st.status.fail(t!("ZIP not packed. {e}"));
    }
    let (root, paths) = (m.root().to_path_buf(), map.path_config().clone());
    st.packing = Job::spawn("mod-pack", ctx, move |done, total, cancel| {
        md::pack::pack(&root, &target, true, &paths, |d, t| {
            done.store(d, Ordering::Relaxed);
            total.store(t, Ordering::Relaxed);
            !cancel.load(Ordering::Relaxed)
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_reaches_the_xml_at_once_and_is_one_undo_step() {
        let base = std::env::temp_dir().join(format!("bge-mod-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("FS25_panel");
        std::fs::create_dir_all(&dir).unwrap();
        let desc = "<modDesc descVersion=\"100\">\n    <author>Max</author>\n    <title>\n        <en>T</en>\n    </title>\n    <storeItems>\n        <storeItem xmlFilename=\"a.xml\"/>\n    </storeItems>\n</modDesc>\n";
        std::fs::write(dir.join("modDesc.xml"), desc).unwrap();
        std::fs::write(dir.join("a.xml"), "<placeable><storeData><name>N</name><price>5</price></storeData></placeable>").unwrap();
        std::fs::write(dir.join("a.i3d"), "<i3D name=\"a\" version=\"1.6\"><Scene/></i3D>").unwrap();
        let opts = scene::OpenOptions { paths: scene::PathConfig::with_game_dir("C:/nonexistent"), load_shapes: false };
        let mut map = MapDocument::open_with(dir.join("a.i3d"), opts).unwrap();

        let ctx = egui::Context::default();
        let theme = Theme::default();
        theme.apply(&ctx);
        let mut st = ModDataState::default();
        let frame = |st: &mut ModDataState, map: &mut MapDocument, events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(460.0, 900.0)));
            let _ = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |root| ui(root, st, Some(map), &theme));
        };
        let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut st, &mut map, Vec::new());
        assert!(map.mod_data().is_some() && !map.is_modified(), "Öffnen ändert nichts");
        st.item = Some(map.store_items()[0].el);
        // mit Tab zum Feld „Autor“
        for _ in 0..20 {
            frame(&mut st, &mut map, vec![tab(true), tab(false)]);
            frame(&mut st, &mut map, Vec::new());
            if st.edit.as_ref().is_some_and(|e| e.1 == "Max") {
                break;
            }
        }
        let author = |map: &MapDocument| md::child_text(map.mod_desc().unwrap(), map.mod_desc().unwrap().root(), "author");
        for text in [" ", "M", "."] {
            frame(&mut st, &mut map, vec![egui::Event::Text(text.into())]);
        }
        let typed = author(&map);
        assert!(typed.contains("M.") && typed != "Max" && map.xml_files_dirty(), "{typed}");
        frame(&mut st, &mut map, vec![tab(true), tab(false)]);
        frame(&mut st, &mut map, Vec::new());
        assert!(map.undo());
        assert_eq!((author(&map).as_str(), map.can_undo(), map.is_modified()), ("Max", false, false));
        map.save_xml_files().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("modDesc.xml")).unwrap(), desc);
        let _ = std::fs::remove_dir_all(&base);
    }
}

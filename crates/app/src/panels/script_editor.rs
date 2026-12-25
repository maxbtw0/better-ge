//! Fenster „Script Editor“: links alle Skripte als Baum (Standard- und Nutzerskripte), rechts der Python-Code mit
//! Einfärbung, Syntaxprüfung, Gegenklammern und Vervollständigung. Standardskripte stecken in der EXE und sind nur
//! lesbar; „Als eigenes Skript kopieren“ legt eine bearbeitbare Kopie an.

mod code;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self,
    text::{CCursor, CCursorRange, LayoutJob, TextFormat},
    text_edit::TextEditState,
    Event, EventFilter, Key, RichText,
};
use egui_phosphor::regular as icons;
use scripting::editor::{Completion, SyntaxError};
use scripting::{Script, ScriptFolder};

use super::widgets::{list_row, Message, FOOTER_BUTTON};
use crate::keybinds::{Command, Keybinds};
use crate::scripts::ScriptList;
use crate::theme::Theme;
use code::Edit;

/// Wartezeit nach dem letzten Tastendruck bis zur Syntaxprüfung.
const CHECK_DELAY: f64 = 0.3;
const POPUP_ROWS: f32 = 9.0;

/// Ein geöffnetes Skript. Ungespeicherte Änderungen bleiben beim Wechsel zu einem anderen Skript erhalten.
struct Doc {
    script: Script,
    text: String,
    /// Stand der Datei (Zeilenenden als `\n`).
    saved: String,
    crlf: bool,
    error: Option<SyntaxError>,
    /// Zeitpunkt der nächsten Syntaxprüfung.
    check_at: Option<f64>,
    /// Die Datei wurde außerhalb geändert, während hier Ungespeichertes steht.
    conflict: bool,
    job: Option<(String, Theme, LayoutJob)>,
}

impl Doc {
    fn new(script: &Script) -> Doc {
        let text = normalize(&script.source);
        Doc { script: script.clone(), saved: text.clone(), text, crlf: script.source.contains("\r\n"), error: None, check_at: Some(0.0), conflict: false, job: None }
    }

    fn modified(&self) -> bool {
        self.text != self.saved
    }

    fn id(&self) -> egui::Id {
        egui::Id::new(("script-editor-text", key(&self.script)))
    }

    /// Schreibt die Datei. Wurde sie außerhalb geändert, erst beim zweiten Mal.
    fn save(&mut self) -> Result<(), String> {
        let Some(path) = &self.script.path else { return Ok(()) };
        let error = |e: std::io::Error| format!("{}: {e}", path.display());
        match std::fs::read(path) {
            Ok(disk) if !self.conflict && normalize(&String::from_utf8_lossy(&disk)) != self.saved => {
                self.conflict = true;
                return Err("Die Datei wurde außerhalb geändert. Noch einmal speichern überschreibt sie.".into());
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(error(e)),
            _ => {}
        }
        let out = if self.crlf { self.text.replace('\n', "\r\n") } else { self.text.clone() };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(error)?;
        }
        std::fs::write(path, out).map_err(error)?;
        self.saved.clone_from(&self.text);
        self.conflict = false;
        Ok(())
    }
}

/// Offene Vorschlagsliste.
struct Popup {
    items: Vec<Completion>,
    selected: usize,
    /// Beginn des Worts, das ersetzt wird (Byte).
    from: usize,
    rect: egui::Rect,
    scroll: bool,
}

#[derive(Default)]
pub struct ScriptEditorState {
    list: ScriptList,
    docs: Vec<Doc>,
    /// Schlüssel des angezeigten Skripts.
    current: Option<String>,
    /// Eingabe für ein neues Skript: Zielordner und Name.
    new: Option<(PathBuf, String)>,
    popup: Option<Popup>,
    /// Zu dieser Stelle (Byte) springen.
    jump: Option<usize>,
    pub status: Message,
    /// Skript, das der Editor nach dem Zeichnen ausführen soll.
    pub run: Option<Script>,
}

impl ScriptEditorState {
    /// Anzahl der Skripte mit ungespeicherten Änderungen.
    pub fn unsaved(&self) -> usize {
        self.docs.iter().filter(|d| d.modified()).count()
    }

    pub fn save_all(&mut self) -> Result<(), String> {
        for d in self.docs.iter_mut().filter(|d| d.modified()) {
            d.save().map_err(|e| format!("Skript „{}“ nicht gespeichert: {e}", d.script.name))?;
        }
        Ok(())
    }

    fn open(&mut self, script: &Script) {
        let k = key(script);
        if !self.docs.iter().any(|d| key(&d.script) == k) {
            self.docs.push(Doc::new(script));
        }
        self.current = Some(k);
        self.popup = None;
        self.status = Message::default();
    }

    fn doc(&mut self) -> Option<&mut Doc> {
        let k = self.current.as_ref()?;
        self.docs.iter_mut().find(|d| key(&d.script) == *k)
    }

    /// Außerhalb geänderte Dateien übernehmen, solange hier nichts Ungespeichertes steht.
    fn follow_files(&mut self, folder: &ScriptFolder) {
        for s in &folder.scripts {
            let Some(d) = self.docs.iter_mut().find(|d| d.script.path == s.path) else { continue };
            let disk = normalize(&s.source);
            if disk != d.saved && !d.modified() {
                *d = Doc::new(s);
                self.popup = None;
            }
        }
        folder.folders.iter().for_each(|f| self.follow_files(f));
    }

    fn create(&mut self, dir: &Path, name: &str, source: Option<&str>) {
        let name = name.trim();
        let result = (|| -> std::io::Result<Script> {
            std::fs::create_dir_all(dir)?;
            let stem = file_stem(name);
            let path = (1..).map(|i| dir.join(if i == 1 { format!("{stem}.py") } else { format!("{stem}_{i}.py") })).find(|p| !p.exists()).expect("unendlich");
            let source = source.map_or_else(|| template(name), str::to_string);
            std::fs::write(&path, &source)?;
            Ok(Script::from_source(source, &stem, Some(path)))
        })();
        match result {
            Ok(s) => {
                self.list = Default::default();
                self.open(&s);
                self.jump = Some(s.source.len());
                self.status.ok(format!("Angelegt: {}", s.path.as_deref().unwrap_or(dir).display()));
            }
            Err(e) => self.status.fail(format!("{}: {e}", dir.display())),
        }
    }

    fn save(&mut self) {
        let Some(d) = self.doc().filter(|d| d.script.path.is_some()) else { return };
        let result = d.save();
        if result.is_ok() {
            // Name und Beschreibung stehen in den Kopfzeilen.
            let stem = d.script.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            d.script = Script { folder: d.script.folder.clone(), ..Script::from_source(d.text.clone(), &stem, d.script.path.clone()) };
            let name = d.script.name.clone();
            self.list = Default::default();
            self.status.ok(format!("Skript „{name}“ gespeichert"));
        }
        if let Err(e) = result {
            self.status.fail(e);
        }
    }

    /// Führt den angezeigten Stand aus, auch ungespeichert. Mit Syntaxfehler springt der Cursor stattdessen dorthin.
    fn execute(&mut self) {
        let Some(d) = self.doc() else { return };
        d.error = scripting::editor::check_syntax(&d.text);
        if let Some(e) = &d.error {
            self.jump = Some(code::error_range(&d.text, e).start);
            return;
        }
        self.run = Some(Script { source: d.text.clone(), ..d.script.clone() });
    }
}

fn key(s: &Script) -> String {
    s.path.as_ref().map_or_else(|| format!("{}/{}", s.folder.join("/"), s.name), |p| p.display().to_string())
}

fn normalize(source: &str) -> String {
    source.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

/// Grundgerüst jedes neuen Skripts.
fn template(name: &str) -> String {
    format!("# Name: {name}\n# Description: \nimport betterGE as ge\n\n")
}

/// Dateiname aus dem Skriptnamen: `Bäume drehen` → `bäume_drehen`.
fn file_stem(name: &str) -> String {
    let s: String = name.trim().trim_end_matches(".py").to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let s = s.split('_').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("_");
    if s.is_empty() { "skript".into() } else { s }
}

pub fn ui(ui: &mut egui::Ui, st: &mut ScriptEditorState, has_map: bool, theme: &Theme, keys: &Keybinds) {
    let (standard, user) = st.list.get();
    let (standard, user) = (standard.clone(), user.clone());
    st.follow_files(&user);
    egui::Panel::left(egui::Id::new("script-editor-tree"))
        .resizable(true)
        .default_size(240.0)
        .size_range(160.0..=460.0)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 6, right: 8, top: 6, bottom: 6 }))
        .show(ui, |ui| tree(ui, st, &standard, &user, theme));
    if st.doc().is_none() {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Links ein Skript auswählen oder ein neues anlegen").weak()));
        return;
    }
    egui::Panel::bottom(egui::Id::new("script-editor-footer")).frame(crate::dialog::bar(theme)).show(ui, |ui| footer(ui, st, has_map, theme, keys));
    egui::CentralPanel::default().frame(egui::Frame::new().fill(theme.bg_input.c())).show(ui, |ui| editor(ui, st, theme, keys));
}

// ------------------------------------------------------------------ Skriptbaum

fn tree(ui: &mut egui::Ui, st: &mut ScriptEditorState, standard: &ScriptFolder, user: &ScriptFolder, theme: &Theme) {
    let dir = crate::scripts::user_dir();
    ui.horizontal(|ui| {
        if ui.button(format!("{} Neues Skript", icons::FILE_PLUS)).on_hover_text("Legt eine Datei im Nutzerskript-Ordner an").clicked() {
            st.new = dir.clone().map(|d| (d, String::new()));
        }
        if ui.button(icons::FOLDER_OPEN).on_hover_text("Nutzerskript-Ordner öffnen").clicked() {
            if let Err(e) = crate::scripts::open_user_dir() {
                st.status.fail(format!("Skriptordner: {e}"));
            }
        }
    });
    if let Some((dir, mut name)) = st.new.take() {
        let r = ui.add(egui::TextEdit::singleline(&mut name).hint_text("Name, dann Enter").desired_width(f32::INFINITY));
        if name.is_empty() && !r.has_focus() && !r.lost_focus() {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if enter && !name.trim().is_empty() {
            // Der Editor bekommt im selben Frame den Fokus und würde das Enter sonst auch auswerten.
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
            st.create(&dir, &name, None);
        } else if !r.lost_focus() {
            st.new = Some((dir, name));
        }
    }
    ui.add_space(2.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        folder(ui, st, standard, None, theme);
        folder(ui, st, user, dir.as_deref(), theme);
        if user.is_empty() {
            ui.label(RichText::new("Noch keine eigenen Skripte").weak().small());
        }
    });
}

fn folder(ui: &mut egui::Ui, st: &mut ScriptEditorState, f: &ScriptFolder, dir: Option<&Path>, theme: &Theme) {
    let r = egui::CollapsingHeader::new(format!("{} {}", icons::FOLDER, f.name)).id_salt((&f.name, dir)).default_open(true).show(ui, |ui| {
        for sub in &f.folders {
            folder(ui, st, sub, dir.map(|d| d.join(&sub.name)).as_deref(), theme);
        }
        for s in &f.scripts {
            script_row(ui, st, s, theme);
        }
    });
    if let Some(dir) = dir {
        r.header_response.context_menu(|ui| {
            if ui.button(format!("{} Neues Skript hier", icons::FILE_PLUS)).clicked() {
                st.new = Some((dir.to_path_buf(), String::new()));
                ui.close();
            }
        });
    }
}

fn script_row(ui: &mut egui::Ui, st: &mut ScriptEditorState, s: &Script, theme: &Theme) {
    let k = key(s);
    let selected = st.current.as_ref() == Some(&k);
    let (rect, r) = list_row(ui, ui.spacing().interact_size.y, selected, egui::Color32::TRANSPARENT, theme);
    let modified = st.docs.iter().any(|d| d.modified() && key(&d.script) == k);
    let color = if selected { theme.text_strong.c() } else { theme.text.c() };
    let text = format!("{} {}{}", icons::FILE_PY, s.name, if modified { " *" } else { "" });
    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).text(rect.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(theme.font_size), color);
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &s.name));
    if r.clicked() {
        st.open(s);
    }
    r.context_menu(|ui| {
        if let Some(p) = &s.path {
            if ui.button(format!("{} Im Explorer zeigen", icons::FOLDER_OPEN)).clicked() {
                if let Err(e) = crate::file_log::show_in_explorer(Some(p), p.parent().unwrap_or(p)) {
                    st.status.fail(format!("Explorer: {e}"));
                }
                ui.close();
            }
        } else if ui.button(format!("{} Als eigenes Skript kopieren", icons::COPY)).clicked() {
            copy_builtin(st, s);
            ui.close();
        }
    });
    if !s.description.is_empty() {
        r.on_hover_text(&s.description);
    }
}

fn copy_builtin(st: &mut ScriptEditorState, s: &Script) {
    if let Some(dir) = crate::scripts::user_dir() {
        st.create(&dir, &s.name, Some(&s.source));
        st.jump = Some(0);
    }
}

// ------------------------------------------------------------------ Fußleiste

fn footer(ui: &mut egui::Ui, st: &mut ScriptEditorState, has_map: bool, theme: &Theme, keys: &Keybinds) {
    let Some(d) = st.doc() else { return };
    let (own, modified, conflict) = (d.script.path.is_some(), d.modified(), d.conflict);
    let error = d.error.as_ref().map(|e| (format!("{} Zeile {}: {}", icons::X_CIRCLE, e.line, e.message), code::error_range(&d.text, e).start));
    let script = d.script.clone();
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let size = egui::vec2(FOOTER_BUTTON, 0.0);
        let run = ui.add_enabled(has_map, theme.primary_button("Ausführen").min_size(size));
        if run.on_hover_text("Führt den angezeigten Stand aus (F5), auch ohne zu speichern. Ein Lauf ist ein Undo-Schritt.").on_disabled_hover_text("Dafür muss eine I3D geöffnet sein").clicked() {
            st.execute();
        }
        if own {
            let label = if conflict { "Überschreiben" } else { "Speichern" };
            if ui.add_enabled(modified, egui::Button::new(label).min_size(size)).on_hover_text(keys.text(Command::Save)).clicked() {
                st.save();
            }
            if conflict && ui.add(egui::Button::new("Neu laden").min_size(size)).on_hover_text("Verwirft die Änderungen hier und liest die Datei neu ein").clicked() {
                reload(st);
            }
        } else if ui.button("Als eigenes Skript kopieren").on_hover_text("Standardskripte gehören zum Programm und sind nur lesbar").clicked() {
            copy_builtin(st, &script);
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| match error {
            Some((text, at)) => {
                let label = egui::Label::new(RichText::new(text).color(theme.error.c())).truncate().sense(egui::Sense::click());
                if ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Zur Stelle springen").clicked() {
                    st.jump = Some(at);
                }
            }
            None => {
                let hint = if own { "Keine Syntaxfehler" } else { "Standardskript, nur lesbar" };
                st.status.show_in_footer(ui, theme, hint);
            }
        });
    });
}

fn reload(st: &mut ScriptEditorState) {
    let Some(d) = st.doc() else { return };
    let Some(path) = d.script.path.clone() else { return };
    match std::fs::read_to_string(&path) {
        Ok(source) => {
            *d = Doc::new(&Script { source, ..d.script.clone() });
            st.popup = None;
            st.status.ok("Neu geladen");
        }
        Err(e) => st.status.fail(format!("{}: {e}", path.display())),
    }
}

// ------------------------------------------------------------------ Code

fn editor(ui: &mut egui::Ui, st: &mut ScriptEditorState, theme: &Theme, keys: &Keybinds) {
    let Some(d) = st.doc() else { return };
    let id = d.id();
    let own = d.script.path.is_some();
    if ui.memory(|m| m.has_focus(id)) {
        if keys.take(ui.ctx(), Command::Save) {
            st.save();
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F5)) {
            st.execute();
        }
    }
    let jump = st.jump.take();
    let mut popup = st.popup.take();
    let Some(d) = st.doc() else { return };
    if let Some(at) = jump {
        let c = CCursor::new(code::to_char(&d.text, at.min(d.text.len())));
        let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(c)));
        state.store(ui.ctx(), id);
        ui.memory_mut(|m| m.request_focus(id));
    }
    let before = d.text.clone();
    let mut typed = false;
    if own && ui.memory(|m| m.has_focus(id)) {
        typed = keyboard(ui, id, &mut d.text, &mut popup);
    }

    let font = egui::FontId::monospace(theme.font_size);
    let char_width = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let digits = d.text.matches('\n').count().max(98).ilog10() as f32 + 1.0;
    let gutter = (digits + 2.0) * char_width;
    let error = d.error.as_ref().map(|e| code::error_range(&d.text, e));
    let error = error.map(|r| code::to_char(&d.text, r.start)..code::to_char(&d.text, r.end));
    let error_line = d.error.as_ref().map(|e| e.line);
    let mut cursor_rect = None;
    egui::ScrollArea::both().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
        let view = ui.clip_rect();
        let visible = ui.available_size();
        let width = layout(ui, &d.text, &mut d.job, theme, &font).size().x + gutter + 6.0 * char_width;
        ui.set_width(width.max(visible.x));
        let line_shape = ui.painter().add(egui::Shape::Noop);
        let job = &mut d.job;
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| layout(ui, text.as_str(), job, theme, &font);
        let mut fixed = d.text.as_str().to_owned();
        let mut read_only = fixed.as_str();
        let buffer: &mut dyn egui::TextBuffer = if own { &mut fixed } else { &mut read_only };
        let rows = (visible.y / ui.fonts_mut(|f| f.row_height(&font))) as usize;
        let out = egui::TextEdit::multiline(buffer)
            .id(id)
            .code_editor()
            .frame(egui::Frame::new().inner_margin(egui::Margin { left: gutter as i8, right: 0, top: 4, bottom: 4 }))
            .desired_width(f32::INFINITY)
            .desired_rows(rows.saturating_sub(1).max(1))
            .layouter(&mut layouter)
            .show(ui);
        if own {
            d.text = fixed;
        }
        let pos = |c: usize| out.galley.pos_from_cursor(CCursor::new(c)).translate(out.galley_pos.to_vec2());
        let line_rect = |r: egui::Rect| egui::Rect::from_x_y_ranges(view.x_range(), r.y_range());
        let cursor = out.cursor_range.map(|r| pos(r.primary.index.into()));
        if let (Some(c), true) = (cursor, out.response.has_focus()) {
            ui.painter().set(line_shape, egui::Shape::rect_filled(line_rect(c), 0.0, theme.text.c().gamma_multiply(0.06)));
        }
        if let Some(r) = &error {
            let (a, b) = (pos(r.start), pos(r.end));
            ui.painter().rect_filled(line_rect(a), 0.0, theme.error.c().gamma_multiply(0.12));
            squiggle(ui.painter(), a.left()..=b.left().max(a.left() + char_width), a.bottom() - 1.0, theme.error.c());
        }
        if jump.is_some() {
            if let Some(c) = cursor {
                ui.scroll_to_rect(c.expand2(egui::vec2(gutter + 20.0, 80.0)), None);
            }
        }
        // Zeilennummern bleiben beim waagerechten Scrollen stehen.
        let column = egui::Rect::from_x_y_ranges(view.left()..=view.left() + gutter - char_width * 0.5, view.y_range());
        ui.painter().rect_filled(column, 0.0, theme.bg_input.c());
        let current = cursor.map(|c| c.top());
        for (i, row) in out.galley.rows.iter().enumerate() {
            let y = out.galley_pos.y + row.pos.y;
            if y > view.bottom() || y + row.height() < view.top() {
                continue;
            }
            let color = if error_line == Some(i + 1) {
                theme.error.c()
            } else if current.is_some_and(|c| (c - y).abs() < 1.0) {
                theme.text.c()
            } else {
                theme.text_weak.c().gamma_multiply(0.7)
            };
            ui.painter().text(egui::pos2(column.right() - char_width, y), egui::Align2::RIGHT_TOP, i + 1, font.clone(), color);
        }
        cursor_rect = cursor;
    });

    let now = ui.input(|i| i.time);
    let changed = d.text != before;
    if changed {
        d.check_at = Some(now + CHECK_DELAY);
    }
    if let Some(at) = d.check_at {
        if now >= at {
            d.error = scripting::editor::check_syntax(&d.text);
            d.check_at = None;
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(at - now));
        }
    }
    if own {
        let range = TextEditState::load(ui.ctx(), id).and_then(|s| s.cursor.char_range());
        let head = range.map(|r| code::to_byte(&d.text, r.primary.index.into()));
        let ask = ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Space));
        if let Some(head) = head {
            refresh(&mut popup, &d.text, head, ask, typed, changed);
        }
        if let (Some(p), Some(c), Some(head)) = (&mut popup, cursor_rect, head) {
            if let Some(i) = suggestions(ui, p, c, theme) {
                accept(ui.ctx(), id, &mut d.text, p, i, head);
                d.check_at = Some(now + CHECK_DELAY);
                popup = None;
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        let over = popup.as_ref().is_some_and(|p| ui.input(|i| i.pointer.interact_pos().is_some_and(|m| p.rect.contains(m))));
        if !ui.memory(|m| m.has_focus(id)) && !over {
            popup = None;
        }
        // Esc schließt nur die Liste und nimmt dem Editor nicht den Fokus.
        let filter = EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: popup.is_some() };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
    }
    st.popup = popup;
}

/// Vorschläge nach einer Eingabe neu bestimmen oder die Liste schließen. `ask`: Strg+Leertaste.
fn refresh(popup: &mut Option<Popup>, text: &str, head: usize, ask: bool, typed: bool, changed: bool) {
    let word = text[..head].trim_end_matches(code::is_word).len();
    if !changed && !ask {
        // Cursor woanders hin gesetzt
        if popup.as_ref().is_some_and(|p| p.from != word) {
            *popup = None;
        }
        return;
    }
    let after_dot = text[..word].ends_with('.');
    let letters = text[word..head].chars().count();
    let wanted = ask || (typed || popup.is_some()) && (letters >= 2 || after_dot);
    let number = text[word..head].starts_with(|c: char| c.is_ascii_digit());
    *popup = None;
    if !wanted || number || code::in_text(text, head) {
        return;
    }
    let items = scripting::editor::complete(text, head);
    if items.is_empty() || (items.len() == 1 && items[0].name == text[word..head]) {
        return;
    }
    *popup = Some(Popup { items, selected: 0, from: word, rect: egui::Rect::NOTHING, scroll: true });
}

fn accept(ctx: &egui::Context, id: egui::Id, text: &mut String, p: &Popup, index: usize, head: usize) {
    let mut e = Edit { text: std::mem::take(text), anchor: head, head };
    e.replace(p.from.min(head)..head, &p.items[index].name);
    *text = store(ctx, id, e);
}

/// Cursor in den Zustand des Textfelds schreiben; gibt den Text zurück.
fn store(ctx: &egui::Context, id: egui::Id, e: Edit) -> String {
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let c = |b| CCursor::new(code::to_char(&e.text, b));
    state.cursor.set_char_range(Some(CCursorRange::two(c(e.anchor), c(e.head))));
    state.store(ctx, id);
    e.text
}

/// Tipphilfen vor dem Textfeld. Ab der ersten Taste, die das Textfeld selbst verarbeitet (Pfeile, Einfügen …), bleiben
/// alle weiteren Eingaben dieses Frames ihm überlassen, damit die Reihenfolge stimmt. `true` = Zeichen getippt.
fn keyboard(ui: &egui::Ui, id: egui::Id, text: &mut String, popup: &mut Option<Popup>) -> bool {
    let ctx = ui.ctx();
    let range = TextEditState::load(ctx, id).and_then(|s| s.cursor.char_range()).unwrap_or_default();
    let mut e = Edit { anchor: code::to_byte(text, range.secondary.index.into()), head: code::to_byte(text, range.primary.index.into()), text: std::mem::take(text) };
    let (mut typed, mut edited, mut foreign) = (false, false, false);
    let mut events = ctx.input_mut(|i| std::mem::take(&mut i.events));
    events.retain(|event| {
        if foreign {
            return true;
        }
        let handled = match event {
            Event::Text(t) if !t.is_empty() && t != "\n" && t != "\r" => {
                typed = t.chars().all(|c| code::is_word(c) || c == '.');
                e.insert(t);
                edited = true;
                true
            }
            Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => match (key, popup.as_mut()) {
                (Key::ArrowDown | Key::ArrowUp, Some(p)) if !modifiers.shift => {
                    let n = p.items.len();
                    p.selected = (p.selected + if *key == Key::ArrowDown { 1 } else { n - 1 }) % n;
                    p.scroll = true;
                    return false;
                }
                (Key::Escape, Some(_)) => {
                    *popup = None;
                    return false;
                }
                // Steht das Wort schon fertig da, beginnt Enter wie gewohnt eine neue Zeile.
                (Key::Enter | Key::Tab, Some(p)) if !modifiers.shift && (*key == Key::Tab || p.items[p.selected].name != e.text[p.from.min(e.head)..e.head]) => {
                    let (from, name) = (p.from.min(e.head), p.items[p.selected].name.clone());
                    e.replace(from..e.head, &name);
                    *popup = None;
                    edited = true;
                    true
                }
                (Key::Enter, _) => {
                    e.enter();
                    *popup = None;
                    edited = true;
                    true
                }
                (Key::Tab, _) => {
                    e.tab(modifiers.shift);
                    edited = true;
                    true
                }
                (Key::Backspace, _) if e.backspace() => {
                    edited = true;
                    true
                }
                (Key::Backspace | Key::Delete | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown, _) => {
                    foreign = true;
                    false
                }
                _ => false,
            },
            // AltGr meldet Strg+Alt, damit tippt man auf deutschen Tastaturen [ ] { }.
            Event::Key { pressed: true, modifiers, .. } => {
                foreign = !(modifiers.command && modifiers.alt);
                false
            }
            Event::Paste(_) | Event::Cut | Event::Ime(_) => {
                foreign = true;
                false
            }
            _ => false,
        };
        !handled
    });
    ctx.input_mut(|i| i.events = events);
    *text = if edited { store(ctx, id, e) } else { e.text };
    typed
}

/// Vorschlagsliste am Cursor; gibt den angeklickten Eintrag zurück.
fn suggestions(ui: &egui::Ui, p: &mut Popup, cursor: egui::Rect, theme: &Theme) -> Option<usize> {
    let row = ui.spacing().interact_size.y;
    let height = row * (p.items.len() as f32).min(POPUP_ROWS) + 8.0;
    let below = cursor.bottom() + height + 4.0 < ui.ctx().content_rect().bottom();
    let y = if below { cursor.bottom() + 2.0 } else { cursor.top() - height - 6.0 };
    let mut clicked = None;
    let area = egui::Area::new(egui::Id::new("script-editor-suggestions")).order(egui::Order::Foreground).fixed_pos(egui::pos2(cursor.left(), y)).constrain(true);
    let r = area.show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).inner_margin(4).show(ui, |ui| {
            ui.set_width(460.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().max_height(row * POPUP_ROWS).min_scrolled_height(row * POPUP_ROWS).show(ui, |ui| {
                for (i, c) in p.items.iter().enumerate() {
                    let (rect, r) = list_row(ui, row, i == p.selected, egui::Color32::TRANSPARENT, theme);
                    if i == p.selected && p.scroll {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() {
                        clicked = Some(i);
                    }
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let icon = match c.kind.as_str() {
                        "function" => icons::FUNCTION,
                        "class" => icons::CUBE,
                        "module" => icons::PACKAGE,
                        "keyword" => icons::KEY,
                        _ => icons::TEXT_AA,
                    };
                    let mut job = LayoutJob::default();
                    let mono = egui::FontId::monospace(theme.font_size);
                    job.append(icon, 0.0, TextFormat::simple(egui::FontId::proportional(theme.font_size), theme.text_weak.c()));
                    job.append(&c.name, 6.0, TextFormat::simple(mono.clone(), theme.text_strong.c()));
                    job.append(&c.detail, 0.0, TextFormat::simple(mono, theme.text_weak.c()));
                    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 12.0);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    let at = egui::pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
                    ui.painter().galley(at, galley, theme.text.c());
                }
            });
        });
    });
    p.rect = r.response.rect;
    p.scroll = false;
    clicked
}

fn squiggle(painter: &egui::Painter, x: std::ops::RangeInclusive<f32>, y: f32, color: egui::Color32) {
    let n = ((x.end() - x.start()) / 2.0).ceil() as usize;
    let points = (0..=n).map(|i| egui::pos2(x.start() + i as f32 * 2.0, y + if i % 2 == 0 { 0.0 } else { 2.0 })).collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.2, color)));
}

/// Eingefärbter Text ohne Umbruch. Die Einfärbung wird nur bei geändertem Text neu berechnet.
fn layout(ui: &egui::Ui, text: &str, cache: &mut Option<(String, Theme, LayoutJob)>, theme: &Theme, font: &egui::FontId) -> Arc<egui::Galley> {
    if !cache.as_ref().is_some_and(|(t, th, _)| t == text && th == theme) {
        *cache = Some((text.to_owned(), theme.clone(), highlight(text, theme, font)));
    }
    let job = cache.as_ref().expect("gerade gesetzt").2.clone();
    ui.fonts_mut(|f| f.layout_job(job))
}

fn highlight(text: &str, theme: &Theme, font: &egui::FontId) -> LayoutJob {
    let color = |k| {
        let hex = |dark, light| crate::theme::Rgb::hex(if theme.is_dark() { dark } else { light }).c();
        match k {
            code::Kind::Comment => theme.text_weak.c(),
            code::Kind::String => hex(0x9ccf8a, 0x2f7a1f),
            code::Kind::Number => hex(0xe0a874, 0xa04a00),
            code::Kind::Keyword => hex(0xc99ae8, 0x8a2bb0),
            code::Kind::Builtin => hex(0x6fc7c9, 0x00727a),
            code::Kind::Definition | code::Kind::Call => hex(0x82b4f2, 0x1f5fbf),
            code::Kind::Decorator => hex(0xe6c875, 0x8a6400),
        }
    };
    let mut job = LayoutJob { keep_trailing_whitespace: true, ..Default::default() };
    let mut add = |part: &str, c| {
        if !part.is_empty() {
            job.append(part, 0.0, TextFormat::simple(font.clone(), c));
        }
    };
    let mut at = 0;
    for (r, k) in code::tokens(text) {
        add(&text[at..r.start], theme.text.c());
        add(&text[r.clone()], color(k));
        at = r.end;
    }
    add(&text[at..], theme.text.c());
    if text.is_empty() {
        job.append("", 0.0, TextFormat::simple(font.clone(), theme.text.c()));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Editor {
        ctx: egui::Context,
        st: ScriptEditorState,
        time: f64,
    }

    impl Editor {
        fn new(source: &str) -> Editor {
            let script = Script::from_source(source.into(), "test", Some("C:/gibt/es/nicht/test.py".into()));
            let mut st = ScriptEditorState::default();
            st.open(&script);
            st.jump = Some(source.len());
            let mut e = Editor { ctx: egui::Context::default(), st, time: 0.0 };
            e.frame(vec![]);
            e.frame(vec![]);
            e
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let input = egui::RawInput { events, time: Some(self.time), screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))), ..Default::default() };
            let _ = self.ctx.clone().run_ui(input, |panel| ui(panel, &mut self.st, false, &Theme::default(), &Keybinds::default()));
        }

        fn typed(&mut self, text: &str) -> &mut Self {
            for c in text.chars() {
                self.frame(vec![Event::Text(c.to_string())]);
            }
            self
        }

        fn key(&mut self, key: Key, modifiers: egui::Modifiers) -> &mut Self {
            self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
            self
        }

        fn text(&self) -> &str {
            &self.st.docs[0].text
        }
    }

    const NONE: egui::Modifiers = egui::Modifiers::NONE;

    #[test]
    fn typing_closes_brackets_indents_and_completes() {
        let mut e = Editor::new("import betterGE as ge\n");
        e.typed("for n in ge.getSelecte");
        assert!(e.st.popup.is_some());
        e.key(Key::Enter, NONE);
        assert_eq!(e.text(), "import betterGE as ge\nfor n in ge.getSelected");
        e.typed("():").key(Key::Enter, NONE).typed("print(n)");
        assert_eq!(e.text(), "import betterGE as ge\nfor n in ge.getSelected():\n    print(n)");
        (0..5).for_each(|_| e.frame(vec![]));
        assert_eq!(e.st.docs[0].error, None);
        e.key(Key::Backspace, NONE);
        (0..5).for_each(|_| e.frame(vec![]));
        assert_eq!(e.st.docs[0].error.as_ref().unwrap().line, 3, "offene Klammer wird gemeldet");
        assert_eq!(e.st.unsaved(), 1);
    }

    #[test]
    fn arrows_choose_and_escape_closes_without_losing_focus() {
        let mut e = Editor::new("eins_a = 1\neins_b = 2\n");
        e.typed("ein").key(Key::ArrowDown, NONE).key(Key::Tab, NONE);
        assert!(e.text().ends_with("\neins_b"), "{}", e.text());
        e.typed(" + ein").key(Key::Escape, NONE);
        assert!(e.st.popup.is_none());
        e.typed("s");
        assert!(e.text().ends_with(" + eins"), "Fokus bleibt: {}", e.text());
    }

    /// AltGr kommt als Strg+Alt an; danach folgt das Zeichen im selben Frame.
    #[test]
    fn german_brackets_and_undo() {
        let mut e = Editor::new("x = ");
        let altgr = egui::Modifiers { alt: true, ctrl: true, command: true, ..NONE };
        e.frame(vec![Event::Key { key: Key::Num8, physical_key: None, pressed: true, repeat: false, modifiers: altgr }, Event::Text("[".into())]);
        assert_eq!(e.text(), "x = []");
        (0..20).for_each(|_| e.frame(vec![]));
        e.key(Key::Z, egui::Modifiers::CTRL | egui::Modifiers::COMMAND);
        assert_eq!(e.text(), "x = ");
    }

    #[test]
    fn builtin_scripts_are_read_only() {
        let mut e = Editor::new("");
        let s = scripting::builtin_scripts().remove(0);
        e.st.open(&s);
        e.st.jump = Some(0);
        e.frame(vec![]);
        e.typed("abc(").key(Key::Enter, NONE);
        assert_eq!(e.st.doc().unwrap().text, normalize(&s.source));
        assert_eq!(e.st.unsaved(), 0);
    }

    #[test]
    fn new_scripts_start_with_the_api_and_are_saved() {
        let dir = std::env::temp_dir().join(format!("betterGE-script-editor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut st = ScriptEditorState::default();
        st.create(&dir, "Bäume drehen", None);
        st.create(&dir, "Bäume drehen", None);
        assert!(dir.join("bäume_drehen.py").is_file() && dir.join("bäume_drehen_2.py").is_file(), "nie überschreiben");
        let d = st.doc().unwrap();
        assert_eq!(d.script.name, "Bäume drehen");
        assert!(d.text.contains("\nimport betterGE as ge\n"));
        assert_eq!(scripting::editor::check_syntax(&d.text), None);
        let path = d.script.path.clone().unwrap();

        // Zeilenenden der Datei bleiben, fremde Änderungen werden nicht still überschrieben
        std::fs::write(&path, "a = 1\r\n").unwrap();
        reload(&mut st);
        let d = st.doc().unwrap();
        d.text += "b = 2\n";
        st.save();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 1\r\nb = 2\r\n");
        std::fs::write(&path, "fremd").unwrap();
        st.doc().unwrap().text += "c = 3\n";
        assert!(st.save_all().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "fremd");
        st.save();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 1\r\nb = 2\r\nc = 3\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Das Enter im Namensfeld ging zusätzlich an den Editor und fügte eine Leerzeile ein.
    #[test]
    fn naming_a_script_adds_no_empty_line() {
        let dir = std::env::temp_dir().join(format!("betterGE-script-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut e = Editor::new("");
        e.st.new = Some((dir.clone(), String::new()));
        (0..3).for_each(|_| e.frame(vec![]));
        e.typed("Neu").key(Key::Enter, NONE);
        (0..3).for_each(|_| e.frame(vec![]));
        let text = e.st.doc().unwrap().text.clone();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(text, template("Neu"));
        assert_eq!(e.st.unsaved(), 0);
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_stem(" ../Mein: Test.py"), "mein_test");
        assert_eq!(file_stem("???"), "skript");
    }
}

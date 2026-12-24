//! Gemeinsame Bausteine der Panels: Gruppen, Formularzeilen, Abschnitte, Meldungen und Vorschaubilder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;

use crate::theme::Theme;

/// Mindestbreite der Buttons in Fußleisten.
pub const FOOTER_BUTTON: f32 = 96.0;

/// Gruppe im Stil der Editor-Fenster.
pub fn group(ui: &mut egui::Ui, theme: &Theme, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    group_frame(ui, theme, 6.0, title, add);
}

/// Rahmen einer Gruppe mit eigenem Zeilenabstand; ohne Überschrift, wenn `title` leer ist.
pub fn group_frame(ui: &mut egui::Ui, theme: &Theme, gap: f32, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme.bg_input.c().gamma_multiply(0.35))
        .stroke(egui::Stroke::new(1.0, theme.border.c()))
        .corner_radius(theme.control_radius())
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = gap;
            if !title.is_empty() {
                ui.label(RichText::new(title).strong());
            }
            add(ui);
        });
}

fn row_label(ui: &mut egui::Ui, width: f32, label: &str, hint: &str) {
    let size = [width, ui.spacing().interact_size.y];
    let left = egui::Layout::left_to_right(egui::Align::Center);
    let r = ui
        .allocate_ui_with_layout(size.into(), left, |ui| {
            ui.set_min_size(size.into());
            ui.add(egui::Label::new(RichText::new(label).weak()).truncate())
        })
        .inner;
    if !hint.is_empty() {
        r.on_hover_text(hint);
    }
}

/// Formularzeile: Beschriftung in der gemeinsamen Spalte (`width`), daneben die Eingabe.
pub fn form_row<R>(ui: &mut egui::Ui, width: f32, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        row_label(ui, width, label, hint);
        add(ui)
    })
    .inner
}

/// Zeile „Beschriftung | Bedienelemente“ in einem [`grid`].
pub fn grid_row(ui: &mut egui::Ui, width: f32, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    row_label(ui, width, label, hint);
    ui.horizontal_wrapped(add);
    ui.end_row();
}

pub fn grid(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([10.0, 6.0]).show(ui, add);
}

/// Einklappbarer Abschnitt (Zustand merkt sich egui).
pub fn section(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, title: impl Into<String>, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong()).id_salt(id).default_open(open).show(ui, |ui| {
        ui.add_space(2.0);
        add(ui);
        ui.add_space(4.0);
    });
}

/// Letzte Meldung eines Panels: (erfolgreich, Text).
#[derive(Clone, Debug, Default)]
pub struct Message(pub Option<(bool, String)>);

impl Message {
    pub fn ok(&mut self, text: impl Into<String>) {
        let text = text.into();
        tracing::info!(success = true, "{text}");
        self.0 = Some((true, text));
    }

    pub fn fail(&mut self, text: impl Into<String>) {
        let text = text.into();
        tracing::error!("{text}");
        self.0 = Some((false, text));
    }

    /// Ergebnis eines Befehls als „`what`: …“.
    pub fn report<T, E: std::fmt::Display>(&mut self, what: &str, result: Result<T, E>, ok: impl FnOnce(T) -> String) {
        match result {
            Ok(v) => self.ok(format!("{what}: {}", ok(v))),
            Err(e) => self.fail(format!("{what}: {e}")),
        }
    }

    /// Zeile mit Symbol, nichts ohne Meldung.
    pub fn show(&self, ui: &mut egui::Ui, theme: &Theme) {
        let Some((ok, text)) = &self.0 else { return };
        let (icon, color) = if *ok { (icons::CHECK, theme.text.c().gamma_multiply(0.75)) } else { (icons::X_CIRCLE, theme.error.c()) };
        ui.add(egui::Label::new(RichText::new(format!("{icon} {text}")).color(color).small()).truncate()).on_hover_text(text);
    }

    /// Zeile einer Fußleiste, `hint` ohne Meldung.
    pub fn show_in_footer(&self, ui: &mut egui::Ui, theme: &Theme, hint: &str) {
        let (ok, text) = self.0.as_ref().map_or((true, hint), |(ok, text)| (*ok, text));
        let color = if ok { theme.text_weak.c() } else { theme.error.c() };
        ui.add(egui::Label::new(RichText::new(text).small().color(color)).truncate());
    }
}

/// RGBA8-Bild: Breite, Höhe, Pixel.
pub type Rgba = (u32, u32, Vec<u8>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thumb {
    Pending,
    Ready(egui::TextureId),
    Missing,
}

/// Vorschaubilder je Datei, im Hintergrund erzeugt.
pub struct Thumbs {
    /// `None` = in Arbeit, `Some(None)` = nicht möglich.
    map: HashMap<PathBuf, Option<Option<egui::TextureHandle>>>,
    tx: Sender<(PathBuf, Option<Rgba>)>,
    rx: Receiver<(PathBuf, Option<Rgba>)>,
    pub options: egui::TextureOptions,
}

impl Default for Thumbs {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { map: HashMap::new(), tx, rx, options: egui::TextureOptions::LINEAR }
    }
}

impl Thumbs {
    /// Bild zu `path`; beim ersten Mal erzeugt es `load` in einem Hintergrund-Thread.
    pub fn get(&mut self, ctx: &egui::Context, path: &Path, load: impl FnOnce(&Path) -> Option<Rgba> + Send + 'static) -> Thumb {
        while let Ok((path, image)) = self.rx.try_recv() {
            let texture = image.map(|(w, h, px)| {
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                ctx.load_texture(format!("thumb-{}", path.display()), image, self.options)
            });
            self.map.insert(path, Some(texture));
        }
        match self.map.get(path) {
            Some(Some(Some(t))) => Thumb::Ready(t.id()),
            Some(Some(None)) => Thumb::Missing,
            Some(None) => Thumb::Pending,
            None => {
                self.map.insert(path.to_path_buf(), None);
                let (tx, ctx, path) = (self.tx.clone(), ctx.clone(), path.to_path_buf());
                crate::workers().spawn(move || {
                    let image = load(&path);
                    let _ = tx.send((path, image));
                    ctx.request_repaint();
                });
                Thumb::Pending
            }
        }
    }
}

/// Einmal im Hintergrund geladene Daten eines Fensters.
pub struct Background<T> {
    value: Option<std::sync::Arc<T>>,
    rx: Option<std::sync::mpsc::Receiver<T>>,
}

impl<T> Default for Background<T> {
    fn default() -> Self {
        Self { value: None, rx: None }
    }
}

impl<T: Send + 'static> Background<T> {
    /// Laden, falls noch nicht geschehen.
    pub fn start(&mut self, name: &str, load: impl FnOnce() -> T + Send + 'static) {
        if self.value.is_some() || self.rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
            let _ = tx.send(load());
        });
        self.rx = Some(rx);
    }

    /// Ergebnis abholen; solange geladen wird, bald neu zeichnen.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(v) => {
                self.value = Some(v.into());
                self.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rx = None,
        }
    }

    pub fn get(&self) -> Option<std::sync::Arc<T>> {
        self.value.clone()
    }

    #[cfg(test)]
    pub fn set(&mut self, value: T) {
        self.value = Some(value.into());
    }
}

/// Zeile einer Auswahlliste: Fläche mit Hintergrund (ausgewählt, unter der Maus, sonst `idle`).
pub fn list_row(ui: &mut egui::Ui, height: f32, selected: bool, idle: egui::Color32, theme: &Theme) -> (egui::Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    let fill = if selected {
        theme.selection_fill(theme.bg_panel)
    } else if resp.hovered() {
        theme.widget_hover.c().gamma_multiply(0.6)
    } else {
        idle
    };
    ui.painter().rect_filled(rect, theme.compact_radius(), fill);
    (rect, resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbs_are_loaded_once_in_the_background() {
        let ctx = egui::Context::default();
        let mut thumbs = Thumbs::default();
        let wait = |thumbs: &mut Thumbs, name: &str| loop {
            match thumbs.get(&ctx, Path::new(name), |_| unreachable!("schon angefordert")) {
                Thumb::Pending => std::thread::sleep(std::time::Duration::from_millis(1)),
                done => return done,
            }
        };
        assert_eq!(thumbs.get(&ctx, Path::new("a"), |_| Some((1, 1, vec![255; 4]))), Thumb::Pending);
        assert!(matches!(wait(&mut thumbs, "a"), Thumb::Ready(_)));
        assert_eq!(thumbs.get(&ctx, Path::new("b"), |_| None), Thumb::Pending);
        assert_eq!(wait(&mut thumbs, "b"), Thumb::Missing);
    }

    #[test]
    fn messages_name_the_command() {
        let mut m = Message::default();
        m.report("Trigger", Ok::<_, String>(3), |n| format!("{n} entfernt"));
        assert_eq!(m.0, Some((true, "Trigger: 3 entfernt".into())));
        m.report("Trigger", Err::<(), _>("fehlt"), |_| String::new());
        assert_eq!(m.0, Some((false, "Trigger: fehlt".into())));
    }
}

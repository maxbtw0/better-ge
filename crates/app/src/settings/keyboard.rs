//! Interaktive Windows-Tastatur für die aktuell bearbeiteten Belegungen.

use egui::{Key, KeyboardShortcut, Modifiers, RichText};

use crate::keybinds::{Keybinds, Modifier, GROUPS};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Layout {
    #[default]
    German,
    Us,
}

#[derive(Default)]
pub(super) struct KeyboardPreview {
    pub(super) visible: bool,
    layout: Layout,
    filter: Option<Modifiers>,
    selected: Option<(usize, SelectedKey)>,
}

#[derive(Clone, Copy)]
pub(super) struct SelectedKey {
    pub(super) label: &'static str,
    kind: Kind,
}

impl SelectedKey {
    pub(super) fn matches_command(self, shortcut: KeyboardShortcut) -> bool {
        self.kind.matches(Input::Command(shortcut))
    }

    pub(super) fn status(self) -> &'static str {
        self.kind.status()
    }
}

impl KeyboardPreview {
    pub(super) fn selected_key(&self) -> Option<SelectedKey> {
        self.selected.map(|(_, key)| key)
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
    }

    pub(super) fn matches_command(&self, shortcut: KeyboardShortcut) -> bool {
        !self.visible
            || self.filter.is_none_or(|filter| {
                if filter.is_none() {
                    shortcut.modifiers.is_none()
                } else {
                    includes(shortcut.modifiers, filter)
                }
            })
    }

    pub(super) fn matches_gesture(&self, modifier: Modifier) -> bool {
        !self.visible
            || self.filter.is_none_or(|filter| {
                !filter.is_none() && includes(gesture_modifier(modifier), filter)
            })
    }

    /// Gibt bei einem Tastenklick oder Filterwechsel einen neuen Sprung zur Liste frei.
    pub(super) fn show(&mut self, ui: &mut egui::Ui, keys: &Keybinds, max_height: f32) -> bool {
        let top = ui.next_widget_position().y;
        let previous_layout = self.layout;
        let previous_filter = self.filter;
        ui.horizontal_wrapped(|ui| {
            ui.strong(t!("Windows keyboard"));
            ui.selectable_value(&mut self.layout, Layout::German, t!("German · QWERTZ"));
            ui.selectable_value(&mut self.layout, Layout::Us, "English (US) · QWERTY");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("Usage##slots"));
            ui.selectable_value(&mut self.filter, None, t!("All combinations"));
            ui.selectable_value(&mut self.filter, Some(Modifiers::NONE), t!("Without modifier key"));
            for modifier in Modifier::ALL {
                let part = gesture_modifier(modifier);
                if ui
                    .selectable_label(self.uses_filter(part), modifier.label())
                    .clicked()
                {
                    self.toggle_filter(part);
                }
            }
        });
        let mut changed = self.layout != previous_layout || self.filter != previous_filter;
        if changed {
            self.clear_selection();
        }

        let caps = layout(self.layout);
        let width = ui.available_width();
        let controls_height = ui.next_widget_position().y - top;
        let rows_height = max_height - controls_height - ui.spacing().interact_size.y - 6.0;
        // Quadratische Tasten: das Raster richtet sich nach der knapperen Seite und wird zentriert,
        // statt in die Breite gezogen zu werden.
        let unit = (width / WIDTH).min(rows_height / 6.28).clamp(14.0, 46.0).min(width / WIDTH);
        let height = unit;
        let (_, row) = ui.allocate_space(egui::vec2(width, 6.28 * height));
        let board = egui::Rect::from_center_size(row.center(), egui::vec2(WIDTH * unit, 6.28 * height));
        let bindings: Vec<_> = GROUPS
            .iter()
            .flat_map(|&(group, commands, gestures)| {
                let group = i18n::tr(group);
                let commands = commands.iter().map(move |&command| Binding {
                    group,
                    action: command.label(),
                    caption: keys.text(command),
                    input: Input::Command(keys.key(command)),
                });
                let gestures = gestures.iter().map(move |&gesture| Binding {
                    group,
                    action: gesture.label(),
                    caption: keys.modifier(gesture).label().to_owned(),
                    input: Input::Gesture(keys.modifier(gesture)),
                });
                commands.chain(gestures)
            })
            .filter(|binding| match binding.input {
                Input::Command(shortcut) => self.matches_command(shortcut),
                Input::Gesture(modifier) => self.matches_gesture(modifier),
            })
            .collect();
        let accent = ui.visuals().selection;
        // Kleiner Innenabstand, damit auch kurze Beschriftungen wie "F10" auf kleinen Tasten Platz haben.
        let padding = std::mem::replace(&mut ui.spacing_mut().button_padding, egui::vec2(1.0, 0.0));
        let font_size = (unit * 0.36).clamp(7.5, 14.0);
        for (index, cap) in caps.iter().enumerate() {
            let cap_bindings = || {
                bindings
                    .iter()
                    .filter(|binding| cap.kind.matches(binding.input))
            };
            let occupied = cap_bindings().next().is_some();
            let system = matches!(cap.kind, Kind::System);
            let selected = match cap.kind {
                Kind::Modifier(part) => self.uses_filter(part),
                _ => self.selected.is_some_and(|(selected, _)| selected == index),
            };
            let min = board.min + egui::vec2(cap.x * unit, cap.y * height);
            let rect = egui::Rect::from_min_size(
                min,
                egui::vec2(cap.w * unit - 3.0, cap.h * height - 3.0),
            );
            // Lange Beschriftungen (Druck, Bild↑, Pause …) etwas kleiner, damit sie nicht abgeschnitten werden.
            let size = if cap.label.chars().count() > 4 { font_size * 0.8 } else { font_size };
            let mut label = RichText::new(cap.label).size(size);
            if system {
                label = label.weak();
            } else if occupied {
                label = label.strong();
            }
            let mut button = egui::Button::new(label)
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected(selected);
            if occupied {
                button = button.fill(accent.bg_fill);
            }
            let response = ui.put(rect, button);
            if occupied {
                ui.painter_at(rect).circle_filled(
                    rect.right_top() + egui::vec2(-4.5, 4.5),
                    2.0,
                    accent.stroke.color,
                );
            }
            let tooltip = if occupied {
                cap_bindings()
                    .map(Binding::description)
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                cap.kind.status().to_owned()
            };
            if response
                .on_hover_text(format!("{}\n{tooltip}", cap.label))
                .clicked()
            {
                changed = true;
                if let Kind::Modifier(part) = cap.kind {
                    self.toggle_filter(part);
                    self.clear_selection();
                } else {
                    self.selected = Some((
                        index,
                        SelectedKey {
                            label: cap.label,
                            kind: cap.kind,
                        },
                    ));
                }
                ui.ctx().request_repaint();
            }
        }

        ui.spacing_mut().button_padding = padding;
        ui.label(
            RichText::new(
                t!("Dot at the top right: assigned    ·    no dot: free    ·    pale: cannot be assigned in the editor"),
            )
            .weak(),
        );
        changed
    }

    fn uses_filter(&self, part: Modifiers) -> bool {
        self.filter.is_some_and(|filter| includes(filter, part))
    }

    fn toggle_filter(&mut self, part: Modifiers) {
        let mut next = self.filter.unwrap_or_default();
        let enable = !includes(next, part);
        if part.command {
            next.command = enable;
        }
        if part.shift {
            next.shift = enable;
        }
        if part.alt {
            next.alt = enable;
        }
        self.filter = (!next.is_none()).then_some(next);
    }
}

fn includes(modifiers: Modifiers, required: Modifiers) -> bool {
    (!required.command || modifiers.command || modifiers.ctrl)
        && (!required.shift || modifiers.shift)
        && (!required.alt || modifiers.alt)
}

fn gesture_modifier(modifier: Modifier) -> Modifiers {
    match modifier {
        Modifier::Control => Modifiers::COMMAND,
        Modifier::Shift => Modifiers::SHIFT,
        Modifier::Alt => Modifiers::ALT,
    }
}

struct Binding {
    group: &'static str,
    action: &'static str,
    caption: String,
    input: Input,
}

impl Binding {
    fn description(&self) -> String {
        format!("{} · {} ({})", self.caption, self.action, self.group)
    }
}

#[derive(Clone, Copy)]
enum Input {
    Command(KeyboardShortcut),
    Gesture(Modifier),
}

#[derive(Clone, Copy)]
enum Kind {
    Key {
        normal: Key,
        shifted: Option<Key>,
        alt_gr: Option<Key>,
    },
    Modifier(Modifiers),
    System,
}

impl Kind {
    fn matches(self, input: Input) -> bool {
        match (self, input) {
            (
                Self::Key {
                    normal,
                    shifted,
                    alt_gr,
                },
                Input::Command(shortcut),
            ) => {
                let mods = shortcut.modifiers;
                let alt_gr = (mods.alt && (mods.ctrl || mods.command))
                    .then_some(alt_gr)
                    .flatten();
                let output = alt_gr
                    .or_else(|| shifted.filter(|_| mods.shift))
                    .unwrap_or(normal);
                output == shortcut.logical_key
                    // egui normalisiert Plus auf Layouts, die es mit Umschalt erzeugen.
                    || (shifted == Some(Key::Plus) && shortcut.logical_key == Key::Plus)
            }
            (Self::Modifier(part), Input::Gesture(modifier)) => {
                includes(part, gesture_modifier(modifier))
            }
            _ => false,
        }
    }

    fn status(self) -> &'static str {
        match self {
            Self::Key {
                normal: Key::Tab, ..
            } => t!("Can be assigned with a modifier key"),
            Self::Key { .. } => t!("Free in this view"),
            Self::Modifier(_) => t!("Modifier key for combinations"),
            Self::System => t!("Cannot be assigned in the editor"),
        }
    }
}

#[derive(Clone, Copy)]
struct Cap {
    label: &'static str,
    kind: Kind,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Cap {
    fn key(key: Key) -> Self {
        Self::named(key.symbol_or_name(), key)
    }

    fn named(label: &'static str, key: Key) -> Self {
        Self::new(
            label,
            Kind::Key {
                normal: key,
                shifted: None,
                alt_gr: None,
            },
        )
    }

    fn glyphs(label: &'static str, normal: Key, shifted: Key) -> Self {
        Self::new(
            label,
            Kind::Key {
                normal,
                shifted: Some(shifted),
                alt_gr: None,
            },
        )
    }

    fn alt_gr(mut self, code: Key) -> Self {
        if let Kind::Key { alt_gr, .. } = &mut self.kind {
            *alt_gr = Some(code);
        }
        self
    }

    fn new(label: &'static str, kind: Kind) -> Self {
        Self {
            label,
            kind,
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        }
    }

    fn wide(self, w: f32) -> Self {
        Self { w, ..self }
    }

    fn tall(self) -> Self {
        Self { h: 2.0, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keybinds::Command;

    #[test]
    fn layouts_match_ansi_and_iso_key_positions() {
        for (locale, count, undo_row) in [(Layout::German, 105, 2.25), (Layout::Us, 104, 4.25)] {
            let caps = layout(locale);
            assert_eq!(caps.len(), count);
            let undo = Input::Command(Command::Undo.default_key());
            assert_eq!(
                caps.iter().find(|cap| cap.kind.matches(undo)).unwrap().y,
                undo_row
            );
            let plus = Input::Command(Command::Faster.default_key());
            assert_eq!(caps.iter().filter(|cap| cap.kind.matches(plus)).count(), 2);
            assert!(caps.iter().all(|cap| cap.x + cap.w <= WIDTH + 0.001));
        }
    }
}

fn row(caps: &mut Vec<Cap>, mut x: f32, y: f32, keys: &[Cap]) {
    for &cap in keys {
        caps.push(Cap { x, y, ..cap });
        x += cap.w;
    }
}

const WIDTH: f32 = 22.9;
const NAV: f32 = 15.45;
const NUM: f32 = 18.9;

fn layout(layout: Layout) -> Vec<Cap> {
    use Key::*;
    let de = layout == Layout::German;
    let localized = |german, english| if de { german } else { english };
    let k = Cap::key;
    let n = Cap::named;
    let glyphs = Cap::glyphs;
    let system = |label| Cap::new(label, Kind::System);
    let modifier = |label, part| Cap::new(label, Kind::Modifier(part));
    let mut caps = Vec::with_capacity(105);

    row(&mut caps, 0.0, 0.0, &[n(t!("Esc"), Escape)]);
    for (x, group) in [
        (2.0, [F1, F2, F3, F4]),
        (6.5, [F5, F6, F7, F8]),
        (11.0, [F9, F10, F11, F12]),
    ] {
        row(&mut caps, x, 0.0, &group.map(k));
    }
    row(
        &mut caps,
        NAV,
        0.0,
        &[
            system(localized("Druck", "PrtSc")),
            system(localized("Rollen", "ScrLk")),
            system(t!("Pause")),
        ],
    );

    row(
        &mut caps,
        0.0,
        1.25,
        &[
            n(localized("^ °", "` ~"), Backtick),
            glyphs("1 !", Num1, Exclamationmark),
            n(localized("2 \"", "2 @"), Num2),
            n(localized("3 §", "3 #"), Num3),
            n("4 $", Num4),
            n("5 %", Num5),
            n(localized("6 &", "6 ^"), Num6),
            if de {
                n("7 /", Num7).alt_gr(OpenCurlyBracket).with_shift(Slash)
            } else {
                n("7 &", Num7)
            },
            if de {
                n("8 (", Num8).alt_gr(OpenBracket)
            } else {
                n("8 *", Num8)
            },
            if de {
                n("9 )", Num9).alt_gr(CloseBracket)
            } else {
                n("9 (", Num9)
            },
            if de {
                n("0 =", Num0).alt_gr(CloseCurlyBracket).with_shift(Equals)
            } else {
                n("0 )", Num0)
            },
            if de {
                glyphs("ß ?", Minus, Questionmark).alt_gr(Backslash)
            } else {
                n("- _", Minus)
            },
            if de {
                glyphs("´ `", Equals, Backtick)
            } else {
                glyphs("= +", Equals, Plus)
            },
            n("\u{E0AE}", Backspace).wide(2.0),
        ],
    );

    row(
        &mut caps,
        0.0,
        2.25,
        &[
            k(Tab).wide(1.5),
            k(Q),
            k(W),
            k(E),
            k(R),
            k(T),
            k(if de { Z } else { Y }),
            k(U),
            k(I),
            k(O),
            k(P),
            if de {
                n("Ü", OpenBracket)
            } else {
                glyphs("[ {", OpenBracket, OpenCurlyBracket)
            },
            if de {
                glyphs("+ *", Plus, CloseBracket)
            } else {
                glyphs("] }", CloseBracket, CloseCurlyBracket)
            },
        ],
    );
    row(
        &mut caps,
        if de { 13.75 } else { 13.5 },
        2.25,
        &[if de {
            n("\u{E782}", Enter).wide(1.25).tall()
        } else {
            glyphs("\\ |", Backslash, Pipe).wide(1.5)
        }],
    );

    row(
        &mut caps,
        0.0,
        3.25,
        &[
            system(localized("Festst.", "Caps")).wide(1.75),
            k(A),
            k(S),
            k(D),
            k(F),
            k(G),
            k(H),
            k(J),
            k(K),
            k(L),
            if de {
                n("Ö", Semicolon)
            } else {
                glyphs("; :", Semicolon, Colon)
            },
            if de { n("Ä", Quote) } else { n("' \"", Quote) },
            if de {
                glyphs("# '", Backslash, Quote)
            } else {
                k(Enter).wide(2.25)
            },
        ],
    );

    row(
        &mut caps,
        0.0,
        4.25,
        &[modifier("\u{E52E}", Modifiers::SHIFT).wide(if de { 1.25 } else { 2.25 })],
    );
    if de {
        row(
            &mut caps,
            1.25,
            4.25,
            &[n("< >", IntlBackslash).alt_gr(Pipe)],
        );
    }
    row(
        &mut caps,
        2.25,
        4.25,
        &[
            k(if de { Y } else { Z }),
            k(X),
            k(C),
            k(V),
            k(B),
            k(N),
            k(M),
            if de {
                glyphs(", ;", Comma, Semicolon)
            } else {
                n(", <", Comma)
            },
            if de {
                glyphs(". :", Period, Colon)
            } else {
                n(". >", Period)
            },
            if de {
                n("- _", Minus)
            } else {
                glyphs("/ ?", Slash, Questionmark)
            },
            modifier("\u{E52E}", Modifiers::SHIFT).wide(2.75),
        ],
    );
    let ctrl = localized(t!("Ctrl"), "Ctrl");
    row(
        &mut caps,
        0.0,
        5.25,
        &[
            modifier(ctrl, Modifiers::COMMAND).wide(1.25),
            system("Win").wide(1.25),
            modifier(t!("Alt"), Modifiers::ALT).wide(1.25),
            n(localized(t!("Space"), "Space"), Space).wide(6.25),
            modifier(
                localized("AltGr", t!("Alt")),
                if de {
                    Modifiers::ALT | Modifiers::COMMAND
                } else {
                    Modifiers::ALT
                },
            )
            .wide(1.25),
            system("Win").wide(1.25),
            system(localized("Menü", "Menu")).wide(1.25),
            modifier(ctrl, Modifiers::COMMAND).wide(1.25),
        ],
    );

    row(
        &mut caps,
        NAV,
        1.25,
        &[
            n(localized(t!("Ins"), "Ins"), Insert),
            n(localized("Pos1", "Home"), Home),
            n(localized("Bild\u{E13C}", "PgUp"), PageUp),
        ],
    );
    row(
        &mut caps,
        NAV,
        2.25,
        &[
            n(localized(t!("Del"), "Del"), Delete),
            n(localized("Ende", "End"), End),
            n(localized("Bild\u{E136}", "PgDn"), PageDown),
        ],
    );
    row(&mut caps, NAV + 1.0, 4.25, &[n("\u{E08E}", ArrowUp)]);
    row(
        &mut caps,
        NAV,
        5.25,
        &[n("\u{E058}", ArrowLeft), n("\u{E03E}", ArrowDown), n("\u{E06C}", ArrowRight)],
    );

    row(
        &mut caps,
        NUM,
        1.25,
        &[system("Num"), k(Slash), system("*"), k(Minus)],
    );
    row(
        &mut caps,
        NUM,
        2.25,
        &[k(Num7), k(Num8), k(Num9), k(Plus).tall()],
    );
    row(&mut caps, NUM, 3.25, &[k(Num4), k(Num5), k(Num6)]);
    row(
        &mut caps,
        NUM,
        4.25,
        &[k(Num1), k(Num2), k(Num3), n("\u{E782}", Enter).tall()],
    );
    row(
        &mut caps,
        NUM,
        5.25,
        &[k(Num0).wide(2.0), if de { k(Comma) } else { k(Period) }],
    );
    caps
}

impl Cap {
    fn with_shift(mut self, code: Key) -> Self {
        if let Kind::Key { shifted, .. } = &mut self.kind {
            *shifted = Some(code);
        }
        self
    }
}

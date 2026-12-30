//! Interaktive Python-Sitzung, unabhängig vom Editor-Log.
use super::{OpenMap, Theme};
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
    Key, Modifiers, RichText, TextEdit, TextStyle,
};
use std::collections::VecDeque;

#[derive(Default)]
pub struct State {
    session: scripting::Console,
    input: String,
    history: VecDeque<String>,
    browsing: Option<usize>,
    draft: String,
    output: VecDeque<(Kind, String)>,
}

enum Kind {
    Input,
    Output,
    Error,
}

impl State {
    pub fn reset_session(&mut self) {
        self.session = Default::default();
        self.push(Kind::Output, t!("Script environment reloaded.").into());
    }

    fn push(&mut self, kind: Kind, line: String) {
        self.output.push_back((kind, line));
        if self.output.len() > 2000 {
            self.output.pop_front();
        }
    }

    fn browse(&mut self, older: bool) {
        let n = self.history.len();
        let pos = self.browsing.unwrap_or(n);
        if pos == n {
            self.draft.clone_from(&self.input);
        }
        let next = if older { pos.saturating_sub(1) } else { (pos + 1).min(n) };
        self.browsing = (next < n).then_some(next);
        self.input.clone_from(self.history.get(next).unwrap_or(&self.draft));
    }

    fn submit(&mut self, open: Option<&mut OpenMap>) {
        if self.input.trim().is_empty() {
            self.input.clear();
            return;
        }
        let terrain = open.as_ref().and_then(|o| o.terrain.clone());
        let height = |x, z| terrain.as_ref()?.height_at_world(x, z);
        let ctx = open.map(|o| scripting::Context {
            map: &mut o.map,
            terrain_height: terrain.as_ref().map(|_| &height as &dyn Fn(f32, f32) -> Option<f32>),
        });
        let Some(result) = self.session.submit(&self.input, ctx) else {
            let last = self.input.rsplit('\n').next().unwrap_or_default();
            let spaces = last.len() - last.trim_start().len() + if last.trim_end().ends_with(':') { 4 } else { 0 };
            self.input.push('\n');
            self.input.push_str(&" ".repeat(spaces));
            return;
        };
        let source = std::mem::take(&mut self.input);
        self.browsing = None;
        for (i, line) in source.lines().enumerate() {
            let prompt = if i == 0 { ">>>" } else { "..." };
            self.push(Kind::Input, format!("{prompt} {line}"));
        }
        if self.history.back() != Some(&source) {
            self.history.push_back(source);
            if self.history.len() > 200 {
                self.history.pop_front();
            }
        }
        match result {
            Ok(out) => {
                for line in out.lines {
                    self.push(Kind::Output, line);
                }
            }
            Err(e) => {
                for line in e.lines {
                    self.push(Kind::Output, line);
                }
                self.push(Kind::Error, e.message);
            }
        }
    }

    fn complete(&mut self, cursor: usize) -> usize {
        let end = self.input.char_indices().nth(cursor).map_or(self.input.len(), |(i, _)| i);
        let before = &self.input[..end];
        let prefix = before
            .rsplit(|c: char| !c.is_alphanumeric() && c != '_' && c != '.')
            .next()
            .unwrap_or_default();
        if prefix.is_empty() {
            self.input.insert_str(end, "    ");
            return cursor + 4;
        }
        let matches = self.session.completions(prefix);
        let Some(first) = matches.first() else {
            return cursor;
        };
        let mut common = first.as_str();
        for item in &matches {
            while !item.starts_with(common) {
                common = &common[..common.char_indices().next_back().unwrap().0];
            }
        }
        let suffix = common.strip_prefix(prefix).unwrap_or_default();
        self.input.insert_str(end, suffix);
        if matches.len() > 1 {
            self.push(Kind::Output, matches.join("  "));
        }
        cursor + suffix.chars().count()
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut State, open: Option<&mut OpenMap>, theme: &Theme) {
    ui.horizontal_wrapped(|ui| {
        if ui.button(t!("Clear")).on_hover_text(t!("Clear only the output")).clicked() {
            st.output.clear();
        }
        ui.weak(t!("↑ ↓ history    Tab complete    Shift+Enter new line"));
    });
    let id = ui.make_persistent_id("python-input");
    let focused = ui.memory(|m| m.has_focus(id));
    let key = |ui: &mut egui::Ui, k| {
        focused
            && ui.input_mut(|i| {
                let mut pressed = false;
                i.events.retain(|event| {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = event
                    {
                        if *key == k && *modifiers == Modifiers::NONE {
                            pressed = true;
                            return false;
                        }
                    }
                    true
                });
                pressed
            })
    };
    let mut execute = key(ui, Key::Enter);
    let tab = key(ui, Key::Tab);
    let history = !st.input.contains('\n') || st.browsing.is_some();
    let up = history && key(ui, Key::ArrowUp);
    let down = history && key(ui, Key::ArrowDown);
    let line_height = ui.text_style_height(&TextStyle::Monospace);
    let rows = (st.input.matches('\n').count() + 1).min(6);
    let input_height = (rows as f32 * line_height + 10.).max(ui.spacing().interact_size.y);
    let height = (ui.available_height() - input_height - ui.spacing().item_spacing.y - 10.).max(0.);
    egui::Frame::new().fill(theme.bg_input.c()).inner_margin(5.).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .max_height(height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.;
                ui.label(RichText::new("import betterGE as ge").monospace().weak())
                    .on_hover_text(t!("Already imported"));
                if open.is_none() {
                    ui.weak(t!("Open an I3D for the editor API."));
                }
                for (kind, line) in &st.output {
                    let text = RichText::new(line).monospace();
                    ui.label(match kind {
                        Kind::Input => text.color(theme.accent_text()),
                        Kind::Error => text.color(theme.error.c()),
                        Kind::Output => text,
                    });
                }
            });
    });
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(">>>").monospace().color(theme.accent_text()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            execute |= ui.button(t!("Run")).on_hover_text("Enter").clicked();
            egui::ScrollArea::vertical()
                .id_salt("python-edit")
                .max_height(input_height)
                .show(ui, |ui| {
                    let mut edit = TextEdit::multiline(&mut st.input)
                        .id(id)
                        .code_editor()
                        .desired_rows(1)
                        .desired_width(f32::INFINITY)
                        .hint_text(t!("Enter Python code …"))
                        .show(ui);
                    if edit.response.changed() {
                        st.browsing = None;
                    }
                    let cursor = if execute {
                        st.submit(open);
                        edit.response.request_focus();
                        st.input.chars().count()
                    } else if up || down {
                        st.browse(up);
                        st.input.chars().count()
                    } else if tab {
                        st.complete(edit.cursor_range.map_or(st.input.chars().count(), |r| r.primary.index.into()))
                    } else {
                        return;
                    };
                    edit.state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(cursor))));
                    edit.state.store(ui.ctx(), id);
                    ui.ctx().request_repaint();
                });
        });
    });
}

#[test]
fn keyboard_controls() {
    let ctx = egui::Context::default();
    let theme = Theme::default();
    let mut state = State::default();
    let mut frame = |events| {
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |panel| {
                let id = panel.make_persistent_id("python-input");
                panel.memory_mut(|m| m.request_focus(id));
                ui(panel, &mut state, None, &theme);
            },
        );
        state.input.clone()
    };
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    frame(vec![]);
    frame(vec![egui::Event::Text("x = 21".into())]);
    assert_eq!(frame(vec![key(Key::Enter, Modifiers::SHIFT)]), "x = 21\n");
    frame(vec![egui::Event::Text("x * 2".into())]);
    assert_eq!(frame(vec![key(Key::Enter, Modifiers::NONE)]), "");
    assert_eq!(frame(vec![key(Key::ArrowUp, Modifiers::NONE)]), "x = 21\nx * 2");
    assert_eq!(frame(vec![key(Key::ArrowDown, Modifiers::NONE)]), "");
    frame(vec![egui::Event::Text("ge.getSel".into())]);
    assert!(frame(vec![key(Key::Tab, Modifiers::NONE)]).starts_with("ge.getSelected"));
    assert_eq!(state.output.back().unwrap().1, "42");
}

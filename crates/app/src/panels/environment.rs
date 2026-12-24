//! Fenster „Umgebung“: Uhrzeit, Datum und Wetter der Vorschau, dazu die Voreinstellungen für Wolken und Niederschlag aus
//! der `environment.xml` der Map. Die Werte liegen in `scene::environment`, die Darstellung in [`crate::environment`].

use eframe::egui::{self, vec2, RichText};
use egui_phosphor::regular as icons;
use scene::environment::xml::PresetKind;
use scene::environment::{sun, Blend, EnvironmentState, Source, Weather};

use super::widgets::{form_row, group, section, Message, FOOTER_BUTTON};
use super::OpenMap;
use crate::dialog::bar;
use crate::theme::Theme;

/// Gemeinsame Beschriftungsspalte.
const LABEL: f32 = 128.0;
const MONTHS: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];

pub struct EnvironmentPanel {
    pub playing: bool,
    /// Vorschau-Minuten je Sekunde.
    speed: f32,
    kind: PresetKind,
    preset: String,
    status: Message,
}

impl Default for EnvironmentPanel {
    fn default() -> Self {
        Self { playing: false, speed: 30.0, kind: PresetKind::Clouds, preset: String::new(), status: Message::default() }
    }
}

impl EnvironmentPanel {
    /// Uhr weiterstellen, `dt` in Sekunden.
    pub fn tick(&mut self, open: Option<&mut OpenMap>, dt: f32, ctx: &egui::Context) {
        let Some(p) = open.map(|o| &mut o.map.environment_mut().preview).filter(|p| p.enabled) else {
            self.playing = false;
            return;
        };
        if self.playing {
            p.hour = (p.hour + dt * self.speed / 60.0).rem_euclid(24.0);
            ctx.request_repaint();
        }
    }
}

pub fn ui(ui: &mut egui::Ui, st: &mut EnvironmentPanel, open: Option<&mut OpenMap>, theme: &Theme) {
    let Some(o) = open else {
        ui.centered_and_justified(|ui| ui.label(RichText::new("Keine I3D geladen").weak()));
        return;
    };
    o.map.ensure_environment();
    egui::Panel::bottom("environment_footer").frame(bar(theme)).show(ui, |ui| footer(ui, st, o, theme));
    egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let lowest = lowest_terrain(o);
            let env = o.map.environment_mut();
            header(ui, env, theme);
            group(ui, theme, "Zeit", |ui| time_group(ui, st, env));
            group(ui, theme, "Wetter", |ui| weather_group(ui, st, env));
            group(ui, theme, "Vegetation und Boden", ground_group(env));
            group(ui, theme, "Nebel", |ui| fog_group(ui, st, env, lowest));
            section(ui, "environment-presets", "Voreinstellung bearbeiten", false, |ui| preset_group(ui, st, env));
        });
    });
}

fn header(ui: &mut egui::Ui, env: &mut EnvironmentState, theme: &Theme) {
    ui.checkbox(&mut env.preview.enabled, "Umgebung im Viewport zeigen").on_hover_text(
        "Licht, Himmel und Sichtbarkeit nach Uhrzeit, Datum und Wetter. Die Sonne in der i3d bleibt, wie sie ist.",
    );
    let (text, path) = match &env.source {
        Source::Map(p) => ("Werte aus der environment.xml der Map".to_string(), Some(p)),
        Source::Basegame(p) => ("Werte aus dem Spielordner, nur lesbar. Zum Bearbeiten braucht der Mod eine eigene environment.xml.".to_string(), Some(p)),
        _ => ("Keine environment.xml gefunden. Es gelten eingebaute Werte.".to_string(), None),
    };
    let own = matches!(env.source, Source::Map(_));
    let color = if own { theme.text_weak.c() } else { theme.warn.c() };
    let r = ui.add(egui::Label::new(RichText::new(text).small().color(color)).wrap());
    let mut hint: Vec<String> = path.map(|p| p.display().to_string()).into_iter().collect();
    hint.extend(env.problems.iter().cloned());
    r.on_hover_text(hint.join("\n"));
    if let Some(first) = env.problems.first() {
        let more = if env.problems.len() > 1 { format!(" (und {} weitere)", env.problems.len() - 1) } else { String::new() };
        ui.add(egui::Label::new(RichText::new(format!("{} {first}{more}", icons::WARNING)).small().color(theme.warn.c())).wrap())
            .on_hover_text(env.problems.join("\n"));
    }
}

/// Regler über die ganze Eingabespalte.
fn slider(ui: &mut egui::Ui, label: &str, hint: &str, slider: egui::Slider<'_>) -> bool {
    form_row(ui, LABEL, label, hint, |ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - 64.0).max(40.0);
        ui.add(slider).changed()
    })
}

pub fn clock(hour: f64) -> String {
    let minutes = (hour * 60.0).round() as i64;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

pub fn parse_clock(text: &str) -> Option<f64> {
    let t = text.trim();
    let Some((h, m)) = t.split_once(':') else { return t.replace(',', ".").parse().ok() };
    Some(h.trim().parse::<f64>().ok()? + m.trim().parse::<f64>().ok()? / 60.0)
}

fn time_group(ui: &mut egui::Ui, st: &mut EnvironmentPanel, env: &mut EnvironmentState) {
    let latitude = env.latitude();
    let p = &mut env.preview;
    ui.add_enabled_ui(p.enabled, |ui| {
        let day = sun::Daylight::new(p.day, latitude);
        let hint = format!("Sonnenaufgang gegen {}, Sonnenuntergang gegen {} (Breitengrad {latitude}°)", clock(day.day_start as f64), clock(day.day_end as f64));
        let time = egui::Slider::new(&mut p.hour, 0.0..=24.0).custom_formatter(|v, _| clock(v)).custom_parser(parse_clock);
        slider(ui, "Uhrzeit", &hint, time);
        form_row(ui, LABEL, "Abspielen", "Uhr im Zeitraffer laufen lassen.", |ui| {
            let (icon, text) = if st.playing { (icons::PAUSE, "Anhalten") } else { (icons::PLAY, "Abspielen") };
            if ui.add(egui::Button::new(format!("{icon} {text}")).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                st.playing = !st.playing;
            }
            let speed = egui::DragValue::new(&mut st.speed).range(1.0..=600.0).speed(1.0).max_decimals(0).suffix(" min/s");
            ui.add_sized(vec2(ui.available_width(), ui.spacing().interact_size.y), speed).on_hover_text("Minuten der Vorschau je Sekunde");
        });
        let (mut month, mut day) = sun::month_day(p.day);
        form_row(ui, LABEL, "Datum", "Bestimmt Jahreszeit, Tageslänge und Höhe der Sonne.", |ui| {
            let half = (ui.available_width() - ui.spacing().item_spacing.x) * 0.6;
            egui::ComboBox::from_id_salt("environment-month").width(half).selected_text(MONTHS[month as usize - 1]).show_ui(ui, |ui| {
                for (i, name) in MONTHS.iter().enumerate() {
                    if ui.selectable_label(month as usize == i + 1, *name).clicked() {
                        month = i as u32 + 1;
                    }
                }
            });
            let drag = egui::DragValue::new(&mut day).range(1..=sun::days_in_month(month)).speed(0.1).suffix(".");
            ui.add_sized(vec2(ui.available_width(), ui.spacing().interact_size.y), drag);
        });
        p.day = sun::day_of_year(month, day);
        form_row(ui, LABEL, "Jahreszeit", "Folgt aus dem Datum. Schaltet Objekte mit Jahreszeitmaske und die Farben der Vegetation um.", |ui| ui.label(p.season().label()));
    });
}

fn preset_combo(ui: &mut egui::Ui, id: &str, width: f32, names: &[String], none: bool, value: &mut String) -> bool {
    let before = value.clone();
    let text = if value.is_empty() { "keine" } else { value.as_str() }.to_string();
    ui.scope(|ui| {
        // Sonst macht ein langer Name das Feld breiter als seine Hälfte.
        ui.set_max_width(width);
        egui::ComboBox::from_id_salt(id).width(width).truncate().selected_text(text).show_ui(ui, |ui| {
            if none {
                ui.selectable_value(value, String::new(), "keine");
            }
            for n in names {
                ui.selectable_value(value, n.clone(), n);
            }
        });
    });
    *value != before
}

/// Zwei Voreinstellungen nebeneinander und darunter der Regler zum Überblenden.
fn blend_rows(ui: &mut egui::Ui, label: &str, hint: &str, names: &[String], none: bool, b: &mut Blend) {
    form_row(ui, LABEL, label, hint, |ui| {
        ui.add_enabled_ui(!names.is_empty(), |ui| {
            let half = (ui.available_width() - ui.spacing().item_spacing.x) * 0.5;
            let same = b.from == b.to;
            if preset_combo(ui, &format!("{label}-from"), half, names, none, &mut b.from) && same {
                // Ohne Überblendung wählt das erste Feld allein
                b.to = b.from.clone();
            }
            preset_combo(ui, &format!("{label}-to"), ui.available_width(), names, none, &mut b.to);
        });
    });
    ui.add_enabled_ui(b.from != b.to, |ui| {
        slider(ui, "Überblenden", "Vom linken zum rechten Eintrag. Ausgegraut, wenn beide gleich sind.", egui::Slider::new(&mut b.mix, 0.0..=1.0).fixed_decimals(2));
    });
}

fn weather_group(ui: &mut egui::Ui, st: &mut EnvironmentPanel, env: &mut EnvironmentState) {
    ui.add_enabled_ui(env.preview.enabled, |ui| {
        let mut weather = env.preview.weather;
        form_row(ui, LABEL, "Wetter", "Wählt Wolken, Niederschlag, Wind, Schnee und Nässe passend zur Jahreszeit und schaltet Objekte mit Wettermaske um.", |ui| {
            egui::ComboBox::from_id_salt("environment-weather").width(ui.available_width()).selected_text(weather.label()).show_ui(ui, |ui| {
                for w in Weather::ALL {
                    ui.selectable_value(&mut weather, w, w.label());
                }
            });
        });
        if weather != env.preview.weather && !env.set_weather(weather) {
            st.status.0 = Some((true, format!("„{}“ kommt im {} dieser Map nicht vor", weather.label(), env.preview.season().label())));
        }
        let names = |kind| env.xml.as_ref().map(|x| x.presets(kind)).unwrap_or_default();
        let (clouds, rain) = (names(PresetKind::Clouds), names(PresetKind::Rain));
        blend_rows(ui, "Wolken", "Voreinstellung aus <clouds>. Rechts die zweite zum Überblenden.", &clouds, false, &mut env.preview.clouds);
        blend_rows(ui, "Niederschlag", "Voreinstellung aus <rain>. Staub und Pollen zeigt die Vorschau nicht.", &rain, true, &mut env.preview.rain);
    });
}

fn ground_group(env: &mut EnvironmentState) -> impl FnOnce(&mut egui::Ui) + '_ {
    move |ui| {
        let p = &mut env.preview;
        slider(ui, "Wind", "Stärke der Windbewegung, 1 = 28 m/s. Wirkt auch ohne Umgebungsvorschau.", egui::Slider::new(&mut p.wind, 0.0..=1.0).fixed_decimals(2));
        ui.add_enabled_ui(p.enabled, |ui| {
            slider(ui, "Windrichtung (°)", "0 = nach Süden (+z), 90 = nach Osten (+x).", egui::Slider::new(&mut p.wind_direction, 0.0..=360.0).fixed_decimals(0));
        });
        slider(ui, "Schnee", "Schneedecke der Shader. Boden und Bewuchs deckt nur die Umgebungsvorschau zu.", egui::Slider::new(&mut p.snow, 0.0..=1.0).fixed_decimals(2));
        slider(ui, "Nässe", "Nässe der Shader. Der Boden wird nur in der Umgebungsvorschau nass.", egui::Slider::new(&mut p.wetness, 0.0..=1.0).fixed_decimals(2));
    }
}

/// Tiefster Punkt des Geländes (Welt), `None` ohne Gelände.
fn lowest_terrain(o: &OpenMap) -> Option<f32> {
    let t = o.terrain.as_ref()?;
    let size = render::glam::Vec2::new(t.width as f32, t.height as f32);
    Some(t.height_range_texels(render::glam::Vec2::ZERO, size).0 + t.model.w_axis.y)
}

/// Ergebnis von „Nebelhöhe prüfen“: (in Ordnung, Text).
fn fog_report(env: &EnvironmentState, lowest: Option<f32>) -> (bool, String) {
    let Some(lowest) = lowest else { return (false, "Die Map hat kein Gelände".into()) };
    let Some(xml) = &env.xml else { return (false, "Keine environment.xml geladen".into()) };
    let hidden = xml.fog_below_terrain(lowest);
    if hidden.is_empty() {
        return (true, format!("Nebelhöhe passt: Der tiefste Punkt liegt bei {lowest:.1} m"));
    }
    let list: Vec<String> = hidden.iter().map(|(s, h)| format!("{} ({h:.0} m)", s.label())).collect();
    (false, format!("{} Jahreszeit(en) ohne sichtbaren Nebel, das Gelände beginnt erst bei {lowest:.1} m: {}", hidden.len(), list.join(", ")))
}

fn fog_group(ui: &mut egui::Ui, st: &mut EnvironmentPanel, env: &mut EnvironmentState, lowest: Option<f32>) {
    ui.add_enabled_ui(env.preview.enabled, |ui| {
        slider(ui, "Höhennebel", "0 = klar, 1 = stärkster Nebel dieser Jahreszeit (<heightFog>). Dichte und Höhe wachsen zusammen.", egui::Slider::new(&mut env.preview.fog, 0.0..=1.0).fixed_decimals(2));
    });
    form_row(ui, LABEL, "Gelände", "Liegt die Oberkante des Nebels unter dem Gelände, ist er im Spiel nie zu sehen.", |ui| {
        if ui.add_sized(vec2(ui.available_width(), ui.spacing().interact_size.y), egui::Button::new("Nebelhöhe prüfen")).clicked() {
            let (ok, text) = fog_report(env, lowest);
            if ok { st.status.ok(text) } else { st.status.fail(text) }
        }
    });
}

fn preset_group(ui: &mut egui::Ui, st: &mut EnvironmentPanel, env: &mut EnvironmentState) {
    let (clouds, rain) = (env.preview.clouds.from.clone(), env.preview.rain.from.clone());
    let editable = env.can_save();
    let Some(xml) = env.xml.as_mut() else {
        ui.label(RichText::new("Keine environment.xml geladen").weak());
        return;
    };
    let before = st.kind;
    form_row(ui, LABEL, "Art", "", |ui| {
        let name = |k| if k == PresetKind::Clouds { "Wolken" } else { "Niederschlag" };
        egui::ComboBox::from_id_salt("environment-kind").width(ui.available_width()).selected_text(name(st.kind)).show_ui(ui, |ui| {
            for k in PresetKind::ALL {
                ui.selectable_value(&mut st.kind, k, name(k));
            }
        });
    });
    let names = xml.presets(st.kind);
    if before != st.kind || !names.contains(&st.preset) {
        let shown = if st.kind == PresetKind::Clouds { clouds } else { rain };
        st.preset = names.iter().find(|n| **n == shown).or(names.first()).cloned().unwrap_or_default();
    }
    form_row(ui, LABEL, "Voreinstellung", "Zum Beobachten der Änderungen oben dieselbe auswählen.", |ui| {
        preset_combo(ui, "environment-preset", ui.available_width(), &names, false, &mut st.preset);
    });
    if st.preset.is_empty() {
        return;
    }
    if !editable {
        ui.add(egui::Label::new(RichText::new("Nur lesbar: Bearbeiten geht mit einer environment.xml im eigenen Mod.").weak().small()).wrap());
    }
    ui.add_enabled_ui(editable, |ui| {
        for f in st.kind.fields() {
            let current = xml.value(st.kind, &st.preset, f).unwrap_or(f.default);
            let mut v = current;
            // Werte außerhalb des üblichen Bereichs bleiben erhalten
            let s = egui::Slider::new(&mut v, f.range.0..=f.range.1).clamping(egui::SliderClamping::Never);
            let s = if f.integer { s.integer() } else { s.max_decimals(if f.range.1 <= 0.2 { 4 } else { 2 }) };
            if slider(ui, f.label, f.key, s) && v != current {
                if let Err(e) = xml.set_value(st.kind, &st.preset, f, v) {
                    st.status.fail(format!("{}: {e}", f.label));
                }
            }
        }
        let changed = xml.is_changed(st.kind, &st.preset);
        let button = egui::Button::new("Diese Voreinstellung zurücksetzen");
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        if ui.add_enabled_ui(changed, |ui| ui.add_sized(size, button)).inner.on_hover_text("Zurück zu den Werten in der Datei").clicked() {
            xml.revert(st.kind, &st.preset);
        }
    });
}

fn footer(ui: &mut egui::Ui, st: &mut EnvironmentPanel, o: &mut OpenMap, theme: &Theme) {
    let dirty = o.map.environment().is_dirty();
    let hint = if dirty { "Geänderte Voreinstellungen sind noch nicht in der environment.xml." } else { "Zeit und Wetter sind nur Vorschau, die Map bleibt unverändert." };
    st.status.show_in_footer(ui, theme, hint);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let can_save = dirty && o.map.environment().can_save();
        let save = ui.add_enabled(can_save, theme.primary_button("Speichern").min_size(vec2(FOOTER_BUTTON, 0.0)));
        if save.on_hover_text("Geänderte Voreinstellungen in die environment.xml der Map schreiben. Alles andere in der Datei bleibt.").clicked() {
            let result = o.map.save_environment();
            st.status.report("Umgebung gespeichert", result, |p| p.display().to_string());
        }
        let discard = ui.add_enabled(dirty, egui::Button::new("Verwerfen").min_size(vec2(FOOTER_BUTTON, 0.0)));
        if discard.on_hover_text("Alle Änderungen an Voreinstellungen zurücknehmen").clicked() {
            if let Some(x) = o.map.environment_mut().xml.as_mut() {
                x.revert_all();
            }
            st.status.ok("Änderungen an der Umgebung verworfen");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_reads_back_what_it_shows() {
        assert_eq!((clock(6.5), clock(23.999), clock(0.0)), ("06:30".into(), "24:00".into(), "00:00".into()));
        assert_eq!((parse_clock("6:45"), parse_clock("19,5"), parse_clock("x")), (Some(6.75), Some(19.5), None));
    }

    #[test]
    fn fog_check_names_the_missing_piece() {
        let env = EnvironmentState::default();
        assert!(!fog_report(&env, None).0 && fog_report(&env, None).1.contains("Gelände"));
        assert!(fog_report(&env, Some(10.0)).1.contains("environment.xml"));
    }
}

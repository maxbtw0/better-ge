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
const MONTHS: [&str; 12] = [i18n::tn!("January"), i18n::tn!("February"), i18n::tn!("March"), i18n::tn!("April"), i18n::tn!("May"), i18n::tn!("June"), i18n::tn!("July"), i18n::tn!("August"), i18n::tn!("September"), i18n::tn!("October"), i18n::tn!("November"), i18n::tn!("December")];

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
        ui.centered_and_justified(|ui| ui.label(RichText::new(t!("No I3D loaded")).weak()));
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
            group(ui, theme, t!("Time"), |ui| time_group(ui, st, env));
            group(ui, theme, t!("Weather"), |ui| weather_group(ui, st, env));
            group(ui, theme, t!("Vegetation and ground"), ground_group(env));
            group(ui, theme, t!("Fog"), |ui| fog_group(ui, st, env, lowest));
            section(ui, "environment-presets", t!("Edit preset"), false, |ui| preset_group(ui, st, env));
        });
    });
}

fn header(ui: &mut egui::Ui, env: &mut EnvironmentState, theme: &Theme) {
    ui.checkbox(&mut env.preview.enabled, t!("Show environment in the viewport")).on_hover_text(
        t!("Light, sky and visibility by time, date and weather. The sun in the i3d stays as it is."),
    );
    let (text, path) = match &env.source {
        Source::Map(p) => (t!("Values from the environment.xml of the map").to_string(), Some(p)),
        Source::Basegame(p) => (t!("Values from the game folder, read-only. To edit them, the mod needs its own environment.xml.").to_string(), Some(p)),
        _ => (t!("No environment.xml found. Built-in values are used.").to_string(), None),
    };
    let own = matches!(env.source, Source::Map(_));
    let color = if own { theme.text_weak.c() } else { theme.warn.c() };
    let r = ui.add(egui::Label::new(RichText::new(text).small().color(color)).wrap());
    let mut hint: Vec<String> = path.map(|p| p.display().to_string()).into_iter().collect();
    hint.extend(env.problems.iter().cloned());
    r.on_hover_text(hint.join("\n"));
    if let Some(first) = env.problems.first() {
        let more = if env.problems.len() > 1 { t!(" (and {} more)", env.problems.len() - 1) } else { String::new() };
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
        let hint = t!("Sunrise around {}, sunset around {} (latitude {latitude}°)", clock(day.day_start as f64), clock(day.day_end as f64));
        let time = egui::Slider::new(&mut p.hour, 0.0..=24.0).custom_formatter(|v, _| clock(v)).custom_parser(parse_clock);
        slider(ui, t!("Time of day"), &hint, time);
        form_row(ui, LABEL, t!("Play"), t!("Run the clock in time lapse."), |ui| {
            let (icon, text) = if st.playing { (icons::PAUSE, t!("Stop")) } else { (icons::PLAY, t!("Play")) };
            if ui.add(egui::Button::new(format!("{icon} {text}")).min_size(vec2(FOOTER_BUTTON, 0.0))).clicked() {
                st.playing = !st.playing;
            }
            let speed = egui::DragValue::new(&mut st.speed).range(1.0..=600.0).speed(1.0).max_decimals(0).suffix(t!(" min/s"));
            ui.add_sized(vec2(ui.available_width(), ui.spacing().interact_size.y), speed).on_hover_text(t!("Preview minutes per second"));
        });
        let (mut month, mut day) = sun::month_day(p.day);
        form_row(ui, LABEL, t!("Date"), t!("Determines season, day length and height of the sun."), |ui| {
            let half = (ui.available_width() - ui.spacing().item_spacing.x) * 0.6;
            egui::ComboBox::from_id_salt("environment-month").width(half).selected_text(i18n::tr(MONTHS[month as usize - 1])).show_ui(ui, |ui| {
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
        form_row(ui, LABEL, t!("Season"), t!("Follows from the date. Switches objects with a season mask and the vegetation colors."), |ui| ui.label(p.season().label()));
    });
}

fn preset_combo(ui: &mut egui::Ui, id: &str, width: f32, names: &[String], none: bool, value: &mut String) -> bool {
    let before = value.clone();
    let text = if value.is_empty() { t!("none##plural") } else { value.as_str() }.to_string();
    ui.scope(|ui| {
        // Sonst macht ein langer Name das Feld breiter als seine Hälfte.
        ui.set_max_width(width);
        egui::ComboBox::from_id_salt(id).width(width).truncate().selected_text(text).show_ui(ui, |ui| {
            if none {
                ui.selectable_value(value, String::new(), t!("none##plural"));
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
        slider(ui, t!("Blend"), t!("From the left to the right entry. Greyed out if both are the same."), egui::Slider::new(&mut b.mix, 0.0..=1.0).fixed_decimals(2));
    });
}

fn weather_group(ui: &mut egui::Ui, st: &mut EnvironmentPanel, env: &mut EnvironmentState) {
    ui.add_enabled_ui(env.preview.enabled, |ui| {
        let mut weather = env.preview.weather;
        form_row(ui, LABEL, t!("Weather"), t!("Chooses clouds, precipitation, wind, snow and wetness for the season and switches objects with a weather mask."), |ui| {
            egui::ComboBox::from_id_salt("environment-weather").width(ui.available_width()).selected_text(weather.label()).show_ui(ui, |ui| {
                for w in Weather::ALL {
                    ui.selectable_value(&mut weather, w, w.label());
                }
            });
        });
        if weather != env.preview.weather && !env.set_weather(weather) {
            st.status.0 = Some((true, t!("“{}” does not occur in {} on this map", weather.label(), env.preview.season().label())));
        }
        let names = |kind| env.xml.as_ref().map(|x| x.presets(kind)).unwrap_or_default();
        let (clouds, rain) = (names(PresetKind::Clouds), names(PresetKind::Rain));
        blend_rows(ui, t!("Clouds"), t!("Preset from <clouds>. On the right the second one for blending."), &clouds, false, &mut env.preview.clouds);
        blend_rows(ui, t!("Precipitation"), t!("Preset from <rain>. The preview does not show dust and pollen."), &rain, true, &mut env.preview.rain);
    });
}

fn ground_group(env: &mut EnvironmentState) -> impl FnOnce(&mut egui::Ui) + '_ {
    move |ui| {
        let p = &mut env.preview;
        slider(ui, t!("Wind"), t!("Strength of the wind movement, 1 = 28 m/s. Also works without the environment preview."), egui::Slider::new(&mut p.wind, 0.0..=1.0).fixed_decimals(2));
        ui.add_enabled_ui(p.enabled, |ui| {
            slider(ui, t!("Wind direction (°)"), t!("0 = to the south (+z), 90 = to the east (+x)."), egui::Slider::new(&mut p.wind_direction, 0.0..=360.0).fixed_decimals(0));
        });
        slider(ui, t!("Snow"), t!("Snow cover of the shaders. Ground and vegetation are covered only in the environment preview."), egui::Slider::new(&mut p.snow, 0.0..=1.0).fixed_decimals(2));
        slider(ui, t!("Wetness"), t!("Wetness of the shaders. The ground gets wet only in the environment preview."), egui::Slider::new(&mut p.wetness, 0.0..=1.0).fixed_decimals(2));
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
    let Some(lowest) = lowest else { return (false, t!("The map has no terrain").into()) };
    let Some(xml) = &env.xml else { return (false, t!("No environment.xml loaded").into()) };
    let hidden = xml.fog_below_terrain(lowest);
    if hidden.is_empty() {
        return (true, t!("Fog height is fine: the lowest point is at {lowest:.1} m"));
    }
    let list: Vec<String> = hidden.iter().map(|(s, h)| format!("{} ({h:.0} m)", s.label())).collect();
    (false, t!("{} season(s) without visible fog, the terrain only starts at {lowest:.1} m: {}", hidden.len(), list.join(", ")))
}

fn fog_group(ui: &mut egui::Ui, st: &mut EnvironmentPanel, env: &mut EnvironmentState, lowest: Option<f32>) {
    ui.add_enabled_ui(env.preview.enabled, |ui| {
        slider(ui, t!("Height fog"), t!("0 = clear, 1 = strongest fog of this season (<heightFog>). Density and height grow together."), egui::Slider::new(&mut env.preview.fog, 0.0..=1.0).fixed_decimals(2));
    });
    form_row(ui, LABEL, t!("Terrain"), t!("If the top of the fog is below the terrain, it is never visible in the game."), |ui| {
        if ui.add_sized(vec2(ui.available_width(), ui.spacing().interact_size.y), egui::Button::new(t!("Check fog height"))).clicked() {
            let (ok, text) = fog_report(env, lowest);
            if ok { st.status.ok(text) } else { st.status.fail(text) }
        }
    });
}

fn preset_group(ui: &mut egui::Ui, st: &mut EnvironmentPanel, env: &mut EnvironmentState) {
    let (clouds, rain) = (env.preview.clouds.from.clone(), env.preview.rain.from.clone());
    let editable = env.can_save();
    let Some(xml) = env.xml.as_mut() else {
        ui.label(RichText::new(t!("No environment.xml loaded")).weak());
        return;
    };
    let before = st.kind;
    form_row(ui, LABEL, t!("Kind"), "", |ui| {
        let name = |k| if k == PresetKind::Clouds { t!("Clouds") } else { t!("Precipitation") };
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
    form_row(ui, LABEL, t!("Preset"), t!("Select the same one above to watch the changes."), |ui| {
        preset_combo(ui, "environment-preset", ui.available_width(), &names, false, &mut st.preset);
    });
    if st.preset.is_empty() {
        return;
    }
    if !editable {
        ui.add(egui::Label::new(RichText::new(t!("Read-only: editing needs an environment.xml in your own mod.")).weak().small()).wrap());
    }
    ui.add_enabled_ui(editable, |ui| {
        for f in st.kind.fields() {
            let current = xml.value(st.kind, &st.preset, f).unwrap_or(f.default);
            let mut v = current;
            // Werte außerhalb des üblichen Bereichs bleiben erhalten
            let s = egui::Slider::new(&mut v, f.range.0..=f.range.1).clamping(egui::SliderClamping::Never);
            let s = if f.integer { s.integer() } else { s.max_decimals(if f.range.1 <= 0.2 { 4 } else { 2 }) };
            if slider(ui, i18n::tr(f.label), f.key, s) && v != current {
                if let Err(e) = xml.set_value(st.kind, &st.preset, f, v) {
                    st.status.fail(format!("{}: {e}", i18n::tr(f.label)));
                }
            }
        }
        let changed = xml.is_changed(st.kind, &st.preset);
        let button = egui::Button::new(t!("Reset this preset"));
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        if ui.add_enabled_ui(changed, |ui| ui.add_sized(size, button)).inner.on_hover_text(t!("Back to the values in the file")).clicked() {
            xml.revert(st.kind, &st.preset);
        }
    });
}

fn footer(ui: &mut egui::Ui, st: &mut EnvironmentPanel, o: &mut OpenMap, theme: &Theme) {
    let dirty = o.map.environment().is_dirty();
    let hint = if dirty { t!("Changed presets are not in the environment.xml yet.") } else { t!("Time and weather are only a preview, the map stays unchanged.") };
    st.status.show_in_footer(ui, theme, hint);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let can_save = dirty && o.map.environment().can_save();
        let save = ui.add_enabled(can_save, theme.primary_button(t!("Save")).min_size(vec2(FOOTER_BUTTON, 0.0)));
        if save.on_hover_text(t!("Write changed presets to the environment.xml of the map. Everything else in the file stays.")).clicked() {
            let result = o.map.save_environment();
            st.status.report(t!("Environment saved"), result, |p| p.display().to_string());
        }
        let discard = ui.add_enabled(dirty, egui::Button::new(t!("Discard")).min_size(vec2(FOOTER_BUTTON, 0.0)));
        if discard.on_hover_text(t!("Undo all changes to presets")).clicked() {
            if let Some(x) = o.map.environment_mut().xml.as_mut() {
                x.revert_all();
            }
            st.status.ok(t!("Changes to the environment discarded"));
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
        assert!(!fog_report(&env, None).0 && fog_report(&env, None).1.contains("terrain"));
        assert!(fog_report(&env, Some(10.0)).1.contains("environment.xml"));
    }
}

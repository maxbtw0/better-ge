//! Reiter „Prozedural“ in den Terrain Brushes: frei oder auf eine Maske malen. Was platziert wird, steht im Fenster
//! „Prozedurale Platzierung“ ([`super::procedural`]).

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::procedural::{Preset, LOCK_FOLIAGE, LOCK_TEXTURE, LOCK_TREES};

use super::procedural::{lock_boxes, preview, run_button, ProceduralPanel};
use super::terrain_brush::{combo, row, section};
use super::{OpenMap, PanelRequest};
use crate::procedural::{MaskTarget, Mode};
use crate::terrain_brush::BrushState;
use crate::theme::Theme;

pub fn sections(ui: &mut egui::Ui, panel: &mut ProceduralPanel, st: &mut BrushState, o: &mut OpenMap, theme: &Theme, requests: &mut Vec<PanelRequest>) {
    panel.load(ui.ctx(), o);
    section(ui, "placement", "Malen", true, |ui| {
        row(ui, "Modus", "", |ui| {
            for mode in Mode::ALL {
                ui.selectable_value(&mut st.cfg.procedural.mode, mode, mode.label()).on_hover_text(mode.hint());
            }
        });
        match st.cfg.procedural.mode {
            Mode::Free => free_row(ui, st, o),
            Mode::Masks => mask_rows(ui, st, o),
        }
    });
    let shown = shown_presets(st, o);
    for p in &shown {
        if shown.len() > 1 {
            ui.label(RichText::new(&p.name).weak());
        }
        preview(ui, panel, p, o, theme);
    }
    if st.cfg.procedural.mode == Mode::Masks && shown.is_empty() && matches!(st.procedural.mask_target(&o.map), Some(MaskTarget::Mask(_))) {
        ui.label(RichText::new("Diese Maske hat noch keine eingeschaltete Regel.").weak());
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button(format!("{} Regeln bearbeiten…", icons::SLIDERS_HORIZONTAL)).on_hover_text("Fenster „Prozedurale Platzierung“: Bäume, Foliage und Texturen mit ihren Anteilen festlegen").clicked() {
            edit_shown(st, o);
            requests.push(PanelRequest::ShowTab(crate::workspace::Tab::Placement));
        }
        if st.cfg.procedural.mode == Mode::Masks {
            run_button(ui, st, o, theme);
        }
    });
    ui.add_space(4.0);
    let c = &mut st.cfg.procedural;
    section(ui, "placement-protect", "Schützen", true, |ui| {
        row(ui, "Nicht ändern", "Diese Arten lassen Pinsel und Regeln unberührt", |ui| {
            ui.horizontal_wrapped(|ui| lock_boxes(ui, &mut c.locks));
        });
        row(ui, "Felder", "Nichts auf bearbeiteten Feldboden setzen", |ui| {
            ui.checkbox(&mut c.skip_fields, "aussparen");
        });
        row(ui, "Blockmaske", "Die Sperren der Map gelten auch für den Pinsel. In den Basegame-Maps ist fast alles gesperrt.", |ui| {
            ui.checkbox(&mut c.use_block_mask, "beachten");
        });
        if c.mode == Mode::Free {
            row(ui, "Alte Foliage", "Aus: Lücken der Dichte behalten, was vorher dort stand", |ui| {
                ui.checkbox(&mut c.replace_foliage, "ersetzen");
            });
        }
        row(ui, "Zielgruppe", "TransformGroup, in die Bäume und Objekte kommen. Der GE nimmt procGenGroup.", |ui| {
            ui.add(egui::TextEdit::singleline(&mut c.target).hint_text(scene::procedural::TARGET_GROUP).desired_width(ui.available_width().min(200.0)));
        });
    });
}

/// Auswahl fürs freie Malen: Presets und die Regeln der Map.
fn free_row(ui: &mut egui::Ui, st: &mut BrushState, o: &OpenMap) {
    let rules: Vec<String> = st.procedural.rules(&o.map).iter().filter(|r| r.editable() && r.python.is_none()).map(|r| r.preset.name.clone()).collect();
    st.procedural.free_rule = st.procedural.free_rule.take().filter(|n| rules.contains(n));
    let text = st.procedural.free_rule.clone().or(st.cfg.procedural.preset().map(|p| p.name.clone())).unwrap_or_else(|| "–".into());
    row(ui, "Regel", "Was gemalt wird: ein Preset oder die Zusammenstellung einer Regel dieser Map", |ui| {
        combo(ui, "placement-preset", text, 0.0, |ui| {
            let (cfg, state) = (&mut st.cfg.procedural, &mut st.procedural);
            ui.label(RichText::new("Presets").weak());
            for (i, p) in cfg.presets.iter().enumerate() {
                if ui.selectable_label(state.free_rule.is_none() && cfg.selected == i, &p.name).clicked() {
                    cfg.selected = i;
                    state.free_rule = None;
                }
            }
            if !rules.is_empty() {
                ui.separator();
                ui.label(RichText::new("Regeln dieser Map").weak());
            }
            for n in &rules {
                if ui.selectable_label(state.free_rule.as_ref() == Some(n), n).clicked() {
                    state.free_rule = Some(n.clone());
                }
            }
        });
    });
}

fn mask_rows(ui: &mut egui::Ui, st: &mut BrushState, o: &OpenMap) {
    const BLOCK: &str = "Sperren (Blockmaske)";
    let target = st.procedural.mask_target(&o.map);
    let text = match &target {
        Some(MaskTarget::Mask(n)) => n.clone(),
        Some(MaskTarget::Block) => BLOCK.into(),
        None => "Noch keine Maske".into(),
    };
    let state = &mut st.procedural;
    row(ui, "Maske", "Wo platziert wird. Neue Masken legst du unter „Regeln bearbeiten“ an.", |ui| {
        combo(ui, "placement-mask", text, 0.0, |ui| {
            for m in o.map.placement_masks() {
                let here = MaskTarget::Mask(m.name.clone());
                if ui.selectable_label(target.as_ref() == Some(&here), &m.name).clicked() {
                    state.target = Some(here);
                }
            }
            ui.separator();
            let hint = "Wie im GE: Wo sie gemalt ist, platziert keine Regel und kein Pinsel, was du unter „Sperrt“ ankreuzt.";
            if ui.selectable_label(target == Some(MaskTarget::Block), BLOCK).on_hover_text(hint).clicked() {
                state.target = Some(MaskTarget::Block);
                if state.block_bits == 0 {
                    state.block_bits = LOCK_TEXTURE | LOCK_FOLIAGE | LOCK_TREES;
                }
            }
        });
    });
    let c = &mut st.cfg.procedural;
    if state.target == Some(MaskTarget::Block) {
        row(ui, "Sperrt", "Was an den gemalten Stellen nicht mehr platziert wird", |ui| {
            ui.horizontal_wrapped(|ui| lock_boxes(ui, &mut state.block_bits));
        });
    } else {
        row(ui, "Beim Malen", "Die Regeln der Maske füllen neu gemalte Stellen sofort (im GE „On the Fly“)", |ui| {
            ui.checkbox(&mut c.live, "sofort platzieren");
        });
        row(ui, "Beim Radieren", "Im GE „Unmasked löschen“", |ui| {
            ui.checkbox(&mut c.clear_erased, "Platziertes entfernen");
        });
    }
    row(ui, "Maske zeigen", "Gewählte Maske auf der ganzen Map einfärben, solange der Pinsel aktiv ist", |ui| {
        ui.checkbox(&mut c.show_mask, "");
    });
}

/// Was der Pinsel gerade platziert.
fn shown_presets(st: &mut BrushState, o: &OpenMap) -> Vec<Preset> {
    if st.cfg.procedural.mode == Mode::Free {
        return st.procedural.free_preset(&st.cfg.procedural, &o.map).into_iter().collect();
    }
    let Some(MaskTarget::Mask(name)) = st.procedural.mask_target(&o.map) else { return Vec::new() };
    st.procedural.rules(&o.map).iter().filter(|r| r.mask == name && r.enabled && r.editable()).map(|r| r.preset.clone()).collect()
}

/// Wählt im Fenster aus, was der Pinsel malt.
fn edit_shown(st: &mut BrushState, o: &OpenMap) {
    let (mode, free) = (st.cfg.procedural.mode, st.procedural.free_rule.clone());
    let target = st.procedural.mask_target(&o.map);
    let rules = st.procedural.rules(&o.map);
    let found = match (mode, free, target) {
        (Mode::Free, Some(name), _) => rules.iter().position(|r| r.preset.name == name),
        (Mode::Masks, _, Some(MaskTarget::Mask(name))) => rules.iter().position(|r| r.mask == name),
        _ => None,
    };
    st.procedural.editing_rule = mode == Mode::Masks || found.is_some();
    if let Some(i) = found {
        st.procedural.rule = i;
    }
}

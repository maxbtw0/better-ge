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
    section(ui, "placement", t!("Paint"), true, |ui| {
        row(ui, t!("Mode"), "", |ui| {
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
        ui.label(RichText::new(t!("This mask has no enabled rule yet.")).weak());
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button(t!("{} Edit rules…", icons::SLIDERS_HORIZONTAL)).on_hover_text(t!("Window “Procedural Placement”: define trees, foliage and textures with their shares")).clicked() {
            edit_shown(st, o);
            requests.push(PanelRequest::ShowTab(crate::workspace::Tab::Placement));
        }
        if st.cfg.procedural.mode == Mode::Masks {
            run_button(ui, st, o, theme);
        }
    });
    ui.add_space(4.0);
    let c = &mut st.cfg.procedural;
    section(ui, "placement-protect", t!("Protect"), true, |ui| {
        row(ui, t!("Do not change"), t!("Brushes and rules leave these kinds untouched"), |ui| {
            ui.horizontal_wrapped(|ui| lock_boxes(ui, &mut c.locks));
        });
        row(ui, t!("Fields"), t!("Place nothing on worked field ground"), |ui| {
            ui.checkbox(&mut c.skip_fields, t!("leave out"));
        });
        row(ui, t!("Block mask"), t!("The blocks of the map also apply to the brush. In the base game maps almost everything is blocked."), |ui| {
            ui.checkbox(&mut c.use_block_mask, t!("respect"));
        });
        if c.mode == Mode::Free {
            row(ui, t!("Old foliage"), t!("Off: gaps in the density keep what was there before"), |ui| {
                ui.checkbox(&mut c.replace_foliage, t!("replace"));
            });
        }
        row(ui, t!("Target group"), t!("Transform group in which trees and objects are placed. GE uses procGenGroup."), |ui| {
            ui.add(egui::TextEdit::singleline(&mut c.target).hint_text(scene::procedural::TARGET_GROUP).desired_width(ui.available_width().min(200.0)));
        });
    });
}

/// Auswahl fürs freie Malen: Presets und die Regeln der Map.
fn free_row(ui: &mut egui::Ui, st: &mut BrushState, o: &OpenMap) {
    let rules: Vec<String> = st.procedural.rules(&o.map).iter().filter(|r| r.editable() && r.python.is_none()).map(|r| r.preset.name.clone()).collect();
    st.procedural.free_rule = st.procedural.free_rule.take().filter(|n| rules.contains(n));
    let text = st.procedural.free_rule.clone().or(st.cfg.procedural.preset().map(|p| p.name.clone())).unwrap_or_else(|| "–".into());
    row(ui, t!("Rule"), t!("What is painted: a preset or the composition of a rule of this map"), |ui| {
        combo(ui, "placement-preset", text, 0.0, |ui| {
            let (cfg, state) = (&mut st.cfg.procedural, &mut st.procedural);
            ui.label(RichText::new(t!("Presets")).weak());
            for (i, p) in cfg.presets.iter().enumerate() {
                if ui.selectable_label(state.free_rule.is_none() && cfg.selected == i, &p.name).clicked() {
                    cfg.selected = i;
                    state.free_rule = None;
                }
            }
            if !rules.is_empty() {
                ui.separator();
                ui.label(RichText::new(t!("Rules of this map")).weak());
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
    let block = t!("Blocks (block mask)");
    let target = st.procedural.mask_target(&o.map);
    let text = match &target {
        Some(MaskTarget::Mask(n)) => n.clone(),
        Some(MaskTarget::Block) => block.into(),
        None => t!("No mask yet").into(),
    };
    let state = &mut st.procedural;
    row(ui, t!("Mask"), t!("Where to place. You create new masks under “Edit rules”."), |ui| {
        combo(ui, "placement-mask", text, 0.0, |ui| {
            for m in o.map.placement_masks() {
                let here = MaskTarget::Mask(m.name.clone());
                if ui.selectable_label(target.as_ref() == Some(&here), &m.name).clicked() {
                    state.target = Some(here);
                }
            }
            ui.separator();
            let hint = t!("As in GE: where it is painted, no rule and no brush places what you check under “Blocks”.");
            if ui.selectable_label(target == Some(MaskTarget::Block), block).on_hover_text(hint).clicked() {
                state.target = Some(MaskTarget::Block);
                if state.block_bits == 0 {
                    state.block_bits = LOCK_TEXTURE | LOCK_FOLIAGE | LOCK_TREES;
                }
            }
        });
    });
    let c = &mut st.cfg.procedural;
    if state.target == Some(MaskTarget::Block) {
        row(ui, t!("Blocks"), t!("What is no longer placed at the painted spots"), |ui| {
            ui.horizontal_wrapped(|ui| lock_boxes(ui, &mut state.block_bits));
        });
    } else {
        row(ui, t!("When painting"), t!("The rules of the mask fill newly painted spots immediately (“On the Fly” in GE)"), |ui| {
            ui.checkbox(&mut c.live, t!("place immediately"));
        });
        row(ui, t!("When erasing"), t!("“Delete unmasked” in GE"), |ui| {
            ui.checkbox(&mut c.clear_erased, t!("Remove placed items"));
        });
    }
    row(ui, t!("Show mask"), t!("Color the chosen mask on the whole map while the brush is active"), |ui| {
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

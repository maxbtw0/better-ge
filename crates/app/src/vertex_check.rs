//! Shader-Eingaben gegen die Originalkanäle prüfen, bevor GPU-Ersatzwerte sie verdecken.
use crate::{
    references::RefLibrary,
    render_sync::RenderSync,
    textures::{MaterialShader, TextureManager},
};
use crate::{dialog, panels::widgets::group, theme::Theme};
use eframe::egui;
use egui_phosphor::regular as icons;
use scene::{MapDocument, NodeId};
use rayon::prelude::*;
use std::collections::BTreeMap;

const NAMES: [&str; 11] = [
    "position",
    "normal",
    "tangent",
    "uv0",
    "uv1",
    "uv2",
    "uv3",
    "color",
    "generic",
    "blendweights",
    "blendindices",
];
const UV0: u16 = 1 << 3;
const UV1: u16 = 1 << 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attributes(u16);

impl Attributes {
    pub fn from_mesh(mesh: &shapes::Mesh) -> Self {
        let weighted = matches!(mesh.skin, Some(shapes::Skin::Weighted { .. }));
        let present = [
            !mesh.positions.is_empty(),
            mesh.normals.is_some(),
            mesh.tangents.is_some(),
            mesh.uvs[0].is_some(),
            mesh.uvs[1].is_some(),
            mesh.uvs[2].is_some(),
            mesh.uvs[3].is_some(),
            mesh.colors.is_some(),
            mesh.generic.is_some(),
            weighted,
            mesh.skin.is_some(),
        ];
        Self(
            present
                .iter()
                .enumerate()
                .fold(0, |mask, (i, &yes)| mask | ((yes as u16) << i)),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub node: NodeId,
    pub attributes: Attributes,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Requirements {
    mask: u16,
    unknown: Vec<String>,
    shader: String,
}

impl Requirements {
    pub fn new(ms: &MaterialShader) -> Self {
        let (Some(xml), Some(r)) = (&ms.xml, &ms.resolved) else {
            return Self::default();
        };
        let mut req = Self::default();
        for a in &xml.vertex_attributes {
            if a.ignored
                || a.group
                    .as_ref()
                    .is_some_and(|g| !g.is_empty() && !r.groups.contains(g))
            {
                continue;
            }
            if let Some(i) = NAMES.iter().position(|n| n.eq_ignore_ascii_case(&a.name)) {
                req.mask |= 1 << i;
            } else {
                req.unknown.push(a.name.clone());
            }
        }
        req.shader = format!(
            "{} · {}",
            ms.filename,
            r.variation.as_deref().unwrap_or("base")
        );
        req
    }

    fn failure(&self, have: Attributes) -> Option<(String, bool)> {
        let missing = self.mask & !have.0;
        if missing == 0 && self.unknown.is_empty() {
            return None;
        }
        let mut names = self.unknown.clone();
        for (i, name) in NAMES.iter().enumerate() {
            if missing & (1 << i) != 0 {
                names.push(
                    match *name {
                        "color" => t!("Vertex Color (color)"),
                        "uv1" => t!("UV1 (second UV channel)"),
                        _ => name,
                    }
                    .to_string(),
                );
            }
        }
        Some((
            names.join(", "),
            missing == UV1 && have.0 & UV0 != 0 && self.unknown.is_empty(),
        ))
    }
}

#[derive(Default)]
struct Issue {
    accepted: bool,
    acknowledged: bool,
    eligible: bool,
    checked: bool,
}

// Gleiche Geometrie kann von unterschiedlichen Shapes und Materialien verwendet werden.
type Key = (NodeId, Option<u32>, NodeId, u32, String);

pub struct Validation {
    pub dirty: bool,
    issues: BTreeMap<Key, Issue>,
}

impl Default for Validation {
    fn default() -> Self {
        Self {
            dirty: true,
            issues: BTreeMap::new(),
        }
    }
}

impl Validation {
    pub fn pending(&self) -> bool {
        self.issues.values().any(|e| !e.acknowledged)
    }

    pub fn has_issues(&self) -> bool {
        !self.issues.is_empty()
    }

    pub fn refresh(
        &mut self,
        map: &MapDocument,
        refs: &RefLibrary,
        sync: &mut RenderSync,
        tm: &TextureManager,
        first: usize,
        slots: &mut Vec<u32>,
    ) {
        self.check(
            sync,
            first,
            slots,
            |id, have| {
                let req = tm.requirements(id)?;
                let (missing, eligible) = req.failure(have)?;
                let base = crate::render_sync::reference_material_base(map);
                let mat = match id.checked_sub(base) {
                    Some(index) => &refs.materials.get(index as usize)?.material,
                    None => map.materials().get(id.checked_sub(1)? as usize)?,
                };
                Some((
                    t!("Material “{}” (ID {}) · {} · missing: {}",
                        mat.name, mat.material_id, req.shader, missing
                    ),
                    eligible,
                ))
            },
            |n| {
                format!(
                    "{} (nodeId {})",
                    map.name(n),
                    map.node_id_attr(n).unwrap_or_default()
                )
            },
        );
    }

    fn check(
        &mut self,
        sync: &mut RenderSync,
        first: usize,
        slots: &mut Vec<u32>,
        failure: impl Fn(u32, Attributes) -> Option<(String, bool)> + Sync,
        name: impl Fn(NodeId) -> String,
    ) {
        self.dirty = false;
        let old = if first == 0 {
            std::mem::take(&mut self.issues)
        } else {
            BTreeMap::new()
        };
        // Fast alle Slots sind in Ordnung und brauchen nur diesen Vergleich.
        let suspicious: Vec<usize> = (first..sync.instances.len())
            .into_par_iter()
            .with_min_len(4096)
            .filter(|&i| {
                let inst = &sync.instances[i];
                inst.invalid_attributes || inst.uv0_as_uv1 || failure(inst.material, sync.slot_source[i].attributes).is_some()
            })
            .collect();
        let mut end = first;
        for i in suspicious {
            if i < end || sync.is_dead(i) {
                continue;
            }
            // alle Slots derselben Shape gemeinsam
            let (node, file, source) = (sync.slot_node[i], sync.slot_ref[i], sync.slot_source[i]);
            let same = |&s: &usize| sync.slot_node[s] == node && sync.slot_ref[s] == file && sync.slot_source[s] == source;
            let start = (end..i).rev().take_while(same).last().unwrap_or(i);
            end = (i..sync.instances.len()).take_while(same).last().unwrap_or(i) + 1;
            let mut messages = Vec::new();
            let mut eligible = true;
            for inst in &sync.instances[start..end] {
                if let Some((msg, uv)) = failure(inst.material, source.attributes) {
                    eligible &= uv;
                    if !messages.contains(&msg) {
                        messages.push(msg);
                    }
                }
            }
            let invalid = !messages.is_empty();
            let mut use_uv = false;
            if invalid {
                let shape = sync.slot_shape[start];
                let text = format!(
                    "{} · shapeId {}\n{}",
                    name(node),
                    shape,
                    messages.join("\n")
                );
                let key = (node, file, source.node, shape, text);
                let issue = self.issues.entry(key.clone()).or_insert_with(|| {
                    if let Some(e) = old.get(&key).filter(|e| e.eligible == eligible) {
                        return Issue { ..*e };
                    }
                    tracing::error!("{}", t!("Shader inputs missing, shape hidden: {}", key.4));
                    Issue {
                        eligible,
                        checked: eligible,
                        ..Default::default()
                    }
                });
                use_uv = issue.accepted && eligible;
            }
            for i in start..end {
                let inst = &mut sync.instances[i];
                let hide = invalid && !use_uv;
                if inst.invalid_attributes != hide || inst.uv0_as_uv1 != use_uv {
                    inst.invalid_attributes = hide;
                    inst.uv0_as_uv1 = use_uv;
                    slots.push(i as u32);
                }
            }
        }
    }

    pub fn dialog(&mut self, ctx: &egui::Context, theme: &Theme) {
        if !self.pending() {
            return;
        }
        let any = self.issues.values().any(|e| !e.acknowledged && e.eligible);
        let checked = std::cell::Cell::new(false);
        let height = ctx.content_rect().height() * 0.42;
        let issues = &mut self.issues;
        let body = |ui: &mut egui::Ui| {
            dialog::message(ui, icons::WARNING, theme.warn.c(), t!("The following shapes are hidden. You can select them in the scenegraph and change or remove the shader."), theme, |ui| {
                if any {
                    ui.label(t!("Also use the first UV channel as the second one for the marked shapes? This applies only to the preview. The shapes file stays unchanged."));
                }
            });
            ui.add_space(4.0);
            group(ui, theme, "", |ui| {
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    for (n, (key, issue)) in issues.iter_mut().filter(|(_, i)| !i.acknowledged).enumerate() {
                        if n > 0 {
                            ui.separator();
                        }
                        ui.label(&key.4);
                        if issue.eligible {
                            ui.push_id(key, |ui| ui.checkbox(&mut issue.checked, t!("Use UV0 as UV1")));
                            checked.set(checked.get() | issue.checked);
                        }
                    }
                });
            });
        };
        let (decision, close) = dialog::prompt(ctx, "vertex-inputs", t!("Missing vertex attributes"), 560.0, theme, body, |ui| {
            if any {
                let accept = dialog::primary(ui, theme, checked.get(), t!("Use UV0 as UV1"));
                let hide = dialog::button(ui, t!("Leave hidden"));
                if accept { Some(true) } else { hide.then_some(false) }
            } else {
                dialog::primary(ui, theme, true, t!("Close")).then_some(false)
            }
        });
        if let Some(accept) = decision.or(close.then_some(false)) {
            for e in self.issues.values_mut().filter(|e| !e.acknowledged) {
                e.acknowledged = true;
                e.accepted = accept && e.eligible && e.checked;
            }
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_sync::tests::{doc, table, XML};
    use render::assets::shader_xml::{resolve, MaterialShaderInput, ShaderFamily, ShaderXml};

    fn requirements(variation: Option<&str>) -> Requirements {
        let xml = ShaderXml::parse(
            r#"<CustomShader version="5">
            <VertexAttributes>
                <VertexAttribute name="uv1" group="second"/>
                <VertexAttribute name="color" group="paint"/>
                <IgnoredVertexAttribute name="normal" group="base"/>
            </VertexAttributes>
            <Variations>
                <Variation name="offset" groups="base second"/>
                <Variation name="wind" groups="base paint second"/>
            </Variations>
        </CustomShader>"#,
        )
        .unwrap();
        let resolved = resolve(
            &xml,
            &MaterialShaderInput {
                variation,
                parameters: &[],
                custom_maps: &[],
                alpha_blending: false,
            },
        );
        Requirements::new(&MaterialShader {
            filename: "test.xml".into(),
            path: Default::default(),
            family: ShaderFamily::Generic,
            xml: Some(xml.into()),
            resolved: Some(resolved),
            maps: Default::default(),
        })
    }

    #[test]
    fn only_active_required_attributes_allow_uv_substitution() {
        let have = Attributes(UV0);
        assert!(requirements(None).failure(have).is_none());
        let offset = requirements(Some("offset"));
        assert!(offset.failure(have).unwrap().1);
        assert!(!offset.failure(Attributes(0)).unwrap().1);
        assert!(offset.failure(Attributes(UV1)).is_none());
        let (msg, eligible) = requirements(Some("wind")).failure(have).unwrap();
        assert!(!eligible && msg.contains("color") && msg.contains("UV1"));
        for (i, name) in NAMES.iter().enumerate() {
            let req = Requirements {
                mask: 1 << i,
                ..Default::default()
            };
            assert!(req.failure(Attributes(0)).is_some(), "{name}");
            assert!(req.failure(Attributes(1 << i)).is_none(), "{name}");
        }
    }

    #[test]
    fn shared_mesh_preview_is_per_node() {
        let map = doc(XML);
        let mut table = table();
        table.shapes.get_mut(&6).unwrap().attributes = Attributes(UV0);
        let mut sync = RenderSync::extract(&map, &table);
        let mut state = Validation::default();
        let mut slots = Vec::new();
        let req = requirements(Some("offset"));
        let test = |id, a: Attributes| {
            if id == 2 && a.0 == UV0 {
                req.failure(a)
            } else {
                None
            }
        };
        let name = |n| map.name(n);
        state.check(&mut sync, 0, &mut slots, test, name);
        assert_eq!(slots, [2, 3]);
        let node = sync.slot_node[2];
        for (key, issue) in &mut state.issues {
            issue.acknowledged = true;
            issue.accepted = key.0 == node;
        }
        state.check(&mut sync, 0, &mut slots, test, name);
        assert!(sync.instances[2].uv0_as_uv1 && !sync.instances[2].invalid_attributes);
        assert!(!sync.instances[3].uv0_as_uv1 && sync.instances[3].invalid_attributes);
    }

    #[test]
    fn whole_shape_hidden_until_accepted_or_shader_removed() {
        let map = doc(XML);
        let mut table = table();
        table.shapes.get_mut(&5).unwrap().attributes = Attributes(UV0);
        let mut sync = RenderSync::extract(&map, &table);
        let mut state = Validation::default();
        let mut slots = Vec::new();
        let req = requirements(Some("offset"));
        let test = |id, a| if id == 1 { req.failure(a) } else { None };
        let name = |n| map.name(n);
        state.check(&mut sync, 0, &mut slots, test, name);
        assert_eq!(slots, [0, 1]);
        assert!(state.pending());
        assert!(sync.instances[..2]
            .iter()
            .all(|i| i.invalid_attributes && i.visible));
        assert!(sync.instances[2..].iter().all(|i| !i.invalid_attributes));
        let issue = state.issues.values_mut().next().unwrap();
        issue.acknowledged = true;
        state.check(&mut sync, 0, &mut slots, test, name);
        assert!(!state.pending() && sync.instances[0].invalid_attributes);
        state.issues.values_mut().next().unwrap().accepted = true;
        state.check(&mut sync, 0, &mut slots, test, name);
        assert!(sync.instances[..2]
            .iter()
            .all(|i| !i.invalid_attributes && i.uv0_as_uv1));
        assert!(sync.instances[2..].iter().all(|i| !i.uv0_as_uv1));
        state.check(&mut sync, 0, &mut slots, |_, _| None, name);
        assert!(state.issues.is_empty() && !sync.instances[0].uv0_as_uv1);
        state.check(&mut sync, 0, &mut slots, test, name);
        assert!(state.pending() && sync.instances[0].invalid_attributes);
        sync.instances[1].visible = false;
        state.check(&mut sync, 0, &mut slots, |_, _| None, name);
        assert!(sync.instances.iter().all(|i| !i.invalid_attributes));
        assert!(sync.instances[0].visible && !sync.instances[1].visible);
    }
}

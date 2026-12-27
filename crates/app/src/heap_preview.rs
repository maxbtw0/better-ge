//! Beispielhaufen im Viewport (Placeable Toolkit → Füllstände): `dynamicFillPlane`, `dynamicFoodPlane`, `fillVolume`.
//!
//! Das unsichtbare Volumen-Mesh (`nonRenderable`) hat schon einen Slot in [`RenderSync`]. Für die Vorschau zeigt
//! dieser Slot auf ein eigenes Haufen-Mesh mit der Textur des FillTypes; danach bekommt er seine Werte zurück.
//! Das Dokument bleibt unberührt.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use render::glam::Vec4;
use render::{GeometryBatch, MeshId, MeshPart, SceneInstance, SceneRenderer, Vertex};
use scene::placeable::heap::{FillLook, Heap, HeapMesh, HeapParams};
use scene::{MapDocument, Material, NodeId};

use crate::references::{RefLibrary, RefMaterial};
use crate::render_sync::RenderSync;

/// Gewünschter Haufen eines Volumen-Nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct HeapRequest {
    pub node: NodeId,
    pub params: HeapParams,
    /// Füllgrad 0..1.
    pub level: f32,
    pub look: Option<FillLook>,
}

struct Entry {
    /// Shape und Parameter, aus denen `heap` stammt.
    source: (u32, HeapParams),
    heap: Heap,
    mesh: MeshId,
    vertices: usize,
    /// Füllgrad und Kachelgröße des hochgeladenen Meshes.
    shown: (f32, f32),
    material: Option<u32>,
}

/// Werte eines Slots vor der Vorschau.
struct Saved {
    mesh: MeshId,
    material: u32,
    hide_mesh: bool,
    /// Von der Vorschau gesetztes Mesh. Weicht der Slot davon ab, wurde er inzwischen neu angelegt.
    heap: MeshId,
}

#[derive(Default)]
pub struct HeapPreview {
    pub wanted: Vec<HeapRequest>,
    entries: HashMap<NodeId, Entry>,
    /// Material in [`RefLibrary::materials`] je Diffuse-Textur.
    materials: HashMap<PathBuf, u32>,
    saved: HashMap<u32, Saved>,
}

fn batch(mesh: &HeapMesh, unit_size: f32) -> GeometryBatch {
    let uvs: Vec<[f32; 2]> = mesh.uvs.iter().map(|uv| uv.map(|v| v / unit_size)).collect();
    let indices: Vec<u32> = (0..mesh.positions.len() as u32).collect();
    let part = MeshPart { first_index: 0, index_count: indices.len() as u32, base_vertex: 0 };
    let mut b = GeometryBatch::default();
    b.push_mesh(&mesh.positions, Some(&mesh.normals), Some(&uvs), None, &indices, &[part]);
    b
}

/// Zugriff auf die Geometrie-Arena (in Tests ohne GPU).
pub trait Arena {
    fn append(&mut self, batch: &GeometryBatch) -> Result<MeshId, String>;
    fn write(&mut self, mesh: MeshId, vertices: &[Vertex], sphere: Vec4) -> bool;
}

pub struct GpuArena<'a> {
    pub scene: &'a mut SceneRenderer,
    pub device: &'a render::wgpu::Device,
    pub queue: &'a render::wgpu::Queue,
}

impl Arena for GpuArena<'_> {
    fn append(&mut self, batch: &GeometryBatch) -> Result<MeshId, String> {
        self.scene.append_geometry(self.device, self.queue, batch).map(MeshId)
    }

    fn write(&mut self, mesh: MeshId, vertices: &[Vertex], sphere: Vec4) -> bool {
        self.scene.mesh_base_vertex(mesh).is_some_and(|first| self.scene.write_vertices(self.queue, first, vertices, &[mesh], sphere))
    }
}

impl HeapPreview {
    /// Nach dem Laden einer Map: Arena und Materialtabelle sind neu.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `true`, solange Haufen gezeigt oder zurückzunehmen sind.
    pub fn active(&self) -> bool {
        !self.wanted.is_empty() || !self.saved.is_empty()
    }

    /// Hat der Node ein Mesh, aus dem ein Haufen entstehen kann? `None`: noch nicht berechnet.
    pub fn content(&self, node: NodeId) -> Option<f32> {
        self.entries.get(&node).map(|e| e.heap.liters())
    }

    fn material(&mut self, map: &MapDocument, refs: &mut RefLibrary, look: &FillLook) -> Option<u32> {
        if let Some(&m) = self.materials.get(&look.diffuse) {
            return Some(m);
        }
        let material = Material {
            node: *map.roots().first()?,
            material_id: 0,
            name: look.name.clone(),
            diffuse_color: None,
            diffuse_file: Some(1),
            normal_file: look.normal.as_ref().map(|_| 2),
            bump_depth: None,
            gloss_file: None,
            specular_color: Some([0.1, 1.0, 0.0]),
            emissive_file: None,
            emissive_color: None,
            shading_rate: None,
            custom_shader_file: None,
            custom_shader_variation: None,
            alpha_blending: false,
            refraction: None,
            textures: Vec::new(),
            custom_parameters: Vec::new(),
            custom_maps: Vec::new(),
        };
        let files = std::iter::once((1, look.diffuse.clone())).chain(look.normal.clone().map(|n| (2, n))).collect();
        let index = refs.materials.len() as u32;
        refs.materials.push(RefMaterial { material, files: Arc::new(files), slot: String::new(), tint: None });
        self.materials.insert(look.diffuse.clone(), index);
        Some(index)
    }

    /// Mesh und Material eines gewünschten Haufens auf den aktuellen Stand bringen.
    fn prepare(&mut self, r: &HeapRequest, map: &MapDocument, refs: &mut RefLibrary, arena: &mut dyn Arena) -> Option<()> {
        let source = (map.shape_id(r.node)?, r.params);
        let unit = r.look.as_ref().map_or(1.0, |l| l.unit_size);
        let material = r.look.as_ref().and_then(|l| self.material(map, refs, l));
        let stale = self.entries.get(&r.node).is_none_or(|e| e.source != source);
        if stale {
            self.entries.remove(&r.node);
            let heap = Heap::new(map.mesh(r.node)?, r.params)?;
            let b = batch(&heap.mesh(r.level), unit);
            let mesh = match arena.append(&b) {
                Ok(m) => m,
                Err(e) => {
                    tracing::error!("{}", t!("New meshes not uploaded: {e}"));
                    return None;
                }
            };
            self.entries.insert(r.node, Entry { source, heap, mesh, vertices: b.vertices.len(), shown: (r.level, unit), material });
            return Some(());
        }
        let e = self.entries.get_mut(&r.node)?;
        e.material = material;
        if e.shown != (r.level, unit) {
            let b = batch(&e.heap.mesh(r.level), unit);
            debug_assert_eq!(b.vertices.len(), e.vertices);
            let sphere = b.meshes.first()?.sphere;
            if arena.write(e.mesh, &b.vertices, sphere) {
                e.shown = (r.level, unit);
            }
        }
        Some(())
    }

    /// Slots an [`Self::wanted`] anpassen. Rückgabe: geänderte Slots.
    pub fn sync(&mut self, map: &MapDocument, refs: &mut RefLibrary, sync: &mut RenderSync, arena: &mut dyn Arena) -> Vec<u32> {
        if !self.active() {
            return Vec::new();
        }
        let base = crate::render_sync::reference_material_base(map);
        let mut changed = Vec::new();
        let mut keep = std::collections::HashSet::new();
        for r in std::mem::take(&mut self.wanted) {
            let before = self.entries.get(&r.node).map(|e| (e.mesh, e.shown));
            if map.is_node(r.node) && r.level > 0.0 && self.prepare(&r, map, refs, arena).is_some() {
                let e = &self.entries[&r.node];
                let rewritten = before != Some((e.mesh, e.shown));
                let (mesh, material) = (e.mesh, e.material.map_or(0, |m| base + m));
                let (start, count) = sync.node_slots.get(&r.node).copied().unwrap_or_default();
                for s in start..start + count {
                    keep.insert(s);
                    let i = &mut sync.instances[s as usize];
                    if i.mesh != mesh {
                        self.saved.insert(s, Saved { mesh: i.mesh, material: i.material, hide_mesh: i.hide_mesh, heap: mesh });
                    }
                    // Der erste Slot trägt den Haufen, weitere Subsets des Volumens bleiben aus
                    let state = (mesh, material, s != start);
                    if (i.mesh, i.material, i.hide_mesh) != state {
                        (i.mesh, i.material, i.hide_mesh) = state;
                        changed.push(s);
                    } else if rewritten {
                        changed.push(s);
                    }
                }
            }
            self.wanted.push(r);
        }
        self.saved.retain(|&s, old| {
            if keep.contains(&s) {
                return true;
            }
            let dead = (s as usize) < sync.instances.len() && sync.is_dead(s as usize);
            if let Some(i) = sync.instances.get_mut(s as usize).filter(|i: &&mut SceneInstance| i.mesh == old.heap) {
                (i.mesh, i.material) = (old.mesh, old.material);
                // Slots gelöschter Nodes bleiben ausgeblendet
                i.hide_mesh = old.hide_mesh || dead;
                changed.push(s);
            }
            false
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::PathConfig;

    #[derive(Default)]
    struct Fake {
        meshes: Vec<usize>,
        writes: usize,
    }

    impl Arena for Fake {
        fn append(&mut self, b: &GeometryBatch) -> Result<MeshId, String> {
            self.meshes.push(b.vertices.len());
            Ok(MeshId(1000 + self.meshes.len() as u32))
        }

        fn write(&mut self, mesh: MeshId, vertices: &[Vertex], _: Vec4) -> bool {
            assert_eq!(self.meshes[mesh.0 as usize - 1001], vertices.len());
            self.writes += 1;
            true
        }
    }

    fn state(s: &RenderSync) -> Vec<(MeshId, u32, bool)> {
        s.instances.iter().map(|i| (i.mesh, i.material, i.hide_mesh)).collect()
    }

    /// Slot des unsichtbaren Volumens zeigt den Haufen und bekommt danach seine Werte zurück; auch nach einem
    /// Neuaufbau der Instanzen. Das Dokument ändert sich nie.
    #[test]
    fn volume_slot_shows_the_heap_and_is_restored() {
        let doc = i3dxml::Document::parse(r#"<i3D name="t" version="1.6"><Files/><Materials/><Shapes/><Scene/></i3D>"#).unwrap();
        let mut map = MapDocument::from_document(doc, None, PathConfig::with_game_dir("G:/game"));
        let node = map.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).unwrap();
        map.execute(scene::Command::SetAttribute { node, name: "nonRenderable".into(), value: Some("true".into()) }).unwrap();
        map.take_changes();
        let (_, table) = crate::render_sync::build_geometry(&map);
        let mut sync = RenderSync::extract(&map, &table);
        let mut refs = RefLibrary::new(map.path_config().clone(), 0, Arc::new(|| {}));
        let mut arena = Fake::default();
        let text = map.document().write();
        let before = state(&sync);
        let slot = sync.node_slots[&node].0 as usize;
        assert!(before[slot].2, "nonRenderable");

        let look = |n: &str| Some(FillLook { name: n.into(), diffuse: n.into(), normal: None, unit_size: 0.5 });
        let params = HeapParams { max_angle: 30.0, max_delta: 0.2, capacity: None, sides: true };
        let mut p = HeapPreview { wanted: vec![HeapRequest { node, params, level: 0.5, look: look("WHEAT") }], ..Default::default() };
        assert_eq!(p.sync(&map, &mut refs, &mut sync, &mut arena), [slot as u32]);
        let base = crate::render_sync::reference_material_base(&map);
        assert_eq!(state(&sync)[slot], (MeshId(1001), base, false));
        assert!(p.sync(&map, &mut refs, &mut sync, &mut arena).is_empty(), "nichts geändert");

        // Füllgrad: gleiches Mesh, neue Vertices; FillType: anderes Material
        p.wanted[0].level = 0.8;
        assert_eq!(p.sync(&map, &mut refs, &mut sync, &mut arena), [slot as u32]);
        assert_eq!((arena.meshes.len(), arena.writes), (1, 1));
        p.wanted[0].look = look("BARLEY");
        p.sync(&map, &mut refs, &mut sync, &mut arena);
        assert_eq!((state(&sync)[slot].1, refs.materials.len()), (base + 1, 2));

        // Neuaufbau: der Haufen kommt wieder
        sync = RenderSync::extract(&map, &table);
        assert_eq!(p.sync(&map, &mut refs, &mut sync, &mut arena), [slot as u32]);
        // Leer: Volumen wieder unsichtbar
        p.wanted[0].level = 0.0;
        assert_eq!(p.sync(&map, &mut refs, &mut sync, &mut arena), [slot as u32]);
        assert_eq!(state(&sync), before);
        p.wanted[0].level = 1.0;
        p.sync(&map, &mut refs, &mut sync, &mut arena);
        p.wanted.clear();
        p.sync(&map, &mut refs, &mut sync, &mut arena);
        assert_eq!(state(&sync), before);
        assert!(!p.active());
        assert_eq!(map.document().write(), text);
    }
}

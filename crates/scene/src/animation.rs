//! Animation einer i3d (`<Animation externalAnimFile="…"/>`): laden, einem Clip die Nodes zuordnen, Pose zur Zeit t.
//!
//! [`MapDocument::open_animation`] lädt sie beim ersten Bedarf, [`MapDocument::edit_animation`] ändert sie im gemeinsamen
//! Undo-Verlauf. [`MapDocument::save_with`] schreibt die geänderte Fassung und nimmt eine unveränderte Datei beim Speichern
//! unter neuem Namen oder in einem anderen Ordner mit. Format: `docs/format/i3d-anim.md`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anim::{Animation, Clip, Pose};
use glam::Vec3;

use crate::paths::same_file;
use crate::{MapDocument, NodeId, SceneError, Transform};

pub use anim;

type Result<T> = std::result::Result<T, SceneError>;

/// Nodes eines Clips, siehe [`MapDocument::bind_clip`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipBinding {
    nodes: HashMap<u32, NodeId>,
    /// `nodeId`s mit Spur, aber ohne Node in der Szene. Der GE überspringt dann laut Meldung das ganze Set.
    pub missing: Vec<u32>,
}

impl ClipBinding {
    /// Szenen-Node zur `nodeId` einer Spur.
    pub fn node(&self, node_id: u32) -> Option<NodeId> {
        self.nodes.get(&node_id).copied()
    }

    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.values().copied()
    }
}

/// Legt animierte Werte über `rest`. Winkel: Radiant in der Animation, Grad in der i3d.
pub fn posed(rest: Transform, pose: &Pose) -> Transform {
    Transform {
        translation: pose.translation.map_or(rest.translation, Vec3::from),
        rotation_deg: pose.rotation.map_or(rest.rotation_deg, |r| Vec3::from(r.map(f32::to_degrees))),
        scale: pose.scale.map_or(rest.scale, Vec3::from),
    }
}

/// Alle Kanäle einer i3d-Transformation als Key-Werte (Umkehrung von [`posed`]).
pub fn key_pose(t: &Transform) -> Pose {
    Pose {
        translation: Some(t.translation.to_array()),
        rotation: Some(t.rotation_deg.to_array().map(f32::to_radians)),
        scale: Some(t.scale.to_array()),
    }
}

/// Geladene Animation eines Dokuments.
#[derive(Debug, Default)]
pub(crate) struct AnimationState {
    /// Schon versucht zu laden; vorher sind die übrigen Felder leer.
    loaded: bool,
    pub(crate) current: Option<Arc<Animation>>,
    /// Stand der Datei. Undo stellt denselben `Arc` wieder her, daran erkennt [`is_dirty`](Self::is_dirty) ihn.
    saved: Option<Arc<Animation>>,
}

impl AnimationState {
    pub(crate) fn is_dirty(&self) -> bool {
        match (&self.current, &self.saved) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        }
    }

    pub(crate) fn mark_saved(&mut self) {
        self.saved = self.current.clone();
    }
}

/// Was beim Speichern mit der `.anim` passiert.
#[derive(Default)]
pub(crate) struct SavePlan {
    /// Neuer Verweis im `<Animation>`-Element.
    pub link: Option<(NodeId, String)>,
    /// Ziel und fertiger Inhalt.
    pub write: Option<(PathBuf, Vec<u8>)>,
}

impl From<anim::EditError> for SceneError {
    fn from(e: anim::EditError) -> Self {
        SceneError::Invalid(e.to_string())
    }
}

impl MapDocument {
    fn animation_link(&self) -> Option<(NodeId, String)> {
        let d = self.document();
        let el = d.find(d.root(), "Animation")?;
        let name = d.get(el, "externalAnimFile")?.into_owned();
        (!name.is_empty()).then_some((el, name))
    }

    /// Pfad der Animationsdatei, `None` ohne Verweis darauf.
    pub fn animation_path(&self) -> Option<PathBuf> {
        self.animation_link().map(|(_, name)| self.resolve_path(&name))
    }

    /// Liest die Animation der i3d von der Platte, ohne ungespeicherte Änderungen. `None`, wenn sie keine hat. Animationen direkt in der i3d (`<AnimationSets>`)
    /// werden nicht gelesen, bleiben beim Speichern aber erhalten.
    pub fn load_animation(&self) -> Result<Option<Animation>> {
        let Some(path) = self.animation_path() else { return Ok(None) };
        match Animation::load(&path) {
            Ok(a) => Ok(Some(a)),
            Err(anim::Error::Io(source)) => Err(SceneError::Io { path, source }),
            Err(e) => Err(SceneError::Invalid(format!("{}: {e}", path.display()))),
        }
    }

    /// Lädt die Animation der i3d, falls noch nicht geschehen, danach gilt [`animation`](Self::animation). Ein Fehler
    /// (Datei fehlt oder ist nicht lesbar) kommt bei jedem Aufruf erneut, Bearbeiten ist dann gesperrt.
    pub fn open_animation(&mut self) -> Result<Option<&Arc<Animation>>> {
        if !self.animation.loaded {
            let a = self.load_animation()?.map(Arc::new);
            self.animation = AnimationState { loaded: true, current: a.clone(), saved: a };
        }
        Ok(self.animation.current.as_ref())
    }

    /// Animation samt ungespeicherten Änderungen. `None` ohne Animation und vor [`open_animation`](Self::open_animation).
    /// Jede Änderung ergibt einen neuen `Arc`.
    pub fn animation(&self) -> Option<&Arc<Animation>> {
        self.animation.current.as_ref()
    }

    /// Ändert die Animation als (Teil von) einem Undo-Schritt. Ohne Animation beginnt `f` mit einer leeren, und die i3d
    /// bekommt den Verweis auf die Datei. Bei einem Fehler oder einem Ergebnis, das sich nicht speichern ließe, bleibt
    /// alles unverändert.
    pub fn edit_animation<T>(&mut self, label: &str, f: impl FnOnce(&mut Animation) -> Result<T>) -> Result<T> {
        self.open_animation()?;
        let before = self.animation.current.clone();
        let mut new = before.as_deref().cloned().unwrap_or_default();
        let out = f(&mut new)?;
        new.check().map_err(SceneError::Invalid)?;
        if before.as_deref().map_or(new.sets.is_empty(), |b| *b == new) {
            return Ok(out);
        }
        self.with_transaction(label, |doc| {
            doc.ensure_animation_link(label)?;
            doc.animation.current = Some(Arc::new(new));
            doc.record_animation_edit(label, before);
            Ok(out)
        })
    }

    fn ensure_animation_link(&mut self, label: &str) -> Result<()> {
        if self.animation_link().is_some() {
            return Ok(());
        }
        let name = self.path().and_then(Path::file_name).map_or_else(|| "animation.i3d.anim".into(), |f| format!("{}.anim", f.to_string_lossy()));
        let d = self.document();
        let root = d.root();
        if let Some(el) = d.find(root, "Animation") {
            if d.children(el).next().is_some() {
                return Err(SceneError::Invalid("Die Animation steht direkt in der i3d, das wird noch nicht unterstützt".into()));
            }
            return self.edit_structure(label, vec![el], |d| {
                d.set(el, "externalAnimFile", &name);
                Ok(())
            });
        }
        // Reihenfolge des GE: Scene, ProceduralPlacement, Animation, UserAttributes
        let before = d.children(root).filter(|&c| matches!(d.tag(c), "Scene" | "ProceduralPlacement")).last();
        let index = d.children(root).position(|c| Some(c) == before).map_or_else(|| d.children(root).count(), |i| i + 1);
        let mut slots = Vec::new();
        crate::history::parent_slots(d, root, &mut slots);
        self.edit_structure(label, slots, |d| {
            let el = d.create_element_with("Animation", &[("externalAnimFile", &name)]);
            d.insert_child(root, index, el)?;
            Ok(())
        })
    }

    /// Ordnet den Spuren die Szenen-Nodes zu. Einmal je Clip, nicht je Bild; nach Strukturänderungen erneut.
    pub fn bind_clip(&self, clip: &Clip) -> ClipBinding {
        let mut open: HashSet<u32> = clip.tracks.iter().map(|t| t.node_id).collect();
        let mut nodes = HashMap::new();
        for &n in self.nodes() {
            if open.is_empty() {
                break;
            }
            if let Some(id) = self.node_id_attr(n).filter(|id| open.remove(id)) {
                nodes.insert(id, n);
            }
        }
        let missing = clip.tracks.iter().map(|t| t.node_id).filter(|id| !nodes.contains_key(id)).collect();
        ClipBinding { nodes, missing }
    }

    /// Lokale Transformationen zur Zeit `time` (ms); nicht animierte Werte kommen aus der i3d. Der dritte Wert ist die
    /// eigene Sichtbarkeit, so passt das Ergebnis direkt in [`set_preview_pose`](Self::set_preview_pose).
    pub fn clip_pose(&self, clip: &Clip, binding: &ClipBinding, time: f32) -> Vec<(NodeId, Transform, bool)> {
        clip.sample(time)
            .filter_map(|(id, pose)| {
                let n = binding.node(id).filter(|&n| self.is_node(n))?;
                Some((n, posed(self.local_transform(n), &pose), self.own_visibility(n)))
            })
            .collect()
    }

    /// Relativer Verweis, zu dem es von `base` aus keine Datei gibt.
    pub(crate) fn animation_file_missing(&self, base: &Path) -> Option<String> {
        let (_, name) = self.animation_link()?;
        let relative = !name.starts_with('$') && !Path::new(&name).is_absolute();
        (relative && !base.join(&name).is_file()).then_some(name)
    }

    /// Plan fürs Speichern nach `target`, noch bevor etwas geschrieben wird. Relativ verwiesene Animationen ziehen mit um.
    /// Eine umbenannte Szene bekommt wie bei den Shapes eine eigene Datei, damit spätere Änderungen nicht das Original
    /// treffen, ebenso eine geänderte Animation aus dem Basegame.
    pub(crate) fn animation_save_plan(&self, target: &Path, renamed: bool) -> Result<SavePlan> {
        let mut plan = SavePlan::default();
        let Some((el, name)) = self.animation_link() else { return Ok(plan) };
        let paths = self.path_config();
        let base = target.parent().unwrap_or(Path::new(""));
        let relative = !name.starts_with('$') && !Path::new(&name).is_absolute();
        let source = self.path().map(|_| self.resolve_path(&name)).filter(|p| p.is_file());
        // Auch eine unveränderte Animation, deren Datei inzwischen weg ist, liegt noch im Speicher
        let current = self.animation.current.as_ref().filter(|_| self.animation.is_dirty() || source.is_none());
        if current.is_none() && (!relative || source.is_none()) {
            return Ok(plan); // bleibt verwiesen bzw. fehlt schon in der Vorlage
        }
        let mut dest = paths.resolve(base, &name);
        let stays = source.as_ref().is_some_and(|s| same_file(s, &dest));
        // `../x.anim` soll nicht außerhalb des gewählten Ordners landen
        let outside = relative && !stays && !crate::paths::contains(base, &dest);
        if renamed || outside || self.path().is_none() || paths.is_protected(&dest) {
            let own = format!("{}.anim", target.file_name().unwrap_or_default().to_string_lossy());
            dest = base.join(&own);
            plan.link = Some((el, own));
        }
        if paths.is_protected(&dest) {
            return Err(SceneError::ProtectedPath(dest));
        }
        plan.write = match (current, source) {
            (Some(a), _) => Some((dest, a.to_bytes())),
            (None, Some(s)) if !same_file(&s, &dest) => {
                let bytes = std::fs::read(&s).map_err(|source| SceneError::Io { path: s, source })?;
                Some((dest, bytes))
            }
            _ => None,
        };
        Ok(plan)
    }
}

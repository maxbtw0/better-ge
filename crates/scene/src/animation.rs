//! Animation einer i3d (`<Animation externalAnimFile="…"/>`): laden, einem Clip die Nodes zuordnen, Pose zur Zeit t.
//!
//! Die Animation gehört (noch) nicht zum Dokumentzustand: [`MapDocument::load_animation`] liest sie frisch von der
//! Platte, Bearbeiten und Undo hält der Aufrufer. Beim Speichern unter neuem Namen oder in einem anderen Ordner nimmt
//! [`MapDocument::save_with`] die Datei unverändert mit. Format: `docs/format/i3d-anim.md`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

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

/// Was beim Speichern mit der `.anim` passiert.
pub(crate) struct SavePlan {
    /// Neuer Verweis im `<Animation>`-Element.
    pub link: Option<(NodeId, String)>,
    /// Quelle und Ziel.
    pub copy: Option<(PathBuf, PathBuf)>,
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

    /// Liest die Animation der i3d. `None`, wenn sie keine hat. Animationen direkt in der i3d (`<AnimationSets>`)
    /// werden nicht gelesen, bleiben beim Speichern aber erhalten.
    pub fn load_animation(&self) -> Result<Option<Animation>> {
        let Some(path) = self.animation_path() else { return Ok(None) };
        match Animation::load(&path) {
            Ok(a) => Ok(Some(a)),
            Err(anim::Error::Io(source)) => Err(SceneError::Io { path, source }),
            Err(e) => Err(SceneError::Invalid(format!("{}: {e}", path.display()))),
        }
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

    /// Relativ verwiesene Animationen ziehen mit um. Eine umbenannte Szene bekommt wie bei den Shapes eine eigene
    /// Datei, damit spätere Änderungen nicht das Original treffen.
    pub(crate) fn animation_save_plan(&self, target: &Path, renamed: bool) -> Result<SavePlan> {
        let mut plan = SavePlan { link: None, copy: None };
        let Some((el, name)) = self.animation_link() else { return Ok(plan) };
        if self.path().is_none() || name.starts_with('$') || Path::new(&name).is_absolute() {
            return Ok(plan);
        }
        let source = self.resolve_path(&name);
        if !source.is_file() {
            return Ok(plan); // fehlt schon in der Vorlage
        }
        let base = target.parent().unwrap_or(Path::new(""));
        let mut dest = self.path_config().resolve(base, &name);
        if same_file(&source, &dest) && !renamed {
            return Ok(plan);
        }
        // `../x.anim` soll nicht außerhalb des gewählten Ordners landen
        if renamed || !crate::paths::contains(base, &dest) {
            let own = format!("{}.anim", target.file_name().unwrap_or_default().to_string_lossy());
            dest = base.join(&own);
            plan.link = Some((el, own));
        }
        if self.path_config().is_protected(&dest) {
            return Err(SceneError::ProtectedPath(dest));
        }
        if !same_file(&source, &dest) {
            plan.copy = Some((source, dest));
        }
        Ok(plan)
    }
}

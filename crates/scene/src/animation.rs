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

/// Ein Clip einer [`Animation`], nach Position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClipRef {
    pub set: usize,
    pub clip: usize,
}

impl ClipRef {
    /// Clip nach Name, auf Wunsch nur in einem Set.
    pub fn find(a: &Animation, clip: &str, set: Option<&str>) -> Option<ClipRef> {
        a.sets
            .iter()
            .enumerate()
            .filter(|(_, s)| set.is_none_or(|name| s.name == name))
            .find_map(|(i, s)| Some(ClipRef { set: i, clip: s.clips.iter().position(|c| c.name == clip)? }))
    }

    pub fn get(self, a: &Animation) -> Option<&Clip> {
        a.sets.get(self.set)?.clips.get(self.clip)
    }

    fn get_mut(self, a: &mut Animation) -> Result<&mut Clip> {
        let clip = a.sets.get_mut(self.set).and_then(|s| s.clips.get_mut(self.clip));
        clip.ok_or_else(|| SceneError::Invalid("Clip gibt es nicht mehr".into()))
    }
}

/// `name` oder `name2`, `name3` …, solange `taken` zutrifft.
pub fn unique_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..).map(|i| if i == 1 { name.to_string() } else { format!("{name}{i}") }).find(|n| !taken(n)).expect("endlos")
}

/// Die Kanäle von `pose`, die auch `mask` hat.
fn only(pose: Pose, mask: u32) -> Pose {
    use anim::mask::{ROTATION, SCALE, TRANSLATION};
    Pose {
        translation: pose.translation.filter(|_| mask & TRANSLATION != 0),
        rotation: pose.rotation.filter(|_| mask & ROTATION != 0),
        scale: pose.scale.filter(|_| mask & SCALE != 0),
    }
}

/// Passt die Keys einer Spur an, deren Node einen anderen Parent-Raum bekommt: neue lokale Matrix = `change` · alte.
/// `rest`: Lage des Nodes davor.
fn rebase(track: &mut anim::Track, rest: Transform, change: glam::Mat4) {
    let moved_only = change.abs_diff_eq(glam::Mat4::from_translation(change.w_axis.truncate()), 1e-6);
    let mut last: Option<[f32; 3]> = None;
    for k in &mut track.keys {
        let old = k.pose;
        if moved_only {
            // Winkel und Skalierung bleiben bitgenau
            k.pose.translation = old.translation.map(|t| (Vec3::from(t) + change.w_axis.truncate()).to_array());
            continue;
        }
        let new = key_pose(&Transform::from_matrix(&(change * posed(rest, &old).matrix())));
        k.pose = only(new, old.mask());
        if let Some(r) = &mut k.pose.rotation {
            *r = anim::nearest_euler(*r, last.or(old.rotation).unwrap_or(*r));
            last = Some(*r);
        }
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

    /// Setzt bei `time` (ms) einen Key für `node`, als ein Undo-Schritt. `pose` darf Kanäle enthalten, die die Spur noch
    /// nicht hat: Die übrigen Keys bekommen dafür den Wert der i3d. Liefert den Index des Keys.
    pub fn set_animation_key(&mut self, at: ClipRef, node: NodeId, time: f32, pose: Pose) -> Result<usize> {
        let id = self.node_id_attr(node).ok_or_else(|| SceneError::Invalid(format!("„{}“ hat keine nodeId", self.name(node))))?;
        let rest = key_pose(&self.local_transform(node));
        self.edit_animation("Keyframe setzen", |a| {
            let clip = at.get_mut(a)?;
            let mut pose = pose;
            if let Some(t) = clip.track_mut(id) {
                if let Some(now) = t.sample(time) {
                    t.add_channels(only(rest, pose.mask() & !now.mask()))?;
                    pose.rotation = pose.rotation.map(|r| anim::nearest_euler(r, now.rotation.unwrap_or(r)));
                }
            }
            Ok(clip.set_key(id, time, pose)?)
        })
    }

    /// Ändert einen Clip als ein Undo-Schritt.
    pub fn edit_clip<T>(&mut self, at: ClipRef, label: &str, f: impl FnOnce(&mut Clip) -> Result<T>) -> Result<T> {
        self.edit_animation(label, |a| f(at.get_mut(a)?))
    }

    /// Neuer leerer Clip in dem Set namens `set` (wird bei Bedarf angelegt).
    pub fn add_clip(&mut self, set: &str, name: &str, duration: f32) -> Result<ClipRef> {
        if set.trim().is_empty() || name.trim().is_empty() {
            return Err(SceneError::Invalid("Set und Clip brauchen einen Namen".into()));
        }
        self.edit_animation("Clip anlegen", |a| {
            let i = a.sets.iter().position(|s| s.name == set).unwrap_or_else(|| {
                a.sets.push(anim::AnimationSet { name: set.into(), clips: Vec::new() });
                a.sets.len() - 1
            });
            let clips = &mut a.sets[i].clips;
            if clips.iter().any(|c| c.name == name) {
                return Err(SceneError::Invalid(format!("Clip „{name}“ gibt es schon")));
            }
            clips.push(Clip { name: name.into(), duration, tracks: Vec::new() });
            Ok(ClipRef { set: i, clip: clips.len() - 1 })
        })
    }

    /// Löscht einen Clip, mit dem letzten auch sein Set.
    pub fn remove_clip(&mut self, at: ClipRef) -> Result<()> {
        self.edit_animation("Clip löschen", |a| {
            at.get_mut(a)?;
            a.sets[at.set].clips.remove(at.clip);
            if a.sets[at.set].clips.is_empty() {
                a.sets.remove(at.set);
            }
            Ok(())
        })
    }

    /// Übernimmt die Spuren kopierter Nodes aus `src` in eigene Sets. `ids`: alte → neue `nodeId`; `changes`: alte `nodeId`
    /// und Änderung ihres Parent-Raums (siehe [`rebase`]). Eine nicht lesbare Animation in `src` wird übergangen, die
    /// Nodes kommen dann wie bisher ohne sie an.
    pub(crate) fn transfer_animation(&mut self, src: &MapDocument, ids: &HashMap<u32, u32>, changes: &HashMap<u32, glam::Mat4>) -> Result<()> {
        let source = match src.animation.loaded {
            true => src.animation.current.clone(),
            false => src.load_animation().ok().flatten().map(Arc::new),
        };
        let Some(source) = source else { return Ok(()) };
        let mut sets = source.sets.clone();
        for clip in sets.iter_mut().flat_map(|s| &mut s.clips) {
            clip.tracks.retain_mut(|t| {
                let Some(&new) = ids.get(&t.node_id) else { return false };
                if let (Some(&change), Some(n)) = (changes.get(&t.node_id), src.find_by_node_id(t.node_id)) {
                    rebase(t, src.local_transform(n), change);
                }
                t.node_id = new;
                true
            });
        }
        for s in &mut sets {
            s.clips.retain(|c| !c.tracks.is_empty());
        }
        sets.retain(|s| !s.clips.is_empty());
        if sets.is_empty() {
            return Ok(());
        }
        self.edit_animation("Animation übernehmen", |a| {
            for mut s in sets {
                s.name = unique_name(&s.name, |n| a.sets.iter().any(|o| o.name == n));
                a.sets.push(s);
            }
            Ok(())
        })
    }

    /// Verschiebt die Keys von `nodes` um `offset`, wenn die Nodes selbst so verschoben wurden.
    pub(crate) fn shift_animation(&mut self, nodes: &[NodeId], offset: Vec3) -> Result<()> {
        let ids: HashSet<u32> = nodes.iter().filter_map(|&n| self.node_id_attr(n)).collect();
        if self.animation.current.is_none() {
            return Ok(());
        }
        self.edit_animation("Animation verschieben", |a| {
            let tracks = a.sets.iter_mut().flat_map(|s| &mut s.clips).flat_map(|c| &mut c.tracks);
            tracks.filter(|t| ids.contains(&t.node_id)).for_each(|t| rebase(t, Transform::IDENTITY, glam::Mat4::from_translation(offset)));
            Ok(())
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

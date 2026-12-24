//! Keyframes bearbeiten. Jede Funktion prüft zuerst und ändert bei einem Fehler nichts.

use std::fmt;

use crate::{mask, Animation, Clip, Key, Pose, Track};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// Zeit oder Wert ist nicht endlich.
    NotFinite,
    /// Kein Key mit diesem Index.
    NoKey,
    /// An der Zielzeit liegt schon ein Key.
    Occupied,
    /// Der Wert gehört zu einem Kanal, den die Spur nicht hat (erst [`Track::add_channels`]).
    MissingChannel,
    /// Weder Position noch Drehung noch Skalierung angegeben.
    Empty,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EditError::NotFinite => "Zeit oder Wert ist keine gültige Zahl",
            EditError::NoKey => "Keyframe gibt es nicht",
            EditError::Occupied => "An dieser Zeit liegt schon ein Keyframe",
            EditError::MissingChannel => "Dieser Wert ist in der Spur nicht animiert",
            EditError::Empty => "Kein Wert angegeben",
        })
    }
}

impl std::error::Error for EditError {}

type Result<T> = std::result::Result<T, EditError>;

fn finite(pose: &Pose) -> Result<()> {
    let ok = pose.channels().iter().flatten().flatten().all(|v| v.is_finite());
    ok.then_some(()).ok_or(EditError::NotFinite)
}

fn overlay(base: Pose, top: &Pose) -> Pose {
    Pose {
        translation: top.translation.or(base.translation),
        rotation: top.rotation.or(base.rotation),
        scale: top.scale.or(base.scale),
    }
}

impl Animation {
    /// Prüft die Regeln des Formats: Zeiten endlich und streng steigend, gleiche Kanäle je Spur, eine Spur je Node,
    /// nur bekannte Linear-Bits. Was hier durchgeht, lässt sich schreiben und wieder lesen.
    pub fn check(&self) -> std::result::Result<(), String> {
        for clip in self.sets.iter().flat_map(|s| &s.clips) {
            let fail = |what: String| Err(format!("Clip „{}“: {what}", clip.name));
            if !(clip.duration.is_finite() && clip.duration >= 0.0) {
                return fail("ungültige Dauer".into());
            }
            let mut nodes = std::collections::HashSet::new();
            for t in &clip.tracks {
                if !nodes.insert(t.node_id) {
                    return fail(format!("zwei Spuren für Node {}", t.node_id));
                }
                if t.keys.iter().any(|k| !k.time.is_finite() || finite(&k.pose).is_err() || k.linear & !mask::LINEAR != 0) {
                    return fail(format!("ungültiger Keyframe an Node {}", t.node_id));
                }
                if t.keys.windows(2).any(|w| w[0].time >= w[1].time || w[0].pose.mask() != w[1].pose.mask()) {
                    return fail(format!("Zeiten oder Kanäle an Node {} passen nicht zusammen", t.node_id));
                }
            }
        }
        Ok(())
    }
}

impl Track {
    /// Setzt einen Key bei `time` (ms) und liefert seinen Index. Liegt dort schon einer, werden nur die angegebenen
    /// Kanäle überschrieben. Fehlende Kanäle bekommen den Wert, den die Spur an dieser Stelle ohnehin hat.
    pub fn set_key(&mut self, time: f32, pose: Pose) -> Result<usize> {
        if !time.is_finite() {
            return Err(EditError::NotFinite);
        }
        finite(&pose)?;
        if pose.mask() == 0 {
            return Err(EditError::Empty);
        }
        let Some(current) = self.sample(time) else {
            self.keys.push(Key { time, pose, linear: 0 });
            return Ok(0);
        };
        if pose.mask() & !current.mask() != 0 {
            return Err(EditError::MissingChannel);
        }
        let pose = overlay(current, &pose);
        let i = self.keys.partition_point(|k| k.time < time);
        if self.keys.get(i).is_some_and(|k| k.time == time) {
            self.keys[i].pose = pose;
        } else {
            // Interpolation wie der Nachbar, zwischen dessen Keys der neue liegt
            let linear = self.keys[i.saturating_sub(1)].linear;
            self.keys.insert(i, Key { time, pose, linear });
        }
        Ok(i)
    }

    /// Ergänzt Kanäle, die die Spur noch nicht hat, in allen Keys mit dem Wert aus `rest` (Ruhelage der i3d).
    /// Vorhandene Kanäle bleiben unverändert.
    pub fn add_channels(&mut self, rest: Pose) -> Result<()> {
        finite(&rest)?;
        for k in &mut self.keys {
            let old = k.pose.mask();
            k.pose = overlay(rest, &k.pose);
            // Neuer Kanal genauso linear wie die vorhandenen
            let new = k.pose.mask() & !old;
            for shift in [mask::LINEAR_IN, mask::LINEAR_OUT] {
                if old != 0 && k.linear & (old << shift) == old << shift {
                    k.linear |= new << shift;
                }
            }
        }
        Ok(())
    }

    /// Verschiebt einen Key und liefert seinen neuen Index; er darf dabei an anderen vorbei.
    pub fn move_key(&mut self, index: usize, time: f32) -> Result<usize> {
        if !time.is_finite() {
            return Err(EditError::NotFinite);
        }
        if index >= self.keys.len() {
            return Err(EditError::NoKey);
        }
        if self.keys.iter().enumerate().any(|(i, k)| i != index && k.time == time) {
            return Err(EditError::Occupied);
        }
        let mut key = self.keys.remove(index);
        key.time = time;
        let i = self.keys.partition_point(|k| k.time < time);
        self.keys.insert(i, key);
        Ok(i)
    }

    /// Entfernt einen Key. Eine leere Spur gehört danach aus dem Clip ([`Clip::remove_key`] macht das selbst).
    pub fn remove_key(&mut self, index: usize) -> Result<Key> {
        if index >= self.keys.len() {
            return Err(EditError::NoKey);
        }
        Ok(self.keys.remove(index))
    }
}

impl Clip {
    /// Wie [`Track::set_key`], legt die Spur für `node_id` bei Bedarf an. `duration` bleibt unverändert.
    pub fn set_key(&mut self, node_id: u32, time: f32, pose: Pose) -> Result<usize> {
        if let Some(t) = self.track_mut(node_id) {
            return t.set_key(time, pose);
        }
        let mut track = Track { node_id, keys: Vec::new() };
        let i = track.set_key(time, pose)?;
        self.tracks.push(track);
        Ok(i)
    }

    /// Entfernt einen Key; mit dem letzten verschwindet die Spur.
    pub fn remove_key(&mut self, node_id: u32, index: usize) -> Result<Key> {
        let track = self.track_mut(node_id).ok_or(EditError::NoKey)?;
        let key = track.remove_key(index)?;
        if track.keys.is_empty() {
            self.tracks.retain(|t| t.node_id != node_id);
        }
        Ok(key)
    }
}

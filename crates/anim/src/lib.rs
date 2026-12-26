//! Animationen der GIANTS Engine (`.i3d.anim`, FS25): Lesen/Schreiben, Auswerten, Bearbeiten.
//!
//! - [`Animation::from_bytes`] / [`Animation::to_bytes`]: byte-identisch, Format in `docs/format/i3d-anim.md`.
//! - [`Track::sample`], [`Clip::sample`]: Pose zur Zeit t, reine Funktionen.
//! - [`Track::set_key`], [`Track::move_key`], [`Track::remove_key`]: Bearbeiten, Zeiten bleiben streng steigend.
//!
//! Einheiten wie in der Datei: Zeit in Millisekunden, Winkel in **Radiant** (die i3d hat Grad), Euler wie in der i3d
//! (`Rz * Ry * Rx`).

#[macro_use]
extern crate i18n;

mod edit;
mod io;
mod sample;

pub use edit::EditError;
pub use io::{Error, Result};
pub use sample::{nearest_euler, wrap_time};

/// Version, die der GE 10 schreibt.
pub const VERSION: u32 = 10;

/// Bits der Key-Maske.
pub mod mask {
    pub const TRANSLATION: u32 = 1;
    pub const ROTATION: u32 = 1 << 1;
    pub const SCALE: u32 = 1 << 2;
    /// Lineare Interpolation in den Key hinein, je Kanal um 4 verschoben.
    pub const LINEAR_IN: u32 = 4;
    /// Lineare Interpolation aus dem Key heraus, je Kanal um 7 verschoben.
    pub const LINEAR_OUT: u32 = 7;
    pub(crate) const CHANNELS: u32 = 0b111;
    pub(crate) const LINEAR: u32 = 0b111_111 << LINEAR_IN;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub version: u32,
    pub sets: Vec<AnimationSet>,
}

impl Default for Animation {
    fn default() -> Self {
        Animation { version: VERSION, sets: Vec::new() }
    }
}

/// Character Set: im Spiel über einen seiner Nodes angesprochen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationSet {
    pub name: String,
    pub clips: Vec<Clip>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub name: String,
    /// Dauer in ms. Abgespielt wird `0..duration`; Keys dürfen davor und danach liegen (Export mehrerer Clips aus
    /// einer Zeitleiste) und bestimmen an den Rändern die Interpolation mit.
    pub duration: f32,
    /// Höchstens eine Spur je Node.
    pub tracks: Vec<Track>,
}

/// Keyframes eines Nodes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    /// `nodeId` in der i3d.
    pub node_id: u32,
    /// Zeiten streng steigend, alle Keys mit denselben Kanälen (verlangt der GE).
    pub keys: Vec<Key>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Key {
    /// ms
    pub time: f32,
    pub pose: Pose,
    /// Interpolations-Bits ([`mask::LINEAR_IN`], [`mask::LINEAR_OUT`]). Werden erhalten, aber nicht ausgewertet.
    pub linear: u32,
}

/// Lokale Werte eines Nodes. `None`: nicht animiert, es gilt der Wert aus der i3d.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub translation: Option<[f32; 3]>,
    /// Euler in Radiant.
    pub rotation: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
}

impl Pose {
    pub(crate) fn channels(&self) -> [Option<[f32; 3]>; 3] {
        [self.translation, self.rotation, self.scale]
    }

    pub(crate) fn from_channels([translation, rotation, scale]: [Option<[f32; 3]>; 3]) -> Pose {
        Pose { translation, rotation, scale }
    }

    /// Gesetzte Kanäle als Bits ([`mask`]).
    pub fn mask(&self) -> u32 {
        self.channels().iter().enumerate().map(|(i, c)| (c.is_some() as u32) << i).sum()
    }
}

impl Animation {
    /// Clip nach Name, der erste Treffer über alle Sets.
    pub fn clip(&self, name: &str) -> Option<&Clip> {
        self.sets.iter().flat_map(|s| &s.clips).find(|c| c.name == name)
    }
}

impl Clip {
    pub fn track(&self, node_id: u32) -> Option<&Track> {
        self.tracks.iter().find(|t| t.node_id == node_id)
    }

    pub fn track_mut(&mut self, node_id: u32) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.node_id == node_id)
    }
}

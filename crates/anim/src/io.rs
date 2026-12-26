//! Binärformat, siehe `docs/format/i3d-anim.md`.

use std::fmt;
use std::path::Path;

use crate::{mask, Animation, AnimationSet, Clip, Key, Pose, Track};

/// Fehler beim Lesen/Schreiben.
#[derive(Debug)]
pub enum Error {
    Truncated { offset: usize },
    /// Nur 7 bis 10 sind belegt.
    Version(u32),
    /// Strukturell ungültiger oder nicht verstandener Inhalt.
    Invalid { offset: usize, what: String },
    Io(std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated { offset } => write!(f, "{}", t!("Animation file ends too early (byte {offset})")),
            Error::Version(v) => write!(f, "{}", t!("Animation file has unknown version {v}")),
            Error::Invalid { offset, what } => write!(f, "{}", t!("Animation file is invalid (byte {offset}): {what}")),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len()).ok_or(Error::Truncated { offset: self.data.len() })?;
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn word(&mut self) -> Result<[u8; 4]> {
        Ok(self.bytes(4)?.try_into().expect("4 Bytes"))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.word()?))
    }

    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.word()?))
    }

    fn vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn invalid(&self, what: impl Into<String>) -> Error {
        Error::Invalid { offset: self.pos, what: what.into() }
    }

    fn text(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        let text = std::str::from_utf8(self.bytes(n)?).map(str::to_owned);
        let text = text.map_err(|_| self.invalid(t!("Name is not UTF-8")))?;
        if self.bytes(padding(n))?.iter().any(|&b| b != 0) {
            return Err(self.invalid(t!("Padding bytes are not 0")));
        }
        Ok(text)
    }

    /// Anzahl, dann so viele Einträge mit mindestens `min` Bytes (schützt vor riesigen Anzahlen in defekten Dateien).
    fn list<T>(&mut self, min: usize, item: impl Fn(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let n = self.u32()? as usize;
        if n > (self.data.len() - self.pos) / min {
            return Err(Error::Truncated { offset: self.data.len() });
        }
        (0..n).map(|_| item(self)).collect()
    }

    fn key(&mut self) -> Result<Key> {
        let time = self.f32()?;
        let bits = self.u32()?;
        if bits & !(mask::CHANNELS | mask::LINEAR) != 0 {
            return Err(self.invalid(t!("unknown key mask {bits:#x}")));
        }
        let mut channels = [None; 3];
        for (i, c) in channels.iter_mut().enumerate() {
            if bits & (1 << i) != 0 {
                *c = Some(self.vec3()?);
            }
        }
        Ok(Key { time, pose: Pose::from_channels(channels), linear: bits & mask::LINEAR })
    }

    fn track(&mut self) -> Result<Track> {
        let node_id = self.u32()?;
        let keys = self.list(8, Self::key)?;
        for w in keys.windows(2) {
            if w[0].pose.mask() != w[1].pose.mask() {
                return Err(self.invalid(t!("Channels change within the track of node {node_id}")));
            }
            if w[0].time.partial_cmp(&w[1].time) != Some(std::cmp::Ordering::Less) {
                return Err(self.invalid(t!("Times of node {node_id} do not increase")));
            }
        }
        Ok(Track { node_id, keys })
    }

    fn clip(&mut self) -> Result<Clip> {
        Ok(Clip { name: self.text()?, duration: self.f32()?, tracks: self.list(8, Self::track)? })
    }
}

fn padding(len: usize) -> usize {
    len.wrapping_neg() % 4
}

fn put_len(out: &mut Vec<u8>, n: usize) {
    out.extend(u32::try_from(n).expect("Anzahl passt in u32").to_le_bytes());
}

fn put_text(out: &mut Vec<u8>, s: &str) {
    put_len(out, s.len());
    out.extend(s.as_bytes());
    out.resize(out.len() + padding(s.len()), 0);
}

impl Animation {
    pub fn load(path: impl AsRef<Path>) -> Result<Animation> {
        Animation::from_bytes(&std::fs::read(path)?)
    }

    pub fn from_bytes(data: &[u8]) -> Result<Animation> {
        let mut r = Reader { data, pos: 0 };
        let version = r.u32()?;
        if !(7..=crate::VERSION).contains(&version) {
            return Err(Error::Version(version));
        }
        let sets = r.list(8, |r| Ok(AnimationSet { name: r.text()?, clips: r.list(12, Reader::clip)? }))?;
        if r.pos != data.len() {
            return Err(r.invalid(t!("{} bytes left over", data.len() - r.pos)));
        }
        Ok(Animation { version, sets })
    }

    /// Unverändert gelesene Dateien ergeben wieder dieselben Bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(self.version.to_le_bytes());
        put_len(&mut out, self.sets.len());
        for set in &self.sets {
            put_text(&mut out, &set.name);
            put_len(&mut out, set.clips.len());
            for clip in &set.clips {
                put_text(&mut out, &clip.name);
                out.extend(clip.duration.to_le_bytes());
                put_len(&mut out, clip.tracks.len());
                for track in &clip.tracks {
                    out.extend(track.node_id.to_le_bytes());
                    put_len(&mut out, track.keys.len());
                    for key in &track.keys {
                        out.extend(key.time.to_le_bytes());
                        out.extend((key.pose.mask() | key.linear & mask::LINEAR).to_le_bytes());
                        for v in key.pose.channels().into_iter().flatten().flatten() {
                            out.extend(v.to_le_bytes());
                        }
                    }
                }
            }
        }
        out
    }
}

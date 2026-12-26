//! Programmdateien am Ende der EXE: `[tar.xz][Länge u64][entpackte Größe u64]["BGESETUP"]`, angehängt von
//! `packaging/build.py`. Der Teil davor ist zugleich der Deinstaller.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

const MAGIC: &[u8; 8] = b"BGESETUP";
const TRAILER: u64 = 24;

pub struct Payload {
    exe: PathBuf,
    start: u64,
    len: u64,
    /// Größe der Dateien nach dem Entpacken.
    pub unpacked: u64,
}

impl Payload {
    /// `None`: EXE ohne Programmdateien (Deinstaller).
    pub fn open(exe: &Path) -> io::Result<Option<Payload>> {
        let mut f = File::open(exe)?;
        let size = f.metadata()?.len();
        if size < TRAILER {
            return Ok(None);
        }
        let mut t = [0; TRAILER as usize];
        f.seek(SeekFrom::Start(size - TRAILER))?;
        f.read_exact(&mut t)?;
        if &t[16..] != MAGIC {
            return Ok(None);
        }
        let number = |i: usize| u64::from_le_bytes(t[i..i + 8].try_into().unwrap());
        let (len, unpacked) = (number(0), number(8));
        let start = (size - TRAILER).checked_sub(len).ok_or(io::ErrorKind::InvalidData)?;
        Ok(Some(Payload { exe: exe.to_path_buf(), start, len, unpacked }))
    }

    /// Entpackt alles nach `dir` und liefert die relativen Pfade.
    pub fn unpack(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let mut f = File::open(&self.exe)?;
        f.seek(SeekFrom::Start(self.start))?;
        let xz = lzma_rust2::XzReader::new(io::BufReader::new(f.take(self.len)), true);
        let mut out = Vec::new();
        for entry in tar::Archive::new(xz).entries()? {
            let mut entry = entry?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let rel = entry.path()?.into_owned();
            if !is_inside(&rel) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let target = dir.join(&rel);
            std::fs::create_dir_all(target.parent().unwrap_or(dir))?;
            io::copy(&mut entry, &mut File::create(target)?)?;
            out.push(rel);
        }
        Ok(out)
    }

    /// Schreibt die EXE ohne die Programmdateien.
    pub fn write_stub(&self, to: &Path) -> io::Result<()> {
        io::copy(&mut File::open(&self.exe)?.take(self.start), &mut File::create(to)?)?;
        Ok(())
    }
}

/// Relativer Pfad, der den Ordner nicht verlässt.
pub fn is_inside(rel: &Path) -> bool {
    !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_)))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    /// Wie `packaging/build.py`: „EXE“ mit angehängten Dateien.
    pub fn write_setup(path: &Path, files: &[(&str, &str)]) {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, text) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(text.len() as u64);
            h.set_mode(0o644);
            tar.append_data(&mut h, name, text.as_bytes()).unwrap();
        }
        let mut xz = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        xz.write_all(&tar.into_inner().unwrap()).unwrap();
        let data = xz.finish().unwrap();
        let unpacked: usize = files.iter().map(|f| f.1.len()).sum();
        let mut out = b"stub".to_vec();
        out.extend(&data);
        out.extend((data.len() as u64).to_le_bytes());
        out.extend((unpacked as u64).to_le_bytes());
        out.extend(MAGIC);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn paths_stay_inside() {
        assert!(is_inside(Path::new("scripts/a.py")));
        for p in ["../a", "a/../../b", "C:/a", "/a", ""] {
            assert!(!is_inside(Path::new(p)), "{p}");
        }
    }
}

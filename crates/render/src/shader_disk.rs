//! Prozessübergreifender Cache für den lokalen Benutzer. Keine Pfade aus Maps oder Mods.
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub type Key = [u8; 32];
static ROOT: OnceLock<PathBuf> = OnceLock::new();
const LIMIT: u64 = 32 * 1024 * 1024;

/// Nur das eigene Cache-Verzeichnis des Benutzers bzw. ein isoliertes Testverzeichnis.
pub fn enable(root: PathBuf) {
    // Ein anderer Build kann den GSL-Übersetzer, die Bindings oder Naga geändert haben.
    let Ok(mut exe) = std::env::current_exe().and_then(std::fs::File::open) else {
        return;
    };
    let mut hash = Sha256::new();
    if io::copy(&mut exe, &mut hash).is_err() {
        return;
    }
    let _ = ROOT.set(root.join(format!("{:x}", hash.finalize())));
}

pub fn enabled() -> bool {
    ROOT.get().is_some()
}

pub fn digest(bytes: &[u8]) -> Key {
    Sha256::digest(bytes).into()
}

pub struct Entry {
    path: PathBuf,
    key: Key,
}

impl Entry {
    pub fn new(kind: &str, key: Key) -> Option<Self> {
        let path = ROOT
            .get()?
            .join(kind)
            .join(format!("{:x}.bin", Sha256::digest(key)));
        Some(Self { path, key })
    }

    pub fn read(&self) -> Option<Vec<u8>> {
        let mut file = std::fs::File::open(&self.path).ok()?.take(LIMIT + 33);
        let mut checksum = [0; 32];
        file.read_exact(&mut checksum).ok()?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).ok()?;
        if data.is_empty() || data.len() as u64 > LIMIT || checksum != self.checksum(&data) {
            return None;
        }
        Some(data)
    }

    fn checksum(&self, data: &[u8]) -> Key {
        Sha256::new()
            .chain_update(self.key)
            .chain_update(data)
            .finalize()
            .into()
    }

    pub fn write(&self, data: &[u8]) {
        if data.is_empty() || data.len() as u64 > LIMIT {
            return;
        }
        if let Err(e) = self.publish(data) {
            tracing::warn!("{}", t!("Shader cache {}: {e}", self.path.display()));
        }
    }

    fn publish(&self, data: &[u8]) -> io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(self.path.parent().unwrap())?;
        let temp = self.path.with_extension(format!(
            "{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut f = std::fs::File::create_new(&temp)?;
        let result = f
            .write_all(&self.checksum(data))
            .and_then(|_| f.write_all(data));
        drop(f);
        let result = result.and_then(|_| std::fs::rename(&temp, &self.path));
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
}

#[derive(Default)]
struct Stats {
    gsl: [usize; 2],
    gpu: [usize; 2],
    gsl_time: Duration,
    gpu_lookup: Duration,
    gpu_start: Option<Instant>,
    gpu_end: Option<Instant>,
}
static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
fn stats() -> std::sync::MutexGuard<'static, Stats> {
    STATS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub fn record_gsl(hit: bool, elapsed: Duration) {
    let mut s = stats();
    s.gsl[hit as usize] += 1;
    s.gsl_time += elapsed;
}

pub(crate) fn record_gpu(hit: bool, start: Instant, lookup: Duration) {
    let mut s = stats();
    s.gpu[hit as usize] += 1;
    s.gpu_lookup += lookup;
    s.gpu_start = Some(s.gpu_start.map_or(start, |a| a.min(start)));
    s.gpu_end = Some(Instant::now());
}

pub fn report() -> String {
    let s = stats();
    let ms = |t: Duration| t.as_secs_f64() * 1000.;
    let span = s.gpu_start.zip(s.gpu_end).map_or(0., |(a, b)| ms(b - a));
    t!("GSL new/loaded {}/{}, {:.3} ms, GPU new/loaded {}/{}, GPU lookup accumulated {:.3} ms, GPU time window {:.3} ms",
        s.gsl[0],s.gsl[1],ms(s.gsl_time),s.gpu[0],s.gpu[1],ms(s.gpu_lookup),span)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_damaged_and_swapped_archives() {
        let path = std::env::temp_dir().join(format!("betterge-disk-{}.bin", std::process::id()));
        let mut entry = Entry { path, key: [1; 32] };
        entry.write(b"shader");
        assert_eq!(entry.read().unwrap(), b"shader");
        entry.key = [2; 32];
        assert!(entry.read().is_none());
        entry.write(b"new");
        assert_eq!(entry.read().unwrap(), b"new");
        std::fs::write(&entry.path, b"bad").unwrap();
        assert!(entry.read().is_none());
        std::fs::remove_file(entry.path).unwrap();
    }
}

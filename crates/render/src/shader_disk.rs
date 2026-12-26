//! Prozessübergreifender Cache für den lokalen Benutzer. Keine Pfade aus Maps oder Mods.
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub type Key = [u8; 32];
static ROOT: OnceLock<PathBuf> = OnceLock::new();
const LIMIT: u64 = 32 * 1024 * 1024;

/// `root`: nur das eigene Cache-Verzeichnis des Benutzers bzw. ein isoliertes Testverzeichnis. `build`: Kennung des
/// Shadercodes und der Übersetzer. Alte Stände werden im Hintergrund gelöscht.
pub fn enable(root: PathBuf, build: &str) {
    let mut hash = Sha256::new();
    hash.update(build);
    // Der Shader-Compiler liegt neben der EXE und kann getrennt von ihr ausgetauscht werden.
    if let Some(dxc) = std::env::current_exe().ok().and_then(|exe| std::fs::read(exe.with_file_name("dxcompiler.dll")).ok()) {
        hash.update(&dxc);
    }
    let name = format!("{:x}", hash.finalize());
    let dir = root.join(&name);
    // Zeitpunkt der letzten Benutzung, siehe `remove_old`
    if std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(USED), b"")).is_err() {
        return;
    }
    if ROOT.set(dir).is_ok() {
        let _ = std::thread::Builder::new().name("shader-cache-cleanup".into()).spawn(move || {
            let removed = remove_old(&root, &name);
            if removed != 0 {
                tracing::info!("{}", t!("{removed} old shader cache(s) deleted"));
            }
        });
    }
}

const USED: &str = "used";

/// Löscht Caches früherer Stände und liefert deren Anzahl. Der zuletzt benutzte andere bleibt: Zwei installierte Stände
/// im Wechsel würden sich sonst bei jedem Start gegenseitig den Cache löschen.
fn remove_old(root: &Path, current: &str) -> usize {
    let is_cache = |n: &str| n.len() == 64 && n != current && n.bytes().all(|b| b.is_ascii_hexdigit());
    let Ok(entries) = std::fs::read_dir(root) else { return 0 };
    let mut old: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_cache) && e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (std::fs::metadata(e.path().join(USED)).and_then(|m| m.modified()).ok(), e.path()))
        .collect();
    old.sort();
    // Stände ohne Vermerk stammen aus Versionen, deren Cache an die EXE gebunden war.
    if old.last().is_some_and(|o| o.0.is_some()) {
        old.pop();
    }
    old.iter().filter(|(_, dir)| std::fs::remove_dir_all(dir).is_ok()).count()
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
    fn deletes_old_caches_but_keeps_current_previous_and_foreign_folders() {
        let root = std::env::temp_dir().join(format!("betterge-old-caches-{}", std::process::id()));
        let name = |c: &str| c.repeat(64);
        for (dir, used) in [("a", false), ("b", false), ("c", true), ("d", true), ("e", true)] {
            std::fs::create_dir_all(root.join(name(dir)).join("gpu")).unwrap();
            std::fs::write(root.join(name(dir)).join("gpu/x.bin"), b"x").unwrap();
            if used {
                std::fs::write(root.join(name(dir)).join(USED), b"").unwrap();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        std::fs::create_dir_all(root.join("notes")).unwrap();
        // „c“ läuft gerade, „e“ wurde zuletzt benutzt
        assert_eq!(remove_old(&root, &name("c")), 3);
        let mut left: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [name("c"), name("e"), "notes".into()]);
        assert_eq!(remove_old(&root, &name("c")), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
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

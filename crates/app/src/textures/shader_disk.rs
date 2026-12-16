//! Persist only translated programs from the configured, canonical FS25 shader directory.
use super::{MaterialShader, ProgramKey, ShaderCache};
use render::{
    gsl::Program,
    shader_disk::{digest, record_gsl, Entry, Key},
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Instant,
};

type Includes = BTreeMap<String, Key>;

#[derive(serde::Deserialize)]
struct Stored {
    includes: Includes,
    program: Program,
}

pub(super) struct BaseShader {
    root: PathBuf,
    xml: Key,
    entry: Entry,
    includes: RefCell<Option<Includes>>,
    start: Instant,
}

impl BaseShader {
    pub fn open(
        cache: &ShaderCache,
        ms: &MaterialShader,
        data: &dyn Fn(&str) -> PathBuf,
        key: &ProgramKey,
    ) -> Option<Self> {
        if !render::shader_disk::enabled() {
            return None;
        }
        let start = Instant::now();
        let xml = *cache
            .xml_hashes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&ms.path)?;
        let root = data("$data/shaders").canonicalize().ok()?;
        let path = ms.path.canonicalize().ok()?;
        if !path.starts_with(&root) {
            return None;
        }
        let entry = Entry::new("gsl", digest(format!("{xml:?}/{key:?}").as_bytes()))?;
        Some(Self {
            root,
            xml,
            entry,
            includes: RefCell::new(Some(Includes::new())),
            start,
        })
    }

    fn program_key(&self, includes: &Includes) -> Key {
        digest(format!("{:?}/{includes:?}", self.xml).as_bytes())
    }

    pub fn load(&self, cache: &ShaderCache, resolve: &dyn Fn(&str) -> PathBuf) -> Option<Program> {
        let Stored {
            includes,
            mut program,
        } = serde_json::from_slice(&self.entry.read()?).ok()?;
        let mut hashes = cache
            .include_hashes
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for (name, expected) in &includes {
            let path = resolve(name).canonicalize().ok()?;
            if !path.starts_with(&self.root) {
                return None;
            }
            let actual = match hashes.entry(path) {
                std::collections::hash_map::Entry::Occupied(e) => *e.get(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let hash = digest(&std::fs::read(e.key()).ok()?);
                    *e.insert(hash)
                }
            };
            if actual != *expected {
                return None;
            }
        }
        program.disk_key = Some(self.program_key(&includes));
        record_gsl(true, self.start.elapsed());
        Some(program)
    }

    pub fn include(&self, name: &str, path: &Path, bytes: &[u8]) {
        let mut includes = self.includes.borrow_mut();
        if path.canonicalize().is_ok_and(|p| p.starts_with(&self.root)) {
            if let Some(map) = includes.as_mut() {
                map.insert(name.to_owned(), digest(bytes));
            }
        } else {
            *includes = None;
        }
    }

    pub fn store(self, program: &mut Program) {
        let Some(includes) = self.includes.take() else {
            return;
        };
        program.disk_key = Some(self.program_key(&includes));
        #[derive(serde::Serialize)]
        struct Output<'a> {
            includes: &'a Includes,
            program: &'a Program,
        }
        if let Ok(bytes) = serde_json::to_vec(&Output {
            includes: &includes,
            program,
        }) {
            self.entry.write(&bytes);
        }
        record_gsl(false, self.start.elapsed());
    }
}

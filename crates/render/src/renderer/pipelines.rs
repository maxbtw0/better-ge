//! Renderer-lokaler Cache. Layouts, Device und Renderziele bleiben je Renderer gleich.
//! Materialwerte und Textur-IDs sind reine Pufferdaten und gehören nicht zum Schlüssel.
use super::{build_mesh_shaders, DrawCommand, MeshShaderInputs, MeshShaders};
use std::sync::{mpsc, Arc, Mutex};

pub(super) type Program = Arc<crate::gsl::Program>;

enum State {
    Building(Mutex<mpsc::Receiver<Option<MeshShaders>>>),
    Ready(Box<MeshShaders>),
    Failed,
}

struct Entry {
    program: Program,
    terrain: bool,
    state: State,
}

impl Entry {
    fn matches(&self, p: &Program, terrain: bool) -> bool {
        self.terrain == (terrain && p.terrain)
            && (Arc::ptr_eq(&self.program, p) || self.program == *p)
    }
}

#[derive(Default)]
pub(crate) struct ShaderManager {
    entries: Vec<Entry>,
}

fn compile(inputs: &MeshShaderInputs, program: &Program, terrain: bool) -> Option<MeshShaders> {
    // wgpu 29 verwaltet die Fehlerbereiche pro Thread.
    let validation = inputs
        .device
        .push_error_scope(wgpu::ErrorFilter::Validation);
    let internal = inputs.device.push_error_scope(wgpu::ErrorFilter::Internal);
    let pipelines = build_mesh_shaders(inputs, program, terrain);
    let error = pollster::block_on(internal.pop()).or(pollster::block_on(validation.pop()));
    if let Some(error) = error {
        tracing::warn!("GSL-Programm abgelehnt, Standardvorschau: {error}");
        return None;
    }
    Some(pipelines)
}

impl ShaderManager {
    pub(super) fn slot(&self, program: Option<&Program>, terrain: bool) -> usize {
        let Some(p) = program else { return 0 };
        self.entries
            .iter()
            .position(|e| matches!(e.state, State::Ready(_)) && e.matches(p, terrain))
            .map_or(0, |i| i + 1)
    }

    pub(crate) fn get(&self, slot: usize) -> Option<&MeshShaders> {
        if slot == 0 {
            return None;
        }
        let State::Ready(s) = &self.entries[slot - 1].state else {
            unreachable!("inaktiver Pipeline-Slot")
        };
        Some(s)
    }

    pub(super) fn pending(&self) -> bool {
        self.entries
            .iter()
            .any(|e| matches!(e.state, State::Building(_)))
    }

    pub(super) fn rejected(&self, wanted: &[Program], terrain: bool) -> usize {
        self.entries
            .iter()
            .filter(|e| {
                matches!(e.state, State::Failed) && wanted.iter().any(|p| e.matches(p, terrain))
            })
            .count()
    }

    /// Rückgabe: Slotnummern haben sich geändert. Aktive und laufende Programme niemals verdrängen.
    pub(super) fn request(
        &mut self,
        inputs: &MeshShaderInputs,
        wanted: &[Program],
        terrain: bool,
    ) -> bool {
        let old = self.entries.len();
        let mut excess = old.saturating_sub(wanted.len() + 16);
        self.entries.retain(|e| {
            if excess == 0
                || matches!(e.state, State::Building(_))
                || wanted.iter().any(|p| e.matches(p, terrain))
            {
                return true;
            }
            excess -= 1;
            false
        });
        let changed = old != self.entries.len();
        let mut running = self
            .entries
            .iter()
            .filter(|e| matches!(e.state, State::Building(_)))
            .count();
        let limit = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4));
        for p in wanted {
            if running >= limit {
                break;
            }
            if self.entries.iter().any(|e| e.matches(p, terrain)) {
                continue;
            }
            let terrain = terrain && p.terrain;
            let (tx, rx) = mpsc::channel();
            let input = inputs.clone();
            let program = p.clone();
            let state = match std::thread::Builder::new()
                .name("mesh-shader".into())
                .spawn(move || {
                    let _ = tx.send(compile(&input, &program, terrain));
                }) {
                Ok(_) => {
                    running += 1;
                    State::Building(Mutex::new(rx))
                }
                Err(err) => {
                    tracing::error!("Shader-Thread: {err}");
                    State::Failed
                }
            };
            self.entries.push(Entry {
                program: p.clone(),
                terrain,
                state,
            });
        }
        changed
    }

    pub(super) fn collect(&mut self, wait: bool) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            let State::Building(rx) = &mut entry.state else {
                continue;
            };
            let rx = rx.get_mut().unwrap_or_else(|e| e.into_inner());
            let result = if wait && !changed {
                rx.recv().ok()
            } else {
                match rx.try_recv() {
                    Ok(s) => Some(s),
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => None,
                }
            };
            entry.state = match result {
                Some(Some(s)) => State::Ready(Box::new(s)),
                Some(None) => State::Failed,
                None => {
                    tracing::error!("Shader-Thread abgebrochen");
                    State::Failed
                }
            };
            changed = true;
        }
        changed
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct PipelineRun {
    pub slot: usize,
    pub range: std::ops::Range<usize>,
}

/// Ein instanzierter Draw kann mehrere Materialien benutzen. Nur an Slotwechseln
/// teilen. Transparenz und Overlays behalten die Reihenfolge der sichtbaren Instanzen.
pub(crate) fn split_draws(
    draws: &mut Vec<DrawCommand>,
    runs: &mut Vec<PipelineRun>,
    visible: &[u32],
    slot: impl Fn(u32) -> usize,
    reorder: bool,
) {
    runs.clear();
    if draws.is_empty() {
        return;
    }
    let mut parts = Vec::with_capacity(draws.len());
    for d in draws.iter() {
        let mut start = d.first_instance;
        let end = start + d.instance_count;
        while start < end {
            let key = slot(visible[start as usize]);
            let mut next = start + 1;
            while next < end && slot(visible[next as usize]) == key {
                next += 1;
            }
            parts.push((
                key,
                DrawCommand {
                    first_instance: start,
                    instance_count: next - start,
                    ..*d
                },
            ));
            start = next;
        }
    }
    if reorder {
        parts.sort_by_key(|p| p.0);
    }
    draws.clear();
    for (i, (key, d)) in parts.into_iter().enumerate() {
        match runs.last_mut() {
            Some(run) if run.slot == key => run.range.end += 1,
            _ => runs.push(PipelineRun {
                slot: key,
                range: i..i + 1,
            }),
        }
        draws.push(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_mesh_preserves_blending_and_groups_opaque_draws() {
        let d = DrawCommand {
            first_instance: 1,
            instance_count: 5,
            first_index: 7,
            index_count: 3,
            base_vertex: 4,
        };
        let mut draws = vec![d];
        let mut runs = vec![];
        let visible = [99, 2, 2, 0, 1, 2];
        split_draws(&mut draws, &mut runs, &visible, |p| p as usize, false);
        assert_eq!(
            runs.iter().map(|r| r.slot).collect::<Vec<_>>(),
            [2, 0, 1, 2]
        );
        assert_eq!(
            draws[0],
            DrawCommand {
                instance_count: 2,
                ..d
            }
        );
        assert_eq!(draws[3].first_instance, 5);
        split_draws(&mut draws, &mut runs, &visible, |p| p as usize, true);
        assert_eq!(
            runs[2],
            PipelineRun {
                slot: 2,
                range: 2..4
            }
        );
        assert_eq!(
            draws.iter().map(|d| d.first_instance).collect::<Vec<_>>(),
            [3, 4, 1, 5]
        );
    }
}

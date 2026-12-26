//! Renderer-lokaler Cache. Layouts, Device und Renderziele bleiben je Renderer gleich.
//! Materialwerte und Textur-IDs sind reine Pufferdaten und gehören nicht zum Schlüssel.
use super::{build_mesh_shaders, DrawCommand, MeshShaderInputs, MeshShaders};
use std::collections::VecDeque;
use std::sync::{mpsc, Arc, Mutex};

pub(super) type Program = Arc<crate::gsl::Program>;

enum State {
    Building(Mutex<mpsc::Receiver<Option<MeshShaders>>>),
    Ready(Box<MeshShaders>),
    Failed,
}

struct Entry {
    animated: bool,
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
    warm: VecDeque<(Program, bool)>,
    notify: Option<Arc<dyn Fn() + Send + Sync>>,
}

mod disk;
use disk::compile;
pub(crate) use disk::cached;

impl ShaderManager {
    pub(super) fn animated(&self, slot: usize) -> bool {
        slot != 0 && self.entries[slot - 1].animated
    }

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

    pub(super) fn interested(&self, wanted: &[Program], terrain: bool) -> bool {
        wanted.iter().any(|p| {
            !self
                .entries
                .iter()
                .any(|e| !matches!(e.state, State::Building(_)) && e.matches(p, terrain))
        })
    }

    pub(super) fn set_notify(&mut self, f: Arc<dyn Fn() + Send + Sync>) {
        self.notify = Some(f);
    }

    pub(super) fn enqueue(&mut self, programs: Vec<Program>, terrain_support: bool) {
        for p in programs {
            if p.disk_key.is_none() {
                continue;
            }
            if terrain_support && p.terrain {
                self.warm.push_back((p.clone(), true));
            }
            self.warm.push_back((p, false));
        }
    }

    pub(super) fn clear_queue(&mut self) {
        self.warm.clear();
    }

    pub(super) fn busy(&self) -> bool {
        self.pending() || !self.warm.is_empty()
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
        // Große Maps bleiben vollständig aktiv. Zusätzlich die Basegame-Profile
        // über Dokumentwechsel hinweg behalten. Mod-Programme bleiben separat begrenzt.
        let mut unused = [0usize; 2];
        for e in &self.entries {
            if !matches!(e.state, State::Building(_))
                && !wanted.iter().any(|p| e.matches(p, terrain))
            {
                unused[e.program.disk_key.is_some() as usize] += 1;
            }
        }
        let mut excess = [unused[0].saturating_sub(16), unused[1].saturating_sub(192)];
        self.entries.retain(|e| {
            let count = &mut excess[e.program.disk_key.is_some() as usize];
            if *count == 0
                || matches!(e.state, State::Building(_))
                || wanted.iter().any(|p| e.matches(p, terrain))
            {
                return true;
            }
            *count -= 1;
            false
        });
        let changed = old != self.entries.len();
        let mut running = self
            .entries
            .iter()
            .filter(|e| matches!(e.state, State::Building(_)))
            .count();
        let limit = std::thread::available_parallelism().map_or(1, |n| (n.get() * 3 / 4).clamp(1, 16));
        let mut demand = wanted.iter();
        // One slot stays available for an interactive request on multi-core machines.
        while running < limit {
            let (p, terrain) = if let Some(p) =
                demand.find(|p| !self.entries.iter().any(|e| e.matches(p, terrain)))
            {
                (p.clone(), terrain && p.terrain)
            } else {
                if running >= limit.saturating_sub(1).clamp(1, 4) {
                    break;
                }
                let Some((p, t)) = self.warm.pop_front() else {
                    break;
                };
                if self.entries.iter().any(|e| e.matches(&p, t)) {
                    continue;
                }
                (p, t)
            };
            let notify = self.notify.clone();
            let (tx, rx) = mpsc::channel();
            let input = inputs.clone();
            let program = p.clone();
            let state = match std::thread::Builder::new()
                .name("mesh-shader".into())
                // Naga und FXC steigen bei großen Shadern tief ab; 2 MB reichten unter DX12 nicht.
                .stack_size(crate::gslc::STACK)
                .spawn(move || {
                    let _ = tx.send(compile(&input, &program, terrain));
                    if let Some(wake) = notify {
                        wake();
                    }
                }) {
                Ok(_) => {
                    running += 1;
                    State::Building(Mutex::new(rx))
                }
                Err(err) => {
                    tracing::error!("{}", t!("Shader thread: {err}"));
                    State::Failed
                }
            };
            self.entries.push(Entry {
                animated: p.uses_time(),
                program: p,
                terrain,
                state,
            });
        }
        changed
    }

    pub(super) fn collect(
        &mut self,
        wait: bool,
        wanted: &[Program],
        terrain: bool,
    ) -> (bool, bool) {
        let mut active = false;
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
            active |= wanted.iter().any(|p| entry.matches(p, terrain));
            entry.state = match result {
                Some(Some(s)) => State::Ready(Box::new(s)),
                Some(None) => State::Failed,
                None => {
                    tracing::error!("{}", t!("Shader thread aborted"));
                    State::Failed
                }
            };
            changed = true;
        }
        (changed, active)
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

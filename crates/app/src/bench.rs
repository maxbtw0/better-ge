//! Benchmark (`--bench`): misst Frame-Zeiten über eine feste Dauer und beendet danach das Programm.
//! Mit `--bench-move N` werden dabei N Objekte wie beim Ziehen am Gizmo in jedem Frame verschoben.

use std::time::{Duration, Instant};

use render::glam::{Mat3, Vec3};
use scene::{Command, MapDocument};

use crate::gizmo::{self, GizmoFrame, Op, Target};
use crate::render_sync::RenderSync;

/// Wartezeit vor der Speichermessung: verzögerte Freigaben (GPU) sind dann durch.
const MEMORY_SETTLE: f64 = 4.0;

pub struct Bench {
    pub duration: f64,
    pub start: Option<f64>,
    frames: Vec<f64>,
    pub loading: Vec<f64>,
    pub ready_frames: u8,
    /// Noch ausstehende Neuladevorgänge (`--reloads`) und Zeitpunkt der letzten Bereitschaft.
    pub reloads: u32,
    pub settle: Option<(f64, f64)>,
    /// CPU-Zeit pro Frame (ms): ganze Oberfläche, davon Abgleich mit dem Renderer, davor das Verschieben selbst.
    ui_ms: Vec<f64>,
    sync_ms: Vec<f64>,
    move_ms: Vec<f64>,
    render_ms: Vec<f64>,
    cull_ms: Vec<f64>,
    move_count: usize,
    targets: Vec<Target>,
}

/// Median und Maximum.
fn summary(values: &[f64]) -> String {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    format!("Median {:.2} / P99 {:.2} ms", v.get(v.len() / 2).unwrap_or(&0.0), v.get(v.len() * 99 / 100).unwrap_or(&0.0))
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

impl Bench {
    pub fn new(duration: f32, reloads: u32, move_count: usize) -> Self {
        let settle = (reloads > 0).then_some((MEMORY_SETTLE, 0.0));
        Self {
            duration: duration as f64,
            start: None,
            frames: Vec::new(),
            loading: Vec::new(),
            ready_frames: 0,
            reloads,
            settle,
            ui_ms: Vec::new(),
            sync_ms: Vec::new(),
            move_ms: Vec::new(),
            render_ms: Vec::new(),
            cull_ms: Vec::new(),
            move_count,
            targets: Vec::new(),
        }
    }

    /// Ein simuliertes Ziehen läuft (die Transaktion bleibt ohne Maustaste offen).
    pub fn moving(&self) -> bool {
        !self.targets.is_empty()
    }

    pub fn cpu(&mut self, ui: Duration, sync: Duration, stats: &render::RenderStats) {
        if self.start.is_some() {
            self.ui_ms.push(ui.as_secs_f64() * 1e3);
            self.sync_ms.push(sync.as_secs_f64() * 1e3);
            self.render_ms.push(stats.frame_ms as f64);
            self.cull_ms.push(stats.cull_ms as f64);
        }
    }

    /// Nächster Schritt des simulierten Ziehens.
    pub fn move_objects(&mut self, map: &mut MapDocument, sync: &RenderSync) {
        if self.move_count == 0 || self.start.is_none() {
            return;
        }
        if self.targets.is_empty() {
            let nodes: Vec<_> = map.nodes().iter().copied().filter(|n| sync.node_slots.contains_key(n)).take(self.move_count).collect();
            map.selection.set(nodes);
            self.targets = gizmo::targets(map);
            map.begin_transaction("Benchmark");
        }
        let t = Instant::now();
        let frame = GizmoFrame { origin: Vec3::ZERO, axes: Mat3::IDENTITY, radius: 1.0 };
        let offset = Vec3::X * (self.move_ms.len() % 100 + 1) as f32 * 0.0137;
        let nodes = gizmo::apply_op(Op::Translate(offset), &frame, &self.targets);
        if let Err(e) = map.execute(Command::SetTransforms { nodes }) {
            tracing::error!("Benchmark: {e}");
        }
        self.move_ms.push(ms(t));
    }

    /// Ziehen beenden, Rückgängig/Wiederholen messen.
    pub fn finish_move(&mut self, map: &mut MapDocument) -> String {
        let mut out = format!("; UI {}, davon Abgleich {}; Rendern (CPU) {}, davon Culling {}", summary(&self.ui_ms), summary(&self.sync_ms), summary(&self.render_ms), summary(&self.cull_ms));
        if self.moving() {
            let t = Instant::now();
            map.commit_transaction();
            let commit = ms(t);
            let t = Instant::now();
            map.undo();
            let undo = ms(t);
            let t = Instant::now();
            map.redo();
            out += &format!(
                "; {} Objekte verschieben {}, Übernehmen {commit:.2} ms, Rückgängig {undo:.2} ms, Wiederholen {:.2} ms",
                self.targets.len(),
                summary(&self.move_ms),
                ms(t)
            );
            self.targets.clear();
        }
        out
    }

    /// Frame-Zeitpunkt eintragen; `Some(Bericht)`, wenn die Dauer erreicht ist.
    pub fn tick(&mut self, now: f64) -> Option<String> {
        let start = *self.start.get_or_insert(now);
        self.frames.push(now);
        if now - start < self.duration || self.frames.len() < 3 {
            return None;
        }
        let mut dt: Vec<f64> = self.frames.windows(2).map(|w| (w[1] - w[0]) * 1e3).collect();
        dt.sort_by(|a, b| a.total_cmp(b));
        let n = dt.len();
        let avg = (now - start) / n as f64;
        Some(format!(
            "Benchmark: {:.1} FPS (Ø {:.2} ms, Median {:.2} ms, P95 {:.2} ms, P99 {:.2} ms) über {n} Frames",
            1e3 / (avg * 1e3),
            avg * 1e3,
            dt[n / 2],
            dt[n * 95 / 100], dt[n * 99 / 100]
        ))
    }
}

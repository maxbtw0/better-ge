//! Benchmark (`--bench`): misst Frame-Zeiten über eine feste Dauer und beendet danach das Programm.
//! Mit `--bench-move N` werden dabei N Objekte wie beim Ziehen am Gizmo in jedem Frame verschoben, mit
//! `--bench-edit N` reihum dupliziert, gelöscht, ausgeblendet und umgehängt (jeweils mit Rückgängig).

use std::time::{Duration, Instant};

use render::glam::{Mat3, Vec3};
use scene::{Command, MapDocument, NodeId};

use crate::actions;
use crate::gizmo::{self, GizmoFrame, Op, Target};
use crate::render_sync::RenderSync;

/// Wartezeit vor der Speichermessung: verzögerte Freigaben (GPU) sind dann durch.
const MEMORY_SETTLE: f64 = 4.0;
/// Verschiedene Bearbeitungen von `--bench-edit`.
const EDIT_STEPS: usize = 18;
/// Abstand der Bearbeitungen von `--bench-edit`.
const EDIT_FRAMES: usize = 20;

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
    edit_count: usize,
    /// Gemessene Bearbeitungen: Dauer des Befehls und CPU-Zeit des Frames danach.
    edits: Vec<(&'static str, f64, f64)>,
    copies: Vec<NodeId>,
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
    pub fn new(duration: f32, reloads: u32, move_count: usize, edit_count: usize) -> Self {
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
            edit_count,
            edits: Vec::new(),
            copies: Vec::new(),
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

    /// Nächste Bearbeitung von `--bench-edit`, alle [`EDIT_FRAMES`] Frames.
    pub fn edit_objects(&mut self, map: &mut MapDocument, sync: &RenderSync) {
        if self.edit_count == 0 || self.start.is_none() {
            return;
        }
        let frame = self.ui_ms.len();
        if frame % EDIT_FRAMES == 1 {
            if let (Some(e), Some(ui)) = (self.edits.last_mut(), self.ui_ms.last()) {
                e.2 = *ui;
            }
        }
        if frame % EDIT_FRAMES != 0 {
            return;
        }
        const STEPS: [&str; EDIT_STEPS] = ["Duplizieren", "Rückgängig", "Wiederholen", "Löschen", "Rückgängig (Löschen)", "Ausblenden", "Rückgängig (Ausblenden)", "Umhängen", "Rückgängig (Umhängen)", "Aufräumen", "Würfel einfügen", "Rückgängig (Einfügen)", "Material ändern", "Rückgängig (Material)", "Sichtweite ändern", "Rückgängig (Sichtweite)", "Alles auswählen", "Auswahl aufheben"];
        let step = self.edits.len() % STEPS.len();
        if step == 0 || step == 14 {
            let nodes: Vec<_> = map.nodes().iter().copied().filter(|n| map.kind(*n) == scene::NodeKind::Shape && map.is_visible(*n) && sync.node_slots.contains_key(n)).take(self.edit_count).collect();
            map.selection.set(nodes);
        }
        if step == 3 || step == 5 || step == 7 {
            map.selection.set(self.copies.iter().copied());
        }
        let selected = map.selection.nodes().to_vec();
        let t = Instant::now();
        let result = match step {
            0 => actions::duplicate_selection(map),
            3 => actions::delete_selection(map).map(|_| ()),
            5 => actions::hide_selection(map),
            7 => actions::move_nodes(map, &map.top_level(&selected), actions::DropTarget::Into(None)).map(|_| ()),
            10 => map.insert_object(scene::InsertKind::Primitive(scene::Primitive::Cube)).map(|_| ()),
            12 => {
                let node = map.materials()[0].node;
                map.execute(Command::SetAttribute { node, name: "diffuseColor".into(), value: Some("0.2 0.4 0.6 1".into()) }).map(|_| ())
            }
            14 => {
                let far = |&node: &scene::NodeId| Command::SetAttribute { node, name: "clipDistance".into(), value: Some("123".into()) };
                map.execute_all("Sichtweite", selected.iter().map(far)).map(|_| ())
            }
            16 => {
                map.selection.set(map.roots());
                Ok(())
            }
            17 => {
                map.selection.clear();
                Ok(())
            }
            2 => {
                map.redo();
                Ok(())
            }
            _ => {
                map.undo();
                Ok(())
            }
        };
        self.edits.push((STEPS[step], ms(t), 0.0));
        if let Err(e) = result {
            tracing::error!("Benchmark: {e}");
        }
        if step == 0 {
            self.copies = map.selection.nodes().to_vec();
        }
    }

    fn edit_report(&self) -> String {
        let mut names: Vec<_> = self.edits.iter().map(|e| e.0).collect();
        names.truncate(EDIT_STEPS);
        let mut out = String::new();
        for name in names {
            let of = |i: usize| summary(&self.edits.iter().filter(|e| e.0 == name && e.2 > 0.0).map(|e| if i == 0 { e.1 } else { e.2 }).collect::<Vec<_>>());
            out += &format!("\n  {name}: Befehl {}, Frame danach {}", of(0), of(1));
        }
        out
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
        out + &self.edit_report()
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

//! Verbindung zu Blender (Menü Datei → „In Blender öffnen“ / „Auswahl in Blender öffnen“).
//!
//! Exportiert die Szene bzw. die ausgewählten Teilbäume als Paket (`%LOCALAPPDATA%/betterGE/blender/<sitzung>`),
//! startet die neueste Blender-Installation mit dem eingebetteten Add-on und fragt jede Sekunde nach Rückpaketen.
//! Ein Rückpaket wird mit der Baseline verglichen und als Änderungsliste angezeigt; „Übernehmen“ macht daraus einen
//! Undo-Schritt.

use std::path::PathBuf;
use std::sync::mpsc;

use eframe::egui::{self, RichText};
use egui_phosphor::regular as icons;
use scene::{MapDocument, NodeId};

use crate::dialog::{bar, button, dialog, Kind};
use crate::panels::widgets::{group, FOOTER_BUTTON};
use crate::theme::Theme;

/// Anzahl alter Sitzungsordner, die beim Export erhalten bleiben.
const KEEP_SESSIONS: usize = 3;

#[derive(Default)]
pub struct BlenderLink {
    session: Option<bridge::Session>,
    plan: Option<bridge::Plan>,
    plan_error: Option<String>,
    /// Position des Fensters mit der Änderungsliste beim Ziehen.
    pos: Option<egui::Pos2>,
    last_poll: f64,
    launch: Option<mpsc::Receiver<Launch>>,
    /// Rückpaket, das gerade gelesen wird.
    reading: Option<mpsc::Receiver<(u64, Result<bridge::ReturnPackage, bridge::BridgeError>)>>,
}

/// Fortschritt eines Exports im Hintergrund.
enum Launch {
    Exported(Box<bridge::Session>),
    Started(Result<String, String>),
}

/// Basisordner der Sitzungen und des Add-ons.
pub fn base_dir() -> PathBuf {
    crate::config::local_dir("blender")
}

fn session_id() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("s{}-{:03}", t.as_secs(), t.subsec_millis())
}

/// Löscht alte Sitzungsordner (die neuesten `keep` bleiben).
fn cleanup(sessions: &std::path::Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(sessions) else { return };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with('s') && e.path().is_dir())
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, d) in dirs.into_iter().skip(keep) {
        let _ = std::fs::remove_dir_all(d);
    }
}

impl BlenderLink {
    /// Neue Map geöffnet: laufende Sitzung beenden (Rückpakete gehören zur alten Map).
    pub fn reset(&mut self) {
        if self.session.take().is_some() {
            tracing::info!("{}", t!("Blender session ended (another map opened)"));
        }
        self.plan = None;
        self.plan_error = None;
        self.launch = None;
        self.reading = None;
    }

    pub fn active(&self) -> bool {
        self.session.is_some() || self.launch.is_some()
    }

    /// Exportiert `roots` (leer = ganze Szene) und startet Blender im Hintergrund.
    pub fn open(&mut self, map: &MapDocument, roots: &[NodeId], blender_path: Option<PathBuf>, game_dir: PathBuf, ctx: &egui::Context) {
        let base = base_dir();
        let sessions = base.join("sessions");
        let id = session_id();
        let dir = sessions.join(&id);
        let t = std::time::Instant::now();
        let export = match bridge::collect(map, roots, &dir, &id) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("{}", t!("Export for Blender failed: {e}"));
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = (|| {
                cleanup(&sessions, KEEP_SESSIONS);
                let (session, man) = export.write().map_err(|e| t!("Export for Blender failed: {e}"))?;
                tracing::info!(
                    "{}", t!("Exported for Blender: {} nodes, {} meshes ({:.0} ms) → {}",
                    man.nodes.iter().filter(|n| !n.proxy).count(),
                    man.meshes.len(),
                    t.elapsed().as_secs_f64() * 1e3,
                    dir.display()
                ));
                let boot = bridge::addon::install(&base).map_err(|e| t!("Blender add-on not written: {e}"))?;
                // Empfänger weg: inzwischen ist eine andere Map offen
                if tx.send(Launch::Exported(Box::new(session))).is_err() {
                    return Err(String::new());
                }
                let inst = bridge::blender::installations(blender_path.as_deref(), Some(&game_dir))
                    .into_iter()
                    .next()
                    .ok_or_else(|| t!("No Blender installation found (Settings → Paths → Blender)").to_string())?;
                if crate::background::blocked(t!("Blender")) {
                    return Err(t!("Blender does not start in background mode").to_string());
                }
                bridge::blender::launch(&inst.exe, &boot, &dir).map_err(|e| e.to_string())?;
                Ok(t!("Blender {} started ({})", inst.version_string(), inst.exe.display()))
            })();
            let _ = tx.send(Launch::Started(r));
            ctx.request_repaint();
        });
        self.session = None;
        self.plan = None;
        self.reading = None;
        self.launch = Some(rx);
    }

    /// Jeden Frame: Startergebnis melden, Rückpakete abfragen (1 s).
    pub fn poll(&mut self, map: &MapDocument, now: f64, ctx: &egui::Context) {
        if let Some(rx) = &self.launch {
            match rx.try_recv() {
                Ok(Launch::Exported(session)) => self.session = Some(*session),
                Ok(Launch::Started(Ok(msg))) => {
                    tracing::info!(success = true, "{msg}");
                    self.launch = None;
                }
                Ok(Launch::Started(Err(e))) => {
                    tracing::error!("{e}");
                    self.launch = None;
                }
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
                Err(mpsc::TryRecvError::Disconnected) => self.launch = None,
            }
        }
        let Some(session) = &mut self.session else { return };
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        if self.plan.is_some() {
            return;
        }
        let Some(reading) = &self.reading else {
            if now - self.last_poll < 1.0 {
                return;
            }
            self.last_poll = now;
            if let Some((seq, dir)) = session.pending_return() {
                let (tx, rx) = mpsc::channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send((seq, bridge::read_return(&dir)));
                    ctx.request_repaint();
                });
                self.reading = Some(rx);
            }
            return;
        };
        let (seq, pkg) = match reading.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.reading = None;
                return;
            }
        };
        self.reading = None;
        match pkg.and_then(|pkg| bridge::plan(map, session, &pkg)) {
            Ok(plan) if plan.is_empty() => {
                session.last_seq = seq;
                tracing::info!(success = true, "{}", t!("Received from Blender (#{seq}): no changes"));
                for w in &plan.warnings {
                    tracing::warn!("{}", t!("Blender: {w}"));
                }
            }
            Ok(plan) => {
                tracing::info!("{}", t!("Received from Blender (#{seq}): {} changes", plan.len()));
                self.plan_error = None;
                self.plan = Some(plan);
            }
            Err(e) => {
                session.last_seq = seq;
                tracing::error!("{}", t!("Return package #{seq} from Blender is not readable: {e}"));
            }
        }
    }

    /// Dialog mit der Änderungsliste. Gibt `true` zurück, wenn übernommen wurde.
    pub fn dialog(&mut self, ctx: &egui::Context, map: &mut MapDocument, theme: &Theme) -> bool {
        let Some(plan) = &mut self.plan else { return false };
        let mut choice = None;
        let mut pos = self.pos.take();
        let (_, dismissed) = dialog(ctx, "blender-return", t!("Apply from Blender"), egui::vec2(560.0, 460.0), &mut pos, Kind::Floating, theme, |ui| {
            egui::Panel::bottom("blender-return-footer").frame(bar(theme)).show(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let size = egui::vec2(FOOTER_BUTTON, 0.0);
                    if ui.add(theme.primary_button(t!("Apply")).min_size(size)).clicked() {
                        choice = Some(true);
                    }
                    if button(ui, t!("Discard")) {
                        choice = Some(false);
                    }
                });
            });
            let status = !plan.warnings.is_empty() || self.plan_error.is_some();
            if status {
                egui::Panel::bottom("blender-return-status").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 8))).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(110.0).auto_shrink([false, true]).show(ui, |ui| {
                        for w in &plan.warnings {
                            ui.label(RichText::new(format!("{} {w}", icons::INFO)).small().color(theme.text_weak.c()));
                        }
                        if let Some(e) = &self.plan_error {
                            ui.colored_label(theme.error.c(), e);
                        }
                    });
                });
            }
            egui::CentralPanel::no_frame().frame(egui::Frame::new().inner_margin(12)).show(ui, |ui| {
                group(ui, theme, &t!("Return package #{}: {} changes", plan.seq, plan.len()), |ui| {
                    let row = ui.spacing().interact_size.y;
                    let count = plan.lines.len() + plan.deletions.len();
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row, count, |ui, rows| {
                        for i in rows {
                            let Some(l) = plan.lines.get(i) else {
                                let d = &mut plan.deletions[i - plan.lines.len()];
                                ui.checkbox(&mut d.enabled, &d.label);
                                continue;
                            };
                            ui.set_min_height(row);
                            if l.conflict {
                                ui.label(RichText::new(format!("{} {}", icons::WARNING, l.text)).color(theme.warn.c()))
                                    .on_hover_text(t!("Was also changed in Better GE since the export and will be overwritten"));
                            } else {
                                ui.label(format!("• {}", l.text));
                            }
                        }
                    });
                });
            });
        });
        self.pos = pos;
        let choice = choice.or(dismissed.then_some(false));
        let Some(apply) = choice else { return false };
        let plan = self.plan.take().unwrap();
        let Some(session) = &mut self.session else { return false };
        if !apply {
            session.last_seq = session.last_seq.max(plan.seq);
            tracing::info!("{}", t!("Return package #{} from Blender discarded", plan.seq));
            return false;
        }
        match bridge::apply(map, session, &plan) {
            Ok(a) => {
                tracing::info!(success = true, "{}", t!("Applied from Blender: {} changes (one undo step)", a.changes));
                for m in &a.merged {
                    tracing::info!("{m}");
                }
                true
            }
            Err(bridge::BridgeError::Stale) => {
                // Map wurde zwischendurch geändert: neu vergleichen
                tracing::warn!("{}", t!("Map was changed since the comparison – comparing the return package again"));
                self.last_poll = f64::MIN;
                false
            }
            Err(e) => {
                tracing::error!("{}", t!("Applying from Blender failed: {e}"));
                session.last_seq = session.last_seq.max(plan.seq);
                false
            }
        }
    }
}

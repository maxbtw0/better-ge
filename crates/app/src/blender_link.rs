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

/// Anzahl alter Sitzungsordner, die beim Export erhalten bleiben.
const KEEP_SESSIONS: usize = 3;

#[derive(Default)]
pub struct BlenderLink {
    session: Option<bridge::Session>,
    plan: Option<bridge::Plan>,
    plan_error: Option<String>,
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
    pub fn dialog(&mut self, ctx: &egui::Context, map: &mut MapDocument) -> bool {
        let Some(plan) = &mut self.plan else { return false };
        let mut choice = None;
        egui::Window::new(t!("{} Apply from Blender", icons::ARROWS_CLOCKWISE))
            .collapsible(false)
            .resizable(true)
            .default_width(560.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(t!("Return package #{}: {} changes", plan.seq, plan.len()));
                ui.add_space(4.0);
                let row = ui.spacing().interact_size.y;
                let count = plan.lines.len() + plan.deletions.len();
                egui::ScrollArea::vertical().max_height(360.0).show_rows(ui, row, count, |ui, rows| {
                    ui.set_min_width(ui.available_width());
                    for i in rows {
                        let Some(l) = plan.lines.get(i) else {
                            let d = &mut plan.deletions[i - plan.lines.len()];
                            ui.checkbox(&mut d.enabled, &d.label);
                            continue;
                        };
                        ui.set_min_height(row);
                        if l.conflict {
                            ui.label(RichText::new(format!("{} {}", icons::WARNING, l.text)).color(egui::Color32::from_rgb(230, 160, 60)))
                                .on_hover_text(t!("Was also changed in Better GE since the export and will be overwritten"));
                        } else {
                            ui.label(format!("• {}", l.text));
                        }
                    }
                });
                if !plan.warnings.is_empty() {
                    ui.separator();
                    for w in &plan.warnings {
                        ui.label(RichText::new(format!("{} {w}", icons::INFO)).small());
                    }
                }
                if let Some(e) = &self.plan_error {
                    ui.colored_label(egui::Color32::from_rgb(230, 90, 90), e);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(t!("{} Apply", icons::CHECK)).clicked() {
                        choice = Some(true);
                    }
                    if ui.button(t!("Discard")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        choice = Some(false);
                    }
                });
            });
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

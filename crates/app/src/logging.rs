//! Log-Integration: Alle `tracing`-Events (und über die `log`-Brücke auch `log`-Makros aus
//! Abhängigkeiten wie wgpu/eframe) landen in einem Ringpuffer, den die Konsole anzeigt,
//! zusätzlich auf stderr und in die Log-Datei der Sitzung (siehe [`crate::file_log`]). Das Log ist in jeder Sprache der
//! Oberfläche englisch, siehe [`i18n::english`].

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

use eframe::egui;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

pub const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Debug)]
pub struct LogEntry {
    /// Sekunden seit Programmstart.
    pub time: f32,
    pub level: Level,
    pub success: bool,
    pub target: String,
    pub message: String,
}

#[derive(Default)]
struct Inner {
    entries: VecDeque<LogEntry>,
    /// Anzahl aller je eingegangenen Einträge (für "neue Einträge?"-Erkennung).
    total: u64,
    /// Weckt den Repaint-Thread (siehe [`LogBuffer::set_repaint_context`]).
    waker: Option<mpsc::Sender<()>>,
}

/// Geteilter Log-Puffer (billig klonbar).
#[derive(Clone, Default)]
pub struct LogBuffer(Arc<Mutex<Inner>>);

impl LogBuffer {
    pub fn push(&self, entry: LogEntry) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if inner.entries.len() >= MAX_ENTRIES {
            inner.entries.pop_front();
        }
        inner.entries.push_back(entry);
        inner.total += 1;
        if let Some(w) = &inner.waker {
            let _ = w.send(());
        }
    }

    /// Neue Meldungen sollen auch im reaktiven Modus sichtbar werden. Der Repaint wird bewusst
    /// von einem eigenen Thread angefordert: Events können entstehen, während egui intern seinen
    /// Context-Lock hält (z. B. egui-Warnungen) – ein direkter `ctx.request_repaint()` im Layer
    /// würde dann verklemmen (Deadlock).
    pub fn set_repaint_context(&self, ctx: egui::Context) {
        let (tx, rx) = mpsc::channel::<()>();
        let spawned = std::thread::Builder::new().name("log-repaint".into()).spawn(move || {
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                ctx.request_repaint();
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        if spawned.is_ok() {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).waker = Some(tx);
        }
    }

    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).entries.clear();
    }

    #[cfg(test)]
    pub fn total(&self) -> u64 {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).total
    }

    /// Letzte `n` Einträge als Textzeilen, ohne zu blockieren (für den Absturzbericht: der Panic kann
    /// mitten in einem Log-Aufruf entstehen).
    pub fn try_tail(&self, n: usize) -> Option<Vec<String>> {
        let inner = match self.0.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        let skip = inner.entries.len().saturating_sub(n);
        Some(inner.entries.iter().skip(skip).map(|e| format!("{:9.2} {:5} {}: {}", e.time, e.level, e.target, e.message)).collect())
    }

    /// Zugriff auf die Einträge (Lock wird nur für die Dauer von `f` gehalten).
    pub fn with_entries<R>(&self, f: impl FnOnce(&VecDeque<LogEntry>) -> R) -> R {
        f(&self.0.lock().unwrap_or_else(|e| e.into_inner()).entries)
    }
}

/// `tracing`-Layer, der Events in einen [`LogBuffer`] schreibt.
pub struct ConsoleLayer {
    buffer: LogBuffer,
    start: Instant,
}

impl ConsoleLayer {
    pub fn new(buffer: LogBuffer) -> Self {
        Self { buffer, start: Instant::now() }
    }
}

#[derive(Default)]
struct MessageVisitor {
    message: String,
    fields: String,
    log_target: Option<String>,
    success: bool,
}

impl Visit for MessageVisitor {
    fn record_bool(&mut self, field: &Field, value: bool) {
        if field.name() == "success" {
            self.success = value;
        } else {
            self.record_debug(field, &value);
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else if field.name() == "log.target" {
            self.log_target = Some(value.to_string());
        } else if !field.name().starts_with("log.") {
            let _ = write!(self.fields, " {}={}", field.name(), value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else if !field.name().starts_with("log.") {
            let _ = write!(self.fields, " {}={:?}", field.name(), value);
        }
    }
}

impl<S: Subscriber> Layer<S> for ConsoleLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut v = MessageVisitor::default();
        event.record(&mut v);
        let meta = event.metadata();
        // Events aus der log-Brücke tragen das Ziel im Feld `log.target`; `meta.target()` ist dann "log".
        let target = v.log_target.take().unwrap_or_else(|| meta.target().to_string());
        let time = self.start.elapsed().as_secs_f32();
        let level = *meta.level();
        let success = level == Level::INFO && v.success;
        let full = i18n::english(&v.message).into_owned() + &v.fields;
        // Mehrzeilige Meldungen als einzelne Zeilen ablegen (Konsole nutzt feste Zeilenhöhe).
        for (i, line) in full.lines().enumerate() {
            let message = if i == 0 { line.to_string() } else { format!("    {}", line.trim_start()) };
            self.buffer.push(LogEntry { time, level, success, target: target.clone(), message });
        }
    }
}

/// Standard-Filter: eigene Crates ausführlich, laute Grafik-Crates nur Warnungen.
pub const DEFAULT_FILTER: &str = "info,wgpu_core=warn,wgpu_hal=warn,naga=warn,eframe=warn,egui_wgpu=warn,egui::context=error";

/// Felder für stderr und Log-Datei; die Meldung ist wie in der Konsole immer englisch.
fn english_fields() -> impl for<'w> tracing_subscriber::fmt::FormatFields<'w> + Send + Sync + 'static {
    use tracing_subscriber::field::MakeExt;
    tracing_subscriber::fmt::format::debug_fn(|w, field, value| match field.name() {
        "message" => write!(w, "{}", i18n::english(&format!("{value:?}"))),
        name if name.starts_with("log.") => Ok(()),
        name => write!(w, "{name}={value:?}"),
    })
    .delimited(" ")
}

/// Initialisiert das globale Logging (stderr + Konsole + Log-Datei). `RUST_LOG` überschreibt den Filter.
pub fn init(buffer: LogBuffer) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let file = crate::file_log::open().map(|w| {
        tracing_subscriber::fmt::layer().fmt_fields(english_fields()).with_ansi(false).with_timer(crate::file_log::LocalTime).with_target(true).with_writer(w)
    });
    let result = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().fmt_fields(english_fields()).with_writer(std::io::stderr).with_target(true))
        .with(file)
        .with(ConsoleLayer::new(buffer))
        .try_init();
    if let Err(e) = result {
        eprintln!("Logging could not be initialized: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_captures_events_with_fields() {
        let buf = LogBuffer::default();
        let subscriber = tracing_subscriber::registry().with(ConsoleLayer::new(buf.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(count = 3, "Hallo Konsole");
            tracing::warn!("Achtung");
            tracing::error!("Zeile 1
	Zeile 2");
        });
        buf.with_entries(|e| {
            assert_eq!(e.len(), 4);
            assert_eq!(e[3].message, "    Zeile 2");
            assert_eq!(e[0].level, Level::INFO);
            assert_eq!(e[0].message, "Hallo Konsole count=3");
            assert_eq!(e[1].level, Level::WARN);
        });
        assert_eq!(buf.total(), 4);
    }

    #[test]
    fn success_metadata_marks_completed_info_without_becoming_console_text() {
        let buf = LogBuffer::default();
        let subscriber = tracing_subscriber::registry().with(ConsoleLayer::new(buf.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("Speichere");
            tracing::info!(success = true, "Gespeichert");
            tracing::warn!(success = true, "Texture missing");
        });
        buf.with_entries(|entries| {
            assert!(!entries[0].success);
            assert!(entries[1].success);
            assert_eq!(entries[1].message, "Gespeichert");
            assert!(!entries[2].success);
            assert_eq!(entries[2].level, Level::WARN);
        });
    }

    #[test]
    fn ring_buffer_is_bounded() {
        let buf = LogBuffer::default();
        for i in 0..MAX_ENTRIES + 10 {
            buf.push(LogEntry { time: 0.0, level: Level::INFO, success: false, target: "t".into(), message: i.to_string() });
        }
        buf.with_entries(|e| {
            assert_eq!(e.len(), MAX_ENTRIES);
            assert_eq!(e.front().unwrap().message, "10");
        });
    }
}

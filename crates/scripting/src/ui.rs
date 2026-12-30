//! Fenster für Python-Skripte (wie `UIWindow`/`UIButton`/… im GIANTS Editor).
//!
//! Ein Skript baut Fenster aus Widgets auf und hinterlegt Callbacks; das Skript selbst endet danach, das Fenster
//! bleibt offen. Die App zeichnet die Fenster jeden Frame ([`with_windows`]) und meldet Klicks und Änderungen
//! als [`UiEvent`] zurück ([`dispatch`]); jeder Callback-Aufruf ist ein eigener Undo-Schritt (Bezeichnung = Fenstertitel)
//! und wird bei einer Exception zurückgerollt. Ausnahme Ziehen: [`UiEvent::Dragging`] ruft den Callback mit jedem
//! Zwischenwert auf (Live-Vorschau), das ganze Ziehen bis zum abschließenden `Changed`/[`UiEvent::DragEnd`] ist ein
//! Undo-Schritt.
//!
//! Python-Seite: `ge.Window`, siehe `ui.py`.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::{Context, RunError, RunOutput};

/// Ein Skriptfenster. `widgets[0]` ist die Wurzel (vertikale Spalte).
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptWindow {
    pub id: u64,
    pub title: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub widgets: Vec<Widget>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    pub kind: WidgetKind,
    pub children: Vec<usize>,
    pub enabled: bool,
    /// Mindestbreite/-höhe in Punkten.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub tooltip: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WidgetKind {
    /// Untereinander.
    Column,
    /// Nebeneinander.
    Row,
    /// Umrandete Spalte mit Überschrift.
    Group { title: String },
    /// Fußleiste des Fensters (nur direkt im Fenster): Buttons rechts, alles andere links.
    Footer,
    Label { text: String },
    /// `primary` = Hauptaktion in der Akzentfarbe.
    Button { text: String, primary: bool },
    /// Mehrzeilig, scrollbar; `read_only` = auswählbar/kopierbar, aber nicht editierbar.
    TextArea { value: String, read_only: bool },
    TextField { text: String, value: String },
    Checkbox { text: String, value: bool },
    /// `live = false`: Änderung erst nach dem Ziehen bzw. beim Verlassen des Felds melden (nicht jeden Frame).
    Number { text: String, value: f64, min: Option<f64>, max: Option<f64>, decimals: usize, live: bool },
    Choice { text: String, options: Vec<String>, selected: usize },
    Separator,
}

impl WidgetKind {
    fn is_container(&self) -> bool {
        matches!(self, WidgetKind::Column | WidgetKind::Row | WidgetKind::Group { .. } | WidgetKind::Footer)
    }
}

/// Rückmeldung der Oberfläche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Clicked { window: u64, widget: usize },
    /// Wert eines Eingabe-Widgets wurde geändert (der neue Wert steht schon im Widget). Schließt ein laufendes
    /// Ziehen ab.
    Changed { window: u64, widget: usize },
    /// Zwischenwert beim Ziehen eines Zahlenfelds: Callback läuft sofort, der Undo-Schritt bleibt offen.
    Dragging { window: u64, widget: usize },
    /// Ziehen ohne abschließende Änderung beendet (schließt den offenen Undo-Schritt).
    DragEnd,
    /// Der Nutzer hat das Fenster geschlossen.
    Closed { window: u64 },
}

#[derive(Default)]
struct State {
    windows: Vec<ScriptWindow>,
    callbacks: HashMap<(u64, usize), Py<PyAny>>,
    on_close: HashMap<u64, Py<PyAny>>,
    next_id: u64,
    /// Vom MCP angelegte Fenster: Ihre Callbacks behalten dessen engere Rechte.
    remote: HashSet<u64>,
    clipboard: Option<String>,
    /// Fenster, dessen Ziehen gerade einen Undo-Schritt offen hält, und die Map (Adresse) dieses Schritts.
    drag: Option<(u64, usize)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// Zugriff auf alle offenen Skriptfenster (zum Zeichnen; Werte dürfen direkt geändert werden).
pub fn with_windows<R>(f: impl FnOnce(&mut [ScriptWindow]) -> R) -> R {
    state(|s| f(&mut s.windows))
}

pub fn has_windows() -> bool {
    state(|s| !s.windows.is_empty())
}

/// Fenster mit laufendem Ziehen (offener Undo-Schritt), siehe [`UiEvent::Dragging`].
pub fn drag_window() -> Option<u64> {
    state(|s| s.drag.map(|(w, _)| w))
}

/// Text, den ein Skript per `ge.setClipboard` in die Zwischenablage legen möchte.
pub fn take_clipboard() -> Option<String> {
    state(|s| s.clipboard.take())
}

/// Schließt alle Skriptfenster ohne `onClose`-Callbacks (z. B. beim Neuladen der Skriptumgebung).
pub fn close_all() {
    let dropped = state(|s| {
        s.windows.clear();
        let cbs: Vec<_> = s.callbacks.drain().map(|(_, c)| c).chain(s.on_close.drain().map(|(_, c)| c)).collect();
        cbs
    });
    if !dropped.is_empty() {
        Python::attach(|_| drop(dropped));
    }
}

/// Ergebnis eines Callback-Aufrufs.
pub struct Dispatched {
    /// Titel des Fensters (Undo-Bezeichnung, Log-Präfix).
    pub title: String,
    pub result: Result<RunOutput, RunError>,
}

/// Verarbeitet ein Ereignis der Oberfläche. `None`, wenn kein Callback hinterlegt ist.
/// Ohne `ctx` (keine Map offen) schlagen API-Aufrufe mit Map-Zugriff fehl, alles andere funktioniert.
pub fn dispatch(event: UiEvent, ctx: Option<Context<'_>>) -> Option<Dispatched> {
    let remote = match event {
        UiEvent::Clicked { window, .. } | UiEvent::Changed { window, .. } | UiEvent::Dragging { window, .. } | UiEvent::Closed { window } => state(|s| s.remote.contains(&window)),
        UiEvent::DragEnd => false,
    };
    if remote { crate::sandbox::remote(|| dispatch_event(event, ctx)) } else { dispatch_event(event, ctx) }
}

fn dispatch_event(event: UiEvent, ctx: Option<Context<'_>>) -> Option<Dispatched> {
    let Some(ctx) = ctx else {
        let _scope = crate::sandbox::enter(None);
        return call_callback(event).map(|(title, call)| Dispatched { title, result: call() });
    };
    let map_ptr: *mut scene::MapDocument = ctx.map;
    // SAFETY: `ctx` leiht die Map exklusiv; der Zeiger wird nur benutzt, wenn `ctx` gerade nicht in Gebrauch ist.
    let map = || unsafe { &mut *map_ptr };
    let key = map_ptr as usize;
    // Ein Ziehen gehört zu genau einer Map (andere Maps, z. B. parallele Tests, bleiben unberührt).
    let drag = state(|s| s.drag.filter(|&(_, m)| m == key).map(|(w, _)| w));
    let continues = matches!(event, UiEvent::Dragging { window, .. } if Some(window) == drag);
    let ends = matches!(event, UiEvent::Changed { window, .. } if Some(window) == drag);
    // Jedes andere Ereignis schließt ein laufendes Ziehen vorher ab.
    if drag.is_some() && !continues && !ends {
        state(|s| s.drag = None);
        if map().in_transaction() {
            map().commit_transaction();
        }
    }
    if event == UiEvent::DragEnd {
        return None;
    }
    let (title, call) = call_callback(event)?;
    if !continues && !ends && map().in_transaction() {
        return Some(Dispatched {
            title,
            result: Err(RunError { message: t!("Please finish the current edit first.").into(), lines: vec![] }),
        });
    }
    if let UiEvent::Dragging { window, .. } = event {
        if !continues {
            map().begin_transaction(&title);
            state(|s| s.drag = Some((window, key)));
        }
    }
    // Innerhalb eines Ziehens ist `transaction` verschachtelt und lässt den Schritt offen.
    let result = crate::transaction(ctx, &title, call);
    if state(|s| s.drag.is_some_and(|(_, m)| m == key)) {
        let failed = result.is_err();
        if failed || ends {
            state(|s| s.drag = None);
            if failed {
                map().cancel_transaction();
            } else {
                map().commit_transaction();
            }
        }
    }
    Some(Dispatched { title, result })
}

/// Sucht den Callback (bei `Closed` wird das Fenster entfernt) und liefert Titel und Aufruf.
type Call = Box<dyn FnOnce() -> Result<RunOutput, RunError>>;

fn call_callback(event: UiEvent) -> Option<(String, Call)> {
    let mut released = Vec::new();
    let (title, callback) = Python::attach(|py| {
        state(|s| {
            let (window, key) = match event {
                UiEvent::Clicked { window, widget } | UiEvent::Changed { window, widget } | UiEvent::Dragging { window, widget } => {
                    (window, Some(widget))
                }
                UiEvent::Closed { window } => (window, None),
                UiEvent::DragEnd => return None,
            };
            let title = s.windows.iter().find(|w| w.id == window)?.title.clone();
            let cb = match key {
                Some(widget) => s.callbacks.get(&(window, widget)).map(|c| c.clone_ref(py)),
                None => {
                    let on_close = s.on_close.get(&window).map(|c| c.clone_ref(py));
                    released = remove_window(s, window);
                    on_close
                }
            };
            Some((title, cb?))
        })
    })
    .unzip();
    Python::attach(|_| drop(released));
    let (title, callback) = (title?, callback?);
    let call = move || {
        let result = crate::exec(|py, _| {
            callback.bind(py).call0()?;
            Ok(())
        });
        Python::attach(|_| drop(callback));
        result
    };
    Some((title, Box::new(call)))
}

/// Entfernt ein Fenster; die Callbacks werden zurückgegeben, damit sie erst nach dem Lock freigegeben werden
/// (ein `__del__` könnte sonst wieder auf den Zustand zugreifen).
#[must_use]
fn remove_window(s: &mut State, window: u64) -> Vec<Py<PyAny>> {
    s.windows.retain(|w| w.id != window);
    s.remote.remove(&window);
    let keys: Vec<_> = s.callbacks.keys().filter(|(w, _)| *w == window).copied().collect();
    let mut out: Vec<_> = keys.into_iter().filter_map(|k| s.callbacks.remove(&k)).collect();
    out.extend(s.on_close.remove(&window));
    out
}

fn with_widget<R>(window: u64, widget: usize, f: impl FnOnce(&mut Widget) -> PyResult<R>) -> PyResult<R> {
    state(|s| {
        let w = s
            .windows
            .iter_mut()
            .find(|w| w.id == window)
            .ok_or_else(|| PyValueError::new_err("Window is closed"))?;
        let widget = w.widgets.get_mut(widget).ok_or_else(|| PyValueError::new_err(format!("no widget {widget}")))?;
        f(widget)
    })
}

// ------------------------------------------------------------------ Python-Funktionen (privat, `ui.py` umhüllt sie)

#[pyfunction(name = "_uiWindow")]
#[pyo3(signature = (title, width=None, height=None))]
fn ui_window(title: String, width: Option<f32>, height: Option<f32>) -> PyResult<u64> {
    crate::sandbox::desktop_only("Script windows")?;
    let remote = crate::sandbox::is_remote();
    let (id, dropped) = state(|s| {
        // Wie im GE ersetzt ein erneuter Skriptlauf das alte Fenster.
        let old: Vec<u64> = s.windows.iter().filter(|w| w.title == title).map(|w| w.id).collect();
        let mut dropped = Vec::new();
        for id in old {
            dropped.extend(remove_window(s, id));
        }
        s.next_id += 1;
        let id = s.next_id;
        if remote {
            s.remote.insert(id);
        }
        let root = Widget { kind: WidgetKind::Column, children: vec![], enabled: true, width: None, height: None, tooltip: String::new() };
        s.windows.push(ScriptWindow { id, title, width, height, widgets: vec![root] });
        (id, dropped)
    });
    drop(dropped);
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
#[pyfunction(name = "_uiAdd")]
#[pyo3(signature = (window, parent, kind, text="", value=None, options=None, min=None, max=None, decimals=2, read_only=false, width=None, height=None, tooltip="", primary=false, live=true))]
fn ui_add(
    window: u64,
    parent: usize,
    kind: &str,
    text: &str,
    value: Option<Bound<'_, PyAny>>,
    options: Option<Vec<String>>,
    min: Option<f64>,
    max: Option<f64>,
    decimals: usize,
    read_only: bool,
    width: Option<f32>,
    height: Option<f32>,
    tooltip: &str,
    primary: bool,
    live: bool,
) -> PyResult<usize> {
    let text = text.to_string();
    let str_value = || -> PyResult<String> { Ok(value.as_ref().map(|v| v.str()?.extract()).transpose()?.unwrap_or_default()) };
    let kind = match kind {
        "column" => WidgetKind::Column,
        "row" => WidgetKind::Row,
        "group" => WidgetKind::Group { title: text },
        "label" => WidgetKind::Label { text },
        "button" => WidgetKind::Button { text, primary },
        "footer" if parent != 0 => return Err(PyValueError::new_err("footer() exists only directly in the window")),
        "footer" => WidgetKind::Footer,
        "separator" => WidgetKind::Separator,
        "textArea" => WidgetKind::TextArea { value: str_value()?, read_only },
        "textField" => WidgetKind::TextField { text, value: str_value()? },
        "checkbox" => WidgetKind::Checkbox { text, value: value.map(|v| v.is_truthy()).transpose()?.unwrap_or(false) },
        "number" => WidgetKind::Number {
            text,
            value: value.map(|v| v.extract()).transpose()?.unwrap_or(0.0),
            min,
            max,
            decimals,
            live,
        },
        "choice" => {
            let options = options.unwrap_or_default();
            let selected: usize = value.map(|v| v.extract()).transpose()?.unwrap_or(0);
            WidgetKind::Choice { selected: selected.min(options.len().saturating_sub(1)), text, options }
        }
        other => return Err(PyValueError::new_err(format!("unknown widget type {other:?}"))),
    };
    state(|s| {
        let w = s
            .windows
            .iter_mut()
            .find(|w| w.id == window)
            .ok_or_else(|| PyValueError::new_err("Window is closed"))?;
        if !w.widgets.get(parent).is_some_and(|p| p.kind.is_container()) {
            return Err(PyValueError::new_err(format!("{parent} is not a container")));
        }
        let id = w.widgets.len();
        w.widgets.push(Widget { kind, children: vec![], enabled: true, width, height, tooltip: tooltip.to_string() });
        w.widgets[parent].children.push(id);
        Ok(id)
    })
}

#[pyfunction(name = "_uiSetCallback")]
#[pyo3(signature = (window, widget, callback))]
fn ui_set_callback(window: u64, widget: Option<usize>, callback: Option<Py<PyAny>>) -> PyResult<()> {
    let old = state(|s| {
        if !s.windows.iter().any(|w| w.id == window) {
            return Err(PyValueError::new_err("Window is closed"));
        }
        Ok(match (widget, callback) {
            (Some(n), Some(c)) => s.callbacks.insert((window, n), c),
            (Some(n), None) => s.callbacks.remove(&(window, n)),
            (None, Some(c)) => s.on_close.insert(window, c),
            (None, None) => s.on_close.remove(&window),
        })
    })?;
    drop(old);
    Ok(())
}

/// Wert eines Widgets: Text bei Label/Button/Textfeldern, bool, float, Index der Auswahl.
#[pyfunction(name = "_uiGet")]
fn ui_get(py: Python<'_>, window: u64, widget: usize) -> PyResult<Py<PyAny>> {
    with_widget(window, widget, |w| {
        Ok(match &w.kind {
            WidgetKind::Label { text } | WidgetKind::Button { text, .. } | WidgetKind::Group { title: text } => {
                text.into_pyobject(py)?.into_any().unbind()
            }
            WidgetKind::TextArea { value, .. } | WidgetKind::TextField { value, .. } => value.into_pyobject(py)?.into_any().unbind(),
            WidgetKind::Checkbox { value, .. } => value.into_pyobject(py)?.to_owned().into_any().unbind(),
            WidgetKind::Number { value, .. } => value.into_pyobject(py)?.into_any().unbind(),
            WidgetKind::Choice { selected, .. } => selected.into_pyobject(py)?.into_any().unbind(),
            WidgetKind::Column | WidgetKind::Row | WidgetKind::Footer | WidgetKind::Separator => py.None(),
        })
    })
}

#[pyfunction(name = "_uiSet")]
fn ui_set(window: u64, widget: usize, prop: &str, value: Bound<'_, PyAny>) -> PyResult<()> {
    let s = || -> PyResult<String> { value.str()?.extract() };
    match prop {
        "enabled" => {
            let v = value.is_truthy()?;
            with_widget(window, widget, |w| {
                w.enabled = v;
                Ok(())
            })
        }
        "tooltip" => {
            let v = s()?;
            with_widget(window, widget, |w| {
                w.tooltip = v;
                Ok(())
            })
        }
        "options" => {
            let v: Vec<String> = value.extract()?;
            with_widget(window, widget, |w| match &mut w.kind {
                WidgetKind::Choice { options, selected, .. } => {
                    *selected = (*selected).min(v.len().saturating_sub(1));
                    *options = v;
                    Ok(())
                }
                _ => Err(PyValueError::new_err("only choice lists have options")),
            })
        }
        "value" => {
            enum V {
                S(String),
                B(bool),
                F(f64),
                I(usize),
            }
            // Erst den Typ des Widgets bestimmen, dann außerhalb des Locks konvertieren.
            let kind = with_widget(window, widget, |w| {
                Ok(match &w.kind {
                    WidgetKind::Checkbox { .. } => 1,
                    WidgetKind::Number { .. } => 2,
                    WidgetKind::Choice { .. } => 3,
                    _ => 0,
                })
            })?;
            let v = match kind {
                1 => V::B(value.is_truthy()?),
                2 => V::F(value.extract()?),
                3 => V::I(value.extract()?),
                _ => V::S(s()?),
            };
            with_widget(window, widget, |w| {
                match (&mut w.kind, v) {
                    (
                        WidgetKind::Label { text } | WidgetKind::Button { text, .. } | WidgetKind::Group { title: text },
                        V::S(v),
                    ) => *text = v,
                    (WidgetKind::TextArea { value, .. } | WidgetKind::TextField { value, .. }, V::S(v)) => *value = v,
                    (WidgetKind::Checkbox { value, .. }, V::B(v)) => *value = v,
                    (WidgetKind::Number { value, min, max, .. }, V::F(v)) => {
                        *value = v.max(min.unwrap_or(f64::NEG_INFINITY)).min(max.unwrap_or(f64::INFINITY))
                    }
                    (WidgetKind::Choice { selected, options, .. }, V::I(v)) => *selected = v.min(options.len().saturating_sub(1)),
                    _ => return Err(PyValueError::new_err("this widget has no value")),
                }
                Ok(())
            })
        }
        other => Err(PyValueError::new_err(format!("unknown property {other:?}"))),
    }
}

#[pyfunction(name = "_uiClose")]
fn ui_close(window: u64) {
    let dropped = state(|s| remove_window(s, window));
    drop(dropped);
}

#[pyfunction(name = "_uiIsOpen")]
fn ui_is_open(window: u64) -> bool {
    state(|s| s.windows.iter().any(|w| w.id == window))
}

/// Legt Text in die Zwischenablage (wird von der App im nächsten Frame übernommen).
#[pyfunction(name = "setClipboard")]
fn set_clipboard(text: String) -> PyResult<()> {
    crate::sandbox::desktop_only("Clipboard")?;
    state(|s| s.clipboard = Some(text));
    Ok(())
}

const UI_PY: &str = include_str!("ui.py");

pub(crate) fn register(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(ui_window, m)?)?;
    m.add_function(wrap_pyfunction!(ui_add, m)?)?;
    m.add_function(wrap_pyfunction!(ui_set_callback, m)?)?;
    m.add_function(wrap_pyfunction!(ui_get, m)?)?;
    m.add_function(wrap_pyfunction!(ui_set, m)?)?;
    m.add_function(wrap_pyfunction!(ui_close, m)?)?;
    m.add_function(wrap_pyfunction!(ui_is_open, m)?)?;
    m.add_function(wrap_pyfunction!(set_clipboard, m)?)?;
    py.import("builtins")?.getattr("exec")?.call1((UI_PY, m.dict()))?;
    Ok(())
}

//! `--ui-script datei`: Eingaben nach dem Laden abspielen und Bilder speichern (Prüfung der Oberfläche ohne
//! Eingriff in Maus und Tastatur). Eine Anweisung pro Zeile, Koordinaten in Bildschirm-Punkten:
//!
//! ```text
//! click 330 15 | rclick 330 15 | dclick 330 15 | move 10 10 | drag 10 10 200 10 | scroll 400 300 -120
//! press 10 10 (Taste halten, danach `move`) | release 200 10
//! type fendt grün | key Escape | key ctrl+Z | wait 30 | shot bild.png | quit
//! view QuadOverdraw (Debug-Ansicht, Name wie in render::DebugView)
//! camera 10 5 -20 90 -15 (x y z, Blickrichtung und Neigung in Grad wie bei --camera)
//! convert C:/mod/modDesc.xml (Konverter mit diesem FS22-Mod öffnen)
//! mod C:/mod/modDesc.xml (wie Datei → Mod öffnen…)
//! import C:/modell.glb (wie Datei → Importieren…)
//! py ge.setEnvironment(enabled=True, hour=6) (eine Zeile Python, Fehler stehen im Log)
//! ```

use std::collections::VecDeque;
use std::path::PathBuf;

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};

#[derive(Clone, Debug)]
enum Frame {
    Events(Vec<Event>),
    Shot(PathBuf),
    View(render::DebugView),
    Python(String),
    Convert(PathBuf),
    OpenMod(PathBuf),
    Import(PathBuf),
    Camera([f32; 5]),
    Quit,
}

#[derive(Debug, Default)]
pub struct UiScript {
    frames: VecDeque<Frame>,
    /// Bild angefordert, noch nicht angekommen.
    pub waiting: Option<PathBuf>,
    modifiers: Modifiers,
}

pub enum Request {
    None,
    Screenshot,
    View(render::DebugView),
    Python(String),
    Convert(PathBuf),
    OpenMod(PathBuf),
    Import(PathBuf),
    Camera([f32; 5]),
    Quit,
}

impl UiScript {
    pub fn load(path: &std::path::Path) -> Result<UiScript, String> {
        std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| Self::parse(&t)).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str) -> Result<UiScript, String> {
        let mut s = UiScript::default();
        for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#')) {
            s.line(line.trim()).ok_or_else(|| t!("Line {}: {line}", n + 1))?;
        }
        Ok(s)
    }

    fn push(&mut self, events: Vec<Event>) {
        self.frames.push_back(Frame::Events(events));
    }

    fn idle(&mut self, n: usize) {
        (0..n).for_each(|_| self.push(Vec::new()));
    }

    fn click(&mut self, p: Pos2, button: PointerButton, times: usize) {
        let event = |pressed| Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE };
        self.push(vec![Event::PointerMoved(p)]);
        self.idle(2);
        for _ in 0..times {
            self.push(vec![event(true)]);
            self.push(vec![event(false)]);
        }
        self.idle(8);
    }

    fn line(&mut self, line: &str) -> Option<()> {
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        let nums: Vec<f32> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let pos = |i: usize| Some(egui::pos2(*nums.get(i)?, *nums.get(i + 1)?));
        match cmd {
            "click" => self.click(pos(0)?, PointerButton::Primary, 1),
            "rclick" => self.click(pos(0)?, PointerButton::Secondary, 1),
            "dclick" => self.click(pos(0)?, PointerButton::Primary, 2),
            "move" => {
                self.push(vec![Event::PointerMoved(pos(0)?)]);
                self.idle(2);
            }
            "drag" => {
                let (a, b) = (pos(0)?, pos(2)?);
                let event = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                self.push(vec![Event::PointerMoved(a)]);
                self.push(vec![event(a, true)]);
                (1..=10).for_each(|i| self.push(vec![Event::PointerMoved(a.lerp(b, i as f32 / 10.0))]));
                self.push(vec![event(b, false)]);
                self.idle(6);
            }
            "press" | "release" => {
                let pos = pos(0)?;
                self.push(vec![Event::PointerMoved(pos)]);
                self.push(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed: cmd == "press", modifiers: Modifiers::NONE }]);
                self.idle(4);
            }
            "scroll" => {
                let delta = egui::vec2(0.0, *nums.get(2)?);
                self.push(vec![Event::PointerMoved(pos(0)?)]);
                self.push(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE }]);
                self.idle(20);
            }
            "type" => {
                self.push(vec![Event::Text(rest.to_string())]);
                self.idle(4);
            }
            "key" => {
                let (ctrl, name) = rest.strip_prefix("ctrl+").map_or((false, rest), |n| (true, n));
                let key = Key::from_name(name)?;
                let modifiers = if ctrl { Modifiers::CTRL | Modifiers::COMMAND } else { Modifiers::NONE };
                let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
                self.push(vec![event(true)]);
                self.push(vec![event(false)]);
                self.idle(4);
            }
            "wait" => self.idle(*nums.first()? as usize),
            "shot" if !rest.is_empty() => self.frames.push_back(Frame::Shot(rest.into())),
            "view" => {
                let view = render::DebugView::ALL.into_iter().find(|v| format!("{v:?}") == rest)?;
                self.frames.push_back(Frame::View(view));
                self.idle(4);
            }
            "py" if !rest.is_empty() => {
                self.frames.push_back(Frame::Python(rest.into()));
                self.idle(4);
            }
            "convert" if !rest.is_empty() => {
                self.frames.push_back(Frame::Convert(rest.into()));
                self.idle(4);
            }
            "mod" if !rest.is_empty() => {
                self.frames.push_back(Frame::OpenMod(rest.into()));
                self.idle(4);
            }
            "import" if !rest.is_empty() => {
                self.frames.push_back(Frame::Import(rest.into()));
                self.idle(4);
            }
            "camera" => {
                self.frames.push_back(Frame::Camera(nums.try_into().ok()?));
                self.idle(4);
            }
            "quit" => self.frames.push_back(Frame::Quit),
            _ => return None,
        }
        Some(())
    }

    /// Ersetzt die echten Eingaben dieses Frames durch die nächsten des Skripts.
    pub fn feed(&mut self, raw: &mut egui::RawInput) {
        raw.events.retain(|e| matches!(e, Event::Screenshot { .. }));
        raw.focused = true;
        if self.waiting.is_some() {
            return;
        }
        if let Some(Frame::Events(_)) = self.frames.front() {
            let Some(Frame::Events(events)) = self.frames.pop_front() else { return };
            if let Some(Event::Key { pressed, modifiers, .. }) = events.first() {
                self.modifiers = if *pressed { *modifiers } else { Modifiers::NONE };
            }
            raw.events.extend(events);
        }
        raw.modifiers = self.modifiers;
    }

    /// Nächste Anweisung an das Fenster (nach dem Zeichnen).
    pub fn next(&mut self) -> Request {
        if self.waiting.is_some() {
            return Request::None;
        }
        match self.frames.front() {
            Some(Frame::Shot(p)) => {
                self.waiting = Some(p.clone());
                self.frames.pop_front();
                Request::Screenshot
            }
            Some(&Frame::View(view)) => {
                self.frames.pop_front();
                Request::View(view)
            }
            Some(&Frame::Camera(c)) => {
                self.frames.pop_front();
                Request::Camera(c)
            }
            Some(Frame::Python(code)) => {
                let code = code.clone();
                self.frames.pop_front();
                Request::Python(code)
            }
            Some(Frame::Convert(path)) => {
                let path = path.clone();
                self.frames.pop_front();
                Request::Convert(path)
            }
            Some(Frame::OpenMod(path)) => {
                let path = path.clone();
                self.frames.pop_front();
                Request::OpenMod(path)
            }
            Some(Frame::Import(path)) => {
                let path = path.clone();
                self.frames.pop_front();
                Request::Import(path)
            }
            Some(Frame::Quit) | None => Request::Quit,
            Some(Frame::Events(_)) => Request::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_feeds_one_step_per_frame() {
        let mut s = UiScript::parse("# Test\nclick 10 20\nkey ctrl+Z\nshot a.png").unwrap();
        let mut seen = Vec::new();
        while matches!(s.next(), Request::None) {
            let mut raw = egui::RawInput { events: vec![Event::PointerGone], ..Default::default() };
            s.feed(&mut raw);
            seen.extend(raw.events);
        }
        assert!(!seen.contains(&Event::PointerGone), "echte Maus stört nicht");
        assert_eq!(seen.iter().filter(|e| matches!(e, Event::PointerButton { .. })).count(), 2);
        assert!(seen.iter().any(|e| matches!(e, Event::Key { key: Key::Z, pressed: true, modifiers, .. } if modifiers.command)));
        assert_eq!(s.waiting, Some("a.png".into()));
        assert!(UiScript::parse("click 10").is_err() && UiScript::parse("tanze").is_err());
        let mut s = UiScript::parse("view QuadOverdraw").unwrap();
        assert!(matches!(s.next(), Request::View(render::DebugView::QuadOverdraw)));
        assert!(UiScript::parse("view Quatsch").is_err());
        let mut s = UiScript::parse("py ge.setEnvironment(hour=6)").unwrap();
        assert!(matches!(s.next(), Request::Python(c) if c == "ge.setEnvironment(hour=6)"));
    }
}

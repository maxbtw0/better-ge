//! Editor-Aktionen, Standardbelegung und in der Konfiguration gespeicherte Abweichungen.

use std::collections::BTreeMap;

use egui::{Event, InputState, Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};

use crate::gizmo::GizmoMode;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum Command {
    New,
    Open,
    Save,
    SaveAs,
    Undo,
    Redo,
    RedoAlternate,
    Duplicate,
    Copy,
    Paste,
    Delete,
    Rename,
    Focus,
    Hide,
    ViewFront,
    ViewBack,
    ViewRight,
    ViewLeft,
    ViewTop,
    ViewBottom,
    ViewProjection,
    ViewReverse,
    ViewOrbitLeft,
    ViewOrbitRight,
    ViewOrbitUp,
    ViewOrbitDown,
    ViewCamera,
    StartMove,
    StartRotate,
    StartScale,
    AxisX,
    AxisY,
    AxisZ,
    ApplyTransform,
    PlaceAtClick,
    FlyForward,
    FlyBackward,
    FlyLeft,
    FlyRight,
    FlyDown,
    FlyUp,
    Faster,
    Slower,
    GizmoAll,
    GizmoMove,
    GizmoRotate,
    GizmoScale,
    GizmoCancel,
    FieldFinish,
    FieldRemovePoint,
    FieldCancel,
    BrushPick,
}

use Command::*;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Scope {
    Editor,
    Fly,
    View,
    Drag,
    Modal,
    Field,
}

pub const VIEWS: &[Command] = &[
    ViewFront,
    ViewBack,
    ViewRight,
    ViewLeft,
    ViewTop,
    ViewBottom,
    ViewProjection,
    ViewReverse,
    ViewOrbitLeft,
    ViewOrbitRight,
    ViewOrbitUp,
    ViewOrbitDown,
    ViewCamera,
];

pub const GROUPS: &[(&str, &[Command], &[Gesture])] = &[
    ("Datei", &[New, Open, Save, SaveAs], &[]),
    (
        "Bearbeiten",
        &[
            Undo,
            Redo,
            RedoAlternate,
            Duplicate,
            Copy,
            Paste,
            Delete,
            Rename,
        ],
        &[],
    ),
    (
        "Auswahl und Scenegraph",
        &[Focus, Hide],
        &[
            Gesture::ToggleSelection,
            Gesture::RangeSelection,
            Gesture::ToggleSubtree,
        ],
    ),
    ("Ansichten (Nummernblock oder Zahlenreihe)", VIEWS, &[]),
    (
        "Blender-Transformationen",
        &[
            StartMove,
            StartRotate,
            StartScale,
            AxisX,
            AxisY,
            AxisZ,
            ApplyTransform,
        ],
        &[],
    ),
    ("Kamera", &[Faster, Slower], &[Gesture::Pan]),
    (
        "Freiflug (rechte Maustaste halten)",
        &[FlyForward, FlyBackward, FlyLeft, FlyRight, FlyDown, FlyUp],
        &[Gesture::Boost],
    ),
    (
        "Transformieren",
        &[
            GizmoAll,
            GizmoMove,
            GizmoRotate,
            GizmoScale,
            GizmoCancel,
            PlaceAtClick,
        ],
        &[Gesture::InvertSnap],
    ),
    (
        "Feld zeichnen",
        &[FieldFinish, FieldRemovePoint, FieldCancel],
        &[],
    ),
    ("Terrain-Pinsel", &[BrushPick], &[]),
];

impl Command {
    fn definition(self) -> (&'static str, Modifiers, Key, Scope) {
        use Key::*;
        use Scope::*;
        const CTRL: Modifiers = Modifiers::COMMAND;
        const CTRL_SHIFT: Modifiers = CTRL.plus(Modifiers::SHIFT);
        const NONE: Modifiers = Modifiers::NONE;
        match self {
            New => ("Neue I3D", CTRL, N, Editor),
            Open => ("Öffnen", CTRL, O, Editor),
            Save => ("Speichern", CTRL, S, Editor),
            SaveAs => ("Speichern unter", CTRL_SHIFT, S, Editor),
            Undo => ("Rückgängig", CTRL, Z, Editor),
            Redo => ("Wiederholen", CTRL, Y, Editor),
            RedoAlternate => ("Wiederholen (alternativ)", CTRL_SHIFT, Z, Editor),
            Duplicate => ("Auswahl duplizieren", CTRL, D, Editor),
            Command::Copy => ("Auswahl kopieren", CTRL, C, Editor),
            Command::Paste => ("Objekte einfügen", CTRL, V, Editor),
            Command::Delete => ("Auswahl löschen", NONE, Key::Delete, Editor),
            Rename => ("Auswahl umbenennen", NONE, F2, Editor),
            Hide => ("Auswahl ausblenden", NONE, H, Editor),
            ViewFront => ("Vorne", NONE, Num1, View),
            ViewBack => ("Hinten", CTRL, Num1, View),
            ViewRight => ("Rechts", NONE, Num3, View),
            ViewLeft => ("Links", CTRL, Num3, View),
            ViewTop => ("Oben", NONE, Num7, View),
            ViewBottom => ("Unten", CTRL, Num7, View),
            ViewProjection => ("Perspektive/Orthografisch", NONE, Num5, View),
            ViewReverse => ("Gegenansicht", NONE, Num9, View),
            ViewOrbitLeft => ("Nach links drehen", NONE, Num4, View),
            ViewOrbitRight => ("Nach rechts drehen", NONE, Num6, View),
            ViewOrbitUp => ("Nach oben drehen", NONE, Num8, View),
            ViewOrbitDown => ("Nach unten drehen", NONE, Num2, View),
            ViewCamera => ("Szenenkamera umschalten", NONE, Num0, View),
            StartMove => ("Verschieben", NONE, G, Modal),
            StartRotate => ("Drehen", NONE, R, Modal),
            StartScale => ("Skalieren", NONE, S, Modal),
            AxisX => ("X-Achse", NONE, X, Drag),
            AxisY => ("Y-Achse", NONE, Y, Drag),
            AxisZ => ("Z-Achse", NONE, Z, Drag),
            ApplyTransform => ("Übernehmen", NONE, Enter, Drag),
            Focus => ("Auswahl fokussieren", NONE, F, View),
            PlaceAtClick => ("Auswahl an Klickposition setzen", CTRL, B, View),
            FlyForward => ("Vorwärts", NONE, W, Fly),
            FlyBackward => ("Rückwärts", NONE, S, Fly),
            FlyLeft => ("Nach links", NONE, A, Fly),
            FlyRight => ("Nach rechts", NONE, D, Fly),
            FlyDown => ("Nach unten", NONE, Q, Fly),
            FlyUp => ("Nach oben", NONE, E, Fly),
            Faster => ("Geschwindigkeit erhöhen", NONE, Plus, Editor),
            Slower => ("Geschwindigkeit verringern", NONE, Minus, Editor),
            GizmoAll => ("Alle Transformationsgriffe", NONE, Q, View),
            GizmoMove => ("Verschieben", NONE, W, View),
            GizmoRotate => ("Drehen", NONE, E, View),
            GizmoScale => ("Skalieren", NONE, R, View),
            GizmoCancel => ("Transformation abbrechen", NONE, Escape, Drag),
            FieldFinish => ("Feld abschließen", NONE, Enter, Field),
            FieldRemovePoint => ("Letzten Feldpunkt entfernen", NONE, Backspace, Field),
            FieldCancel => ("Zeichnen abbrechen", NONE, Escape, Field),
            BrushPick => ("Wert unter dem Pinsel übernehmen", CTRL, R, View),
        }
    }

    pub fn label(self) -> &'static str {
        self.definition().0
    }

    pub fn default_key(self) -> KeyboardShortcut {
        let (_, modifiers, key, _) = self.definition();
        KeyboardShortcut::new(modifiers, key)
    }

    pub fn is_flight(self) -> bool {
        self.definition().3 == Scope::Fly
    }
}

impl From<GizmoMode> for Command {
    fn from(mode: GizmoMode) -> Self {
        match mode {
            GizmoMode::All => GizmoAll,
            GizmoMode::Translate => GizmoMove,
            GizmoMode::Rotate => GizmoRotate,
            GizmoMode::Scale => GizmoScale,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum Gesture {
    Boost,
    Pan,
    InvertSnap,
    ToggleSelection,
    RangeSelection,
    ToggleSubtree,
}

impl Gesture {
    pub fn label(self) -> &'static str {
        match self {
            Self::Boost => "Schneller fliegen (halten)",
            Self::Pan => "Blender: Schwenken (mit MMB)",
            Self::InvertSnap => "Raster beim Ziehen umkehren",
            Self::ToggleSelection => "Auswahl umschalten (mit Klick)",
            Self::RangeSelection => "Bereich auswählen (mit Klick)",
            Self::ToggleSubtree => "Teilbaum auf- oder zuklappen (mit Klick)",
        }
    }

    pub fn default_modifier(self) -> Modifier {
        match self {
            Self::Boost | Self::Pan | Self::RangeSelection => Modifier::Shift,
            Self::InvertSnap | Self::ToggleSelection => Modifier::Control,
            Self::ToggleSubtree => Modifier::Alt,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Modifier {
    Control,
    Shift,
    Alt,
}

impl Modifier {
    pub const ALL: [Self; 3] = [Self::Control, Self::Shift, Self::Alt];

    pub fn label(self) -> &'static str {
        match self {
            Self::Control if cfg!(target_os = "macos") => "Cmd",
            Self::Control => "Strg",
            Self::Shift => "Umschalt",
            Self::Alt => "Alt",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keybinds {
    keys: BTreeMap<Command, KeyboardShortcut>,
    gestures: BTreeMap<Gesture, Modifier>,
}

impl Keybinds {
    pub fn is_default(&self) -> bool {
        self.keys.is_empty() && self.gestures.is_empty()
    }

    pub fn key(&self, command: Command) -> KeyboardShortcut {
        self.keys
            .get(&command)
            .copied()
            .unwrap_or_else(|| command.default_key())
    }

    pub fn text(&self, command: Command) -> String {
        shortcut_text(self.key(command))
    }

    pub fn set_key(&mut self, command: Command, shortcut: KeyboardShortcut) -> Result<(), String> {
        let shortcut = normalize(shortcut);
        if command.is_flight() && !shortcut.modifiers.is_none() {
            return Err("Für den Freiflug eine einzelne Taste drücken.".into());
        }
        let clipboard_command = match shortcut.logical_key {
            Key::C if shortcut.modifiers.command => Some(Command::Copy),
            Key::V if shortcut.modifiers.command => Some(Command::Paste),
            _ => None,
        };
        if clipboard_command
            .is_some_and(|owner| owner != command || shortcut != owner.default_key())
        {
            return Err("Diese Kombination ist für die Zwischenablage reserviert.".into());
        }
        let scope = command.definition().3;
        for &other in GROUPS.iter().flat_map(|(_, commands, _)| commands.iter()) {
            if other == command || self.key(other) != shortcut {
                continue;
            }
            // Im Viewport startet R die modale Drehung, sonst wählt es das Skaliergizmo.
            if matches!(
                (command, other),
                (StartRotate, GizmoScale) | (GizmoScale, StartRotate)
            ) && shortcut == StartRotate.default_key()
            {
                continue;
            }
            let other_scope = other.definition().3;
            if !matches!(
                (scope, other_scope),
                (Scope::Fly, Scope::Modal)
                    | (Scope::Modal, Scope::Fly)
                    | (Scope::Fly, Scope::View)
                    | (Scope::View, Scope::Fly)
                    | (Scope::Field, Scope::Drag)
                    | (Scope::Drag, Scope::Field)
            ) {
                return Err(format!(
                    "{} ist bereits für „{}“ belegt.",
                    shortcut_text(shortcut),
                    other.label()
                ));
            }
        }
        if shortcut == command.default_key() {
            self.keys.remove(&command);
        } else {
            self.keys.insert(command, shortcut);
        }
        Ok(())
    }

    pub fn modifier(&self, gesture: Gesture) -> Modifier {
        self.gestures
            .get(&gesture)
            .copied()
            .unwrap_or_else(|| gesture.default_modifier())
    }

    pub fn set_modifier(&mut self, gesture: Gesture, modifier: Modifier) {
        // Die beiden Auswahlgesten können mit demselben Klick ausgelöst werden. Beim
        // Umbelegen ihre Tasten tauschen, wenn die neue Taste bereits der anderen gehört.
        use Gesture::*;
        let previous = self.modifier(gesture);
        for (one, other) in [
            (ToggleSelection, RangeSelection),
            (RangeSelection, ToggleSelection),
        ] {
            if gesture == one && self.modifier(other) == modifier {
                self.store_modifier(other, previous);
            }
        }
        self.store_modifier(gesture, modifier);
    }

    fn store_modifier(&mut self, gesture: Gesture, modifier: Modifier) {
        if modifier == gesture.default_modifier() {
            self.gestures.remove(&gesture);
        } else {
            self.gestures.insert(gesture, modifier);
        }
    }

    pub fn held(&self, gesture: Gesture, modifiers: Modifiers) -> bool {
        match self.modifier(gesture) {
            Modifier::Shift => modifiers.shift,
            Modifier::Control => modifiers.command,
            Modifier::Alt => modifiers.alt,
        }
    }

    pub fn pressed(&self, input: &InputState, command: Command) -> bool {
        input.events.iter().any(|e| self.matches(e, command))
    }

    pub fn matches(&self, event: &Event, command: Command) -> bool {
        matches!(event, Event::Key { key, modifiers, pressed: true, .. }
            if normalize(KeyboardShortcut::new(*modifiers, *key)) == self.key(command))
    }

    pub fn transform_axis(&self, key: Key, modifiers: Modifiers) -> Option<(Key, bool)> {
        let shortcut = normalize(KeyboardShortcut::new(modifiers, key));
        for (command, axis) in [(AxisX, Key::X), (AxisY, Key::Y), (AxisZ, Key::Z)] {
            let binding = self.key(command);
            if shortcut == binding {
                return Some((axis, false));
            }
            if shortcut
                == KeyboardShortcut::new(binding.modifiers | Modifiers::SHIFT, binding.logical_key)
            {
                return Some((axis, true));
            }
        }
        None
    }

    pub fn take(&self, ctx: &egui::Context, command: Command) -> bool {
        ctx.input_mut(|input| {
            let mut found = false;
            input.events.retain(|event| {
                let matched = self.matches(event, command);
                found |= matched;
                !matched
            });
            found
        })
    }

    pub fn flight_keys(&self) -> String {
        [FlyForward, FlyLeft, FlyBackward, FlyRight, FlyDown, FlyUp]
            .map(|command| self.text(command))
            .join(" / ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bindings_accept_contextual_overlaps() {
        let mut keys = Keybinds::default();
        for &command in GROUPS.iter().flat_map(|(_, commands, _)| commands.iter()) {
            keys.set_key(command, command.default_key()).unwrap();
        }
        assert!(keys.is_default());
        assert!(keys.set_key(FlyForward, FlyBackward.default_key()).is_err());
        assert!(keys.set_key(GizmoMove, FlyRight.default_key()).is_ok());
        assert!(
            keys.set_key(FieldFinish, GizmoCancel.default_key())
                .is_err()
        );
        assert!(
            keys.set_key(FieldFinish, KeyboardShortcut::new(Modifiers::NONE, Key::F8))
                .is_ok()
        );
        assert!(keys.set_key(FieldCancel, GizmoCancel.default_key()).is_ok());
    }

    #[test]
    fn matches_the_new_combination_using_event_modifiers() {
        let mut keys = Keybinds::default();
        let shortcut = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::F6);
        keys.set_key(Save, shortcut).unwrap();
        let event = |key, modifiers| Event::Key {
            key,
            modifiers,
            pressed: true,
            repeat: false,
            physical_key: None,
        };
        assert!(keys.matches(&event(Key::F6, shortcut.modifiers), Save));
        assert!(!keys.matches(&event(Key::F6, Modifiers::COMMAND), Save));
        assert!(!keys.matches(&event(Key::S, Modifiers::COMMAND), Save));
        assert!(keys.matches(&event(Key::Plus, Modifiers::SHIFT), Faster));
    }

    #[test]
    fn selection_modifiers_swap_without_conflicts() {
        let mut keys = Keybinds::default();
        keys.set_modifier(Gesture::ToggleSelection, Modifier::Shift);
        assert!(keys.held(Gesture::ToggleSelection, Modifiers::SHIFT));
        assert!(keys.held(Gesture::RangeSelection, Modifiers::COMMAND));
        assert!(!keys.held(Gesture::RangeSelection, Modifiers::SHIFT));
    }
}

fn normalize(mut shortcut: KeyboardShortcut) -> KeyboardShortcut {
    let m = &mut shortcut.modifiers;
    if m.command {
        m.mac_cmd = false;
        if !cfg!(target_os = "macos") {
            m.ctrl = false;
        }
    }
    // Auf Tastaturlayouts mit Umschalt+Taste für '+' meldet egui bereits Key::Plus.
    if shortcut.logical_key == Key::Plus {
        m.shift = false;
    }
    shortcut
}

fn shortcut_text(shortcut: KeyboardShortcut) -> String {
    let modifiers = shortcut.modifiers;
    let mut parts = Vec::new();
    if modifiers.command {
        parts.push(Modifier::Control.label());
    }
    if modifiers.ctrl {
        parts.push("Strg");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    if modifiers.shift {
        parts.push("Umschalt");
    }
    parts.push(match shortcut.logical_key {
        Key::Delete => "Entf",
        Key::Insert => "Einfg",
        Key::Backspace => "Rücktaste",
        Key::Escape => "Esc",
        Key::Space => "Leertaste",
        key => key.symbol_or_name(),
    });
    parts.join("+")
}

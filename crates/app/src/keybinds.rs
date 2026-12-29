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
    SplineExtend,
    SplineExtrude,
    SplineDeleteAlternate,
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
    (i18n::tn!("File"), &[New, Open, Save, SaveAs], &[]),
    (
        i18n::tn!("Edit"),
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
        i18n::tn!("Selection and scenegraph"),
        &[Focus, Hide],
        &[
            Gesture::ToggleSelection,
            Gesture::RangeSelection,
            Gesture::ToggleSubtree,
        ],
    ),
    (i18n::tn!("Views (numpad or number row)"), VIEWS, &[]),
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
    (i18n::tn!("Camera"), &[Faster, Slower], &[Gesture::Pan]),
    (
        i18n::tn!("Free flight (hold right mouse button)"),
        &[FlyForward, FlyBackward, FlyLeft, FlyRight, FlyDown, FlyUp],
        &[Gesture::Boost],
    ),
    (
        i18n::tn!("Transform"),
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
        i18n::tn!("Splines"),
        &[SplineExtend, SplineExtrude, SplineDeleteAlternate],
        &[],
    ),
    (
        i18n::tn!("Draw field"),
        &[FieldFinish, FieldRemovePoint, FieldCancel],
        &[],
    ),
    (i18n::tn!("Terrain brush"), &[BrushPick], &[]),
];

impl Command {
    fn definition(self) -> (&'static str, Modifiers, Key, Scope) {
        use Key::*;
        use Scope::*;
        const CTRL: Modifiers = Modifiers::COMMAND;
        const CTRL_SHIFT: Modifiers = CTRL.plus(Modifiers::SHIFT);
        const NONE: Modifiers = Modifiers::NONE;
        match self {
            New => (t!("New I3D"), CTRL, N, Editor),
            Open => (t!("Open"), CTRL, O, Editor),
            Save => (t!("Save"), CTRL, S, Editor),
            SaveAs => (t!("Save as"), CTRL_SHIFT, S, Editor),
            Undo => (t!("Undone"), CTRL, Z, Editor),
            Redo => (t!("Redo"), CTRL, Y, Editor),
            RedoAlternate => (t!("Redo (alternative)"), CTRL_SHIFT, Z, Editor),
            Duplicate => (t!("Duplicate selection"), CTRL, D, Editor),
            Command::Copy => (t!("Copy selection"), CTRL, C, Editor),
            Command::Paste => (t!("Insert objects"), CTRL, V, Editor),
            Command::Delete => (t!("Delete selection"), NONE, Key::Delete, Editor),
            Rename => (t!("Rename selection"), NONE, F2, Editor),
            Hide => (t!("Hide selection"), NONE, H, Editor),
            ViewFront => (t!("Front"), NONE, Num1, View),
            ViewBack => (t!("Back##side"), CTRL, Num1, View),
            ViewRight => (t!("Right"), NONE, Num3, View),
            ViewLeft => (t!("Left"), CTRL, Num3, View),
            ViewTop => (t!("Top"), NONE, Num7, View),
            ViewBottom => (t!("Bottom"), CTRL, Num7, View),
            ViewProjection => (t!("Perspective/orthographic"), NONE, Num5, View),
            ViewReverse => (t!("Opposite view"), NONE, Num9, View),
            ViewOrbitLeft => (t!("Rotate left"), NONE, Num4, View),
            ViewOrbitRight => (t!("Rotate right"), NONE, Num6, View),
            ViewOrbitUp => (t!("Rotate up"), NONE, Num8, View),
            ViewOrbitDown => (t!("Rotate down"), NONE, Num2, View),
            ViewCamera => (t!("Toggle scene camera"), NONE, Num0, View),
            StartMove => (t!("Move"), NONE, G, Modal),
            StartRotate => (t!("Rotate"), NONE, R, Modal),
            StartScale => (t!("Scale##verb"), NONE, S, Modal),
            AxisX => (t!("X axis"), NONE, X, Drag),
            AxisY => (t!("Y axis"), NONE, Y, Drag),
            AxisZ => (t!("Z axis"), NONE, Z, Drag),
            ApplyTransform => (t!("Apply"), NONE, Enter, Drag),
            Focus => (t!("Focus selection"), NONE, F, View),
            PlaceAtClick => (t!("Place selection at click position"), CTRL, B, View),
            FlyForward => (t!("Forward"), NONE, W, Fly),
            FlyBackward => (t!("Backward"), NONE, S, Fly),
            FlyLeft => (t!("To the left"), NONE, A, Fly),
            FlyRight => (t!("To the right"), NONE, D, Fly),
            FlyDown => (t!("Downward"), NONE, Q, Fly),
            FlyUp => (t!("Upward"), NONE, E, Fly),
            Faster => (t!("Increase speed"), NONE, Plus, Editor),
            Slower => (t!("Decrease speed"), NONE, Minus, Editor),
            GizmoAll => (t!("All transform handles"), NONE, Q, View),
            GizmoMove => (t!("Move"), NONE, W, View),
            GizmoRotate => (t!("Rotate"), NONE, E, View),
            GizmoScale => (t!("Scale##verb"), NONE, R, View),
            GizmoCancel => (t!("Cancel transformation"), NONE, Escape, Drag),
            SplineExtend => (t!("Extend spline"), NONE, Insert, View),
            SplineExtrude => (t!("Extrude spline point"), NONE, E, Modal),
            SplineDeleteAlternate => (t!("Delete spline point (alternative)"), NONE, Backspace, Drag),
            FieldFinish => (t!("Finish field"), NONE, Enter, Field),
            FieldRemovePoint => (t!("Remove last field point"), NONE, Backspace, Field),
            FieldCancel => (t!("Cancel drawing"), NONE, Escape, Field),
            BrushPick => (t!("Pick value under the brush"), CTRL, R, View),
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
            Self::Boost => t!("Fly faster (hold)"),
            Self::Pan => t!("Blender: pan (with MMB)"),
            Self::InvertSnap => t!("Invert snapping while dragging"),
            Self::ToggleSelection => t!("Toggle selection (with click)"),
            Self::RangeSelection => t!("Select range (with click)"),
            Self::ToggleSubtree => t!("Expand or collapse subtree (with click)"),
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
            Self::Control if cfg!(target_os = "macos") => t!("Cmd"),
            Self::Control => t!("Ctrl"),
            Self::Shift => t!("Shift"),
            Self::Alt => t!("Alt"),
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
            return Err(t!("Press a single key for free flight.").into());
        }
        let clipboard_command = match shortcut.logical_key {
            Key::C if shortcut.modifiers.command => Some(Command::Copy),
            Key::V if shortcut.modifiers.command => Some(Command::Paste),
            _ => None,
        };
        if clipboard_command
            .is_some_and(|owner| owner != command || shortcut != owner.default_key())
        {
            return Err(t!("This combination is reserved for the clipboard.").into());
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
            if matches!((command, other), (SplineExtrude, GizmoRotate) | (GizmoRotate, SplineExtrude))
                && shortcut == SplineExtrude.default_key()
            {
                continue;
            }
            if !matches!(
                (scope, other_scope),
                (Scope::Fly, Scope::Modal)
                    | (Scope::Modal, Scope::Fly)
                    | (Scope::Fly, Scope::View)
                    | (Scope::View, Scope::Fly)
                    | (Scope::Field, Scope::Drag)
                    | (Scope::Drag, Scope::Field)
            ) {
                return Err(t!("{} is already assigned to “{}”.",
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
        parts.push(t!("Ctrl"));
    }
    if modifiers.alt {
        parts.push(t!("Alt"));
    }
    if modifiers.shift {
        parts.push(t!("Shift"));
    }
    parts.push(match shortcut.logical_key {
        Key::Delete => t!("Del"),
        Key::Insert => t!("Ins"),
        Key::Backspace => t!("Backspace"),
        Key::Escape => t!("Esc"),
        Key::Space => t!("Space"),
        key => key.symbol_or_name(),
    });
    parts.join("+")
}

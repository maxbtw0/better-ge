//! Darstellung der Node-Typen aus `crates/scene` (Icons). Die Panels arbeiten direkt mit
//! [`scene::MapDocument`]; Änderungen laufen ausschließlich über [`scene::Command`]s.

use egui_phosphor::regular as icons;
use scene::NodeKind;

pub fn kind_icon(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::TransformGroup => icons::DOT_OUTLINE,
        NodeKind::Shape => icons::CUBE,
        NodeKind::Light => icons::LIGHTBULB,
        NodeKind::Camera => icons::VIDEO_CAMERA,
        NodeKind::ReferenceNode => icons::LINK,
        NodeKind::TerrainTransformGroup => icons::MOUNTAINS,
        NodeKind::NavigationMesh => icons::PATH,
        NodeKind::Dummy => icons::CIRCLE_DASHED,
        NodeKind::Note => icons::NOTE,
        NodeKind::AudioSource => icons::SPEAKER_HIGH,
        NodeKind::Other => icons::QUESTION,
    }
}

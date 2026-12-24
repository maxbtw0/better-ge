//! Animation einer i3d: laden, Pose je Node, und die `.anim` bleibt beim Speichern und Kopieren erhalten.

mod common;

use std::path::{Path, PathBuf};

use scene::animation::anim::{Animation, AnimationSet, Clip, Key, Pose, Track};
use scene::animation::{key_pose, posed};
use scene::glam::Vec3;
use scene::{MapDocument, OpenOptions, PathConfig, Transform};

const NAME: &str = "tor.i3d.anim";

/// Ordner mit `tor.i3d` und `.anim`; dahinter kommt `game/` als Spielordner.
struct Setup {
    dir: PathBuf,
}

impl Setup {
    fn new(tag: &str, link: &str) -> Setup {
        let s = Setup { dir: common::scratch(&format!("anim-{tag}")) };
        std::fs::create_dir_all(s.dir.join("a")).unwrap();
        std::fs::write(
            s.dir.join("a/tor.i3d"),
            format!(
                r#"<i3D name="tor" version="1.6"><Files></Files><Materials></Materials><Scene><TransformGroup name="tor" translation="1 2 3" rotation="0 10 0" nodeId="4"/><TransformGroup name="rad" scale="2 2 2" nodeId="6"/></Scene><Animation externalAnimFile="{link}"/></i3D>"#
            ),
        )
        .unwrap();
        s
    }

    fn open(&self, file: &str) -> MapDocument {
        let paths = PathConfig::with_game_dir(self.dir.join("game"));
        MapDocument::open_with(self.dir.join(file), OpenOptions { paths, load_shapes: true }).unwrap()
    }

    fn write(&self, file: &str, bytes: &[u8]) -> PathBuf {
        let p = self.dir.join(file);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn read(&self, file: &str) -> Vec<u8> {
        std::fs::read(self.dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
    }
}

fn link(map: &MapDocument) -> String {
    let d = map.document();
    d.get(d.find(d.root(), "Animation").unwrap(), "externalAnimFile").unwrap().into_owned()
}

#[test]
fn saving_to_another_folder_takes_the_animation_along() {
    let s = Setup::new("folder", NAME);
    s.write("a/tor.i3d.anim", b"bewegung");
    let mut map = s.open("a/tor.i3d");
    map.save(s.dir.join("b/tor.i3d")).unwrap();
    assert_eq!(s.read("b/tor.i3d.anim"), b"bewegung");
    assert_eq!(link(&s.open("b/tor.i3d")), NAME);
    // Danach ist b die Quelle
    s.write("b/tor.i3d.anim", b"neu");
    map.save(s.dir.join("c/tor.i3d")).unwrap();
    assert_eq!(s.read("c/tor.i3d.anim"), b"neu");
    assert_eq!(s.read("a/tor.i3d.anim"), b"bewegung");
}

#[test]
fn a_renamed_scene_gets_its_own_animation() {
    let s = Setup::new("rename", NAME);
    s.write("a/tor.i3d.anim", b"bewegung");
    let mut map = s.open("a/tor.i3d");
    map.save(s.dir.join("a/neu.i3d")).unwrap();
    assert_eq!(link(&map), "neu.i3d.anim");
    assert_eq!(link(&s.open("a/neu.i3d")), "neu.i3d.anim");
    assert_eq!(s.read("a/neu.i3d.anim"), b"bewegung");
    assert_eq!(s.read("a/tor.i3d.anim"), b"bewegung");
    // Erneutes Speichern am selben Ort fasst die Datei nicht an
    s.write("a/neu.i3d.anim", b"von Hand");
    map.save(s.dir.join("a/neu.i3d")).unwrap();
    assert_eq!(s.read("a/neu.i3d.anim"), b"von Hand");
}

#[test]
fn basegame_animations_stay_linked() {
    let s = Setup::new("data", "$data/tor.i3d.anim");
    s.write("game/data/tor.i3d.anim", b"spiel");
    let mut map = s.open("a/tor.i3d");
    map.save(s.dir.join("b/neu.i3d")).unwrap();
    assert_eq!(link(&map), "$data/tor.i3d.anim");
    assert!(!s.dir.join("b/neu.i3d.anim").exists());
}

#[test]
fn a_missing_animation_does_not_block_saving() {
    let s = Setup::new("missing", NAME);
    let mut map = s.open("a/tor.i3d");
    let report = map.save(s.dir.join("b/neu.i3d")).unwrap();
    assert_eq!(report.missing_relative_files, [NAME]);
    assert_eq!(link(&map), NAME, "Verweis bleibt, wie er war");
}

#[test]
fn copied_assets_keep_their_animation() {
    let s = Setup::new("install", NAME);
    s.write("a/tor.i3d.anim", b"bewegung");
    let paths = PathConfig::with_game_dir(s.dir.join("game"));
    let made = scene::asset_files::install(&s.dir.join("a/tor.i3d"), &s.dir.join("assets"), &paths).unwrap();
    let copy: &Path = made.file.as_ref();
    assert_eq!(std::fs::read(copy.with_file_name(NAME)).unwrap(), b"bewegung");
}

#[test]
fn an_animation_from_a_sibling_folder_is_not_written_outside_the_target() {
    let s = Setup::new("sibling", "../shared/x.anim");
    s.write("shared/x.anim", b"bewegung");
    let mut map = s.open("a/tor.i3d");
    // Gleiche Ebene: der Verweis stimmt weiter
    map.save(s.dir.join("b/tor.i3d")).unwrap();
    assert_eq!(link(&map), "../shared/x.anim");
    assert!(!s.dir.join("b/tor.i3d.anim").exists());
    map.save(s.dir.join("tief/unten/tor.i3d")).unwrap();
    assert_eq!(link(&map), "tor.i3d.anim");
    assert_eq!(s.read("tief/unten/tor.i3d.anim"), b"bewegung");
    assert!(!s.dir.join("tief/shared").exists());
}

fn door() -> Animation {
    let key = |time, x: f32, y: f32| Key {
        time,
        pose: Pose { translation: Some([x, 2.0, 3.0]), rotation: Some([0.0, y.to_radians(), 0.0]), scale: None },
        linear: 0,
    };
    let tracks = vec![
        Track { node_id: 4, keys: vec![key(0.0, 1.0, 10.0), key(1000.0, 3.0, 50.0)] },
        Track { node_id: 99, keys: vec![key(0.0, 0.0, 0.0)] },
        Track { node_id: 6, keys: vec![key(0.0, 7.0, 0.0)] },
    ];
    Animation { sets: vec![AnimationSet { name: "tor".into(), clips: vec![Clip { name: "auf".into(), duration: 1000.0, tracks }] }], ..Default::default() }
}

#[test]
fn a_clip_poses_the_nodes_of_the_scene() {
    let s = Setup::new("pose", NAME);
    s.write("a/tor.i3d.anim", &door().to_bytes());
    let mut map = s.open("a/tor.i3d");
    let a = map.load_animation().unwrap().unwrap();
    assert_eq!(a, door());
    let clip = a.clip("auf").unwrap();
    let binding = map.bind_clip(clip);
    let (tor, rad) = (map.find_by_name("tor").unwrap(), map.find_by_name("rad").unwrap());
    assert_eq!((binding.node(4), binding.node(6), binding.missing.as_slice()), (Some(tor), Some(rad), &[99][..]));

    let start = map.clip_pose(clip, &binding, 0.0);
    assert_eq!(start.iter().map(|p| p.0).collect::<Vec<_>>(), [tor, rad]);
    assert!((start[0].1.matrix() - map.local_matrix(tor).unwrap()).abs_diff_eq(scene::glam::Mat4::ZERO, 1e-5), "Clip beginnt in der Ruhelage");
    assert_eq!(start[1].1.scale, Vec3::splat(2.0), "nicht animierter Kanal kommt aus der i3d");

    let half = map.clip_pose(clip, &binding, 500.0);
    assert!(half[0].1.translation.abs_diff_eq(Vec3::new(2.0, 2.0, 3.0), 1e-5));
    assert!(half[0].1.rotation_deg.abs_diff_eq(Vec3::new(0.0, 30.0, 0.0), 1e-3), "{:?}", half[0].1);
    // Als Vorschau: sichtbar bewegt, i3d unverändert
    map.set_preview_pose(&half);
    assert!((map.world_matrix(tor).unwrap().w_axis.x - 2.0).abs() < 1e-5);
    assert_eq!(map.clip_pose(clip, &binding, 500.0), half, "Vorschau verfälscht die Ruhelage nicht");
    assert!(!map.is_modified());
}

#[test]
fn poses_and_key_values_are_inverse() {
    let t = Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation_deg: Vec3::new(10.0, -20.0, 200.0), scale: Vec3::new(1.0, 2.0, 0.5) };
    let back = posed(Transform::IDENTITY, &key_pose(&t));
    assert!(back.rotation_deg.abs_diff_eq(t.rotation_deg, 1e-4));
    assert_eq!((back.translation, back.scale), (t.translation, t.scale));
}

#[test]
fn scenes_without_or_with_broken_animation() {
    let s = Setup::new("broken", NAME);
    let map = s.open("a/tor.i3d");
    assert!(matches!(map.load_animation(), Err(scene::SceneError::Io { .. })), "Datei fehlt");
    s.write("a/tor.i3d.anim", b"kaputt");
    assert!(matches!(map.load_animation(), Err(scene::SceneError::Invalid(_))));
    s.write("a/ohne.i3d", br#"<i3D name="x"><Files/><Materials/><Scene/></i3D>"#);
    assert_eq!(s.open("a/ohne.i3d").load_animation().unwrap(), None);
}

/// Alle Spuren des Basegames treffen einen Node, und die Tore der Placeables haben ihre Ruhelage am Anfang oder Ende.
#[test]
#[ignore = "braucht das Basegame"]
fn basegame_animations_fit_their_scenes() {
    fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
        for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.is_dir() {
                collect(&p, out);
            } else if p.extension().is_some_and(|e| e == "anim") {
                out.push(p.with_extension(""));
            }
        }
    }
    let paths = PathConfig::default();
    let mut files = Vec::new();
    collect(&paths.data_dir, &mut files);
    assert!(files.len() >= 19);
    for f in &files {
        let map = MapDocument::open_with(f, OpenOptions { paths: paths.clone(), load_shapes: false }).unwrap();
        let a = map.load_animation().unwrap().unwrap();
        for clip in a.sets.iter().flat_map(|s| &s.clips) {
            let binding = map.bind_clip(clip);
            assert_eq!(binding.missing, [0u32; 0], "{} {}", f.display(), clip.name);
            if !f.starts_with(paths.data_dir.join("placeables")) {
                continue;
            }
            let off = |time| {
                map.clip_pose(clip, &binding, time)
                    .iter()
                    .map(|(n, t, _)| {
                        let d = t.matrix() - map.local_matrix(*n).unwrap();
                        d.to_cols_array().iter().fold(0f32, |m, v| m.max(v.abs()))
                    })
                    .fold(0f32, f32::max)
            };
            assert!(off(0.0).min(off(clip.duration)) < 1e-4, "{}: {} / {}", f.display(), off(0.0), off(clip.duration));
        }
    }
}

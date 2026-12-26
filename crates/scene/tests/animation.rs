//! Animation einer i3d: laden, Pose je Node, und die `.anim` bleibt beim Speichern und Kopieren erhalten.

mod common;

use std::path::{Path, PathBuf};

use scene::animation::anim::{Animation, AnimationSet, Clip, Key, Pose, Track};
use scene::animation::{key_pose, posed, ClipRef};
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
    assert!(matches!(map.load_animation(), Err(scene::SceneError::Io { .. })), "File missing");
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

/// `tor.i3d` samt [`door`] als Datei.
fn with_door(tag: &str) -> (Setup, MapDocument) {
    let s = Setup::new(tag, NAME);
    s.write("a/tor.i3d.anim", &door().to_bytes());
    let map = s.open("a/tor.i3d");
    (s, map)
}

fn set_duration(map: &mut MapDocument, ms: f32) {
    map.edit_animation("Duration", |a| {
        a.sets[0].clips[0].duration = ms;
        Ok(())
    })
    .unwrap();
}

fn duration(map: &MapDocument) -> f32 {
    map.animation().unwrap().sets[0].clips[0].duration
}

#[test]
fn animation_edits_share_the_undo_history() {
    let (_s, mut map) = with_door("undo");
    assert!(map.animation().is_none(), "erst bei Bedarf geladen");
    assert_eq!(**map.open_animation().unwrap().unwrap(), door());
    assert!(!map.is_modified());

    set_duration(&mut map, 500.0);
    let tor = map.find_by_name("tor").unwrap();
    map.execute(scene::Command::Rename { node: tor, name: "x".into() }).unwrap();
    assert!(map.is_modified());
    map.undo();
    assert_eq!((duration(&map), map.name(tor).as_str()), (500.0, "tor"));
    assert_eq!(map.undo_label(), Some("Duration"));
    map.undo();
    assert_eq!(duration(&map), 1000.0);
    assert!(!map.is_modified(), "zurück beim Stand der Datei");
    map.redo();
    assert_eq!(duration(&map), 500.0);
    assert!(map.is_modified());

    // Ziehen: viele Änderungen, ein Schritt; Abbrechen stellt den Anfang wieder her
    map.begin_transaction("Ziehen");
    (1..5).for_each(|i| set_duration(&mut map, i as f32));
    map.commit_transaction();
    map.undo();
    assert_eq!(duration(&map), 500.0);
    map.begin_transaction("Ziehen");
    set_duration(&mut map, 7.0);
    set_duration(&mut map, 8.0);
    map.cancel_transaction();
    assert_eq!(duration(&map), 500.0);
}

#[test]
fn refused_edits_change_nothing() {
    let (_s, mut map) = with_door("refused");
    // Fehler aus der Bearbeitung und ein Ergebnis, das niemand mehr lesen könnte
    let failed = map.edit_animation("x", |a| {
        a.sets.clear();
        Err::<(), _>(scene::SceneError::Invalid("nein".into()))
    });
    assert!(failed.is_err());
    let broken = map.edit_animation("x", |a| {
        a.sets[0].clips[0].tracks[0].keys.swap(0, 1);
        Ok(())
    });
    assert!(broken.is_err());
    assert_eq!(**map.animation().unwrap(), door());
    map.edit_animation("x", |_| Ok(())).unwrap();
    assert!(!map.can_undo() && !map.is_modified(), "ohne Änderung kein Schritt");
}

#[test]
fn saving_writes_the_edited_animation() {
    let (s, mut map) = with_door("save-edit");
    set_duration(&mut map, 500.0);
    let report = map.save(s.dir.join("a/tor.i3d")).unwrap();
    assert!(report.animation.is_some() && !map.is_modified());
    let written = |file: &str| Animation::from_bytes(&s.read(file)).unwrap().sets[0].clips[0].duration;
    assert_eq!(written("a/tor.i3d.anim"), 500.0);
    // Unverändert: nicht noch einmal schreiben
    assert_eq!(map.save(s.dir.join("a/tor.i3d")).unwrap().animation, None);
    map.undo();
    assert!(map.is_modified(), "Undo hinter das Speichern zurück");

    // Speichern unter: neue Fassung im neuen Ordner, das Original bleibt
    set_duration(&mut map, 250.0);
    map.save(s.dir.join("b/neu.i3d")).unwrap();
    assert_eq!((written("b/neu.i3d.anim"), written("a/tor.i3d.anim")), (250.0, 500.0));
    assert_eq!(link(&map), "neu.i3d.anim");
}

#[test]
fn edited_basegame_animations_are_saved_beside_the_scene() {
    let s = Setup::new("data-edit", "$data/tor.i3d.anim");
    s.write("game/data/tor.i3d.anim", &door().to_bytes());
    let mut map = s.open("a/tor.i3d");
    set_duration(&mut map, 500.0);
    map.save(s.dir.join("a/tor.i3d")).unwrap();
    assert_eq!(s.read("game/data/tor.i3d.anim"), door().to_bytes(), "Basegame unberührt");
    assert_eq!(link(&map), NAME);
    assert_eq!(Animation::from_bytes(&s.read("a/tor.i3d.anim")).unwrap().sets[0].clips[0].duration, 500.0);
    // Szene selbst im Basegame: abgelehnt, bevor etwas geschrieben ist
    set_duration(&mut map, 100.0);
    assert!(matches!(map.save(s.dir.join("game/data/tor.i3d")), Err(scene::SceneError::ProtectedPath(_))));
    assert!(map.is_modified());
}

#[test]
fn a_first_animation_adds_the_link_to_the_scene() {
    let s = Setup::new("first", NAME);
    s.write("a/ohne.i3d", br#"<i3D name="x"><Files/><Materials/><Scene><TransformGroup name="tor" nodeId="4"/></Scene><UserAttributes/></i3D>"#);
    let mut map = s.open("a/ohne.i3d");
    let before = map.document().to_bytes().unwrap();
    map.edit_animation("New", |a| {
        *a = door();
        Ok(())
    })
    .unwrap();
    assert_eq!(link(&map), "ohne.i3d.anim");
    assert!(map.undo() && !map.can_undo(), "ein Schritt");
    assert_eq!(map.document().to_bytes().unwrap(), before);
    assert!(map.animation().is_none() && !map.is_modified());
    map.redo();
    map.save(s.dir.join("a/ohne.i3d")).unwrap();
    let again = s.open("a/ohne.i3d");
    assert_eq!(again.load_animation().unwrap(), Some(door()));
    let d = again.document();
    let tags: Vec<_> = d.children(d.root()).map(|c| d.tag(c).to_string()).collect();
    assert_eq!(tags, ["Files", "Materials", "Scene", "Animation", "UserAttributes"]);
}

#[test]
fn an_unsaved_scene_can_have_an_animation() {
    let s = Setup::new("unsaved", NAME);
    let xml = i3dxml::Document::parse(r#"<i3D name="x"><Files/><Materials/><Scene/></i3D>"#).unwrap();
    let mut map = MapDocument::from_document(xml, None, PathConfig::with_game_dir(s.dir.join("game")));
    map.edit_animation("New", |a| {
        *a = door();
        Ok(())
    })
    .unwrap();
    map.save(s.dir.join("n/neu.i3d")).unwrap();
    assert_eq!(s.open("n/neu.i3d").load_animation().unwrap(), Some(door()));
    assert_eq!(link(&map), "neu.i3d.anim");
}

#[test]
fn the_last_started_preview_wins() {
    use scene::PreviewOwner::{Animation as Anim, Placeable};
    let (_s, mut map) = with_door("owner");
    let (tor, rad) = (map.find_by_name("tor").unwrap(), map.find_by_name("rad").unwrap());
    let pose = |n| [(n, Transform { translation: Vec3::splat(9.0), ..Transform::IDENTITY }, true)];
    let x = |map: &MapDocument, n| map.world_matrix(n).unwrap().w_axis.x;
    assert!(map.drive_preview(Anim, true, &pose(tor)));
    assert!(map.drive_preview(Placeable, false, &[]), "ein untätiges Fenster");
    assert_eq!(x(&map, tor), 9.0, "löscht fremde Vorschauen nicht");
    assert!(map.drive_preview(Placeable, true, &pose(rad)));
    assert_eq!((x(&map, tor), x(&map, rad)), (1.0, 9.0));
    assert!(!map.drive_preview(Anim, false, &pose(tor)), "abgelöst");
    assert!(map.drive_preview(Placeable, false, &[]));
    assert!(!map.has_preview() && map.preview_owner().is_none());
    assert_eq!(x(&map, rad), 0.0);
}

/// Animierter Root und Kind, Keys mit allen Kanälen; der Clip steht zu Beginn in der Ruhelage.
fn crane(s: &Setup) -> PathBuf {
    let key = |time, t: [f32; 3], y: f32| Key { time, pose: Pose { translation: Some(t), rotation: Some([0.0, y.to_radians(), 0.0]), scale: None }, linear: 0 };
    let tracks = vec![
        Track { node_id: 3, keys: vec![key(0.0, [1.0, 0.0, 0.0], 0.0), key(100.0, [1.0, 5.0, 0.0], 40.0)] },
        Track { node_id: 4, keys: vec![key(0.0, [0.0, 2.0, 0.0], 0.0), key(100.0, [0.0, 3.0, 0.0], 0.0)] },
        Track { node_id: 5, keys: vec![key(0.0, [0.0; 3], 0.0)] },
    ];
    let a = Animation { sets: vec![AnimationSet { name: "kran".into(), clips: vec![Clip { name: "hoch".into(), duration: 100.0, tracks }] }], ..Default::default() };
    s.write("a/kran.i3d.anim", &a.to_bytes());
    s.write(
        "a/kran.i3d",
        br#"<i3D name="k" version="1.6"><Files/><Materials/><Scene><TransformGroup name="platz" translation="10 0 0" rotation="0 90 0" nodeId="1"><TransformGroup name="arm" translation="1 0 0" nodeId="3"><TransformGroup name="haken" translation="0 2 0" nodeId="4"/></TransformGroup><TransformGroup name="rest" nodeId="5"/></TransformGroup></Scene><Animation externalAnimFile="kran.i3d.anim"/></i3D>"#,
    )
}

/// Weltmatrix eines Nodes zur Clip-Zeit.
fn world_at(map: &mut MapDocument, clip: &str, time: f32, name: &str) -> scene::glam::Mat4 {
    let a = map.open_animation().unwrap().unwrap().clone();
    let clip = a.clip(clip).unwrap();
    let binding = map.bind_clip(clip);
    assert_eq!(binding.missing, [0u32; 0]);
    map.set_preview_pose(&map.clip_pose(clip, &binding, time));
    let m = map.world_matrix(map.find_by_name(name).unwrap()).unwrap();
    map.clear_preview();
    m
}

#[test]
fn inserted_objects_bring_their_animation() {
    let s = Setup::new("insert", NAME);
    s.write("a/tor.i3d.anim", &door().to_bytes());
    let file = crane(&s);
    let mut map = s.open("a/tor.i3d");
    let before = map.document().to_bytes().unwrap();
    // Zweimal, damit die nodeIds sicher andere sind und die Set-Namen sich beißen
    for _ in 0..2 {
        map.import_i3d(&file, false).unwrap();
    }
    let a = map.open_animation().unwrap().unwrap().clone();
    assert_eq!(a.sets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["tor", "kran", "kran2"]);
    let clip = &a.sets[2].clips[0];
    let binding = map.bind_clip(clip);
    let names: Vec<_> = clip.tracks.iter().map(|t| map.name(binding.node(t.node_id).unwrap())).collect();
    assert_eq!(names, ["arm", "haken", "rest"]);
    assert_ne!(clip.tracks[0].node_id, a.sets[1].clips[0].tracks[0].node_id);
    map.undo();
    map.undo();
    assert!(!map.can_undo() && !map.is_modified(), "Import ist ein Schritt samt Animation");
    assert_eq!(map.document().to_bytes().unwrap(), before);
    assert_eq!(**map.animation().unwrap(), door());
}

/// Nur ein Teil, aus einem gedrehten Parent herausgelöst und in den Ursprung gerückt: die Bewegung bleibt dieselbe.
#[test]
fn saved_assets_keep_moving_the_same_way() {
    let s = Setup::new("asset", NAME);
    let mut map = s.open(crane(&s).to_str().unwrap());
    let arm = map.find_by_name("arm").unwrap();
    let pivot = map.world_matrix(arm).unwrap().w_axis.truncate();
    let file = map.save_asset(&[arm], &s.dir.join("lager/arm.i3d")).unwrap();
    let mut asset = s.open(file.to_str().unwrap());
    let a = asset.load_animation().unwrap().expect("Animation mitgespeichert");
    assert_eq!(a.sets[0].clips[0].tracks.len(), 2, "nur die Spuren der gespeicherten Nodes");
    for (time, name) in [(0.0, "arm"), (100.0, "arm"), (100.0, "haken")] {
        let expected = scene::glam::Mat4::from_translation(-pivot) * world_at(&mut map, "hoch", time, name);
        let got = world_at(&mut asset, "hoch", time, name);
        assert!(got.abs_diff_eq(expected, 1e-4), "{name} bei {time}: {got:?} statt {expected:?}");
    }

    // Wieder eingefügt an einer Stelle: Clip beginnt dort
    let mut dest = s.open("a/tor.i3d");
    std::fs::write(s.dir.join("a/tor.i3d.anim"), door().to_bytes()).unwrap();
    dest.insert_asset(&file, None, false, Vec3::new(5.0, 6.0, 7.0)).unwrap();
    let at = world_at(&mut dest, "hoch", 0.0, "arm").w_axis.truncate();
    assert!(at.abs_diff_eq(Vec3::new(5.0, 6.0, 7.0), 1e-4), "{at}");
    assert!(!dest.is_node(arm) || dest.animation().unwrap().sets.len() == 2);
}

#[test]
fn recorded_keys_add_missing_channels_at_rest() {
    let (_s, mut map) = with_door("record");
    map.open_animation().unwrap();
    let at = ClipRef::find(map.animation().unwrap(), "auf", Some("tor")).unwrap();
    assert_eq!(ClipRef::find(map.animation().unwrap(), "auf", Some("x")), None);
    let tor = map.find_by_name("tor").unwrap();
    // 730° ist dieselbe Lage wie 10° und bleibt neben 30° in deren Nähe
    let t = Transform { translation: Vec3::ONE, rotation_deg: Vec3::new(0.0, 390.0, 0.0), scale: Vec3::splat(3.0) };
    assert_eq!(map.set_animation_key(at, tor, 500.0, key_pose(&t)).unwrap(), 1);
    let keys = &at.get(map.animation().unwrap()).unwrap().track(4).unwrap().keys;
    assert_eq!(keys.iter().map(|k| k.pose.scale.unwrap()[0]).collect::<Vec<_>>(), [1.0, 3.0, 1.0]);
    assert!((keys[1].pose.rotation.unwrap()[1].to_degrees() - 30.0).abs() < 1e-3);
    assert!(map.undo() && !map.can_undo());

    let new = map.add_clip("tor", "zu", 200.0).unwrap();
    assert_eq!(new, ClipRef { set: 0, clip: 1 });
    assert!(map.add_clip("tor", "zu", 200.0).is_err(), "Name vergeben");
    map.remove_clip(new).unwrap();
    map.remove_clip(at).unwrap();
    assert!(map.animation().unwrap().sets.is_empty());
}

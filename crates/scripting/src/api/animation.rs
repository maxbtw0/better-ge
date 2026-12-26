//! Animationen der i3d (`.i3d.anim`). Zeiten in Millisekunden, Winkel in Grad, Werte lokal zum Parent wie bei
//! `getTranslation` usw. Ein Clip wird über seinen Namen angesprochen, bei Bedarf mit `set`.

use pyo3::types::PyDict;
use scene::animation::anim::{Pose, Track};
use scene::animation::{key_pose, posed, ClipRef};

use super::*;

fn clip_ref(c: &mut Context<'_>, clip: &str, set: Option<&str>) -> PyResult<ClipRef> {
    let a = c.map.open_animation().map_err(err)?;
    a.and_then(|a| ClipRef::find(a, clip, set)).ok_or_else(|| PyValueError::new_err(format!("Clip “{clip}” does not exist")))
}

/// nodeId des Nodes und seine Spur im Clip.
fn track<'a>(c: &'a Context<'_>, at: ClipRef, n: NodeId) -> PyResult<(u32, &'a Track)> {
    let id = c.map.node_id_attr(n);
    let clip = c.map.animation().and_then(|a| at.get(a));
    id.and_then(|id| Some((id, clip?.track(id)?))).ok_or_else(|| PyValueError::new_err(format!("{} has no keyframes in this clip", c.map.name(n))))
}

/// Index des Keys bei `time`, auf 0,01 ms genau (Dateien enthalten Drittel-Millisekunden).
fn key_at(t: &Track, time: f32) -> PyResult<usize> {
    let near = |k: &scene::animation::anim::Key| (k.time - time).abs() <= 0.01f32.max(time.abs() * 1e-6);
    t.keys.iter().position(near).ok_or_else(|| PyValueError::new_err(format!("No keyframe at {time} ms")))
}

/// Alle Clips als `(Set, Clip, Dauer)`.
#[pyfunction(name = "getAnimationClips")]
fn get_animation_clips() -> PyResult<Vec<(String, String, f32)>> {
    ctx(|c| {
        let a = c.map.open_animation().map_err(err)?;
        let sets = a.iter().flat_map(|a| &a.sets);
        Ok(sets.flat_map(|s| s.clips.iter().map(|c| (s.name.clone(), c.name.clone(), c.duration))).collect())
    })
}

/// Leeren Clip anlegen; das Set entsteht bei Bedarf.
#[pyfunction(name = "createAnimationClip")]
#[pyo3(signature = (clip, duration, set="characterSet"))]
fn create_animation_clip(clip: &str, duration: f32, set: &str) -> PyResult<()> {
    ctx(|c| c.map.add_clip(set, clip, duration).map(|_| ()).map_err(err))
}

#[pyfunction(name = "deleteAnimationClip")]
#[pyo3(signature = (clip, set=None))]
fn delete_animation_clip(clip: &str, set: Option<&str>) -> PyResult<()> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        c.map.remove_clip(at).map_err(err)
    })
}

/// Dauer ändern; die Keyframes bleiben an ihren Zeiten.
#[pyfunction(name = "setAnimationClipDuration")]
#[pyo3(signature = (clip, duration, set=None))]
fn set_animation_clip_duration(clip: &str, duration: f32, set: Option<&str>) -> PyResult<()> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        c.map
            .edit_clip(at, t!("Clip duration"), |c| {
                c.duration = duration;
                Ok(())
            })
            .map_err(err)
    })
}

/// Nodes mit Keyframes im Clip. Spuren, deren Node in der Szene fehlt, sind nicht dabei.
#[pyfunction(name = "getAnimatedNodes")]
#[pyo3(signature = (clip, set=None))]
fn get_animated_nodes(clip: &str, set: Option<&str>) -> PyResult<Vec<usize>> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        let clip = c.map.animation().and_then(|a| at.get(a)).expect("gefunden");
        let nodes = c.map.bind_clip(clip);
        Ok(clip.tracks.iter().filter_map(|t| Some(nodes.node(t.node_id)?.index())).collect())
    })
}

/// Keyframes eines Nodes als dicts mit `time` und den animierten Werten `translation`, `rotation`, `scale`.
#[pyfunction(name = "getKeyframes")]
#[pyo3(signature = (clip, n, set=None))]
fn get_keyframes(py: Python<'_>, clip: &str, n: usize, set: Option<&str>) -> PyResult<Vec<Py<PyDict>>> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        let n = node(c, n)?;
        let Ok((_, t)) = track(c, at, n) else { return Ok(Vec::new()) };
        t.keys
            .iter()
            .map(|k| {
                let d = PyDict::new(py);
                d.set_item("time", k.time)?;
                let v = posed(Transform::IDENTITY, &k.pose);
                for (name, set, v) in [
                    ("translation", k.pose.translation.is_some(), v.translation),
                    ("rotation", k.pose.rotation.is_some(), v.rotation_deg),
                    ("scale", k.pose.scale.is_some(), v.scale),
                ] {
                    if set {
                        d.set_item(name, v3(v))?;
                    }
                }
                Ok(d.unbind())
            })
            .collect()
    })
}

/// Keyframe setzen oder ändern. Ohne Werte gilt die aktuelle Position und Drehung des Nodes.
#[pyfunction(name = "setKeyframe")]
#[pyo3(signature = (clip, n, time, translation=None, rotation=None, scale=None, set=None))]
fn set_keyframe(clip: &str, n: usize, time: f32, translation: Option<V3>, rotation: Option<V3>, scale: Option<V3>, set: Option<&str>) -> PyResult<()> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        let n = node(c, n)?;
        let mut t = c.map.local_transform(n);
        let given = translation.is_some() || rotation.is_some() || scale.is_some();
        for (field, value) in [(&mut t.translation, translation), (&mut t.rotation_deg, rotation), (&mut t.scale, scale)] {
            if let Some(v) = value {
                *field = v.into();
            }
        }
        let all = key_pose(&t);
        let scaled = c.map.node_id_attr(n).and_then(|id| at.get(c.map.animation()?)?.track(id)?.keys.first()?.pose.scale).is_some();
        let pose = Pose {
            translation: all.translation.filter(|_| !given || translation.is_some()),
            rotation: all.rotation.filter(|_| !given || rotation.is_some()),
            scale: all.scale.filter(|_| scale.is_some() || !given && scaled),
        };
        c.map.set_animation_key(at, n, time, pose).map(|_| ()).map_err(err)
    })
}

#[pyfunction(name = "moveKeyframe")]
#[pyo3(signature = (clip, n, time, newTime, set=None))]
fn move_keyframe(clip: &str, n: usize, time: f32, newTime: f32, set: Option<&str>) -> PyResult<()> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        let n = node(c, n)?;
        let (id, t) = track(c, at, n)?;
        let i = key_at(t, time)?;
        c.map.edit_clip(at, t!("Move keyframe"), |c| Ok(c.track_mut(id).expect("gefunden").move_key(i, newTime).map(|_| ())?)).map_err(err)
    })
}

/// Einen Keyframe löschen, ohne `time` alle des Nodes.
#[pyfunction(name = "deleteKeyframe")]
#[pyo3(signature = (clip, n, time=None, set=None))]
fn delete_keyframe(clip: &str, n: usize, time: Option<f32>, set: Option<&str>) -> PyResult<()> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        let n = node(c, n)?;
        let (id, t) = track(c, at, n)?;
        let index = time.map(|time| key_at(t, time)).transpose()?;
        c.map
            .edit_clip(at, t!("Delete keyframe"), |c| {
                match index {
                    Some(i) => c.remove_key(id, i).map(|_| ())?,
                    None => c.tracks.retain(|t| t.node_id != id),
                }
                Ok(())
            })
            .map_err(err)
    })
}

/// Lage aller animierten Nodes zu einer Zeit als `(Node, Translation, Rotation, Skalierung)`. Die Szene bleibt unverändert.
#[pyfunction(name = "getAnimationPose")]
#[pyo3(signature = (clip, time, set=None))]
fn get_animation_pose(clip: &str, time: f32, set: Option<&str>) -> PyResult<Vec<(usize, V3, V3, V3)>> {
    ctx(|c| {
        let at = clip_ref(c, clip, set)?;
        let clip = c.map.animation().and_then(|a| at.get(a)).expect("gefunden");
        let poses = c.map.clip_pose(clip, &c.map.bind_clip(clip), time);
        Ok(poses.into_iter().map(|(n, t, _)| (n.index(), v3(t.translation), v3(t.rotation_deg), v3(t.scale))).collect())
    })
}

functions!(
    get_animation_clips, create_animation_clip, delete_animation_clip, set_animation_clip_duration, get_animated_nodes, get_keyframes, set_keyframe,
    move_keyframe, delete_keyframe, get_animation_pose,
);

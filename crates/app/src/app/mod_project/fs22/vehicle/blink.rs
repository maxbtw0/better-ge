//! FS22 uses angular speed for glow and a different time origin for vehicle lights.
use super::*;
use std::f64::consts::TAU;

fn param(doc: &Document, m: NodeId, key: &str) -> Option<NodeId> {
    doc.children(m)
        .find(|&n| doc.tag(n) == "CustomParameter" && doc.get_raw(n, "name") == Some(key))
}

fn add(doc: &mut Document, m: NodeId, name: &str, value: &str) -> Result<()> {
    let n = doc.create_element_with("CustomParameter", &[("name", name), ("value", value)]);
    doc.append_child(m, n)?;
    Ok(())
}

fn timing([x, y, z]: [f64; 3], speed: Option<f64>) -> (f64, f64) {
    let frequency = speed.unwrap_or(7.) * z / TAU;
    let phase = if speed.is_some() {
        x - frequency * y
    } else {
        frequency * (TAU * x - y)
    };
    (frequency, phase.rem_euclid(1.))
}

fn values(doc: &Document, n: NodeId) -> Option<Vec<f64>> {
    doc.get_raw(n, "value")?
        .split_whitespace()
        .map(|s| s.parse::<f64>().ok().filter(|x| x.is_finite()))
        .collect()
}

fn migrate(
    doc: &mut Document,
    m: NodeId,
    vehicle: Option<bool>,
    log: &mut Vec<String>,
) -> Result<()> {
    let offset = param(doc, m, "blinkOffset");
    let speed = param(doc, m, "blinkSpeed");
    let multi = doc.get_raw(m, "customShaderVariation") == Some("staticLight_multiBlink");
    let slide = doc.get_raw(m, "customShaderVariation") == Some("staticLight_slide");
    let name = doc.get_raw(m, "name").unwrap_or("?").to_owned();
    if ["blinkSimple", "blinkMulti", "lightTypeBitMask"]
        .iter()
        .any(|key| param(doc, m, key).is_some())
    {
        return Ok(());
    }
    let mut xyz = if vehicle.is_some() {
        [0., 0., 1.]
    } else {
        [1., 0., 1.]
    };
    if let Some(n) = offset {
        let Some(v) = values(doc, n).filter(|v| v.len() >= 3) else {
            return Ok(());
        };
        xyz.copy_from_slice(&v[..3]);
    }
    let rate = if vehicle.is_none() {
        Some(if let Some(n) = speed {
            let Some(v) = values(doc, n).and_then(|v| v.first().copied()) else {
                return Ok(());
            };
            v
        } else {
            7.
        })
    } else {
        None
    };
    if vehicle != Some(false) {
        let (key, value, mask) = if multi {
            let [ticks, pause, rate] = xyz;
            if ticks < 1. || pause < 0. || xyz.iter().any(|v| *v > 100.) || rate <= 0. {
                log.push(format!("Prüfen – {name} · ungültige Mehrfachimpulse"));
                return Ok(());
            }
            ("blinkMulti", format!("{ticks} {pause} {rate} 0"), "2")
        } else {
            let (hz, phase) = timing(xyz, rate);
            if !(0.0..=100.0).contains(&hz) || !phase.is_finite() {
                return Ok(());
            }
            ("blinkSimple", format!("{hz:.9} {phase:.9}"), if slide { "3" } else { "1" })
        };
        add(doc, m, key, &value)?;
        if vehicle.is_some() {
            add(doc, m, "lightTypeBitMask", mask)?;
        }
        let note = if vehicle.is_none() {
            " · Glow-Helligkeitskurve im Spiel prüfen"
        } else {
            ""
        };
        log.push(format!("Blinklicht · {name} · {key} {value}{note}"));
    }
    if let Some(n) = offset {
        doc.remove(n)?;
    }
    if let Some(n) = speed.filter(|_| vehicle.is_none()) {
        doc.remove(n)?;
    }
    Ok(())
}

/// Pulse, pause, speed and offset for `multiBlinkParameters` if part of the
/// lamp flashes. FS22 selected that with V coordinates below -1.
pub(in super::super) fn flash(doc: &Document, shape: NodeId, mesh: &Mesh) -> Option<String> {
    let uv = mesh.uvs[0].as_ref()?;
    let flashes = |f: &[u32]| f.iter().map(|&i| uv[i as usize][1]).sum::<f32>() / 3.0 < -1.0;
    if !mesh.indices_u32().chunks_exact(3).any(flashes) {
        return None;
    }
    let id = doc.get_raw(shape, "materialIds")?.trim();
    let m = doc.iter_tag("Material").find(|&m| doc.get_raw(m, "materialId") == Some(id))?;
    let multi = match doc.get_raw(m, "customShaderVariation")? {
        "staticLight" => false,
        "staticLight_multiBlink" => true,
        _ => return None,
    };
    let mut xyz = [0., 0., 1.];
    if let Some(n) = param(doc, m, "blinkOffset") {
        xyz.copy_from_slice(values(doc, n)?.get(..3)?);
    }
    let round = |v: f64| (v * 1e4).round() / 1e4;
    if multi {
        return Some(format!("{} {} {} 0", xyz[0], xyz[1], round(xyz[2])));
    }
    // The FS22 wave is lit for 60 % of the time. Two such lamps in one place, as
    // on many trucks, look steady with the brightness of FS25. Its own lamps
    // flash twice and pause, a faster FS22 lamp keeps the faster pulse.
    let (hz, _) = timing(xyz, None);
    (hz > 0.).then(|| format!("2 5 {} 0", (hz * 9.).round().clamp(30., 60.)))
}

pub(super) fn vehicle(
    doc: &mut Document,
    m: NodeId,
    blinking: bool,
    log: &mut Vec<String>,
) -> Result<()> {
    migrate(doc, m, Some(blinking), log)
}

pub(super) fn glow(doc: &mut Document, log: &mut Vec<String>) -> Result<()> {
    let shaders = doc
        .iter_tag("File")
        .filter(|&n| doc.get_raw(n, "filename") == Some("$data/shaders/glowShader.xml"))
        .filter_map(|n| doc.get_raw(n, "fileId"))
        .collect::<Vec<_>>();
    let mats = doc
        .iter_tag("Material")
        .filter(|&m| {
            doc.get_raw(m, "customShaderId")
                .is_some_and(|id| shaders.contains(&id))
                && matches!(
                    doc.get_raw(m, "customShaderVariation"),
                    Some("staticLight" | "blink")
                )
                && (param(doc, m, "blinkSpeed").is_some() || param(doc, m, "blinkOffset").is_some())
        })
        .collect::<Vec<_>>();
    for m in mats {
        migrate(doc, m, None, log)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phase_and_frequency_match_over_time() {
        for speed in [None, Some(7.), Some(3.5)] {
            let [x, y, z] = [0.25, 1.3, 1.5];
            let (hz, phase) = timing([x, y, z], speed);
            for frame in 0..1200 {
                let t = frame as f64 / 60.;
                let old = if let Some(rate) = speed {
                    rate * z * (t - y) + TAU * x
                } else {
                    7. * z * (t + TAU * x - y)
                };
                assert!((old.cos() - ((hz * t + phase) * TAU).cos()).abs() < 1e-10);
            }
        }
    }

    // staticLight_slide: FS22 sweeps with 3.5 * z * (t + TAU * x - y) / PI - 0.3,
    // FS25 with blinkSimple.x * t + blinkSimple.y - 0.3 and light type 3.
    #[test]
    fn slide_keeps_the_sweep_position() -> Result<()> {
        let mut doc = Document::parse(
            r#"<Material customShaderVariation="staticLight_slide"><CustomParameter name="blinkOffset" value="0.25 1.3 1.5 0"/></Material>"#,
        )?;
        let m = doc.root();
        vehicle(&mut doc, m, true, &mut vec![])?;
        assert_eq!(
            doc.get_raw(param(&doc, m, "lightTypeBitMask").unwrap(), "value"),
            Some("3")
        );
        let v = values(&doc, param(&doc, m, "blinkSimple").unwrap()).unwrap();
        for frame in 0..1200 {
            let t = frame as f64 / 60.;
            let old = 3.5 * 1.5 * (t + TAU * 0.25 - 1.3) / std::f64::consts::PI;
            let diff = (old - (v[0] * t + v[1])).rem_euclid(1.);
            assert!(diff.min(1. - diff) < 1e-6, "{t} {diff}");
        }
        Ok(())
    }

    #[test]
    fn multi_blink_preserves_ticks_and_pause() -> Result<()> {
        let mut doc = Document::parse(
            r#"<Material customShaderVariation="staticLight_multiBlink"><CustomParameter name="blinkOffset" value="2 5 50 0"/></Material>"#,
        )?;
        let m = doc.root();
        vehicle(&mut doc, m, true, &mut vec![])?;
        assert_eq!(
            doc.get_raw(param(&doc, m, "blinkMulti").unwrap(), "value"),
            Some("2 5 50 0")
        );
        assert_eq!(
            doc.get_raw(param(&doc, m, "lightTypeBitMask").unwrap(), "value"),
            Some("2")
        );
        assert!(param(&doc, m, "blinkSimple").is_none());
        Ok(())
    }
}

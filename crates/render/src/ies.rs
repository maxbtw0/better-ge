//! Relative Type-C photometry for the viewport. 16 azimuths x 32 polar angles, packed as UNORM8.
pub type Profile = [[u32; 4]; 32];

pub fn read_ies(path: &std::path::Path) -> Option<std::sync::Arc<Profile>> {
    if path.metadata().ok()?.len() > 4_000_000 {
        return None;
    }
    parse(&std::fs::read_to_string(path).ok()?).map(std::sync::Arc::new)
}

fn parse(text: &str) -> Option<Profile> {
    let mut lines = text.lines();
    if lines.find(|l| l.trim().starts_with("TILT="))?.trim() != "TILT=NONE" {
        return None;
    }
    let data: Vec<f32> = lines
        .flat_map(str::split_ascii_whitespace)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if data.len() < 13 || data[5] != 1. || !data.iter().all(|n| n.is_finite()) {
        return None;
    }
    let (nv, nh) = (data[3] as usize, data[4] as usize);
    if !(2..=4096).contains(&nv) || !(1..=4096).contains(&nh) {
        return None;
    }
    let vertical = data.get(13..13 + nv)?;
    let horizontal = data.get(13 + nv..13 + nv + nh)?;
    let start = 13 + nv + nh;
    let values = data.get(start..start + nv * nh)?;
    let peak = values.iter().copied().fold(0.0f32, f32::max);
    if peak <= 0.
        || horizontal[0] != 0.
        || [horizontal, vertical]
            .iter()
            .any(|a| a.windows(2).any(|p| p[0] >= p[1]))
    {
        return None;
    }
    let interpolate = |angles: &[f32], angle: f32| {
        let b = angles.partition_point(|&v| v < angle).min(angles.len() - 1);
        let a = b.saturating_sub(1);
        (
            a,
            b,
            if a == b {
                0.
            } else {
                (angle - angles[a]) / (angles[b] - angles[a])
            },
        )
    };
    let mut bytes = [0u8; 512];
    for az in 0..16 {
        let mut h = az as f32 * 22.5;
        if horizontal[nh - 1] <= 180. {
            h = h.min(360. - h);
        }
        if horizontal[nh - 1] <= 90. {
            h = h.min(180. - h);
        }
        let (a, b, f) = interpolate(horizontal, h);
        for el in 0..32 {
            let v = el as f32 * 180. / 31.;
            if v < vertical[0] || v > vertical[nv - 1] {
                continue;
            }
            let (c, d, g) = interpolate(vertical, v);
            let row = |i: usize| values[i * nv + c] * (1. - g) + values[i * nv + d] * g;
            bytes[az * 32 + el] = ((row(a) * (1. - f) + row(b) * f) / peak * 255.).round() as u8;
        }
    }
    Some(bytemuck::cast(bytes))
}

#[test]
fn profile_mirrors_quadrants_and_rejects_truncation() {
    let text = "TILT=NONE\n1 1 1 2 2 1 2 0 0 0 1 1 1 0 90 0 90 100 100 100 0";
    let profile = parse(text).unwrap();
    let b = bytemuck::bytes_of(&profile);
    assert_eq!(b[15], 255);
    assert!(b[4 * 32 + 15] < 10);
    assert_eq!(b[4 * 32 + 15], b[12 * 32 + 15]);
    assert_eq!(b[31], 0);
    assert!(parse(text.trim_end_matches('0')).is_none());
}

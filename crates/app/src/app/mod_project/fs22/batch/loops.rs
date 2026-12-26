//! FS22 GLS v14: shorten only oversized Vorbis loops, without transcoding.
//! Keep RPM ranges, the original packets and the trailing transition data.
use super::*;
const LIMIT: u64 = 524287;

fn word(data: &[u8], pos: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?) as usize)
}

fn shorten(data: &[u8], samples: usize) -> Option<(Vec<u8>, u32)> {
    let mut pos = 0;
    let mut cut = None;
    let mut last = 0;
    while pos < data.len() {
        let page = data.get(pos..pos + 27)?;
        if &page[..5] != b"OggS\x00" {
            return None;
        }
        let count = page[26] as usize;
        let sizes = data.get(pos + 27..pos + 27 + count)?;
        let end = pos + 27 + count + sizes.iter().map(|&s| s as usize).sum::<usize>();
        if end > data.len() {
            return None;
        }
        last = u64::from_le_bytes(page[6..14].try_into().ok()?);
        if (1..=LIMIT).contains(&last) && sizes.last() != Some(&255) {
            cut = Some((pos, end, last as u32));
        }
        pos = end;
    }
    if last != samples as u64 {
        return None;
    }
    let (start, end, frames) = cut?;
    let mut out = data[..end].to_vec();
    out[start + 5] |= 4; // last complete page becomes end-of-stream
    out[start + 22..start + 26].fill(0);
    let mut crc = 0u32;
    for &byte in &out[start..] {
        crc ^= (byte as u32) << 24;
        for _ in 0..8 {
            crc = if crc >> 31 != 0 {
                (crc << 1) ^ 0x04c11db7
            } else {
                crc << 1
            };
        }
    }
    out[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
    Some((out, frames))
}

fn rewrite(raw: &[u8], trim: bool) -> Option<(Vec<u8>, usize)> {
    if !raw.starts_with(b" slg\x0e\0\0\0") || word(raw, 8)? != 2 {
        return None;
    }
    let mut pos = 56;
    let mut out = raw.get(..pos)?.to_vec();
    let mut changed = 0;
    for _ in 0..word(raw, 48)? {
        let samples = word(raw, pos + 16)?;
        let end = pos + 24 + word(raw, pos + 20)?;
        let audio = raw.get(pos + 24..end)?;
        if !audio.starts_with(b"OggS") {
            return None;
        }
        out.extend_from_slice(&raw[pos..pos + 16]);
        let (data, frames) = if trim && samples as u64 > LIMIT {
            changed += 1;
            shorten(audio, samples)?
        } else {
            (audio.to_vec(), samples as u32)
        };
        out.extend_from_slice(&frames.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        pos = end;
    }
    out.extend_from_slice(&raw[pos..]);
    Some((out, changed))
}

pub(super) fn convert(
    xml: &Document,
    root: &Path,
    changes: &mut BTreeMap<PathBuf, Vec<u8>>,
    log: &mut Vec<String>,
) -> Result<()> {
    for n in xml.iter_tag("motor") {
        let Some(name) = xml
            .get_raw(n, "file")
            .filter(|s| !s.starts_with('$') && s.ends_with(".gls"))
        else {
            continue;
        };
        let src = local(root, name)?;
        let rel = src.strip_prefix(root)?;
        if changes.contains_key(rel) {
            continue;
        }
        let raw = fs::read(&src)?;
        let Some((roundtrip, _)) = rewrite(&raw, false) else {
            log.push(t!("Check – unknown GLS structure {name}"));
            continue;
        };
        if roundtrip != raw {
            return Err(t!("GLS roundtrip is not byte-identical").into());
        }
        let Some((converted, count)) = rewrite(&raw, true) else {
            log.push(t!("Check – GLS {name} cannot be shortened safely"));
            continue;
        };
        if count > 0 {
            if rewrite(&converted, true) != Some((converted.clone(), 0)) {
                return Err(t!("Invalid GLS output").into());
            }
            log.push(t!("{name} – {count} overlong loops shortened to complete Ogg pages. Check the transitions in the game."));
            changes.insert(rel.to_owned(), converted);
        }
    }
    Ok(())
}

pub(super) fn import(raw: &[u8]) -> Result<Vec<u8>> {
    let (roundtrip, _) = rewrite(raw, false).ok_or(t!("Unknown GLS format"))?;
    if roundtrip != raw {
        return Err(t!("GLS roundtrip is not byte-identical").into());
    }
    let (out, _) = rewrite(raw, true).ok_or(t!("GLS cannot be shortened safely"))?;
    if rewrite(&out, true) != Some((out.clone(), 0)) {
        return Err(t!("Invalid GLS output").into());
    }
    Ok(out)
}

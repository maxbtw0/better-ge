//! Analysis of `cm` attachments. `pack out.bin <path>...` collects all distinct ones below files/directories,
//! `check in.bin [out.jsonl]` cooks them again and compares (optionally dumping the mismatches).
use std::io::Write;

type V3 = [f32; 3];
fn walk(p: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if p.is_dir() {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            walk(&e.path(), out);
        }
    } else if p.to_string_lossy().ends_with(".i3d.shapes") {
        out.push(p.into());
    }
}
fn arr(v: &[V3]) -> String {
    let s: Vec<String> = v.iter().map(|p| format!("[{:?},{:?},{:?}]", p[0], p[1], p[2])).collect();
    format!("[{}]", s.join(","))
}
fn faces(h: &collision::hull::ConvexHull) -> String {
    let f = |&f: &i32| {
        let f = f as usize;
        let (mut poly, mut e) = (Vec::new(), f);
        loop {
            poly.push(h.edge_source(e));
            e = h.next_edge_of_face(e);
            if e == f {
                return format!("{poly:?}");
            }
        }
    };
    h.faces.iter().map(f).collect::<Vec<_>>().join(",")
}
fn verts(d: &[u8]) -> Vec<V3> {
    d.chunks_exact(12).map(|c| [0, 1, 2].map(|k| f32::from_le_bytes(c[4 * k..4 * k + 4].try_into().unwrap()))).collect()
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "pack" {
        let mut w = std::io::BufWriter::new(std::fs::File::create(&args[1]).unwrap());
        let mut files = Vec::new();
        args[2..].iter().for_each(|a| walk(std::path::Path::new(a), &mut files));
        let mut seen = std::collections::HashSet::new();
        for p in files {
            let Ok(file) = shapes::ShapesFile::load(&p) else { continue };
            for m in file.meshes() {
                for a in m.attachments().iter().filter(|a| a.flags == 2 && a.data[..4] == *b"cm\x04\x00") {
                    if !seen.insert(a.data.clone()) {
                        continue;
                    }
                    let name = format!("{}|{}", p.file_name().unwrap().to_string_lossy(), m.name);
                    let pos: Vec<u8> = m.positions.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
                    for part in [name.as_bytes(), &pos, &a.data] {
                        w.write_all(&(part.len() as u32).to_le_bytes()).unwrap();
                        w.write_all(part).unwrap();
                    }
                }
            }
        }
        eprintln!("{} cm", seen.len());
        return;
    }
    let data = std::fs::read(&args[1]).unwrap();
    let mut o = 0;
    let mut part = || {
        let n = u32::from_le_bytes(data[o..o + 4].try_into().unwrap()) as usize;
        o += 4 + n;
        &data[o - n..o]
    };
    let mut out = args.get(2).map(|p| std::io::BufWriter::new(std::fs::File::create(p).unwrap()));
    let (mut n, mut same, mut margin, mut set) = (0, 0, 0, 0);
    let total = data.len();
    let mut read = 0;
    while read < total {
        let (name, pos, d) = (part(), part(), part());
        read += 12 + name.len() + pos.len() + d.len();
        let (pos, ge) = (verts(pos), verts(&d[64..]));
        let c = collision::cm::cook(&pos);
        let ge_margin = f32::from_le_bytes(d[8..12].try_into().unwrap());
        n += 1;
        same += (c.vertices == ge) as usize;
        margin += (c.margin == ge_margin) as usize;
        let sorted = |v: &[V3]| { let mut b: Vec<[u32; 3]> = v.iter().map(|p| p.map(f32::to_bits)).collect(); b.sort(); b };
        set += (sorted(&c.vertices) == sorted(&ge)) as usize;
        if let Some(w) = &mut out {
            let h = collision::hull::compute(&collision::simplify::drop_close_points(&pos), collision::cm::SHRINK, collision::cm::SHRINK_CLAMP);
            let vol = f32::from_le_bytes(d[12..16].try_into().unwrap());
            writeln!(w, "{{\"name\":{:?},\"margin\":{ge_margin:?},\"our_margin\":{:?},\"vol\":{vol:?},\"our_vol\":{:?},\"ge\":{},\"ours\":{},\"shrunk\":{},\"faces\":[{}],\"pos\":{}}}",
                String::from_utf8_lossy(name), c.margin, c.volume, arr(&ge), arr(&c.vertices), arr(&h.vertices), faces(&h), if pos.len() < 400 { arr(&pos) } else { "[]".into() }).unwrap();
        }
    }
    println!("{n} cm: Vertices gleich {same}, als Menge gleich {set}, Margin gleich {margin}");
}

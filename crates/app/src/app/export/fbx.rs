//! Binary FBX 7.4. Control points are already in world space (Y up, metres).
use super::*;

enum Prop<'a> {
    I(i32),
    L(i64),
    S(&'a str),
    D(f64),
    Floats(&'a [f32]),
    Faces(&'a [u32]),
}
use Prop::*;

struct File(Vec<u8>);
impl File {
    fn u32(&mut self, v: usize) {
        self.0.extend((v as u32).to_le_bytes())
    }
    fn array(&mut self, tag: u8, len: usize, width: usize) {
        self.0.push(tag);
        self.u32(len);
        self.u32(0);
        self.u32(len * width);
    }
    fn node(&mut self, name: &str, props: &[Prop], children: impl FnOnce(&mut Self)) {
        let start = self.0.len();
        self.u32(0);
        self.u32(props.len());
        self.u32(0);
        self.0.push(name.len() as u8);
        self.0.extend(name.as_bytes());
        let pos = self.0.len();
        for p in props {
            match p {
                I(v) => {
                    self.0.push(b'I');
                    self.0.extend(v.to_le_bytes())
                }
                L(v) => {
                    self.0.push(b'L');
                    self.0.extend(v.to_le_bytes())
                }
                D(v) => {
                    self.0.push(b'D');
                    self.0.extend(v.to_le_bytes())
                }
                S(v) => {
                    self.0.push(b'S');
                    self.u32(v.len());
                    self.0.extend(v.as_bytes())
                }
                Floats(values) => {
                    self.array(b'd', values.len(), 8);
                    for &v in *values {
                        self.0.extend(f64::from(v).to_le_bytes())
                    }
                }
                Faces(values) => {
                    self.array(b'i', values.len(), 4);
                    for (i, &v) in values.iter().enumerate() {
                        self.0.extend(if i % 3 == 2 { !v } else { v }.to_le_bytes())
                    }
                }
            }
        }
        let end = self.0.len();
        children(self);
        if self.0.len() != end {
            self.0.extend([0; 13])
        }
        let offset = self.0.len() as u32;
        self.0[start..start + 4].copy_from_slice(&offset.to_le_bytes());
        self.0[start + 8..start + 12].copy_from_slice(&((end - pos) as u32).to_le_bytes());
    }
    fn leaf(&mut self, name: &str, props: &[Prop]) {
        self.node(name, props, |_| {})
    }
    fn geometry(&mut self, m: &Mesh) {
        self.leaf("GeometryVersion", &[I(124)]);
        self.leaf("Vertices", &[Floats(m.positions.as_flattened())]);
        self.leaf("PolygonVertexIndex", &[Faces(&m.indices)]);
        let mut layers = Vec::new();
        for (layer, tag, data) in [
            ("LayerElementNormal", "Normals", m.normals.as_flattened()),
            ("LayerElementUV", "UV", m.uv.as_flattened()),
        ] {
            if data.is_empty() {
                continue;
            }
            layers.push(layer);
            self.node(layer, &[I(0)], |f| {
                f.leaf("Version", &[I(101)]);
                f.leaf("Name", &[S(tag)]);
                f.leaf("MappingInformationType", &[S("ByVertice")]);
                f.leaf("ReferenceInformationType", &[S("Direct")]);
                f.leaf(tag, &[Floats(data)]);
            });
        }
        self.node("Layer", &[I(0)], |f| {
            f.leaf("Version", &[I(100)]);
            for layer in layers {
                f.node("LayerElement", &[], |f| {
                    f.leaf("Type", &[S(layer)]);
                    f.leaf("TypedIndex", &[I(0)]);
                });
            }
        });
    }
}
pub(super) fn write(meshes: &[Mesh], out: &mut impl Write) -> Result<()> {
    let mut f = File(b"Kaydara FBX Binary  \0\x1a\0".to_vec());
    f.u32(7400);
    f.node("FBXHeaderExtension", &[], |f| {
        f.leaf("FBXHeaderVersion", &[I(1003)]);
        f.leaf("FBXVersion", &[I(7400)]);
        f.leaf("Creator", &[S("Better GE")]);
    });
    f.node("GlobalSettings", &[], |f| {
        f.leaf("Version", &[I(1000)]);
        f.node("Properties70", &[], |f| {
            for (name, value) in [
                ("UpAxis", 1),
                ("UpAxisSign", 1),
                ("FrontAxis", 2),
                ("FrontAxisSign", 1),
                ("CoordAxis", 0),
                ("CoordAxisSign", 1),
            ] {
                f.leaf("P", &[S(name), S("int"), S("Integer"), S(""), I(value)]);
            }
            f.leaf("P", &[S("UnitScaleFactor"), S("double"), S("Number"), S(""), D(100.)]);
        });
    });
    f.node("Definitions", &[], |f| {
        f.leaf("Version", &[I(100)]);
        f.leaf("Count", &[I(2 * meshes.len() as i32)]);
        for kind in ["Model", "Geometry"] {
            f.node("ObjectType", &[S(kind)], |f| f.leaf("Count", &[I(meshes.len() as i32)]));
        }
    });
    f.node("Objects", &[], |f| {
        for (i, m) in meshes.iter().enumerate() {
            let id = 2 * i as i64 + 1;
            f.node("Geometry", &[L(id), S(&format!("{}\0\x01Geometry", m.name)), S("Mesh")], |f| {
                f.geometry(m)
            });
            f.node("Model", &[L(id + 1), S(&format!("{}\0\x01Model", m.name)), S("Mesh")], |f| {
                f.leaf("Version", &[I(232)]);
                f.leaf("Properties70", &[]);
            });
        }
    });
    f.node("Connections", &[], |f| {
        for i in 0..meshes.len() {
            let id = 2 * i as i64 + 1;
            f.leaf("C", &[S("OO"), L(id), L(id + 1)]);
            f.leaf("C", &[S("OO"), L(id + 1), L(0)]);
        }
    });
    f.0.extend([0; 13]);
    f.0.extend([
        0xfa, 0xbc, 0xab, 0x09, 0xd0, 0xc8, 0xd4, 0x66, 0xb1, 0x76, 0xfb, 0x83, 0x1c, 0xf7, 0x26, 0x7e,
    ]);
    f.u32(0);
    f.0.resize(f.0.len() + 16 - f.0.len() % 16, 0);
    f.u32(7400);
    f.0.extend([0; 120]);
    f.0.extend([
        0xf8, 0x5a, 0x8c, 0x6a, 0xde, 0xf5, 0xd9, 0x7e, 0xec, 0xe9, 0x0c, 0xe3, 0x75, 0x8f, 0x29, 0x0b,
    ]);
    if f.0.len() > u32::MAX as usize {
        return Err(t!("FBX larger than 4 GiB").into());
    }
    out.write_all(&f.0)?;
    Ok(())
}

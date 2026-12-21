//! Cipher / container tests with synthetic data (no external files needed).

use shapes::cipher::{self, keystream_block, Cursor};
use shapes::*;

/// Reference values computed with research/i3dshapes/cipher.py (`keystream(seed, block, 1)[:4]`).
#[test]
fn keystream_matches_python_reference() {
    assert_eq!(keystream_block(207, 5)[..4], [0x940f4373, 0x2c592d04, 0x02146b9a, 0x270f560e]);
    assert_eq!(keystream_block(1, 0)[..4], [0x64b4096f, 0xc45723e3, 0x6d62c789, 0xf89ea501]);
}

#[test]
fn call_granularity_consumes_whole_blocks() {
    let mut c = Cursor::new(42);
    c.process(&mut [0u8; 4]);
    assert_eq!(c.block(), 1);
    c.process(&mut [0u8; 64]);
    assert_eq!(c.block(), 2);
    c.process(&mut [0u8; 65]);
    assert_eq!(c.block(), 4);
    c.process(&mut []);
    assert_eq!(c.block(), 4);
    // a 70-byte call == block 0 (64 bytes) + first 6 bytes of block 1
    let mut a = [0u8; 70];
    cipher::apply(42, 0, &mut a);
    let k1 = keystream_block(42, 1);
    assert_eq!(a[64..68], k1[0].to_le_bytes());
}

fn sample_mesh() -> Mesh {
    let mut m = Mesh {
        kind: MeshKind::Shape,
        name: "testCube_äö".into(),
        id: 7,
        bounding_sphere: Some([0.0, 0.5, 0.0, 1.0]),
        options: 0,
        vtx_compression: Some(0.0),
        subsets: vec![Subset { first_vertex: 0, num_vertices: 3, first_index: 0, num_indices: 3, uv_densities: vec![1.5] }],
        material_slots: Some(vec!["slot".into()]),
        indices: Indices::U16(vec![0, 1, 2]),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: Some(vec![[0.0, 0.0, 1.0]; 3]),
        tangents: None,
        uvs: [Some(vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]), None, None, None],
        colors: None,
        skin: None,
        generic: None,
        trailer: MeshTrailer::Attachments(vec![]),
        tail: vec![],
    };
    m.sync_options();
    assert_eq!(m.options, opt::NORMALS | opt::UV1);
    m
}

fn sample_file(seed: u8) -> ShapesFile {
    let mut f = ShapesFile::new(10, seed);
    f.entities.push(Entity::Mesh(sample_mesh()));
    f.entities.push(Entity::Spline(Spline {
        kind: SplineKind::Linear,
        name: "spline1".into(),
        id: 8,
        flags1: 1,
        points: vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]],
        flags2: Some(0),
        tail: vec![],
    }));
    f
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn seed0_is_plaintext() {
    let f = sample_file(0);
    let bytes = f.to_bytes().unwrap();
    assert_eq!(bytes[..4], [10, 0, 0, 0]);
    // entity count in plain little endian, name visible
    assert_eq!(bytes[4..8], 2i32.to_le_bytes());
    assert!(contains(&bytes, b"spline1"));
    let back = ShapesFile::from_bytes(&bytes).unwrap();
    assert_eq!(back, f);
}

#[test]
fn other_seed_encrypts_and_roundtrips() {
    let f = sample_file(207);
    let bytes = f.to_bytes().unwrap();
    assert_eq!(bytes[..4], [10, 0, 207, 0]);
    assert!(!contains(&bytes, b"spline1"));
    let back = ShapesFile::from_bytes(&bytes).unwrap();
    assert_eq!(back, f);
    // container roundtrip and re-seeding
    let raw = RawShapesFile::from_bytes(&bytes).unwrap();
    assert_eq!(raw.to_bytes().unwrap(), bytes);
    let reseeded = raw.to_bytes_with_seed(3).unwrap();
    let raw3 = RawShapesFile::from_bytes(&reseeded).unwrap();
    assert_eq!(raw3.seed, 3);
    assert_eq!(raw3.entities, raw.entities);
}

#[test]
fn index_width_follows_vertex_count() {
    let mut m = sample_mesh();
    // > 65536 vertices -> u32 indices on disk even when stored as U16
    let n = 0x10001;
    m.positions = vec![[0.0; 3]; n];
    m.normals = None;
    m.uvs = Default::default();
    m.subsets[0].uv_densities.clear();
    m.sync_options();
    let bytes = m.write(10).unwrap();
    let back = Mesh::parse(&bytes, MeshKind::Shape, 10).unwrap();
    assert!(matches!(back.indices, Indices::U32(_)));
    assert_eq!(&*back.indices_u32(), &[0, 1, 2]);
}

#[test]
fn version_5_has_no_uv_densities() {
    let m = sample_mesh();
    let sets = m.subsets[0].uv_densities.len();
    assert!(sets > 0);
    let mut old = m.clone();
    old.vtx_compression = None;
    old.material_slots = None;
    let (v5, v7) = (old.write(5).unwrap(), old.write(7).unwrap());
    assert_eq!(v7.len() - v5.len(), 4 * sets * m.subsets.len());
    let back = Mesh::parse(&v5, MeshKind::Shape, 5).unwrap();
    assert_eq!(back.indices, m.indices);
    assert_eq!(back.write(5).unwrap(), v5);
    // The derived densities allow saving in a newer version.
    assert!(back.write(10).is_ok());
}

#[test]
fn inconsistent_options_are_rejected() {
    let mut m = sample_mesh();
    m.normals = None;
    assert!(m.write(10).is_err());
    m.sync_options();
    assert!(m.write(10).is_ok());
}

#[test]
fn broken_input_does_not_panic() {
    let good = sample_file(5).to_bytes().unwrap();
    // every truncation must error (never panic)
    for n in 0..good.len() {
        assert!(ShapesFile::from_bytes(&good[..n]).is_err(), "truncated at {n} parsed");
    }
    // random byte flips: may parse or error, but must not panic
    let mut state = 0x1234_5678u32;
    for _ in 0..2000 {
        let mut b = good.clone();
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let i = 4 + (state as usize) % (b.len() - 4);
        b[i] ^= (state >> 24) as u8 | 1;
        let _ = ShapesFile::from_bytes(&b);
        // also feed garbage directly to the payload parser
        let _ = Mesh::parse(&b, MeshKind::Shape, 10);
        let _ = NavMesh::parse(&b, 10);
    }
    assert!(matches!(ShapesFile::from_bytes(&[1, 2, 3]), Err(Error::TooShort(3))));
    assert!(matches!(ShapesFile::from_bytes(&[0, 0, 0, 3]), Err(Error::UnsupportedVersion(3))));
}

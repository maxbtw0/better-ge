//! Collision filter flags and presets of GE's attribute panel ("Kollisionsfiltergruppe/-maske", "Voreinstellung").
//!
//! GE reads them from `<GE>/shared/collisionMaskFlags.xml` ("exported from script"). We load the file of the newest
//! installed GIANTS Editor so new flags/presets appear automatically, and fall back to [`CollisionFlags::builtin`]
//! (values of GE 10.0.14) when no installation is found. [V] names, bits and preset values from that file.

use std::path::{Path, PathBuf};

/// One named bit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollisionFlag {
    pub bit: u32,
    pub name: String,
    pub desc: String,
}

/// Named group/mask combination ("Voreinstellung").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollisionPreset {
    pub name: String,
    pub desc: String,
    pub group: u32,
    pub mask: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollisionFlags {
    pub flags: Vec<CollisionFlag>,
    /// `<defaultMask>` of the file.
    pub default_mask: u32,
    pub presets: Vec<CollisionPreset>,
    /// File the data came from (`None` = built-in table).
    pub source: Option<PathBuf>,
}

/// GE default of `collisionFilterGroup` / `collisionFilterMask` when the attribute is absent (GE panel of a new
/// rigid body shows `ff` for both) [H: omitted at this value; Basegame never writes 0xff explicitly].
pub const DEFAULT_FILTER: u32 = 0xff;

const BUILTIN_FLAGS: &[(u32, &str, &str)] = &[
    (0, "DEFAULT", "The default bit"),
    (1, "STATIC_OBJECT", "Static object"),
    (2, "CAMERA_BLOCKING", "Blocks the player camera from being inside"),
    (3, "GROUND_TIP_BLOCKING", "Blocks tipping on the ground beneath/above"),
    (4, "PLACEMENT_BLOCKING", "Blocks placing objects via construction"),
    (5, "AI_BLOCKING", "Blocks vehicle navigation map beneath/above"),
    (6, "PRECIPITATION_BLOCKING", "Masks all precipitation inside and below the collision"),
    (8, "TERRAIN", "Terrain without tip any or displacement"),
    (9, "TERRAIN_DELTA", "Tip anything"),
    (10, "TERRAIN_DISPLACEMENT", "Terrain displacement (tiretrack deformation)"),
    (11, "TREE", "A tree"),
    (12, "BUILDING", "A building"),
    (13, "ROAD", "A road"),
    (14, "AI_DRIVABLE", "Blocks vehicle navigation map at the vertical faces of the mesh if they are above the terrain"),
    (16, "VEHICLE", "A vehicle"),
    (17, "VEHICLE_FORK", "A vehicle fork tip for pallets or bales"),
    (18, "DYNAMIC_OBJECT", "A dynamic object"),
    (19, "TRAFFIC_VEHICLE", "A AI traffic vehicle"),
    (20, "PLAYER", "A player"),
    (21, "ANIMAL", "An Animal"),
    (22, "ANIMAL_POSITIONING", "For animal to walk on (position is raycast from above)"),
    (23, "ANIMAL_NAV_MESH_BLOCKING", "Area of the collision is excluded from generated nav meshes"),
    (24, "TRAFFIC_VEHICLE_BLOCKING", "Blocks AI traffic vehicles"),
    (28, "INTERACTABLE_TARGET", "An interactable trigger that the player can target"),
    (29, "TRIGGER", "A trigger"),
    (30, "FILLABLE", "A fillable node. For trailer fillNodes and unload triggers"),
    (31, "WATER", "A water plane"),
];

/// (name, desc, group, mask) of GE 10.0.14.
const BUILTIN_PRESETS: &[(&str, &str, u32, u32)] = &[
    ("VEHICLE", "Vehicle main collisions", 0x0001_0004, 0xfe3f_fb83),
    ("VEHICLE_NO_TIP_ANY", "Vehicle collision not colliding with terrain delta/tipany", 0x0001_0004, 0xfe3f_f983),
    ("EXACT_FILL_ROOT_NODE", "target shape for fill triggers and raycasts", 0x4000_0000, 0x2000_0000),
    ("FILL_TRIGGER", "trigger for shapes using the FILLABLE-flag in their collision group", 0x2000_0000, 0x4000_0000),
    ("VEHICLE_TRIGGER", "trigger for shapes using the VEHICLE-flag in their collision group", 0x2000_0000, 0x0001_0000),
    ("DYN_OBJECT_TRIGGER", "trigger for shapes using the DYNAMIC_OBJECT-flag in their collision group", 0x2000_0000, 0x0004_0000),
    ("PLAYER_TRIGGER", "trigger for player characters", 0x2000_0000, 0x0010_0000),
    ("PLAYER_VEHICLE_TRIGGER", "trigger for players and vehicles", 0x2000_0000, 0x0011_0000),
    ("WOOD_TRIGGER", "trigger for trees/logs", 0x2000_0000, 0x0000_0800),
    ("TREE", "", 0x0000_0830, 0xfe3f_fb83),
    ("FORK", "", 0x0002_0000, 0xfe3f_fb83),
    ("PALLET_FLOOR", "", 0x0001_0000, 0xfe3d_fb83),
    ("BALE", "", 0x0004_0000, 0xfe3d_fb83),
    ("TRAFFIC_VEHICLE", "", 0x0008_0024, 0x0037_0800),
    ("BUILDING", "", 0x0000_103c, 0xffff_fbff),
    ("PLACEABLE_BUILDING", "", 0x0000_1034, 0xffff_fbff),
    ("ROAD", "", 0x0000_601c, 0xffff_fbff),
    ("ROAD_BRIDGE", "", 0x0000_207c, 0xffff_fbff),
    ("WATER", "Collision used by water planes to make it interact with players and vehicles", 0x8000_0000, 0x0000_0001),
    ("STATIC_OBJECT", "", 0x0000_003e, 0xffff_fbff),
    ("DYNAMIC_OBJECT", "", 0x0004_003c, 0xfe3f_fb83),
    ("TIP_BLOCKING_COL", "", 0x0000_0008, 0x0000_0001),
    ("PLACEMENT_BLOCKING_COL", "", 0x0000_0010, 0x0000_0001),
    ("ANIMAL_POSITIONING_COL", "Collision used by animals in nav meshes to determine their y position/height", 0x0040_0000, 0x0000_0001),
    ("DEFAULT", "", 0, 0xfe3f_fb83),
];

impl CollisionFlags {
    /// Table of GE 10.0.14 (fallback without installation).
    pub fn builtin() -> Self {
        CollisionFlags {
            flags: BUILTIN_FLAGS.iter().map(|&(bit, n, d)| CollisionFlag { bit, name: n.into(), desc: d.into() }).collect(),
            default_mask: 0xfe3f_fb83,
            presets: BUILTIN_PRESETS
                .iter()
                .map(|&(n, d, group, mask)| CollisionPreset { name: n.into(), desc: d.into(), group, mask })
                .collect(),
            source: None,
        }
    }

    /// Parse `collisionMaskFlags.xml`. Presets name their bits with `<flag name>` or give `<mask value>`;
    /// a missing `<group>` is 0 (preset DEFAULT).
    pub fn parse(xml: &str) -> Result<Self, String> {
        let xml = xml.trim_start_matches('\u{feff}');
        let doc = i3dxml::Document::parse(xml).map_err(|e| format!("{e:?}"))?;
        let root = doc.root();
        if doc.tag(root) != "collisionMaskFlags" {
            return Err(format!("unerwartetes Wurzelelement <{}>", doc.tag(root)));
        }
        let mut out = CollisionFlags { flags: Vec::new(), default_mask: 0xfe3f_fb83, presets: Vec::new(), source: None };
        for c in doc.children(root) {
            match doc.tag(c) {
                "flag" => {
                    let bit = doc.get_raw(c, "bit").and_then(|b| b.trim().parse::<u32>().ok()).filter(|&b| b < 32);
                    let name = doc.get(c, "name").map(|s| s.to_string());
                    if let (Some(bit), Some(name)) = (bit, name) {
                        let desc = doc.get(c, "desc").map(|s| s.to_string()).unwrap_or_default();
                        out.flags.push(CollisionFlag { bit, name, desc });
                    }
                }
                "defaultMask" => {
                    let text: String = doc.child_nodes(c).iter().filter_map(|&t| doc.text(t)).collect();
                    if let Some(v) = crate::attributes::parse_hex(&text) {
                        out.default_mask = v;
                    }
                }
                _ => {}
            }
        }
        for c in doc.children(root).filter(|&c| doc.tag(c) == "preset") {
            let Some(name) = doc.get(c, "name").map(|s| s.to_string()) else { continue };
            let desc = doc.get(c, "desc").map(|s| s.to_string()).unwrap_or_default();
            let bits = |el| -> u32 {
                if let Some(v) = doc.get_raw(el, "value").and_then(crate::attributes::parse_hex) {
                    return v;
                }
                doc.children(el)
                    .filter(|&f| doc.tag(f) == "flag")
                    .filter_map(|f| doc.get(f, "name"))
                    .filter_map(|n| out.bit_of(&n))
                    .fold(0, |acc, b| acc | (1 << b))
            };
            let group = doc.children(c).find(|&e| doc.tag(e) == "group").map_or(0, bits);
            let mask = doc.children(c).find(|&e| doc.tag(e) == "mask").map_or(0, bits);
            out.presets.push(CollisionPreset { name, desc, group, mask });
        }
        if out.flags.is_empty() {
            return Err("keine <flag>-Einträge".into());
        }
        Ok(out)
    }

    /// Bit of a flag name.
    pub fn bit_of(&self, name: &str) -> Option<u32> {
        self.flags.iter().find(|f| f.name == name).map(|f| f.bit)
    }

    /// Flag of a bit (unnamed bits such as 7 return `None`).
    pub fn flag(&self, bit: u32) -> Option<&CollisionFlag> {
        self.flags.iter().find(|f| f.bit == bit)
    }

    /// Preset with exactly this group and mask (first in file order).
    pub fn preset_for(&self, group: u32, mask: u32) -> Option<&CollisionPreset> {
        self.presets.iter().find(|p| p.group == group && p.mask == mask)
    }

    /// Same game family as the built-in table: at least half of its flag names exist. GE installations of other
    /// GIANTS games (10.5.x = Project Motor Racing: GROUND, STATIC, DYNAMIC, …) are skipped this way.
    pub fn is_farming_flags(&self) -> bool {
        let builtin = Self::builtin();
        let known = builtin.flags.iter().filter(|b| self.bit_of(&b.name) == Some(b.bit)).count();
        known * 2 >= builtin.flags.len()
    }

    /// Load the file of the newest GIANTS Editor in `dirs` (directories that contain `GIANTS_Editor_*` folders)
    /// whose flags belong to Farming Simulator ([`Self::is_farming_flags`]); built-in table if there is none.
    pub fn load_installed(dirs: &[PathBuf]) -> Self {
        for file in installed_flag_files(dirs) {
            match std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| Self::parse(&t)) {
                Ok(mut f) if f.is_farming_flags() => {
                    f.source = Some(file);
                    return f;
                }
                _ => continue,
            }
        }
        Self::builtin()
    }
}

/// Default directories with GE installations.
pub fn default_ge_dirs() -> Vec<PathBuf> {
    vec![PathBuf::from("C:/Program Files/GIANTS Software"), PathBuf::from("C:/Program Files (x86)/GIANTS Software")]
}

/// Version from a folder name like `GIANTS_Editor_10.0.14` or `GIANTS_Editor_9.0.6_64-bit`.
pub fn ge_version(folder: &str) -> Option<Vec<u32>> {
    let rest = folder.strip_prefix("GIANTS_Editor_")?;
    let ver = rest.split('_').next()?;
    ver.split('.').map(|p| p.parse().ok()).collect()
}

/// `shared/collisionMaskFlags.xml` of all GE installations in `dirs`, newest version first.
pub fn installed_flag_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(v) = ge_version(&name) else { continue };
            let f = e.path().join("shared").join("collisionMaskFlags.xml");
            if Path::new(&f).is_file() {
                found.push((v, f));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, f)| f).collect()
}

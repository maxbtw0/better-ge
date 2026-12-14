//! Collision flags/presets: GE file parsing, built-in fallback, newest installation wins.

use scene::collision::{ge_version, installed_flag_files, CollisionFlags};
use std::path::PathBuf;

const GE_DIR: &str = "C:/Program Files/GIANTS Software/GIANTS_Editor_10.0.14/shared/collisionMaskFlags.xml";

#[test]
fn builtin_matches_ge_10_0_14_file() {
    let Ok(text) = std::fs::read_to_string(GE_DIR) else {
        eprintln!("GE 10.0.14 nicht installiert – übersprungen");
        return;
    };
    let parsed = CollisionFlags::parse(&text).unwrap();
    let builtin = CollisionFlags::builtin();
    assert_eq!(parsed.flags, builtin.flags);
    assert_eq!(parsed.default_mask, builtin.default_mask);
    assert_eq!(parsed.presets, builtin.presets, "eingebaute Tabelle = Datei");
}

#[test]
fn parse_flag_lists_and_values() {
    let xml = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<collisionMaskFlags>
  <flag bit=\"0\" name=\"DEFAULT\" desc=\"d\"/>
  <flag bit=\"5\" name=\"AI_BLOCKING\" desc=\"\"/>
  <flag bit=\"25\" name=\"NEW_THING\" desc=\"neu\"/>
  <defaultMask>0xfe3ffb83</defaultMask>
  <preset name=\"A\" desc=\"x\"><group><flag name=\"AI_BLOCKING\"/><flag name=\"NEW_THING\"/></group><mask value=\"0xff\"/></preset>
  <preset name=\"ONLY_MASK\"><mask><flag name=\"DEFAULT\"/></mask></preset>
</collisionMaskFlags>";
    let f = CollisionFlags::parse(xml).unwrap();
    assert_eq!(f.flags.len(), 3);
    assert_eq!(f.flag(25).unwrap().name, "NEW_THING", "neue Bits aus der Datei");
    assert_eq!(f.default_mask, 0xfe3ffb83);
    assert_eq!((f.presets[0].group, f.presets[0].mask), ((1 << 5) | (1 << 25), 0xff));
    assert_eq!((f.presets[1].group, f.presets[1].mask), (0, 1));
    assert_eq!(f.preset_for(0, 1).unwrap().name, "ONLY_MASK");
    assert!(CollisionFlags::parse("<other/>").is_err());
}

#[test]
fn builtin_presets_are_consistent() {
    let f = CollisionFlags::builtin();
    let p = f.preset_for(0x3e, 0xfffffbff).unwrap();
    assert_eq!(p.name, "STATIC_OBJECT", "häufigste Kombination in mapUS");
    assert_eq!(f.flag(7), None, "Bit 7 hat keinen Namen");
    assert_eq!(f.presets.len(), 25);
}

#[test]
fn newest_farming_installation_first() {
    assert_eq!(ge_version("GIANTS_Editor_10.0.14"), Some(vec![10, 0, 14]));
    assert_eq!(ge_version("GIANTS_Editor_9.0.6_64-bit"), Some(vec![9, 0, 6]));
    assert_eq!(ge_version("Other"), None);
    let tmp = std::env::temp_dir().join(format!("bge_colflags_{}", std::process::id()));
    let fs_file = |marker: &str| {
        let mut s = String::from("<collisionMaskFlags>");
        for f in CollisionFlags::builtin().flags {
            s += &format!("<flag bit=\"{}\" name=\"{}\"/>", f.bit, f.name);
        }
        s + &format!("<flag bit=\"25\" name=\"{marker}\"/></collisionMaskFlags>")
    };
    let write = |v: &str, text: String| {
        let d = tmp.join(v).join("shared");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("collisionMaskFlags.xml"), text).unwrap();
    };
    write("GIANTS_Editor_10.0.9", fs_file("V10_0_9"));
    write("GIANTS_Editor_10.0.14", fs_file("V10_0_14"));
    write("GIANTS_Editor_8.2.2_64-bit", fs_file("V8"));
    // anderes Spiel (Project Motor Racing): neuer, aber andere Bits
    write("GIANTS_Editor_10.5.1", "<collisionMaskFlags><flag bit=\"0\" name=\"GROUND\"/><flag bit=\"1\" name=\"STATIC\"/><flag bit=\"3\" name=\"VEHICLE\"/></collisionMaskFlags>".into());
    let files = installed_flag_files(&[tmp.clone()]);
    assert!(files[0].to_string_lossy().contains("10.5.1"));
    assert!(files[1].to_string_lossy().contains("10.0.14"), "10.0.14 > 10.0.9 numerisch");
    let loaded = CollisionFlags::load_installed(&[tmp.clone()]);
    assert_eq!(loaded.flag(25).unwrap().name, "V10_0_14", "PMR-Editor übersprungen, neuester FS-Editor gewinnt");
    assert!(loaded.source.is_some());
    // kaputte Datei → nächste
    write("GIANTS_Editor_10.0.14", "kaputt".into());
    assert_eq!(CollisionFlags::load_installed(&[tmp.clone()]).flag(25).unwrap().name, "V10_0_9");
    let none = CollisionFlags::load_installed(&[PathBuf::from("Z:/gibt/es/nicht")]);
    assert_eq!(none, CollisionFlags::builtin(), "Fallback");
    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn real_installations_pick_a_farming_editor() {
    let f = CollisionFlags::load_installed(&scene::collision::default_ge_dirs());
    assert!(f.is_farming_flags());
    assert_eq!(f.bit_of("STATIC_OBJECT"), Some(1));
}

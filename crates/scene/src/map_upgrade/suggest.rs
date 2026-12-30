//! Automatic suggestions: which FS25 texture and which plant fits.

use super::look::Look;
use super::{ground, Kind, Proposal, Region, Row, Target};
use crate::ground_textures::GroundTemplate;

/// Words of the FS22 name and the texture of mapEU, mapUS and mapAS that is named alike. The first match wins, so
/// special surfaces come before general ones. All words of an entry must occur. [`ground`] prefers this texture as long
/// as it looks similar.
const GROUND: &[(&[&str], [&str; 3])] = &[
    (&["asphalt", "rough"], ["TARMACDIRT", "ASPHALT_CRACKS", "ASPHALT_CRACKS"]),
    (&["asphalt", "crack"], ["TARMACDIRT", "ASPHALT_CRACKS", "ASPHALT_CRACKS"]),
    (&["asphalt", "dirt"], ["TARMACDIRT", "ASPHALT_DUSTY", "ASPHALT_DIRT"]),
    (&["asphalt"], ["TARMAC", "ASPHALT", "ASPHALT"]),
    (&["tarmac"], ["TARMAC", "ASPHALT", "ASPHALT"]),
    (&["concrete", "rubble"], ["TARMACDIRT", "CONCRETE_SHATTERED", "CEMENT_CRACKED"]),
    (&["concrete", "tile"], ["SIDEWALKTILES", "ROCK_FLOOR_TILES", "CEMENT_PLATES"]),
    (&["concrete"], ["CONCRETEINDUSTRIAL", "CONCRETE", "CEMENT_PLATES"]),
    (&["cobble"], ["SIDEWALKTILES", "ROCK_FLOOR_TILES", "ROCK_FLOOR_TILES_SQUARE"]),
    (&["brick"], ["SIDEWALKTILES", "ROCK_FLOOR_TILES_PATTERN", "ROCK_FLOOR_TILES_PATTERN"]),
    (&["paving"], ["SIDEWALKTILES", "ROCK_FLOOR_TILES", "ROCK_FLOOR_TILES"]),
    (&["animal", "mud"], ["MUD", "MUD_TRACKS", "DIRT"]),
    (&["mud"], ["MUD", "MUD", "DIRT"]),
    (&["forest", "leaves"], ["FORESTMOSSGROUNDLEAVES", "FOREST_LEAVES", "DIRT_LEAF"]),
    (&["forest", "root"], ["FORESTROOTS", "FOREST_ROOTS", "FOREST_ROOTS"]),
    (&["forest", "grass"], ["FORESTMOSSGROUND", "FOREST_GRASS", "GRASS_FOREST"]),
    (&["forest"], ["FORESTMOSSGROUND", "FOREST_NEEDELS", "FOREST_GROUND"]),
    (&["gravel", "moss"], ["GRAVELDIRT", "MOSS_PEBBLES", "GRAVEL_STONE"]),
    (&["gravel", "grass"], ["GRAVELDIRT", "MOSS_ROCKS", "GRAVEL_STONE"]),
    (&["gravel", "dirt"], ["GRAVELDIRT", "DIRT_GRAVEL", "GRAVEL_STONE"]),
    (&["gravel", "sand"], ["SANDGRAVEL", "GRAVELSMALL", "SAND_GRAVEL"]),
    (&["gravel", "dust"], ["SANDGRAVEL", "GRAVELSMALL", "GRAVEL_SMALL"]),
    (&["gravel"], ["GRAVEL", "GRAVEL", "GRAVEL"]),
    (&["river"], ["SANDGRAVEL", "GRAVEL", "GRAVEL_STONE"]),
    (&["moss"], ["FORESTMOSSGROUND", "GRASS_MOSS", "FOREST"]),
    (&["grass", "dirt"], ["GRASSDRY", "GRASS_DIRT", "GRASS_DIRT"]),
    (&["grass", "dry"], ["GRASSDRY", "GRASSDRY", "GRASS_DRY"]),
    (&["grass"], ["GRASS", "GRASS", "GRASS"]),
    (&["dirt", "dark"], ["DIRTDARK", "MUD", "DIRT_FOREST"]),
    (&["dirt", "wet"], ["MUD", "MUD", "DIRT_FOREST"]),
    (&["dirt"], ["DIRT", "MUDLIGHT", "DIRT"]),
    (&["puddle"], ["MUD", "MUD", "DIRT_FOREST"]),
    (&["beach"], ["SAND", "SAND", "SAND"]),
    (&["sand"], ["SAND", "SAND", "SAND"]),
    (&["rock"], ["ROCK", "MOUNTAINROCK", "ROCK"]),
    (&["stone"], ["ROCK", "MOUNTAINROCK", "ROCK_GROUND"]),
];

/// FS22 plants whose FS25 file has another name. Region variants are handled in [`Proposal::plant_candidates`].
const PLANTS: &[(&str, &str)] = &[("catchcrop", "oilseedradish"), ("decostone", "stone"), ("fern", "forestplants"), ("forestfoliage", "forestplants"), ("hedge", "decobush")];

/// The map from which most ground textures come.
pub(super) fn region(layers: &[ground::OldLayer]) -> Region {
    let count = |part: &str| layers.iter().filter(|l| l.diffuse.contains(part)).count();
    if count("/mapUS/") > count("/mapFR/") + count("/mapAlpine/") + count("/mapDE/") { Region::America } else { Region::Europe }
}

/// What a ground is made of. Names of both games fall into the same groups.
const MATERIALS: &[(&str, u16)] = &[
    ("forest", FOREST), ("needle", FOREST), ("leaves", FOREST), ("leaf", FOREST), ("root", FOREST), ("moss", FOREST),
    ("grass", GRASS), ("meadow", GRASS),
    ("dirt", SOIL), ("mud", SOIL), ("soil", SOIL), ("puddle", SOIL),
    ("gravel", GRAVEL), ("pebble", GRAVEL), ("riverbed", GRAVEL),
    ("sand", SAND), ("beach", SAND),
    ("rock", ROCK), ("stone", ROCK), ("cliff", ROCK),
    ("tile", TILES), ("brick", TILES), ("cobble", TILES), ("paving", TILES), ("pavement", TILES), ("plates", TILES),
    ("asphalt", SMOOTH), ("tarmac", SMOOTH), ("concrete", SMOOTH), ("cement", SMOOTH),
    ("wet", WET),
];
const FOREST: u16 = 1;
const GRASS: u16 = 2;
const SOIL: u16 = 4;
const GRAVEL: u16 = 8;
const SAND: u16 = 16;
const ROCK: u16 = 32;
const TILES: u16 = 64;
const SMOOTH: u16 = 128;
const WET: u16 = 256;

fn materials(name: &str) -> u16 {
    let name = name.to_ascii_lowercase();
    let mut set = MATERIALS.iter().filter(|(word, _)| name.contains(word)).fold(0, |set, (_, m)| set | m);
    // Pavements are named after what they are made of: cobblestone, concreteTiles, rockFloorTiles.
    if set & TILES != 0 {
        set = TILES | set & GRASS;
    }
    set
}

/// Fits better than any difference in looks within the same material.
const OTHER_MATERIAL: f32 = 40.0;
/// Part of the materials differs: gravelDirt and gravel.
const PART_MATERIAL: f32 = 5.0;
/// Textures of other base-game maps only if they are clearly closer.
const OTHER_MAP: f32 = 8.0;
/// The name says exactly this texture.
const SAME_NAME: f32 = 4.0;
/// Up to here nobody needs to check the suggestion.
const SURE: f32 = 14.0;

/// A texture to be replaced.
pub(super) struct Wanted<'a> {
    pub name: &'a str,
    pub attributes: &'a str,
    pub look: Option<Look>,
}

/// Fitting texture and whether it is a clear case. The name decides on the material, the picture on the texture:
/// `dirtDark` of FS22 is as bright as `DIRT` of FS25, whose own `DIRTDARK` is almost black.
pub(super) fn ground(templates: &[GroundTemplate], looks: &[Option<Look>], region: Region, wanted: &Wanted) -> (Option<usize>, bool) {
    let name = wanted.name.to_ascii_lowercase();
    let known = GROUND.iter().find(|(words, _)| words.iter().all(|w| name.contains(w))).map(|(_, t)| t[region as usize]);
    let (own, code) = (materials(&name), material_id(wanted.attributes));
    let score = |i: usize| {
        let t = &templates[i];
        let other = materials(&t.name);
        let home = t.source == region.map();
        let mut score = match (wanted.look, looks[i]) {
            (Some(a), Some(b)) => a.distance(&b),
            // Without a picture only the names count.
            _ => SURE,
        };
        if own == 0 {
            // The name says nothing, but sound and driving behavior tell what it is.
            let id = t.layers[0].attrs.iter().find(|a| a.0 == "attributes").and_then(|a| material_id(&a.1));
            score += if code.is_some() && code == id { 0.0 } else { PART_MATERIAL * 2.0 };
        } else if own & other == 0 {
            score += OTHER_MATERIAL;
        } else if own != other {
            score += PART_MATERIAL * (own ^ other).count_ones() as f32;
        }
        if home && known == Some(t.name.as_str()) {
            score -= SAME_NAME;
        }
        if !home {
            score += OTHER_MAP;
        }
        score
    };
    let best = (0..templates.len()).map(|i| (i, score(i))).min_by(|a, b| a.1.total_cmp(&b.1));
    match best {
        Some((i, score)) => (Some(i), own != 0 && score <= SURE),
        None => (None, false),
    }
}

/// `materialId` in the attributes of a layer: color (3), softness, material, driving cost.
fn material_id(attributes: &str) -> Option<u32> {
    attributes.split_whitespace().nth(4)?.parse().ok()
}

impl Proposal {
    /// Plants of the same name, best first: variant of the region, neutral file, other regions.
    pub(super) fn plant_candidates(&self, name: &str) -> Vec<usize> {
        let name = name.to_ascii_lowercase();
        let wanted = PLANTS.iter().find(|p| p.0 == name).map_or(name.as_str(), |p| p.1);
        // The American meadow looks best on every map.
        let region = if wanted == "meadow" { Region::America } else { self.region };
        let own = format!("{wanted}{}", region.map()[3..].to_ascii_lowercase());
        let rank = |i: usize| {
            let path = self.plants[i].filename.trim_start_matches("$data/foliage/").trim_end_matches(".xml").to_ascii_lowercase();
            let parts = path.split('/').collect::<Vec<_>>();
            let file = *parts.last()?;
            if parts.contains(&own.as_str()) && (file == own || file == wanted) {
                Some(0)
            } else if file == wanted && parts.len() == 2 {
                Some(1)
            } else {
                let other = file.strip_prefix(wanted).is_some_and(|s| matches!(s, "" | "eu" | "us" | "as"));
                other.then_some(2)
            }
        };
        let mut list = (0..self.plants.len()).filter_map(|i| Some((rank(i)?, i))).collect::<Vec<_>>();
        list.sort();
        list.into_iter().map(|(_, i)| i).collect()
    }

    pub(super) fn suggest(&mut self) {
        let mut rows: Vec<Row> = Vec::new();
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, l) in self.layers.iter().enumerate() {
            let base = l.name.trim_end_matches(|c: char| c.is_ascii_digit()).to_owned();
            match groups.iter_mut().find(|g| g.0 == base) {
                Some(g) => g.1.push(i),
                None => groups.push((base, vec![i])),
            }
        }
        for (name, members) in groups {
            let first = &self.layers[members[0]];
            let look = Look::mean(&members.iter().filter_map(|&i| self.layers[i].look).collect::<Vec<_>>());
            let wanted = Wanted { name: &name, attributes: &first.attributes, look };
            let (found, sure) = ground(&self.grounds, &self.looks, self.region, &wanted);
            let target = found.map_or(Target::Keep, Target::Template);
            rows.push(Row {
                kind: Kind::Ground,
                name,
                share: members.iter().map(|&i| self.layers[i].share).sum(),
                suggested: target,
                target,
                sure,
                preview: Some(self.source.resolve(&self.source.base(), &first.diffuse)).filter(|p| p.exists() || p.with_extension("dds").exists()),
                members,
            });
        }
        for (i, p) in self.old_plants.iter().enumerate().filter(|(_, p)| !p.single) {
            // Never lose something that grows on the map: a complete match before the variant of the region.
            let list = self.plant_candidates(&p.name);
            let complete = list.iter().copied().find(|&t| p.lost(&self.plants[t].states).is_empty());
            let lossless = complete.is_some();
            let found = complete.or(list.first().copied());
            let original = if p.local { Target::Keep } else { Target::Remove };
            let target = found.filter(|_| lossless || !p.local).map_or(original, Target::Template);
            rows.push(Row {
                kind: Kind::Plant,
                name: p.name.clone(),
                share: p.share,
                suggested: target,
                target,
                sure: lossless,
                preview: None,
                members: vec![i],
            });
        }
        self.rows = rows;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ground_textures::NewLayer;

    #[test]
    fn material_by_name_texture_by_look() {
        let color = |c: [u8; 3]| Look::of(&[c[0], c[1], c[2], 255].repeat(4));
        // Mean colors of the textures of mapEU and mapUS.
        let list = [
            ("DIRT", "mapEU", [103, 88, 75]),
            ("DIRTDARK", "mapEU", [64, 55, 48]),
            ("FORESTMOSSGROUND", "mapEU", [98, 88, 71]),
            ("GRASS", "mapEU", [87, 90, 49]),
            ("GRASSDRY", "mapEU", [104, 96, 63]),
            ("SIDEWALKTILES", "mapEU", [130, 122, 115]),
            ("sandWet01", "mapEU", [130, 124, 114]),
            ("SAND", "mapEU", [130, 124, 114]),
            ("DIRT", "mapUS", [103, 88, 75]),
        ];
        let templates = list
            .iter()
            .map(|(name, source, _)| GroundTemplate { source: source.to_string(), name: name.to_string(), noise_frequency: 2.0, layers: vec![NewLayer::default()] })
            .collect::<Vec<_>>();
        let looks = list.iter().map(|l| color(l.2)).collect::<Vec<_>>();
        let find = |name: &str, c: [u8; 3]| {
            let (found, sure) = ground(&templates, &looks, Region::Europe, &Wanted { name, attributes: "", look: color(c) });
            let i = found.unwrap();
            (list[i].0, list[i].1, sure)
        };
        assert_eq!(find("dirtDark", [101, 86, 66]), ("DIRT", "mapEU", true));
        assert_eq!(find("dirtDark", [66, 56, 48]), ("DIRTDARK", "mapEU", true));
        assert_eq!(find("grassDirt", [96, 102, 56]), ("GRASS", "mapEU", true));
        // Own texture of the map.
        assert_eq!(find("forestGround", [90, 76, 46]).0, "FORESTMOSSGROUND");
        // Same color, another material.
        assert_eq!(find("cobblestone", [130, 124, 114]).0, "SIDEWALKTILES");
        assert_eq!(find("beachSandDry", [130, 124, 114]).0, "SAND");
        // Nothing in the name: the picture decides, the user should check.
        assert_eq!(find("layer7", [87, 90, 49]), ("GRASS", "mapEU", false));
    }
}

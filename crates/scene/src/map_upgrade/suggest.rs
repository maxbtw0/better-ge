//! Automatic suggestions: which FS25 texture and which plant fits.

use super::{ground, Kind, Proposal, Region, Row, Target};
use crate::ground_textures::GroundTemplate;

/// Words of the FS22 name and the fitting texture of mapEU, mapUS and mapAS. The first match wins, so special
/// surfaces come before general ones. All words of an entry must occur.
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

/// Texture whose material and color come closest, for names that say nothing.
fn nearest(templates: &[GroundTemplate], region: Region, attributes: &str) -> Option<usize> {
    let parse = |s: &str| s.split_whitespace().filter_map(|v| v.parse::<f32>().ok()).collect::<Vec<_>>();
    let old = parse(attributes);
    if old.len() < 5 {
        return None;
    }
    let distance = |t: &GroundTemplate| {
        let new = parse(&t.layers[0].attrs.iter().find(|a| a.0 == "attributes")?.1);
        // color, softness, material: another material (sound, driving) weighs more than any color
        (new.len() >= 5).then(|| (0..3).map(|k| (old[k] - new[k]).abs()).sum::<f32>() + if old[4] == new[4] { 0.0 } else { 10.0 })
    };
    (0..templates.len())
        .filter(|&i| templates[i].source == region.map())
        .filter_map(|i| Some((i, distance(&templates[i])?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Fitting texture and whether the name was clear.
pub(super) fn ground(templates: &[GroundTemplate], region: Region, name: &str, attributes: &str) -> (Option<usize>, bool) {
    let name = name.to_ascii_lowercase();
    let find = |target: &str| templates.iter().position(|t| t.source == region.map() && t.name == target);
    let known = GROUND.iter().find(|(words, _)| words.iter().all(|w| name.contains(w)));
    match known.and_then(|(_, targets)| find(targets[region as usize])) {
        Some(i) => (Some(i), true),
        None => (nearest(templates, region, attributes), false),
    }
}

impl Proposal {
    /// Plants of the same name, best first: variant of the region, neutral file, other regions.
    pub(super) fn plant_candidates(&self, name: &str) -> Vec<usize> {
        let name = name.to_ascii_lowercase();
        let wanted = PLANTS.iter().find(|p| p.0 == name).map_or(name.as_str(), |p| p.1);
        let own = format!("{wanted}{}", self.region.map()[3..].to_ascii_lowercase());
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
            let (found, sure) = ground(&self.grounds, self.region, &name, &first.attributes);
            // Textures the author made for this map are part of its look.
            let own = members.iter().all(|&i| !self.layers[i].diffuse.starts_with('$'));
            let target = found.filter(|_| !own).map_or(Target::Keep, Target::Template);
            rows.push(Row {
                kind: Kind::Ground,
                name,
                share: members.iter().map(|&i| self.layers[i].share).sum(),
                suggested: target,
                target,
                sure: own || sure,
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
            let target = found.filter(|_| lossless || !p.local).map_or(Target::Keep, Target::Template);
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

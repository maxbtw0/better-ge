//! Bereifung: Auswahl von Hersteller und Modell und die Bauteile der Räder.
use super::paint::Painter;
use super::{read, Config, Part};
use crate::presets::{Finish, ANY_SLOT};
use i3dxml::Document;
use render::glam::{Mat4, Vec3};
use scene::NodeId;
use std::f32::consts::PI;
use std::path::Path;

/// Ein Reifen in einer Größe aus dem Radkatalog.
struct Tire {
    brand: String,
    name: String,
    /// Dateiname ohne Endung, z. B. `600_70R30`.
    dimension: String,
    categories: Vec<String>,
    mixture: bool,
    file: String,
}

/// `shared/wheels/wheels.xml`, sortiert nach Hersteller, Priorität und Modell.
#[derive(Default)]
pub struct Catalog(Vec<Tire>);

/// Reifen eines Modells für alle Räder der gewählten Bereifung.
#[derive(Clone, Debug, PartialEq)]
pub struct TireSet {
    pub brand: String,
    pub name: String,
    /// Je Rad die Datei, `None` = Rad ohne Dimension.
    files: Vec<Option<String>>,
}

impl Catalog {
    pub fn load(data_dir: &Path) -> Result<Catalog, String> {
        Ok(Self::parse(&read(&data_dir.join("shared/wheels/wheels.xml"))?))
    }

    fn parse(doc: &Document) -> Catalog {
        let mut tires: Vec<(f32, Tire)> = doc
            .iter_tag("wheel")
            .filter_map(|w| {
                let file = doc.get_raw(w, "filename")?;
                let mut parts = file.rsplit('/');
                let dimension = parts.next()?.split('.').next()?.to_owned();
                let (name, brand) = (parts.next()?.to_owned(), parts.next()?.to_uppercase());
                let categories = doc.get_raw(w, "category").unwrap_or("").split_whitespace().map(str::to_owned).collect();
                let priority = doc.get_raw(w, "priority").and_then(|s| s.parse().ok()).unwrap_or(1.0);
                let mixture = doc.get_raw(w, "allowMixture") != Some("false");
                Some((priority, Tire { brand, name, dimension, categories, mixture, file: file.to_owned() }))
            })
            .collect();
        tires.sort_by(|(p, a), (q, b)| a.brand.cmp(&b.brand).then(q.total_cmp(p)).then_with(|| a.name.cmp(&b.name)));
        Catalog(tires.into_iter().map(|t| t.1).collect())
    }
}

impl Config {
    /// Wählbare Reifen der aktuellen Bereifung, Modelle eines Herstellers hintereinander. Leer, wenn die XML ihre
    /// Räder fest vorgibt.
    ///
    /// Die Regel des Spiels liegt nicht offen. Hier gilt: Ein Modell muss alle Größen haben. Nur wenn das kein Modell
    /// des Herstellers schafft, ergänzen andere Modelle die fehlenden Größen.
    pub fn tires(&self, catalog: &Catalog) -> Vec<TireSet> {
        let xml = &self.xml;
        let Some(group) = (0..self.groups.len()).find(|&g| self.groups[g].tag == "wheelConfiguration" && self.enabled(g)).map(|g| &self.groups[g]) else {
            return Vec::new();
        };
        let (Ok(chain), Ok(wheels), Some(parent)) = (self.wheel_chain(group), self.wheels(), xml.parent(group.nodes[0])) else { return Vec::new() };
        let dims: Vec<Vec<&str>> = wheels
            .iter()
            .map(|w| match w.iter().find_map(|&n| xml.get_raw(n, "filename").map(|_| "").or_else(|| xml.get_raw(n, "dimensions"))) {
                Some(s) => s.split_whitespace().collect(),
                None => Vec::new(),
            })
            .collect();
        let combinations = dims.iter().map(Vec::len).max().unwrap_or(0);
        let categories: Vec<&str> =
            xml.get_raw(chain[0], "tireCategories").or_else(|| xml.get_raw(parent, "tireCategories")).unwrap_or("").split_whitespace().collect();
        // Die Variante ersetzt die Liste desselben Herstellers, „-“ sperrt ihn.
        let mut lists: Vec<(String, Vec<&str>)> = Vec::new();
        for n in std::iter::once(parent).chain(chain.iter().rev().copied()) {
            for c in xml.children(n).filter(|&c| xml.tag(c) == "tireCombination") {
                let (Some(brand), Some(names)) = (xml.get_raw(c, "brand"), xml.get_raw(c, "names")) else { continue };
                let brand = brand.to_uppercase();
                lists.retain(|l| l.0 != brand);
                lists.push((brand, names.split_whitespace().filter(|s| *s != "-").collect()));
            }
        }
        let fits = |t: &&Tire| categories.is_empty() || t.categories.iter().any(|c| categories.contains(&c.as_str()));
        let mut brands: Vec<&str> = catalog.0.iter().map(|t| t.brand.as_str()).collect();
        brands.dedup();
        let order = xml.get_raw(parent, "customBrandOrder").unwrap_or("").to_uppercase();
        brands.sort_by_key(|b| order.split_whitespace().position(|o| o == *b).unwrap_or(usize::MAX));
        let mut out: Vec<TireSet> = Vec::new();
        for brand in brands {
            let mut tires: Vec<&Tire> = catalog.0.iter().filter(|t| t.brand == brand).filter(fits).collect();
            if let Some((_, names)) = lists.iter().find(|l| l.0 == brand) {
                let place = |t: &Tire| names.iter().position(|n| n.eq_ignore_ascii_case(&t.name));
                tires.retain(|t| place(t).is_some());
                tires.sort_by_key(|t| place(t));
            }
            let mut names: Vec<&str> = tires.iter().map(|t| t.name.as_str()).collect();
            names.dedup();
            let set = |name: &str, mix: bool, k: usize| -> Option<TireSet> {
                let mut own = false;
                let mut files = Vec::new();
                for d in &dims {
                    let Some(d) = d.get(k) else {
                        files.push(None);
                        continue;
                    };
                    let mut sized = tires.iter().filter(|t| t.dimension == *d);
                    let tire = match sized.clone().find(|t| t.name == name) {
                        Some(t) => {
                            own = true;
                            t
                        }
                        None => sized.find(|t| mix && t.mixture)?,
                    };
                    files.push(Some(tire.file.clone()));
                }
                own.then(|| TireSet { brand: brand.to_owned(), name: name.to_owned(), files })
            };
            for mix in [false, true] {
                let found: Vec<TireSet> = names.iter().filter_map(|n| (0..combinations).find_map(|k| set(n, mix, k))).collect();
                if !found.is_empty() {
                    out.extend(found);
                    break;
                }
            }
        }
        out
    }

    /// Gewählter Reifen in [`Self::tires`]: Modell, sonst Hersteller, sonst der erste.
    pub fn tire_index(&self, tires: &[TireSet]) -> usize {
        let Some((brand, name)) = &self.tire else { return 0 };
        let brand = |t: &TireSet| t.brand.eq_ignore_ascii_case(brand);
        tires.iter().position(|t| brand(t) && t.name.eq_ignore_ascii_case(name)).or_else(|| tires.iter().position(brand)).unwrap_or(0)
    }
}

/// Ein Rad: Angaben des Fahrzeugs vor der Variante (`configId`) und den Standardwerten der Rad-XML.
struct Wheel<'a> {
    sources: Vec<(&'a Document, NodeId)>,
    path: &'a Path,
    left: bool,
    offset: f32,
}

impl Wheel<'_> {
    fn width(&self) -> f32 {
        self.sources.iter().find_map(|&(d, n)| d.get_raw(d.find(n, "physics")?, "width")?.parse().ok()).unwrap_or(0.0)
    }

    /// Bauteile an `link`, `x` = Mitte des Rads.
    fn parts(&self, painter: &Painter, link: NodeId, x: f32, out: &mut Vec<Part>) {
        let side = if self.left { 1.0 } else { -1.0 };
        let rims = self.sources.iter().find_map(|&(d, n)| d.get_raw(n, "rimMaterialTemplateName")).map(|name| painter.rims(name)).unwrap_or_default();
        for (tag, slot) in [("tire", None), ("outerRim", Some("rim_outer_mat")), ("innerRim", Some("rim_inner_mat")), ("additional", Some("rim_additional_mat"))] {
            for i in 0.. {
                let nodes: Vec<_> = self.sources.iter().filter_map(|&(d, n)| Some((d, d.children(n).filter(|&c| d.tag(c) == tag).nth(i)?))).collect();
                if nodes.is_empty() {
                    break;
                }
                let attr = |key| nodes.iter().find_map(|&(d, n)| d.get_raw(n, key));
                let numbers = |key| attr(key).map(scene::math::parse_floats).unwrap_or_default();
                let Some(file) = attr("filename").filter(|s| *s != "-") else { continue };
                // Je Quelle: `node` des Fahrzeugs geht vor `nodeLeft` der Rad-XML.
                let side_node = if self.left { "nodeLeft" } else { "nodeRight" };
                let node = nodes.iter().find_map(|&(d, n)| d.get_raw(n, side_node).or_else(|| d.get_raw(n, "node")));
                let mut offset = attr("offset").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                if matches!(tag, "tire" | "outerRim") {
                    offset += self.offset;
                }
                let mut local = Mat4::from_translation(Vec3::X * (x + offset * side));
                if attr("isInverted") == Some("true") {
                    local *= Mat4::from_rotation_z(PI);
                }
                match (numbers("widthAndDiam").as_slice(), numbers("scale").as_slice()) {
                    (&[w, d], _) => local *= Mat4::from_scale(Vec3::new(w, d, d) * 0.0254),
                    (_, &[x, y, z]) => local *= Mat4::from_scale(Vec3::new(x, y, z)),
                    _ => {}
                }
                if !self.left && tag == "tire" && attr("nodeLeft") == node {
                    local *= Mat4::from_rotation_y(PI);
                }
                let mut paints = rims.clone();
                for &(d, n) in nodes.iter().rev() {
                    let own = std::iter::once((n, slot)).chain(d.children(n).filter(|&c| d.tag(c) == "material").map(|c| (c, None)));
                    for (n, default) in own {
                        let Some(slot) = d.get_raw(n, "materialSlotName").or(default) else { continue };
                        let f = painter.material(d, n, None);
                        if !f.is_empty() {
                            paints.push((slot.to_owned(), f));
                        }
                    }
                }
                out.push(Part { link, local, file: painter.file(self.path, file), node: node.map(str::to_owned), origin: false, paints, look: String::new() });
            }
        }
    }

    /// Verbindung zum vorigen Rad, das bei `x` sitzt. Ihr Shader zieht das Mesh auf Breite und Abstand beider Räder.
    fn connectors(&self, painter: &Painter, link: NodeId, x: f32, gap: f32, last: f32, outward: f32, out: &mut Vec<Part>) -> Result<(), String> {
        const INCH: f32 = 0.0254;
        for &(d, n) in &self.sources {
            for c in d.children(n).filter(|&c| d.tag(c) == "connector") {
                let Some(name) = d.get_raw(c, "filename").filter(|s| *s != "-") else { continue };
                let number = |key| d.get_raw(c, key).and_then(|s| s.parse::<f32>().ok());
                let flag = |key| matches!(d.get_raw(c, key), Some("true" | "1"));
                let mut file = painter.file(self.path, name);
                let side_node = if self.left { "nodeLeft" } else { "nodeRight" };
                let mut node = d.get_raw(c, side_node).or_else(|| d.get_raw(c, "node")).map(str::to_owned);
                if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")) {
                    let doc = read(&file)?;
                    let Some(f) = doc.find(doc.root(), "file") else { continue };
                    let Some(name) = doc.get_raw(f, "name") else { continue };
                    node = node.or_else(|| doc.get_raw(f, if self.left { "leftNode" } else { "rightNode" }).map(str::to_owned));
                    file = painter.file(&file, name);
                }
                let rim = self.sources.iter().find_map(|&(d, n)| d.get_raw(d.find(n, "outerRim")?, "widthAndDiam"));
                let rim = rim.map(scene::math::parse_floats).and_then(|v| v.get(1).copied());
                let diameter = number("diameter").or(rim).unwrap_or(0.0);
                let width = self.width() / INCH;
                let mut shape = Finish::default();
                let mut position = x;
                if flag("useWidthAndDiam") {
                    position += outward * ((last + gap) * 0.5 + number("offset").unwrap_or(0.0));
                    shape.set("widthAndDiam", &format!("{} {diameter} 1", number("width").unwrap_or(40.0)));
                } else {
                    let (start, end) = (number("startPosOffset").unwrap_or(0.0), number("endPosOffset").unwrap_or(0.0));
                    shape.set("connectorPos", &format!("0 {} {} {}", width + start, gap / INCH + end, number("hookOffset").unwrap_or(width)));
                    shape.set("widthAndDiam", &format!("40 {diameter} 1"));
                }
                if flag("usePosAndScale") {
                    let value = |key, default| number(key).unwrap_or(default);
                    shape.set("connectorPosAndScale", &format!("{} {} {}", value("startPos", 0.0), value("endPos", 80.0), value("uniformScale", 1.0)));
                }
                let mut local = Mat4::from_translation(Vec3::X * position);
                if let Some(&[x, y, z]) = d.get_raw(c, "scale").map(scene::math::parse_floats).as_deref() {
                    local *= Mat4::from_scale(Vec3::new(x, y, z));
                }
                let look = format!("{shape:?}");
                let mut paints = vec![(ANY_SLOT.to_owned(), shape)];
                let own = painter.material(d, c, None);
                if !own.is_empty() {
                    paints.push((d.get_raw(c, "materialSlotName").unwrap_or("rim_bolt_mat").to_owned(), own));
                }
                out.push(Part { link, local, file, node, origin: true, paints, look });
            }
        }
        Ok(())
    }
}

/// Bauteile aller Räder der gewählten Bereifung samt Zwillingsrädern.
pub(super) fn parts(config: &Config, painter: &Painter, path: &Path, lookup: impl Fn(&str) -> Option<NodeId>) -> Result<Vec<Part>, String> {
    let xml: &Document = &config.xml;
    let wheels = config.wheels()?;
    let attr = |chain: &[NodeId], key| chain.iter().find_map(|&n| xml.get_raw(n, key));
    let mut out = Vec::new();
    let sized = wheels.iter().any(|w| attr(w, "filename").is_none() && attr(w, "dimensions").is_some());
    let tires = if sized { config.tires(&Catalog::load(&painter.paths().data_dir)?) } else { Vec::new() };
    let tire = tires.get(config.tire_index(&tires));
    for (i, chain) in wheels.iter().enumerate() {
        let Some(link) = ["driveNode", "repr"].into_iter().find_map(|k| chain.iter().find_map(|&n| xml.get_raw(xml.find(n, "physics")?, k)).and_then(&lookup)) else {
            continue;
        };
        // Reine Physikräder haben keine eigene Geometrie, z. B. die Aufhängung eines Raupenlaufwerks.
        if attr(chain, "filename").is_none() && attr(chain, "dimensions").is_none() {
            continue;
        }
        let Some(filename) = attr(chain, "filename").or_else(|| tire?.files.get(i)?.as_deref()) else {
            return Err(t!("No tire in the wheel catalog for {}", attr(chain, "dimensions").unwrap_or("?")));
        };
        let left = attr(chain, "isLeft") != Some("false");
        let number = |chain: &[NodeId], key| attr(chain, key).and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
        let rim_offset = number(chain, "rimOffset");
        let mut last: Option<(f32, f32)> = None;
        let twins = (0..).map_while(|k| {
            let c: Vec<NodeId> = chain.iter().filter_map(|&n| xml.children(n).filter(|&c| xml.tag(c) == "additionalWheel").nth(k)).collect();
            (!c.is_empty()).then_some(c)
        });
        for (k, chain) in std::iter::once(chain.clone()).chain(twins).enumerate() {
            let path = painter.file(path, attr(&chain, "filename").unwrap_or(filename));
            let doc = read(&path)?;
            let mut sources: Vec<(&Document, NodeId)> = chain.iter().map(|&n| (xml, n)).collect();
            let variant = attr(&chain, "configId").and_then(|id| doc.iter_tag("configuration").find(|&x| doc.get_raw(x, "id") == Some(id)));
            sources.extend(variant.into_iter().chain(doc.find(doc.root(), "default")).map(|n| (&doc, n)));
            let left = attr(&chain, "isLeft").map_or(left, |s| s != "false");
            let wheel = Wheel { sources, path: &path, left, offset: if k == 0 { rim_offset } else { 0.0 } };
            let width = wheel.width();
            // Das Zwillingsrad sitzt neben dem vorigen, bei negativem Abstand auf der Innenseite.
            let mut x = 0.0;
            if let Some((before, w)) = last {
                let gap = rim_offset + number(&chain, "offset");
                let shift = gap + (width + w) * 0.5;
                x = before + if left == (gap >= 0.0) { shift } else { -shift };
                wheel.connectors(painter, link, before, gap, w, (x - before).signum(), &mut out)?;
            }
            wheel.parts(painter, link, x, &mut out);
            last = Some((x, width));
        }
    }
    Ok(out)
}

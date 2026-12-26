//! Baugrenze: Bereich, in dem Spieler bauen dürfen (`<map><placeableSystem><boundary><point translation="x z"/>`).

use super::*;

impl MapDocument {
    /// Punkte der Baugrenze (X, Z) ohne den wiederholten Endpunkt. `None`: Die Map-XML gibt keine vor, es gilt der
    /// Standard des Spiels.
    pub fn boundary(&self) -> Option<Vec<Vec2>> {
        let d = &self.map_file(MapFile::Map)?.doc;
        let el = d.find(d.find(d.root(), "placeableSystem")?, "boundary")?;
        let point = |n| {
            let v = d.get(n, "translation")?;
            let v: Vec<f32> = v.split_whitespace().map(|v| v.parse().ok()).collect::<Option<_>>()?;
            // Drei Werte: X Y Z
            match v[..] {
                [x, z] | [x, _, z] => Some(Vec2::new(x, z)),
                _ => None,
            }
        };
        let mut points: Vec<Vec2> = d.children(el).filter(|&n| d.tag(n) == "point").filter_map(point).collect();
        if points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        Some(points)
    }

    /// Schreibt die Baugrenze in die Map-XML, der erste Punkt steht am Ende noch einmal. Leer entfernt sie.
    pub fn set_boundary(&mut self, points: &[Vec2]) -> Result<()> {
        self.load_map_files();
        if !points.is_empty() && points.len() < 3 {
            return Err(err(t!("The build boundary needs at least three points")));
        }
        self.edit_map_file(t!("Build boundary"), MapFile::Map, |d| {
            let root = d.root();
            let system = d.find(root, "placeableSystem");
            let old = system.and_then(|s| d.find(s, "boundary"));
            if points.is_empty() {
                if let (Some(system), Some(old)) = (system, old) {
                    d.remove(old)?;
                    if d.children(system).next().is_none() {
                        d.remove(system)?;
                    }
                }
                return Ok(());
            }
            let child = |d: &mut Document, parent, tag: &str| -> Result<NodeId> {
                let n = d.create_element(tag);
                let end = d.children(parent).count();
                if parent == root {
                    insert_top(d, end, n)?;
                } else {
                    d.insert_child(parent, end, n)?;
                }
                Ok(n)
            };
            let system = system.map_or_else(|| child(d, root, "placeableSystem"), Ok)?;
            let boundary = old.map_or_else(|| child(d, system, "boundary"), Ok)?;
            // Vorhandene Punkte behalten ihre Zeile, nur geänderte Werte werden neu geschrieben
            let have: Vec<NodeId> = d.children(boundary).filter(|&n| d.tag(n) == "point").collect();
            let want: Vec<Vec2> = points.iter().chain(points.first()).copied().collect();
            for (i, p) in want.iter().enumerate() {
                let value = format!("{:.3} {:.3}", p.x, p.y);
                let n = have.get(i).copied().map_or_else(|| child(d, boundary, "point"), Ok)?;
                let same = d.get(n, "translation").is_some_and(|v| {
                    let v: Vec<f32> = v.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                    v.len() == 2 && (Vec2::new(v[0], v[1]) - *p).abs().max_element() < 0.0005
                });
                if !same {
                    d.set(n, "translation", &value);
                }
            }
            d.remove_elements(have.get(want.len()..).unwrap_or_default())?;
            Ok(())
        })
    }

    /// Quadrat mit 40 m Abstand zum Rand des Geländes.
    pub fn default_boundary(&self) -> Option<Vec<Vec2>> {
        let half = self.terrain_geo()?.size * 0.5 - 40.0;
        (half > 0.0).then(|| [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, z)| Vec2::new(x, z) * half).to_vec())
    }
}


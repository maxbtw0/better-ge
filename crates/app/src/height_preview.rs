//! Geländevorschau: Der Renderer zeigt eine Kopie der Heightmap mit geänderten Texeln, das Dokument bleibt unberührt.
//! Speichern, Rückgängig und Pinsel arbeiten deshalb immer mit dem echten Gelände.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use scene::terrain_edit::TILE;
use terrain::Grid;

type Heights = Arc<RwLock<Grid<u16>>>;

#[derive(Default)]
pub struct HeightPreview {
    shown: Option<(Heights, Arc<HashMap<usize, u16>>)>,
}

impl HeightPreview {
    /// Gleicht das angezeigte Gelände mit `next` ab. `source` = Heightmap des Dokuments, `current` = die des Renderers.
    /// `changed`: im Dokument geänderte Rechtecke, ergänzt um die der Vorschau. Liefert eine neue Heightmap für den
    /// Renderer, wenn die Vorschau beginnt oder endet.
    pub fn sync(&mut self, source: &Heights, current: &Heights, next: &Arc<HashMap<usize, u16>>, changed: &mut Vec<[usize; 4]>) -> Option<Heights> {
        // Terrain wurde neu geladen
        if self.shown.as_ref().is_some_and(|s| !Arc::ptr_eq(&s.0, current)) {
            self.shown = None;
        }
        if self.shown.is_none() && (next.is_empty() || !Arc::ptr_eq(source, current)) {
            return None;
        }
        if changed.is_empty() && self.shown.as_ref().is_some_and(|s| Arc::ptr_eq(&s.1, next)) {
            return None;
        }
        let fresh = self.shown.is_none();
        let (grid, texels) = self.shown.get_or_insert_with(|| (Arc::new(RwLock::new(source.read().unwrap().clone())), Arc::default()));
        let mut touched: Vec<usize> = Vec::new();
        {
            let (from, mut to) = (source.read().unwrap(), grid.write().unwrap());
            let width = from.width;
            for &[x, y, w, h] in changed.iter() {
                for row in y..y + h {
                    let i = row * width + x;
                    to.data[i..i + w].copy_from_slice(&from.data[i..i + w]);
                }
            }
            for &i in texels.keys().filter(|i| !next.contains_key(i)) {
                to.data[i] = from.data[i];
                touched.push(i);
            }
            // Auch unveränderte Werte setzen: Das Dokument kann sie gerade überschrieben haben
            for (&i, &v) in next.iter() {
                if to.data[i] != v {
                    to.data[i] = v;
                    touched.push(i);
                }
            }
            let mut tiles: HashMap<(usize, usize), [usize; 4]> = HashMap::new();
            for i in touched {
                let (x, y) = (i % width, i / width);
                let r = tiles.entry((x / TILE, y / TILE)).or_insert([x, y, 1, 1]);
                *r = scene::terrain_edit::union(Some(*r), [x, y, 1, 1]);
            }
            changed.extend(tiles.into_values());
        }
        *texels = next.clone();
        if next.is_empty() {
            self.shown = None;
            return Some(source.clone());
        }
        fresh.then(|| grid.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_leaves_the_document_alone_and_ends_cleanly() {
        let source: Heights = Arc::new(RwLock::new(Grid::filled(200, 200, 10u16)));
        let mut p = HeightPreview::default();
        let mut changed = Vec::new();
        assert!(p.sync(&source, &source, &Arc::default(), &mut changed).is_none() && changed.is_empty());

        let at = |x: usize, y: usize| y * 200 + x;
        let shown = p.sync(&source, &source, &Arc::new(HashMap::from([(at(5, 6), 50), (at(150, 6), 60)])), &mut changed).expect("eigene Kopie");
        let read = |g: &Heights, i: usize| g.read().unwrap().data[i];
        assert_eq!((read(&shown, at(5, 6)), read(&source, at(5, 6))), (50, 10));
        changed.sort_unstable();
        assert_eq!(changed, [[5, 6, 1, 1], [150, 6, 1, 1]]);

        // Pinsel ändert das Dokument unter der Vorschau
        source.write().unwrap().data.iter_mut().for_each(|v| *v = 20);
        changed = vec![[0, 0, 200, 200]];
        assert!(p.sync(&source, &shown, &Arc::new(HashMap::from([(at(5, 6), 50)])), &mut changed).is_none());
        assert_eq!((read(&shown, at(5, 6)), read(&shown, at(150, 6)), read(&shown, 0)), (50, 20, 20));

        changed.clear();
        let back = p.sync(&source, &shown, &Arc::default(), &mut changed).expect("zurück zum Dokument");
        assert!(Arc::ptr_eq(&back, &source));
        assert_eq!(changed, [[5, 6, 1, 1]], "Texel der Vorschau werden neu hochgeladen");
    }
}

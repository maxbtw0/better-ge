//! Cross-document copies use the clipboard for node IDs, bones and user attributes.
use super::*;
use std::collections::BTreeMap;

const FILE_KEYS: &[&str] = &[
    "fileId",
    "referenceId",
    "customShaderId",
    "iesProfileFileId",
    "heightMapId",
    "detailMapId",
    "displacementMapId",
    "normalMapId",
    "weightMapId",
    "foliageXmlId",
    "densityMapId",
    "blockMaskFileId",
];
type Ids = BTreeMap<u32, u32>;

fn collect(xml: &Document, root: NodeId, keys: &[&str], ids: &mut Ids) {
    for n in xml.descendants(root) {
        for &key in keys {
            if let Some(value) = xml.get_raw(n, key) {
                for id in i3dxml::id_list(value).flatten() {
                    ids.insert(id, 0);
                }
            }
        }
    }
}

fn number(ids: &mut Ids, mut last: u32) -> Result<()> {
    for v in ids.values_mut() {
        last = last.checked_add(1).ok_or_else(|| SceneError::Invalid("Keine freie ID".into()))?;
        *v = last;
    }
    Ok(())
}

fn rewrite(xml: &mut Document, root: NodeId, keys: &[&str], ids: &Ids) {
    for n in xml.descendants(root).collect::<Vec<_>>() {
        for &key in keys {
            if let Some(value) = xml.get_raw(n, key) {
                if i3dxml::id_list(value).flatten().next().is_some() {
                    let v = i3dxml::map_id_list(value, |_, id| Some(ids[&id?]));
                    xml.set(n, key, &v);
                }
            }
        }
    }
}

fn section(xml: &mut Document, tag: &str) -> Result<NodeId> {
    let root = xml.root();
    if let Some(n) = xml.find(root, tag) {
        return Ok(n);
    }
    let n = xml.create_element(tag);
    let pos = xml
        .children(root)
        .position(|c| xml.tag(c) == "Scene")
        .unwrap_or_else(|| xml.children(root).count());
    xml.insert_child(root, pos, n)?;
    Ok(n)
}

impl MapDocument {
    pub fn import_i3d(&mut self, path: &Path, reference: bool) -> Result<Vec<NodeId>> {
        if self.in_transaction() {
            return Err(SceneError::Invalid("Laufende Bearbeitung zuerst abschließen".into()));
        }
        self.import_at(path, None, reference, None, "I3D importieren")
    }

    /// Fügt ein Asset an der Weltposition `position` ein (ein Undo-Schritt, innerhalb einer
    /// Transaktion Teil davon) und wählt es aus. `reference`: als
    /// ReferenceNode, sonst als eigene Objekte. `node`: nur dieser Node der Datei (`1|0`), immer als eigenes Objekt.
    /// Dateien außerhalb von Spiel und Mod werden vorher neben die Map kopiert ([`crate::asset_files::install`]).
    pub fn insert_asset(&mut self, file: &Path, node: Option<&str>, reference: bool, position: Vec3) -> Result<Vec<NodeId>> {
        const LABEL: &str = "Asset einfügen";
        let inside = |dir: &Path| crate::paths::contains(dir, file);
        let project = self.path().and_then(crate::asset_catalog::project_dir);
        if inside(&self.paths.data_dir) || project.as_deref().is_some_and(inside) {
            return self.import_at(file, node, reference, Some(position), LABEL);
        }
        if self.path().is_none() {
            return Err(SceneError::Invalid("Bitte zuerst die Map speichern: Die Dateien des Assets werden neben die Map kopiert".into()));
        }
        let target = self.base_dir().join(crate::asset_catalog::INSTALL_DIR);
        let installed = crate::asset_files::install(file, &target, &self.paths)?;
        let keep_file = reference && node.is_none();
        let result = self.import_at(&installed.file, node, reference, Some(position), LABEL);
        if !keep_file {
            // Geometrie und Szene stecken jetzt in der Map, gebraucht werden nur noch die Texturen.
            installed.remove_scene();
        }
        result
    }

    /// Importiert einen Bauteil direkt ins Dokument im Speicher, ohne Projektdateien anzulegen.
    pub fn import_icon_part(&mut self, path: &Path, node: Option<&str>) -> Result<Vec<NodeId>> {
        self.import_at(path, node, false, None, "Icon-Bauteil")
    }

    fn import_at(&mut self, path: &Path, node: Option<&str>, reference: bool, position: Option<Vec3>, label: &str) -> Result<Vec<NodeId>> {
        let reference = reference && node.is_none();
        let mut source = Self::open_with(
            path,
            OpenOptions {
                paths: self.paths.clone(),
                load_shapes: !reference,
            },
        )?;
        if source.roots().is_empty() {
            return Err(SceneError::Invalid("Leere Szene".into()));
        }
        if reference {
            let path = source.path().unwrap();
            if self.path().is_some_and(|p| same_file(p, path)) {
                return Err(SceneError::Invalid("Selbstreferenz".into()));
            }
            let mut xml =
                Document::parse(r#"<i3D><Files><File fileId="1"/></Files><Scene><ReferenceNode referenceId="1" nodeId="1"/></Scene></i3D>"#)
                    .unwrap();
            let root = xml.root();
            let file = xml.find(xml.find(root, "Files").unwrap(), "File").unwrap();
            xml.set(file, "filename", &path.to_string_lossy());
            let n = xml.find(xml.find(root, "Scene").unwrap(), "ReferenceNode").unwrap();
            xml.set(n, "name", &path.file_stem().unwrap_or_default().to_string_lossy());
            let source = Self::from_document(xml, None, self.paths.clone());
            return self.transfer(&source, &source.roots(), false, position, label);
        }
        let roots = match node {
            Some(node) => {
                let n = source.node_at_path(node).ok_or_else(|| SceneError::Invalid(format!("Node {node} fehlt in {}", path.display())))?;
                // Einzelne LOD-Stufen heißen nur „LOD0“, der Name des Objekts steht an der Gruppe darüber.
                if let Some(group) = source.parent(n).filter(|_| source.name(n).starts_with("LOD")) {
                    let name = source.name(group);
                    source.execute(Command::Rename { node: n, name })?;
                }
                vec![n]
            }
            None => source.roots(),
        };
        self.transfer(&source, &roots, node.is_some(), position, label)
    }

    /// Node zu einem Indexpfad (`1|0` oder `1>0`).
    fn node_at_path(&self, path: &str) -> Option<NodeId> {
        let mut found = None;
        for part in path.split(['|', '>']).filter(|p| !p.is_empty()) {
            let index: usize = part.trim().parse().ok()?;
            let list = found.map_or_else(|| self.roots(), |n| self.children(n));
            found = Some(*list.get(index)?);
        }
        found
    }

    /// Ein Bauteil wie [`Self::import_icon_part`] als eigenes Dokument im Speicher, Dateipfade bleiben auflösbar.
    pub fn icon_part(path: &Path, node: Option<&str>, paths: &crate::PathConfig) -> Result<Self> {
        let mut dest = Self::empty_selection(path, paths.clone());
        dest.import_icon_part(path, node)?;
        Ok(dest)
    }

    pub fn selection_document(&self, roots: &[NodeId], target: &Path) -> Result<Self> {
        let mut dest = Self::empty_selection(target, self.paths.clone());
        dest.transfer(self, roots, true, None, "I3D importieren")?;
        Ok(dest)
    }

    fn empty_selection(target: &Path, paths: crate::PathConfig) -> Self {
        let xml=Document::parse(r#"<?xml version="1.0" encoding="utf-8"?>
<i3D name="Selection" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Files/>
  <Materials/>
  <Shapes/>
  <Scene/>
  <UserAttributes/>
</i3D>
"#).unwrap();
        Self::from_document(xml, Some(target.to_owned()), paths)
    }

    /// Speichert `roots` als eigene i3d in `file`, mit dem Pivot im Ursprung statt an ihrer Stelle in der Map. Innerhalb des
    /// Mods verweist die Datei auf die vorhandenen Texturen. Anderswo (Asset-Ordner) entsteht ein eigener Ordner mit
    /// Kopien aller Dateien, damit das Asset in jeder Map funktioniert. Gibt die geschriebene i3d zurück.
    pub fn save_asset(&self, roots: &[NodeId], file: &Path) -> Result<PathBuf> {
        let roots = self.top_level(roots);
        if self.paths.is_protected(file) {
            return Err(SceneError::ProtectedPath(file.to_path_buf()));
        }
        if self.path().is_some_and(|p| same_file(p, file)) || self.files().iter().any(|f| same_file(&f.path, file)) {
            return Err(SceneError::Invalid("Diese Datei gehört zur geöffneten Map. Bitte einen anderen Namen wählen".into()));
        }
        let inside = self.path().and_then(crate::asset_catalog::project_dir).is_some_and(|p| crate::paths::contains(&p, file));
        let dir = file.parent().ok_or_else(|| SceneError::Invalid("Zielordner fehlt".into()))?;
        if inside {
            std::fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
            self.centered_document(&roots, file)?.save(file)?;
            return Ok(file.to_path_buf());
        }
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let temp = std::env::temp_dir().join(format!("betterGE-asset-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&temp).map_err(|e| io_err(&temp, e))?;
        let draft = temp.join(file.file_name().unwrap_or_default());
        let result = self
            .centered_document(&roots, &draft)
            .and_then(|mut doc| doc.save(&draft))
            .and_then(|_| crate::asset_files::install(&draft, dir, &self.paths));
        let _ = std::fs::remove_dir_all(&temp);
        Ok(result?.file)
    }

    /// Kopie von `roots` mit dem Pivot im Ursprung: ein Objekt an seinem Pivot, mehrere mittig auf Höhe des tiefsten.
    fn centered_document(&self, roots: &[NodeId], file: &Path) -> Result<Self> {
        let points: Vec<Vec3> = roots.iter().filter_map(|&n| Some(self.world_matrix(n)?.w_axis.truncate())).collect();
        let (lo, hi) = crate::math::bounds3(points).ok_or_else(|| SceneError::Invalid("Nichts ausgewählt".into()))?;
        let pivot = Vec3::new((lo.x + hi.x) / 2.0, lo.y, (lo.z + hi.z) / 2.0);
        let mut doc = self.selection_document(roots, file)?;
        let nodes = doc
            .roots()
            .into_iter()
            .map(|n| {
                let mut t = doc.local_transform(n);
                t.translation -= pivot;
                (n, t)
            })
            .collect();
        doc.execute(Command::SetTransforms { nodes })?;
        let roots = doc.roots();
        doc.shift_animation(&roots, -pivot)?;
        Ok(doc)
    }

    /// Dateiname für die i3d in `base`: auch andere Ordner desselben Mods relativ (`../placeables/x.i3d`), damit keine
    /// absoluten Pfade in den Mod geraten.
    pub(crate) fn portable_filename(&self, base: &Path, file: &Path, src: &Self) -> String {
        let file = crate::paths::lexical(file);
        let name = self.paths.to_i3d_filename(base, &file);
        if name.starts_with("$data/") || !Path::new(&name).is_absolute() {
            return name;
        }
        let project = crate::paths::mod_root(&base.join("x")).or_else(|| crate::asset_catalog::project_dir(src.path()?));
        project.and_then(|root| crate::paths::relative_within(&root, base, &file)).unwrap_or(name)
    }

    /// `filename` für einen neuen `<File>`-Eintrag dieser Map: im Mod relativ, im Spiel `$data/…`, sonst absolut.
    pub fn file_reference(&self, file: &Path) -> String {
        self.portable_filename(&self.base_dir(), file, self)
    }

    /// `position`: Weltposition eines einzelnen Roots; mehrere werden gemeinsam dorthin verschoben.
    fn transfer(&mut self, src: &Self, roots: &[NodeId], world: bool, position: Option<Vec3>, label: &str) -> Result<Vec<NodeId>> {
        if roots.is_empty() {
            return Err(SceneError::Invalid("Nichts ausgewählt".into()));
        }
        let mut clip = src.copy_subtrees(roots)?;
        let root = clip.xml.root();
        let (mut files, mut materials, mut shapes) = (Ids::new(), Ids::new(), Ids::new());
        collect(&clip.xml, root, FILE_KEYS, &mut files);
        collect(&clip.xml, root, &["materialIds", "materialId"], &mut materials);
        collect(&clip.xml, root, &["shapeId"], &mut shapes);
        for &id in materials.keys() {
            let mat = src.material(id).ok_or_else(|| SceneError::Invalid(format!("Material {id} fehlt")))?;
            collect(&src.doc, mat.node, FILE_KEYS, &mut files);
        }
        number(&mut materials, self.next_material_id() - 1)?;
        number(&mut files, self.next_file_id() - 1)?;
        number(&mut shapes, self.next_shape_id() - 1)?;
        rewrite(&mut clip.xml, root, FILE_KEYS, &files);
        rewrite(&mut clip.xml, root, &["materialIds", "materialId"], &materials);
        rewrite(&mut clip.xml, root, &["shapeId"], &shapes);
        // Änderung des Parent-Raums je kopiertem Root: ihre Animation hält lokale Werte und muss mitziehen
        let mut changes: HashMap<u32, Mat4> = HashMap::new();
        if world {
            for &n in roots {
                if let (Some(id), Some(p)) = (src.node_id_attr(n), src.parent(n).and_then(|p| src.world_matrix(p))) {
                    changes.insert(id, p);
                }
            }
            for (&n, &copy) in roots.iter().zip(&clip.roots) {
                if src.parent(n).is_some() {
                    write_transform(&mut clip.xml, copy, &Transform::from_matrix(&src.world_matrix(n).unwrap()));
                }
            }
        }
        if let Some(position) = position {
            let mut poses: Vec<Transform> = roots
                .iter()
                .map(|&n| if world { Transform::from_matrix(&src.world_matrix(n).unwrap()) } else { src.local_transform(n) })
                .collect();
            // Mehrere Roots sind um den Ursprung der Datei angeordnet, ein einzelner hat dort seinen Pivot.
            let origin = if poses.len() == 1 { poses[0].translation } else { Vec3::ZERO };
            let offset = Mat4::from_translation(position - origin);
            for ((pose, &copy), &n) in poses.iter_mut().zip(&clip.roots).zip(roots) {
                pose.translation += position - origin;
                clip.xml.set(copy, "translation", &crate::math::fmt_vec3(pose.translation));
                if let Some(id) = src.node_id_attr(n) {
                    let change = changes.entry(id).or_insert(Mat4::IDENTITY);
                    *change = offset * *change;
                }
            }
        }
        let base = self.base_dir();
        let mut slots = Vec::new();
        for tag in ["Files", "Materials", "Shapes", "PerInstanceMaterialParameters"] {
            history::parent_slots(&self.doc, self.doc.find(self.doc.root(), tag).unwrap_or(self.doc.root()), &mut slots);
        }
        let names: HashMap<u32, String> = files.keys().filter_map(|&id| Some((id, self.portable_filename(&base, &src.file(id)?.path, src)))).collect();
        let result = self.with_transaction(label, |doc| {
            for (&old, &new) in &shapes {
                if let Some(s) = src.derived_surface(old) {
                    doc.create_surface(new, &s.surface)?;
                    continue;
                }
                let mut entity = src
                    .shape_entity(old)
                    .cloned()
                    .ok_or_else(|| SceneError::Invalid(format!("Shape {old} fehlt oder ist nicht binär")))?;
                match &mut entity {
                    Entity::Mesh(m) => m.id = new,
                    Entity::Spline(s) => s.id = new,
                    Entity::NavMesh(n) => n.id = new,
                    _ => return Err(SceneError::Invalid(format!("Shape {old} nicht unterstützt"))),
                }
                doc.set_shape_entity(new, Some(entity))?;
            }
            let created = doc.insert_copies("Import", &clip, &vec![(None, None); roots.len()])?;
            let mut instances = Vec::new();
            let mut ids = HashMap::new();
            for (&a, &b) in roots.iter().zip(&created) {
                for (&old, &new) in src.subtree(a).iter().zip(doc.subtree(b)) {
                    if let (Some(old), Some(new)) = (src.node_id_attr(old), doc.node_id_attr(new)) {
                        ids.insert(old, new);
                    }
                }
            }
            doc.transfer_animation(src, &ids, &changes)?;
            if let Some(params) = src.doc.find(src.doc.root(), "PerInstanceMaterialParameters") {
                for n in src.doc.children(params) {
                    if let Some(id) = src.node_id_attr(n).and_then(|id| ids.get(&id)) {
                        instances.push((n, *id));
                    }
                }
            }
            let (_, delta) = history::record(&mut doc.doc, slots, true, vec![], |xml| {
                if !shapes.is_empty() {
                    section(xml, "Shapes")?;
                }
                for (&old, &new) in &files {
                    let f = src.file(old).ok_or_else(|| SceneError::Invalid(format!("Datei-ID {old} fehlt")))?;
                    let parent = section(xml, "Files")?;
                    let n = xml.copy_subtree(&src.doc, f.node)?;
                    xml.set(n, "fileId", &new.to_string());
                    let name = if f.filename.starts_with("$data/") {
                        f.filename.clone()
                    } else if base.as_os_str().is_empty() {
                        // ohne Speicherort: `$data/…` oder absolut
                        src.paths.to_i3d_filename(&src.paths.data_dir, &f.path)
                    } else {
                        names[&old].clone()
                    };
                    xml.set(n, "filename", &name);
                    xml.append_child(parent, n)?;
                }
                for (&old, &new) in &materials {
                    let parent = section(xml, "Materials")?;
                    let n = xml.copy_subtree(&src.doc, src.material(old).unwrap().node)?;
                    xml.set(n, "materialId", &new.to_string());
                    rewrite(xml, n, FILE_KEYS, &files);
                    xml.append_child(parent, n)?;
                }
                for (entry, id) in instances {
                    let parent = section(xml, "PerInstanceMaterialParameters")?;
                    let n = xml.copy_subtree(&src.doc, entry)?;
                    xml.set(n, "nodeId", &id.to_string());
                    xml.append_child(parent, n)?;
                }
                Ok::<_, SceneError>(())
            })?;
            doc.record_edit("Ressourcen", delta);
            Ok(created)
        });
        if let Ok(nodes) = &result {
            self.selection.set(nodes.iter().copied());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_material_ids_keep_their_subset() {
        let mut xml = Document::parse(r#"<i3D><Shape materialIds="1,,4"/><Shape materialIds="4 1"/><Shape materialIds="x"/></i3D>"#).unwrap();
        let mut ids = Ids::new();
        collect(&xml, xml.root(), &["materialIds"], &mut ids);
        number(&mut ids, 10).unwrap();
        let root = xml.root();
        rewrite(&mut xml, root, &["materialIds"], &ids);
        let lists: Vec<_> = xml.iter_tag("Shape").map(|n| xml.get_raw(n, "materialIds").unwrap()).collect();
        assert_eq!(lists, ["11,0,12", "12,11", "x"]);
    }
}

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
        let source = Self::open_with(
            path,
            OpenOptions {
                paths: self.paths.clone(),
                load_shapes: !reference,
            },
        )?;
        if source.roots().is_empty() {
            return Err(SceneError::Invalid("Leere Szene".into()));
        }
        let source = if reference {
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
            Self::from_document(xml, None, self.paths.clone())
        } else {
            source
        };
        self.transfer(&source, &source.roots(), false)
    }

    pub fn selection_document(&self, roots: &[NodeId], target: &Path) -> Result<Self> {
        let xml=Document::parse(r#"<?xml version="1.0" encoding="utf-8"?>
<i3D name="Selection" version="1.6" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://i3d.giants.ch/schema/i3d-1.6.xsd">
  <Files/>
  <Materials/>
  <Shapes/>
  <Scene/>
  <UserAttributes/>
</i3D>
"#).unwrap();
        let mut dest = Self::from_document(xml, Some(target.to_owned()), self.paths.clone());
        dest.transfer(self, roots, true)?;
        Ok(dest)
    }

    fn transfer(&mut self, src: &Self, roots: &[NodeId], world: bool) -> Result<Vec<NodeId>> {
        if roots.is_empty() || self.in_transaction() {
            return Err(SceneError::Invalid("Keine Auswahl oder laufende Bearbeitung".into()));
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
        if world {
            for (&n, &copy) in roots.iter().zip(&clip.roots) {
                if src.parent(n).is_some() {
                    write_transform(&mut clip.xml, copy, &Transform::from_matrix(&src.world_matrix(n).unwrap()));
                }
            }
        }
        let base = self.base_dir();
        let mut slots = Vec::new();
        for tag in ["Files", "Materials", "Shapes", "PerInstanceMaterialParameters"] {
            history::parent_slots(&self.doc, self.doc.find(self.doc.root(), tag).unwrap_or(self.doc.root()), &mut slots);
        }
        let result = self.with_transaction("I3D importieren", |doc| {
            for (&old, &new) in &shapes {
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
            if let Some(params) = src.doc.find(src.doc.root(), "PerInstanceMaterialParameters") {
                let mut ids = HashMap::new();
                for (&a, &b) in roots.iter().zip(&created) {
                    for (&old, &new) in src.subtree(a).iter().zip(doc.subtree(b)) {
                        if let Some(id) = src.node_id_attr(old) {
                            ids.insert(id, doc.node_id_attr(new).unwrap());
                        }
                    }
                }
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
                        f.path.to_string_lossy().replace('\\', "/")
                    } else {
                        src.paths.to_i3d_filename(&base, &f.path)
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

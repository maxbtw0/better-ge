//! Materialien: lesen, anlegen, zuweisen, Texturen, Shader und Shader-Parameter.

use serde_json::json;

use super::*;

fn material<'a>(c: &'a Context<'_>, id: u32) -> PyResult<&'a scene::Material> {
    c.map.material(id).ok_or_else(|| PyValueError::new_err(format!("Material {id} nicht gefunden")))
}

fn edit(id: u32, cmd: impl FnOnce(NodeId) -> Command) -> PyResult<()> {
    ctx(|c| {
        let node = material(c, id)?.node;
        c.map.execute(cmd(node)).map(|_| ()).map_err(err)
    })
}

/// Alle Materialien als `[(Id, Name), …]`.
#[pyfunction(name = "getMaterials")]
fn get_materials() -> PyResult<Vec<(u32, String)>> {
    ctx(|c| Ok(c.map.materials().iter().map(|m| (m.material_id, m.name.clone())).collect()))
}

/// Ein Material als dict.
#[pyfunction(name = "getMaterial")]
fn get_material(py: Python<'_>, material: u32) -> PyResult<Py<PyAny>> {
    ctx(|c| {
        let m = self::material(c, material)?;
        let file = |id: u32| c.map.file(id).map(|f| f.filename.clone());
        let textures = m.textures.iter().filter(|t| t.slot != "Custommap").map(|t| (t.slot.clone(), json!(file(t.file_id))));
        let maps = m.custom_maps.iter().map(|t| (t.name.clone(), json!(file(t.file_id))));
        let parameters = m.custom_parameters.iter().map(|(k, v)| (k.clone(), json!(v)));
        let attributes = c.map.attrs(m.node).into_iter().map(|(k, v)| (k, json!(v)));
        let info = json!({
            "id": m.material_id, "name": m.name,
            "attributes": attributes.collect::<serde_json::Map<_, _>>(),
            "textures": textures.collect::<serde_json::Map<_, _>>(),
            "shader": m.custom_shader_file.and_then(file), "variation": m.custom_shader_variation,
            "parameters": parameters.collect::<serde_json::Map<_, _>>(),
            "customMaps": maps.collect::<serde_json::Map<_, _>>(),
        });
        to_py(py, &info)
    })
}

/// Material-Ids eines Shapes, je Subset eine.
#[pyfunction(name = "getNodeMaterials")]
fn get_node_materials(n: usize) -> PyResult<Vec<Option<u32>>> {
    ctx(|c| {
        let ids = c.map.attr(node(c, n)?, "materialIds").unwrap_or_default();
        Ok(ids.split([',', ' ']).filter(|s| !s.is_empty()).map(|s| s.parse().ok()).collect())
    })
}

/// Einem Subset ein vorhandenes Material zuweisen.
#[pyfunction(name = "setNodeMaterial")]
#[pyo3(signature = (n, material, subset=0))]
fn set_node_material(n: usize, material: u32, subset: usize) -> PyResult<()> {
    ctx(|c| {
        let id = node(c, n)?;
        c.map.replace_subset_material(id, subset, material, false).map_err(err)
    })
}

/// Neues Material (grau) oder Kopie von `copyFrom`; gibt die Id zurück.
#[pyfunction(name = "createMaterial")]
#[pyo3(signature = (name, copyFrom=None))]
fn create_material(name: String, copyFrom: Option<u32>) -> PyResult<u32> {
    ctx(|c| {
        if let Some(from) = copyFrom {
            return c.map.duplicate_material(from, &name).map_err(err);
        }
        let doc = c.map.document();
        let section = doc.find(doc.root(), "Materials").ok_or_else(|| PyRuntimeError::new_err("i3d ohne <Materials>"))?;
        let id = c.map.next_material_id();
        let attrs = vec![
            ("name".into(), name),
            ("materialId".into(), id.to_string()),
            ("diffuseColor".into(), scene::insert::DEFAULT_DIFFUSE_COLOR.into()),
        ];
        c.map.execute(Command::CreateNode { parent: Some(section), index: None, tag: "Material".into(), attrs }).map_err(err)?;
        Ok(id)
    })
}

/// XML-Attribut des Materials, z. B. `diffuseColor`, `alphaBlending`, `customShaderVariation` (`None` entfernt).
#[pyfunction(name = "setMaterialAttribute")]
#[pyo3(signature = (material, name, value))]
fn set_material_attribute(material: u32, name: String, value: Option<String>) -> PyResult<()> {
    match name.as_str() {
        "materialId" => return Err(PyValueError::new_err("materialId ist fest vergeben")),
        "customShaderId" => return Err(PyValueError::new_err("Shader mit setMaterialShader setzen")),
        _ => {}
    }
    edit(material, |node| Command::SetAttribute { node, name, value })
}

/// Textur eines Slots (`Texture`, `Normalmap`, `Glossmap`, `Emissivemap`, …) setzen, `None` entfernt sie.
#[pyfunction(name = "setMaterialTexture")]
#[pyo3(signature = (material, slot, filename))]
fn set_material_texture(material: u32, slot: String, filename: Option<String>) -> PyResult<()> {
    if !scene::MATERIAL_SLOT_ORDER.contains(&slot.as_str()) {
        return Err(PyValueError::new_err(format!("slot: {}", scene::MATERIAL_SLOT_ORDER.join(", "))));
    }
    edit(material, |material| Command::SetMaterialTexture { material, slot, filename })
}

/// Normal und Gloss Map passend zur Diffuse Map setzen, sonst die Standardtexturen; gibt die gesetzten als dict zurück.
#[pyfunction(name = "autocompleteMaterial")]
fn autocomplete_material(material: u32) -> PyResult<std::collections::HashMap<&'static str, String>> {
    ctx(|c| {
        let m = self::material(c, material)?.clone();
        let maps = c.map.complete_maps(material).map_err(err)?;
        let commands: Vec<Command> = maps.iter().flat_map(|x| scene::texture_commands(&m, x.slot, Some(x.filename.clone()))).collect();
        c.map.execute_all("Autocomplete", commands).map_err(err)?;
        Ok(maps.into_iter().map(|x| (x.slot, x.filename)).collect())
    })
}

/// Shader-XML setzen (`None` entfernt ihn), auf Wunsch samt Variation.
#[pyfunction(name = "setMaterialShader")]
#[pyo3(signature = (material, filename, variation=None))]
fn set_material_shader(material: u32, filename: Option<String>, variation: Option<String>) -> PyResult<()> {
    edit(material, |material| Command::SetCustomShader { material, filename })?;
    match variation {
        Some(v) => set_material_attribute(material, "customShaderVariation".into(), Some(v)),
        None => Ok(()),
    }
}

/// Shader-Parameter als Text (`"1 0.5 0 1"`), `None` = Standardwert des Shaders.
#[pyfunction(name = "setMaterialParameter")]
#[pyo3(signature = (material, name, value))]
fn set_material_parameter(material: u32, name: String, value: Option<String>) -> PyResult<()> {
    edit(material, |material| Command::SetCustomParameter { material, name, value })
}

/// Shader-Textur (`Custommap`), `None` = Standardtextur des Shaders.
#[pyfunction(name = "setMaterialCustomMap")]
#[pyo3(signature = (material, name, filename))]
fn set_material_custom_map(material: u32, name: String, filename: Option<String>) -> PyResult<()> {
    edit(material, |material| Command::SetCustomMap { material, name, filename })
}

/// Shader-Parameter nur dieses Shapes als `[(Subset, Name, Wert), …]`.
#[pyfunction(name = "getInstanceParameters")]
fn get_instance_parameters(n: usize) -> PyResult<Vec<(u32, String, String)>> {
    ctx(|c| Ok(c.map.instance_parameters(node(c, n)?).into_iter().map(|p| (p.material_index, p.name, p.value.trim().to_string())).collect()))
}

/// Shader-Parameter nur für dieses Shape setzen, `None` entfernt ihn.
#[pyfunction(name = "setInstanceParameter")]
#[pyo3(signature = (n, name, value, subset=0))]
fn set_instance_parameter(n: usize, name: String, value: Option<String>, subset: u32) -> PyResult<()> {
    ctx(|c| {
        let shape = node(c, n)?;
        if c.map.tag(shape) != "Shape" {
            return Err(PyValueError::new_err(format!("{} ist kein Shape", c.map.name(shape))));
        }
        // GE schreibt nach jeder Komponente ein Leerzeichen
        let value = value.map(|v| v.split_whitespace().map(|p| format!("{p} ")).collect());
        c.map.execute(Command::SetInstanceParameter { shape, material_index: subset, name, value }).map(|_| ()).map_err(err)
    })
}

/// Material überall durch ein anderes ersetzen und löschen; gibt die Zahl der umgestellten Elemente zurück.
#[pyfunction(name = "replaceMaterial")]
fn replace_material(old: u32, new: u32) -> PyResult<usize> {
    ctx(|c| c.map.replace_materials(&[(old, new)], false).map_err(err))
}

/// Unbenutztes Material löschen; Fehler, wenn es noch benutzt wird.
#[pyfunction(name = "deleteMaterial")]
fn delete_material(material: u32) -> PyResult<()> {
    ctx(|c| c.map.delete_unused_materials(&[material]).map_err(err))
}

functions!(
    get_materials, get_material, get_node_materials, set_node_material, create_material, set_material_attribute, set_material_texture, autocomplete_material, set_material_shader,
    set_material_parameter, set_material_custom_map, get_instance_parameters, set_instance_parameter, replace_material, delete_material,
);

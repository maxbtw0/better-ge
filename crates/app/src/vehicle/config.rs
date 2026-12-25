//! Konfigurationsgruppen in Dokumentreihenfolge. UI und Szenenaufbau arbeiten auf demselben XML-Snapshot.
use i3dxml::Document;
use scene::NodeId;
use std::{collections::HashMap, path::Path, sync::Arc};

#[derive(Clone)]
pub struct Group {
    pub tag: String,
    title: Option<String>,
    pub labels: Vec<String>,
    nodes: Vec<NodeId>,
    pub default: usize,
    pub selected: usize,
}
impl Group {
    pub fn label(&self) -> &str {
        if let Some(title) = &self.title {
            return title;
        }
        match self.tag.as_str() {
            "ackermannSteeringConfiguration" => "Lenkung",
            "differentialConfiguration" => "Differenzial",
            "pipeConfiguration" => "Auswurfrohr",
            "foldingConfiguration" => "Klappmechanik",
            "wheelConfiguration" => "Bereifung",
            "motorConfiguration" => "Motor",
            "rimColorConfiguration" => "Felgenfarbe",
            "baseColorConfiguration" => "Grundfarbe",
            "designColorConfiguration" => "Designfarbe",
            "designConfiguration" => "Design",
            "frontloaderConfiguration" => "Frontlader",
            "attacherJointConfiguration" => "Anbau",
            "fillUnitConfiguration" => "Füllmenge",
            "fillVolumeConfiguration" => "Füllvolumen",
            "componentConfiguration" => "Komponenten",
            "consumerConfiguration" => "Verbrauch",
            "vehicleTypeConfiguration" => "Fahrzeugtyp",
            "configurationSet" => "Kombination",
            s => s.trim_end_matches("Configuration"),
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub pose: super::pose::Pose,
    pub xml: Arc<Document>,
    pub groups: Vec<Group>,
    membership: HashMap<NodeId, (usize, usize)>,
}

fn label(doc: &Document, n: NodeId, i: usize) -> String {
    let get = |key| doc.get(n, key).map(|s| s.into_owned()).filter(|s| !s.trim().is_empty());
    let name = get("name")
        .filter(|s| !s.starts_with("$l10n_"))
        .or_else(|| get("materialTemplateName"))
        .or_else(|| get("saveId"))
        .or_else(|| get("name").map(|s| s.trim_start_matches("$l10n_configuration_value").to_owned()))
        .unwrap_or_else(|| format!("Variante {}", i + 1));
    let name = match name.as_str() {
        "Yes" => "Ja".to_string(),
        "No" => "Nein".to_string(),
        "Default" | "DEFAULT" => "Standard".to_string(),
        _ => name,
    };
    let price = get("price").filter(|s| s != "0").map(|s| format!(" · {s} €")).unwrap_or_default();
    format!("{}. {name}{price}", i + 1)
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        Ok(Self::parse(super::read(path)?))
    }

    fn parse(doc: Document) -> Self {
        let mut groups = Vec::new();
        let mut membership = HashMap::new();
        for n in doc.iter() {
            let tag = doc.tag(n);
            if !tag.ends_with("Configuration") || membership.contains_key(&n) {
                continue;
            }
            let Some(parent) = doc.parent(n) else { continue };
            if !doc.tag(parent).ends_with("Configurations") {
                continue;
            }
            let nodes: Vec<_> = doc.children(parent).filter(|&x| doc.tag(x) == tag).collect();
            let default = nodes.iter().position(|&x| matches!(doc.get_raw(x, "isDefault"), Some("true" | "1"))).unwrap_or(0);
            let labels = nodes
                .iter()
                .enumerate()
                .map(|(i, &x)| {
                    membership.insert(x, (groups.len(), i));
                    label(&doc, x, i)
                })
                .collect();
            let title = doc.get(parent, "title").filter(|s| !s.starts_with("$l10n_")).map(|s| s.into_owned());
            groups.push(Group { title, tag: tag.to_owned(), nodes, labels, default, selected: default });
        }
        Self { xml: Arc::new(doc), groups, membership, pose: Default::default() }
    }

    pub fn active(&self, mut n: NodeId) -> bool {
        loop {
            if let Some(&(g, i)) = self.membership.get(&n) {
                if self.groups[g].selected != i {
                    return false;
                }
            }
            let Some(p) = self.xml.parent(n) else { return true };
            n = p;
        }
    }

    pub fn select(&mut self, group: usize, index: usize) {
        let Some(&node) = self.groups[group].nodes.get(index) else { return };
        self.groups[group].selected = index;
        for (attr, value) in self.xml.attrs(node) {
            let Some(tag) = attr.strip_suffix("Index").filter(|t| t.ends_with("Configuration")) else { continue };
            let Some(target) = value.parse::<usize>().ok().and_then(|i| i.checked_sub(1)) else { continue };
            for g in &mut self.groups {
                if g.tag == tag && target < g.labels.len() {
                    g.selected = target;
                }
            }
        }
    }

    pub fn enabled(&self, g: usize) -> bool {
        self.xml.parent(self.groups[g].nodes[0]).is_none_or(|n| self.active(n))
    }

    /// Die Räder einer Variante können nur einzelne Attribute von baseConfig überschreiben.
    pub fn wheels(&self) -> Result<Vec<Vec<NodeId>>, String> {
        let doc = &self.xml;
        let mut wheels = Vec::<Vec<NodeId>>::new();
        for (i, g) in self.groups.iter().enumerate().filter(|(_, g)| g.tag == "wheelConfiguration") {
            if !self.enabled(i) {
                continue;
            }
            let mut chain = Vec::new();
            let mut current = g.nodes[g.selected];
            while let Some(node) = doc.find(current, "wheels") {
                if chain.contains(&node) {
                    return Err("Zyklische Vererbung der Bereifung".into());
                }
                chain.push(node);
                let Some(base) = doc.get_raw(node, "baseConfig") else { break };
                current = g
                    .nodes
                    .iter()
                    .copied()
                    .find(|&x| doc.get_raw(x, "saveId") == Some(base))
                    .or_else(|| base.parse::<usize>().ok()?.checked_sub(1).and_then(|i| g.nodes.get(i).copied()))
                    .ok_or_else(|| format!("Radkonfiguration {base} fehlt"))?;
            }
            let mut set = Vec::<Vec<NodeId>>::new();
            for node in chain.into_iter().rev() {
                for (idx, w) in doc.children(node).filter(|&x| doc.tag(x) == "wheel").enumerate() {
                    if idx == set.len() {
                        set.push(Vec::new());
                    }
                    set[idx].insert(0, w);
                }
            }
            wheels.extend(set);
        }
        if !self.groups.iter().any(|g| g.tag == "wheelConfiguration") {
            wheels.extend(doc.iter_tag("wheel").filter(|&n| self.active(n)).map(|n| vec![n]));
        }
        Ok(wheels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icon_excludes_mapped_discharge_effect_but_keeps_pipe() {
        let config = Config::parse(
            Document::parse(
                r#"<vehicle><effects><effectNode effectNode="stream"/></effects><i3dMappings><i3dMapping id="stream" node="0>0"/></i3dMappings></vehicle>"#,
            )
            .unwrap(),
        );
        let mut map = scene::MapDocument::from_document(
            Document::parse(r#"<i3D><Scene><TransformGroup name="pipe" nodeId="1"><Shape name="geometry" nodeId="2"/></TransformGroup></Scene></i3D>"#)
                .unwrap(),
            None,
            Default::default(),
        );
        let pipe = map.roots()[0];
        let stream = map.children(pipe)[0];
        let hidden = crate::vehicle::assemble(&mut map, Path::new("vehicle.xml"), &config).unwrap();
        assert!(hidden.contains(&stream) || !map.is_visible(stream));
        assert!(!hidden.contains(&pipe) && map.is_visible(pipe));
    }
    #[test]
    fn switch_configuration_and_inherit_physics() {
        let mut c = Config::parse(
            Document::parse(
                r#"<vehicle><wheelConfigurations>
            <wheelConfiguration saveId="A"><wheels><wheel dimensions="a"><physics repr="rear"/></wheel></wheels></wheelConfiguration>
            <wheelConfiguration isDefault="true"><wheels baseConfig="A"><wheel dimensions="b"/></wheels></wheelConfiguration>
            </wheelConfigurations></vehicle>"#,
            )
            .unwrap(),
        );
        let w = c.wheels().unwrap();
        assert_eq!(w[0].len(), 2);
        assert!(c.active(w[0][0]) && !c.active(w[0][1]));
        c.groups[0].selected = 0;
        assert_eq!(c.wheels().unwrap(), vec![vec![w[0][1]]]);
        assert!(!c.active(w[0][0]) && c.active(w[0][1]));
    }
    #[test]
    fn cyclic_wheel_configs_fail() {
        let c = Config::parse(
            Document::parse(
                r#"<vehicle><wheelConfigurations><wheelConfiguration saveId="A"><wheels baseConfig="A"/></wheelConfiguration></wheelConfigurations></vehicle>"#,
            )
            .unwrap(),
        );
        assert!(c.wheels().is_err());
    }

    #[test]
    fn folding_and_animated_pipe_move_independently() {
        let mut c = Config::parse(
            Document::parse(
                r#"<vehicle>
          <foldable><foldingParts turnOnFoldMaxLimit="0.1"><foldingPart animationName="arms"/></foldingParts></foldable>
          <pipe><animation name="swing"/></pipe>
          <animations>
            <animation name="arms">
              <part node="0>0" startTime="0" endTime="1" startRot="0 0 0" endRot="0 0 15"/>
              <part node="0>0" startTime="4" endTime="6" startRot="0 0 15" endRot="0 0 150"/>
            </animation>
            <animation name="swing"><part node="0>1" startTime="0" endTime="6" startRot="0 0 0" endRot="0 -105 0"/></animation>
          </animations></vehicle>"#,
            )
            .unwrap(),
        );
        let mut m = scene::MapDocument::from_document(
            Document::parse(
                r#"<i3D><Scene><TransformGroup nodeId="1"><TransformGroup nodeId="2"/><TransformGroup nodeId="3"/></TransformGroup></Scene></i3D>"#,
            )
            .unwrap(),
            None,
            Default::default(),
        );
        let n = m.children(m.roots()[0]);
        c.pose_scene(&mut m, &HashMap::new());
        assert_eq!(m.shown_transform(n[0]).rotation_deg.z, 150.);
        c.pose.fold = 0.5;
        c.pose.pipe = 1.;
        c.pose_scene(&mut m, &HashMap::new());
        assert_eq!(m.shown_transform(n[0]).rotation_deg.z, 15.);
        assert_eq!(m.shown_transform(n[1]).rotation_deg.y, -105.);
        c.pose.fold = 1.;
        c.pose.pipe = 0.;
        c.pose_scene(&mut m, &HashMap::new());
        assert_eq!(m.shown_transform(n[0]).rotation_deg.z, 0.);
        assert_eq!(m.shown_transform(n[1]).rotation_deg.y, 0.);
        assert_eq!(m.local_transform(n[0]).rotation_deg.z, 0.);
    }
}

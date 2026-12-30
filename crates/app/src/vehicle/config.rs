//! Konfigurationsgruppen in Dokumentreihenfolge, im Fenster geordnet über [`Config::menu`](super::menu). UI und Szenenaufbau arbeiten auf demselben XML-Snapshot.
use super::texts::Texts;
use i3dxml::Document;
use scene::NodeId;
use std::{collections::HashMap, path::Path, sync::Arc};

#[derive(Clone)]
pub struct Group {
    pub tag: String,
    pub(super) title: Option<String>,
    /// Bei Farbgruppen folgen auf die Varianten der XML die Standardfarben und „Eigene Farbe“.
    pub labels: Vec<String>,
    pub(super) parent: NodeId,
    pub(super) nodes: Vec<NodeId>,
    pub default: usize,
    pub selected: usize,
    /// Eigene Farbe einer Farbgruppe, linear.
    pub custom: [f32; 3],
}
#[derive(Clone)]
pub struct Config {
    pub pose: super::pose::Pose,
    pub xml: Arc<Document>,
    pub groups: Vec<Group>,
    /// Gewählter Reifen (Marke, Modell), siehe [`Config::tires`](super::wheels).
    pub tire: Option<(String, String)>,
    membership: HashMap<NodeId, (usize, usize)>,
}

fn title(doc: &Document, n: NodeId, texts: &Texts) -> Option<String> {
    doc.get(n, "title").map(|s| texts.resolve(&s, None)).filter(|s| !s.is_empty())
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        Ok(Self::with_texts(super::read(path)?, &Texts::load(path)))
    }

    #[cfg(test)]
    pub(super) fn parse(doc: Document) -> Self {
        Self::with_texts(doc, &Texts::default())
    }

    fn with_texts(doc: Document, texts: &Texts) -> Self {
        let mut groups = Vec::new();
        let mut membership = HashMap::new();
        for n in doc.iter() {
            let tag = doc.tag(n);
            // Farbgruppe ganz ohne eigene Varianten, nur mit den Standardfarben
            if let Some(item) = tag.strip_suffix('s').filter(|t| super::colors::is_color(t)) {
                if !doc.children(n).any(|c| doc.tag(c) == item) {
                    let title = title(&doc, n, texts);
                    groups.push(Group { title, tag: item.to_owned(), parent: n, nodes: Vec::new(), labels: Group::default_labels(0), default: 0, selected: 0, custom: [1.0; 3] });
                }
                continue;
            }
            if !tag.ends_with("Configuration") || membership.contains_key(&n) {
                continue;
            }
            let Some(parent) = doc.parent(n) else { continue };
            if !doc.tag(parent).ends_with("Configurations") {
                continue;
            }
            let nodes: Vec<_> = doc.children(parent).filter(|&x| doc.tag(x) == tag).collect();
            let default = nodes.iter().position(|&x| matches!(doc.get_raw(x, "isDefault"), Some("true" | "1"))).unwrap_or(0);
            let mut labels: Vec<String> = nodes
                .iter()
                .enumerate()
                .map(|(i, &x)| {
                    membership.insert(x, (groups.len(), i));
                    super::menu::label(&doc, x, i, texts)
                })
                .collect();
            if super::colors::is_color(tag) {
                labels.extend(Group::default_labels(nodes.len()));
            }
            groups.push(Group { title: title(&doc, parent, texts), tag: tag.to_owned(), parent, nodes, labels, default, selected: default, custom: [1.0; 3] });
        }
        Self { xml: Arc::new(doc), groups, membership, tire: None, pose: Default::default() }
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

    /// Gilt ein `objectChange` am unbenutzten Fahrzeug? Ja direkt an der gewählten Variante und in `objectChanges`.
    /// Alles andere (Anbaugerät, Schlauch, Ballenart …) schaltet das Spiel erst bei Gebrauch um.
    pub fn applied(&self, n: NodeId) -> bool {
        let fixed = self.xml.parent(n).is_some_and(|p| self.membership.contains_key(&p) || self.xml.tag(p) == "objectChanges");
        fixed && self.active(n)
    }

    pub fn select(&mut self, group: usize, index: usize) {
        if index >= self.groups[group].labels.len() {
            return;
        }
        self.groups[group].selected = index;
        let Some(&node) = self.groups[group].nodes.get(index) else { return };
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
        self.active(self.groups[g].parent)
    }

    /// Beide zeigen dasselbe bis auf die Klappstellung.
    pub fn same_choice(&self, other: &Config) -> bool {
        let choice = |c: &Config| c.groups.iter().map(|g| (g.selected, g.custom)).collect::<Vec<_>>();
        Arc::ptr_eq(&self.xml, &other.xml) && self.tire == other.tire && choice(self) == choice(other)
    }

    /// Gruppe `tag`, wenn sie in der gewählten Zusammenstellung gilt.
    pub fn group(&self, tag: &str) -> Option<usize> {
        (0..self.groups.len()).find(|&g| self.groups[g].tag == tag && self.enabled(g))
    }

    /// Gewählte Variante der Bereifung und ihre `baseConfig`-Vorgänger.
    pub(super) fn wheel_chain(&self, g: &Group) -> Result<Vec<NodeId>, String> {
        let doc = &self.xml;
        let mut chain = vec![g.nodes[g.selected]];
        while let Some(base) = doc.find(chain[chain.len() - 1], "wheels").and_then(|w| doc.get_raw(w, "baseConfig")) {
            let next = g
                .nodes
                .iter()
                .copied()
                .find(|&x| doc.get_raw(x, "saveId") == Some(base))
                .or_else(|| base.parse::<usize>().ok()?.checked_sub(1).and_then(|i| g.nodes.get(i).copied()))
                .ok_or_else(|| t!("Wheel configuration {base} missing"))?;
            if chain.contains(&next) {
                return Err(t!("Cyclic inheritance of the tires").into());
            }
            chain.push(next);
        }
        Ok(chain)
    }

    /// Die Räder einer Variante können nur einzelne Attribute von baseConfig überschreiben.
    pub fn wheels(&self) -> Result<Vec<Vec<NodeId>>, String> {
        let doc = &self.xml;
        let mut wheels = Vec::<Vec<NodeId>>::new();
        for (i, g) in self.groups.iter().enumerate().filter(|(_, g)| g.tag == "wheelConfiguration") {
            if !self.enabled(i) {
                continue;
            }
            let mut set = Vec::<Vec<NodeId>>::new();
            for node in self.wheel_chain(g)?.into_iter().rev().filter_map(|c| doc.find(c, "wheels")) {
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

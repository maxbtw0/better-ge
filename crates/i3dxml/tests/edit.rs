//! Edit API: attribute and tree edits with exact expected output.
//! The base document is in GE-10 canonical layout, so after every edit the lossless output must also equal
//! the canonical writer's output (edits produce canonical formatting).

use i3dxml::{canonical, Document, EditError};

const BASE: &str = r#"<?xml version="1.0" encoding="iso-8859-1"?>

<i3D name="t" version="1.6">
  <Asset>
    <Export program="GIANTS Editor 64bit" version="10.0.14"/>
  </Asset>

  <Files>
    <File fileId="1" filename="a.png"/>
  </Files>


  <Materials>
  </Materials>


  <Shapes externalShapesFile="t.i3d.shapes">
  </Shapes>

  <Scene>
    <TransformGroup name="g" nodeId="1">
      <Shape name="s" shapeId="1" nodeId="2"/>
    </TransformGroup>
  </Scene>

</i3D>
"#;

fn base() -> Document {
    let d = Document::parse(BASE).unwrap();
    assert_eq!(d.write(), BASE);
    assert_eq!(canonical::write(&d), BASE);
    d
}

/// lossless output == expected == canonical output
fn check(d: &Document, expected: &str) {
    assert_eq!(d.write(), expected);
    assert_eq!(canonical::write(d), expected, "edit is not canonical");
}

fn first(d: &Document, tag: &str) -> i3dxml::NodeId {
    d.iter_tag(tag).next().unwrap()
}

#[test]
fn set_existing_attribute_escapes() {
    let mut d = base();
    let s = first(&d, "Shape");
    d.set(s, "name", "a&b<c\"d>e");
    assert_eq!(d.get(s, "name").unwrap(), "a&b<c\"d>e");
    assert_eq!(d.get_raw(s, "name").unwrap(), "a&amp;b&lt;c&quot;d>e");
    check(&d, &BASE.replace(r#"<Shape name="s""#, r#"<Shape name="a&amp;b&lt;c&quot;d>e""#));
}

#[test]
fn add_attributes_in_ge_order() {
    let mut d = base();
    let s = first(&d, "Shape");
    d.set(s, "translation", "1 2 3"); // between name and shapeId
    d.set(s, "castsShadows", "true"); // after nodeId
    d.set(s, "lockedgroup", "true"); // between name and translation
    d.set(s, "fooBar", "x"); // unknown -> appended
    check(
        &d,
        &BASE.replace(
            r#"<Shape name="s" shapeId="1" nodeId="2"/>"#,
            r#"<Shape name="s" lockedgroup="true" translation="1 2 3" shapeId="1" nodeId="2" castsShadows="true" fooBar="x"/>"#,
        ),
    );
    let names: Vec<_> = d.attrs(s).map(|(n, _)| n.to_string()).collect();
    assert_eq!(names, ["name", "lockedgroup", "translation", "shapeId", "nodeId", "castsShadows", "fooBar"]);
}

#[test]
fn remove_attribute() {
    let mut d = base();
    let s = first(&d, "Shape");
    assert!(d.remove_attr(s, "shapeId"));
    assert!(!d.remove_attr(s, "shapeId"));
    check(&d, &BASE.replace(r#" shapeId="1""#, ""));
}

#[test]
fn insert_elements() {
    let mut d = base();
    let tg = first(&d, "TransformGroup");
    // append a sibling Shape
    let n = d.create_element_with("Shape", &[("name", "n"), ("shapeId", "2"), ("nodeId", "3")]);
    d.append_child(tg, n).unwrap();
    // insert at index 0
    let n0 = d.create_element_with("TransformGroup", &[("name", "first"), ("nodeId", "4")]);
    d.insert_child(tg, 0, n0).unwrap();
    // child into a self-closing element -> element opens
    let old = first(&d, "Shape");
    let c = d.create_element_with("TransformGroup", &[("name", "c")]);
    d.append_child(old, c).unwrap();
    // into the empty always-open Materials, a Material (itself always-open) with a child
    let mats = first(&d, "Materials");
    let m = d.create_element_with("Material", &[("name", "m"), ("materialId", "1")]);
    let tex = d.create_element_with("Texture", &[("fileId", "1")]);
    d.append_child(m, tex).unwrap(); // built while detached, re-indented on insert
    d.append_child(mats, m).unwrap();
    // new top-level section between Shapes and Scene -> 3 line breaks before it
    let dynamics = d.create_element("Dynamics");
    d.insert_child(d.root(), 4, dynamics).unwrap();
    let expected = BASE
        .replace(
            "  <Materials>\n  </Materials>",
            "  <Materials>\n    <Material name=\"m\" materialId=\"1\">\n      <Texture fileId=\"1\"/>\n    </Material>\n  </Materials>",
        )
        .replace("  </Shapes>\n", "  </Shapes>\n\n\n  <Dynamics>\n  </Dynamics>\n")
        .replace(
            "      <Shape name=\"s\" shapeId=\"1\" nodeId=\"2\"/>\n",
            "      <TransformGroup name=\"first\" nodeId=\"4\"/>\n      <Shape name=\"s\" shapeId=\"1\" nodeId=\"2\">\n        <TransformGroup name=\"c\"/>\n      </Shape>\n      <Shape name=\"n\" shapeId=\"2\" nodeId=\"3\"/>\n",
        );
    check(&d, &expected);
    // tree queries
    let kids: Vec<_> = d.children(tg).map(|c| d.get(c, "name").unwrap().into_owned()).collect();
    assert_eq!(kids, ["first", "s", "n"]);
    assert_eq!(d.parent(c), Some(old));
    assert_eq!(d.depth(c), 4);
    assert_eq!(d.iter_tag("Shape").count(), 2);
}

#[test]
fn space_before_slash_and_gt() {
    let mut d = base();
    let s = first(&d, "Shape");
    let a = d.create_element_with("Arg", &[("value", "@1>2")]);
    d.append_child(s, a).unwrap();
    assert!(d.write().contains("<Arg value=\"@1>2\" />"));
    // Arg gets a child: opens without space, keeps canonical
    let x = d.create_element("Object");
    d.append_child(a, x).unwrap();
    assert!(d.write().contains("<Arg value=\"@1>2\">\n          <Object />\n        </Arg>"));
    assert_eq!(d.write(), canonical::write(&d));
    // removing the child closes it again with ' />'
    d.remove(x).unwrap();
    assert!(d.write().contains("<Arg value=\"@1>2\" />"));
    let g = d.create_element("Group");
    d.append_child(s, g).unwrap();
    let r = d.create_element("Rule");
    d.append_child(g, r).unwrap();
    assert!(d.write().contains("<Group >\n          <Rule/>\n        </Group>"));
    assert_eq!(d.write(), canonical::write(&d));
}

#[test]
fn remove_elements() {
    let mut d = base();
    let s = first(&d, "Shape");
    d.remove(s).unwrap();
    assert!(d.is_removed(s));
    let f = first(&d, "File");
    d.remove(f).unwrap();
    let expected = BASE
        .replace("    <TransformGroup name=\"g\" nodeId=\"1\">\n      <Shape name=\"s\" shapeId=\"1\" nodeId=\"2\"/>\n    </TransformGroup>", "    <TransformGroup name=\"g\" nodeId=\"1\"/>")
        .replace("  <Files>\n    <File fileId=\"1\" filename=\"a.png\"/>\n  </Files>", "  <Files>\n  </Files>");
    check(&d, &expected);
    assert_eq!(d.remove(d.root()), Err(EditError::IsRoot));
}

#[test]
fn move_reindents() {
    let mut d = base();
    let s = first(&d, "Shape");
    let scene = first(&d, "Scene");
    d.move_node(s, scene, 0).unwrap();
    let expected = BASE.replace(
        "    <TransformGroup name=\"g\" nodeId=\"1\">\n      <Shape name=\"s\" shapeId=\"1\" nodeId=\"2\"/>\n    </TransformGroup>",
        "    <Shape name=\"s\" shapeId=\"1\" nodeId=\"2\"/>\n    <TransformGroup name=\"g\" nodeId=\"1\"/>",
    );
    check(&d, &expected);
    // move the TransformGroup (with a subtree) into the Shape: deeper indentation
    let tg = first(&d, "TransformGroup");
    let inner = d.create_element_with("Shape", &[("name", "i")]);
    d.append_child(tg, inner).unwrap();
    d.move_node(tg, s, 0).unwrap();
    let expected = BASE.replace(
        "    <TransformGroup name=\"g\" nodeId=\"1\">\n      <Shape name=\"s\" shapeId=\"1\" nodeId=\"2\"/>\n    </TransformGroup>",
        "    <Shape name=\"s\" shapeId=\"1\" nodeId=\"2\">\n      <TransformGroup name=\"g\" nodeId=\"1\">\n        <Shape name=\"i\"/>\n      </TransformGroup>\n    </Shape>",
    );
    check(&d, &expected);
    assert_eq!(d.move_node(s, tg, 0), Err(EditError::Cycle));
}

#[test]
fn edit_errors() {
    let mut d = base();
    let s = first(&d, "Shape");
    let tg = first(&d, "TransformGroup");
    assert_eq!(d.insert_child(tg, 0, s), Err(EditError::Attached));
    let n = d.create_element("Shape");
    assert_eq!(d.insert_child(tg, 5, n), Err(EditError::IndexOutOfRange));
    assert_eq!(d.insert_child(n, 0, d.root()), Err(EditError::IsRoot));
    d.detach(s).unwrap();
    assert_eq!(d.insert_child(s, 0, s), Err(EditError::Cycle));
    d.remove(s).unwrap();
    assert_eq!(d.insert_child(tg, 0, s), Err(EditError::Removed));
}

#[test]
fn lossless_odd_formatting() {
    // comments, single quotes, raw '>' in values, CRLF, odd whitespace, DOCTYPE-less prolog, CDATA, epilog
    let src = "<?xml version=\"1.0\"?>\r\n<!-- head -->\r\n<i3D  a = 'x\"y' b=\"1>2\"\t>\r\n  <!-- c -->\r\n  <A x=\"&amp;&lt;\"   />\r\n  <B><![CDATA[<raw>]]>text</B>\r\n</i3D>\r\n<!-- tail -->\r\n";
    let mut d = Document::parse(src).unwrap();
    assert_eq!(d.write(), src);
    let r = d.root();
    assert_eq!(d.get(r, "a").unwrap(), "x\"y");
    assert_eq!(d.get(r, "b").unwrap(), "1>2");
    assert_eq!(d.get(first(&d, "A"), "x").unwrap(), "&<");
    // set on a single-quoted attribute keeps the quote and escapes the apostrophe
    d.set(r, "a", "it's");
    assert!(d.write().contains("a = 'it&apos;s'"));
    // insert keeps CRLF (top-level section: blank line before it, GE rule)
    let c = d.create_element("C");
    d.append_child(r, c).unwrap();
    assert!(d.write().contains("</B>\r\n\r\n  <C/>\r\n</i3D>"), "{:?}", d.write());
}

#[test]
fn parse_errors() {
    for bad in ["<a><b></a>", "<a>", "<a x=1/>", "<a/><b/>", "<a>x < y</a>", "<a x=\"1\"y=\"2\"/>", "text only"] {
        assert!(Document::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn latin1_bytes() {
    let raw = b"<a n=\"M\xfchle \xe9\"/>\n";
    let mut d = Document::from_bytes(raw).unwrap();
    assert_eq!(d.get(d.root(), "n").unwrap(), "M\u{fc}hle \u{e9}");
    assert_eq!(d.to_bytes().unwrap(), raw);
    d.set(d.root(), "n", "\u{20ac}");
    assert!(d.to_bytes().is_err());
}

#[test]
fn raw_slot_snapshot_restores_exactly() {
    // non-canonical formatting (CRLF, odd spacing) must also come back byte-exactly
    let src = "<i3D>\r\n  <Scene>\r\n    <A  x = 'q' />\r\n      <B/>\r\n  </Scene>\r\n</i3D>";
    let mut d = Document::parse(src).unwrap();
    let a = first(&d, "A");
    let b = first(&d, "B");
    let scene = first(&d, "Scene");
    let ids: Vec<i3dxml::NodeId> = (0..d.slot_count()).map(i3dxml::NodeId::from_index).collect();
    let before: Vec<_> = ids.iter().map(|&i| d.raw_node(i)).collect();
    let n0 = d.slot_count();
    d.move_node(b, a, 0).unwrap();
    d.set(a, "y", "1");
    let c = d.create_element("C");
    d.append_child(scene, c).unwrap();
    assert_ne!(d.write(), src);
    for (&i, r) in ids.iter().zip(before) {
        d.restore_raw_node(i, r);
    }
    for i in n0..d.slot_count() {
        d.restore_raw_node(i3dxml::NodeId::from_index(i), i3dxml::RawNode::default());
    }
    assert_eq!(d.write(), src);
    assert_eq!(i3dxml::NodeId::from_index(a.index()), a);
}

#[test]
fn end_tags_may_contain_trailing_whitespace() {
    let doc = i3dxml::Document::parse("<a><b x=\"1\"></b ></a\n>").unwrap();
    assert_eq!(doc.iter_tag("b").count(), 1);
    assert!(i3dxml::Document::parse("<a></b ></a>").is_err());
}

#[test]
fn element_content_keeps_cdata_comments_and_spacing() {
    let src = "<m>\r\n  <a>\r\n    alt &amp; neu\r\n  </a><!-- x --><b><![CDATA[eins\r\n<b>zwei</b>]]></b><c/><d><!-- nur Kommentar --></d>\r\n</m>";
    let mut d = Document::from_xml_bytes(src.as_bytes()).unwrap();
    let [a, b, c, e] = ["a", "b", "c", "d"].map(|t| first(&d, t));
    assert_eq!(d.content(a).unwrap(), "alt & neu");
    assert_eq!(d.content(b).unwrap(), "eins\n<b>zwei</b>");
    assert_eq!((d.content(c).unwrap(), d.content(e).unwrap()), (String::new(), String::new()));
    assert_eq!(d.content(d.root()), None);
    assert!(d.set_content(d.root(), "x", false).is_err());
    d.set_content(a, "\"A\" < B & C", false).unwrap();
    d.set_content(b, "x\ny ]]> z", false).unwrap();
    d.set_content(c, "Preis > 5", true).unwrap();
    d.set_content(e, "da", false).unwrap();
    assert_eq!(
        d.write(),
        "<m>\r\n  <a>\r\n    \"A\" &lt; B &amp; C\r\n  </a><!-- x --><b><![CDATA[x\r\ny ]]]]><![CDATA[> z]]></b><c><![CDATA[Preis > 5]]></c><d><!-- nur Kommentar -->da</d>\r\n</m>"
    );
    assert_eq!(d.content(b).unwrap(), "x\ny ]]> z");
    // iso-8859-1: Zeichen außerhalb gehen nur als Zeichenverweis, also nicht in CDATA
    let mut l = Document::from_xml_bytes(b"<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><m><![CDATA[a]]></m>").unwrap();
    l.set_content(l.root(), "Łódź", true).unwrap();
    let again = Document::from_xml_bytes(&l.to_bytes().unwrap()).unwrap();
    assert_eq!(again.content(again.root()).unwrap(), "Łódź");
}

//! Canonical GE-style writer: ignores stored trivia and text nodes, regenerates the layout from GE's rules.
//!
//! Port of `research/i3dxml/canonical.py`. Rules derived from the basegame files exported by
//! "GIANTS Editor 64bit" 10.x; reproduces all 202 of them byte-identically (see docs/format/i3d-xml.md).
//! Attributes are written in stored order (use [`crate::attr_order`] / `Document::set` for GE's order).

use crate::doc::{Document, NodeId};
use crate::escape::{escape, unescape};
use crate::latin1;

/// Tags GE writes as `<Tag ... />` (space before slash); all others `<Tag .../>`.
pub const SPACE_BEFORE_SLASH: &[&str] = &["Arg", "Distance", "LayerAttribute", "Mask", "Object", "OccluderLod"];
/// Tags whose opening tag GE writes as `<Tag ... >` (space before `>`).
pub const SPACE_BEFORE_GT: &[&str] = &["Group", "Rule", "Script"];
/// Containers GE never self-closes, even when empty: `<Tag ...>\n<indent></Tag>`.
pub const NEVER_SELFCLOSE: &[&str] = &[
    "Files",
    "Materials",
    "Material",
    "Shapes",
    "PerInstanceMaterialParameters",
    "UserAttributes",
    "FoliageMultiLayer",
    "Objects",
    "Scene",
    "Dynamics",
    "Asset",
    "i3D",
];
/// Line breaks before a top-level section (child of `<i3D>`); default 2 (= one blank line).
pub const TOP_NEWLINES: &[(&str, usize)] =
    &[("Asset", 1), ("Materials", 3), ("PerInstanceMaterialParameters", 3), ("Shapes", 3), ("Dynamics", 3)];

pub const PROLOG: &str = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n\n";

/// Write `doc` in GE's canonical format (decoded text).
pub fn write(doc: &Document) -> String {
    let mut out = String::with_capacity(1 << 16);
    out.push_str(PROLOG);
    write_el(doc, doc.root(), 0, true, &mut out);
    out.push('\n');
    out
}

/// Canonical output encoded as iso-8859-1.
pub fn to_bytes(doc: &Document) -> Result<Vec<u8>, latin1::EncodeError> {
    latin1::encode(&write(doc))
}

fn write_el(doc: &Document, id: NodeId, depth: usize, top: bool, out: &mut String) {
    let tag = doc.tag(id);
    out.push('<');
    out.push_str(tag);
    for (i, (name, raw)) in doc.attrs(id).enumerate() {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        if doc.attr_quote(id, i) == b'"' {
            out.push_str(raw);
        } else {
            out.push_str(&escape(&unescape(raw)));
        }
        out.push('"');
    }
    let mut kids = doc.children(id).peekable();
    if kids.peek().is_none() && !NEVER_SELFCLOSE.contains(&tag) {
        out.push_str(if SPACE_BEFORE_SLASH.contains(&tag) { " />" } else { "/>" });
        return;
    }
    out.push_str(if SPACE_BEFORE_GT.contains(&tag) { " >" } else { ">" });
    for c in kids {
        let nl = if top { TOP_NEWLINES.iter().find(|(t, _)| *t == doc.tag(c)).map_or(2, |x| x.1) } else { 1 };
        for _ in 0..nl {
            out.push('\n');
        }
        push_indent(out, depth + 1);
        write_el(doc, c, depth + 1, false, out);
    }
    out.push_str(if top { "\n\n" } else { "\n" });
    push_indent(out, depth);
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

"""Canonical GE-style writer: ignores stored trivia, regenerates formatting from rules.
Rules derived from basegame files exported by 'GIANTS Editor 64bit' 10.x (research/xml_canonical_test.py)."""
from .doc import Element, Text, escape

# tags that GE writes as '<Tag ... />' (space before slash); all others '<Tag .../>'
SPACE_BEFORE_SLASH = {'Arg', 'Distance', 'LayerAttribute', 'Mask', 'Object', 'OccluderLod'}
# tags whose opening tag GE writes as '<Tag ... >' (space before '>')
SPACE_BEFORE_GT = {'Group', 'Rule', 'Script'}
# containers GE never self-closes, even when empty: '<Tag ...>\n<indent></Tag>'
NEVER_SELFCLOSE = {'Files', 'Materials', 'Material', 'Shapes', 'PerInstanceMaterialParameters', 'UserAttributes',
                   'FoliageMultiLayer', 'Objects', 'Scene', 'Dynamics', 'Asset', 'i3D'}
# newlines before a top-level section (i3D child); default 2 (= one blank line)
TOP_NEWLINES = {'Asset': 1, 'Materials': 3, 'PerInstanceMaterialParameters': 3, 'Shapes': 3, 'Dynamics': 3}


def _write(el, depth, out):
    out.append('<' + el.tag)
    for a in el.attrs:
        out.append(f' {a[1]}="{a[4]}"')
    kids = el.elements
    if not kids and el.tag not in NEVER_SELFCLOSE:
        out.append(' />' if el.tag in SPACE_BEFORE_SLASH else '/>'); return
    out.append(' >' if el.tag in SPACE_BEFORE_GT else '>')
    top = el.parent is None
    for c in kids:
        nl = TOP_NEWLINES.get(c.tag, 2) if top else 1
        out.append('\n' * nl + '  ' * (depth + 1))
        _write(c, depth + 1, out)
    out.append(('\n\n' if top else '\n') + '  ' * depth + f'</{el.tag}>')


def write(doc) -> str:
    out = ['<?xml version="1.0" encoding="iso-8859-1"?>\n\n']
    _write(doc.root, 0, out)
    out.append('\n')
    return ''.join(out)

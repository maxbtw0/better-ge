"""Lossless i3d XML model: parse -> tree -> write gives the identical bytes.

Every Element keeps its attributes in order (raw, still XML-escaped) plus the exact formatting
('trivia': whitespace before attributes, before '>' / '/>'). Text between tags is kept as Text nodes.
Edits go through Element.set()/get() which escape/unescape values.
"""
import re, os, json

_ORDER = json.load(open(os.path.join(os.path.dirname(__file__), 'attr_order_ge10.json')))['order']

# start tags are matched quote-aware: GE writes raw '>' inside attribute values (e.g. Arg value="@123>...")
_TOKEN = re.compile(r'<\?.*?\?>|<!--.*?-->|<!\[CDATA\[.*?\]\]>|<!DOCTYPE[^>]*>|</[^>]+>'
                    r'|<[^\s/>!?]+(?:\s+[^\s=/>]+\s*=\s*(?:"[^"]*"|\'[^\']*\'))*\s*/?>|[^<]+', re.S)
_ATTR = re.compile(r'(\s+)([^\s=/>]+)(\s*=\s*)(["\'])(.*?)\4', re.S)
_START = re.compile(r'<([^\s/>]+)(.*?)(\s*)(/?)>$', re.S)

_ESC = [('&', '&amp;'), ('<', '&lt;'), ('"', '&quot;')]   # GE leaves '>' unescaped in attributes


def escape(s):
    for a, b in _ESC: s = s.replace(a, b)
    return s


def unescape(s):
    for a, b in reversed(_ESC): s = s.replace(b, a)
    return s.replace('&apos;', "'")


class Text:
    __slots__ = ("raw",)
    def __init__(self, raw): self.raw = raw


class Element:
    __slots__ = ("tag", "attrs", "children", "selfclose", "tail_ws", "parent", "fmt")

    def __init__(self, tag, attrs=None, parent=None):
        self.tag = tag
        self.attrs = attrs or []      # list of [ws, name, eq, quote, rawvalue]
        self.children = []
        self.selfclose = True
        self.tail_ws = ""             # whitespace before '>' or '/>'
        self.parent = parent

    # --- convenience API -------------------------------------------------
    def get(self, name, default=None):
        for a in self.attrs:
            if a[1] == name: return unescape(a[4])
        return default

    def set(self, name, value):
        """Change or add an attribute. New attributes are inserted at GE's canonical position (attr_order_ge10.json)."""
        v = escape(str(value))
        for a in self.attrs:
            if a[1] == name: a[4] = v; return
        new = [" ", name, "=", '"', v]
        order = _ORDER.get(self.tag, [])
        if name in order:
            rank = order.index(name)
            for i, a in enumerate(self.attrs):
                if a[1] in order and order.index(a[1]) > rank:
                    self.attrs.insert(i, new); return
        self.attrs.append(new)

    def remove(self, name):
        self.attrs = [a for a in self.attrs if a[1] != name]

    @property
    def elements(self):
        return [c for c in self.children if isinstance(c, Element)]

    def iter(self, tag=None):
        if tag is None or self.tag == tag: yield self
        for c in self.children:
            if isinstance(c, Element): yield from c.iter(tag)

    def find(self, tag):
        return next((c for c in self.elements if c.tag == tag), None)

    def __repr__(self):
        return f"<{self.tag} {' '.join(a[1] + '=' + repr(unescape(a[4])) for a in self.attrs[:4])}>"


class Document:
    def __init__(self):
        self.prolog = []   # tokens before root (xml decl, whitespace, comments)
        self.root = None
        self.epilog = []

    def iter(self, tag=None):
        return self.root.iter(tag)


def parse(text: str) -> Document:
    doc = Document(); stack = []
    for m in _TOKEN.finditer(text):
        tok = m.group(0)
        if tok.startswith('</'):
            el = stack.pop()
            el.selfclose = False
            if tok != f'</{el.tag}>': raise ValueError(f"unexpected {tok} for {el.tag} at {m.start()}")
            continue
        if tok.startswith('<') and not tok.startswith(('<?', '<!')):
            mm = _START.match(tok)
            tag, body, ws, slash = mm.groups()
            attrs = [list(a) for a in _ATTR.findall(body)]
            if ''.join(''.join(a[:3]) + a[3] + a[4] + a[3] for a in attrs) != body:
                raise ValueError(f"attribute parse mismatch in {tok[:80]}")
            el = Element(tag, attrs, stack[-1] if stack else None)
            el.tail_ws = ws
            if stack: stack[-1].children.append(el)
            elif doc.root is None: doc.root = el
            else: raise ValueError("second root")
            if not slash:
                el.selfclose = False
                stack.append(el)
            continue
        node = Text(tok)
        if stack: stack[-1].children.append(node)
        elif doc.root is None: doc.prolog.append(tok)
        else: doc.epilog.append(tok)
    if stack: raise ValueError(f"unclosed {stack[-1].tag}")
    return doc


def _write(el, out):
    out.append('<' + el.tag)
    for ws, n, eq, q, v in el.attrs:
        out.append(f'{ws}{n}{eq}{q}{v}{q}')
    out.append(el.tail_ws)
    if el.selfclose and not el.children:
        out.append('/>'); return
    out.append('>')
    for c in el.children:
        if isinstance(c, Element): _write(c, out)
        else: out.append(c.raw)
    out.append(f'</{el.tag}>')


def write(doc: Document) -> str:
    out = list(doc.prolog); _write(doc.root, out); out += doc.epilog
    return ''.join(out)


def load(path):
    return parse(open(path, encoding='iso-8859-1', newline='').read())


def save(doc, path):
    open(path, 'w', encoding='iso-8859-1', newline='').write(write(doc))

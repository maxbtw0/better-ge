# Hilfen für den Script Editor: Syntaxprüfung und Vervollständigung. Der bearbeitete Code wird nie ausgeführt, nur
# gelesen. Importiert werden ausschließlich betterGE und Module der Standardbibliothek.
import builtins
import importlib
import inspect
import keyword
import re
import sys
import warnings

SKIP = {"antigravity", "this", "test", "idlelib", "turtledemo", "lib2to3"}
STDLIB = set(getattr(sys, "stdlib_module_names", ())) | {
    "math", "random", "os", "sys", "re", "json", "time", "datetime", "itertools", "functools", "collections", "pathlib"}
OWN = {"betterGE", "bettereditor", "betterGE_tools"}
MODULES = (STDLIB | OWN) - SKIP
IDENT = re.compile(r"[^\W\d]\w*")
# Strings und Kommentare, damit deren Wörter nicht als Namen gelten.
NOISE = re.compile(r"'''.*?(?:'''|\Z)|\"\"\".*?(?:\"\"\"|\Z)|'(?:\\.|[^'\\\n])*'?|\"(?:\\.|[^\"\\\n])*\"?|#[^\n]*", re.S)
LITERALS = [(re.compile(r"[rbfuRBFU]{0,2}['\"]"), str), (re.compile(r"\["), list), (re.compile(r"\{\s*\}|\{[^:}]*:"), dict),
            (re.compile(r"\{"), set)]


def check(source):
    """(Zeile, Spalte, Endzeile, Endspalte, Meldung) des ersten Syntaxfehlers, Zeilen und Spalten ab 1; sonst None."""
    try:
        with warnings.catch_warnings():
            warnings.simplefilter("ignore")
            compile(source, "<Script Editor>", "exec", dont_inherit=True)
    except SyntaxError as e:
        line, col = e.lineno or 1, e.offset or 1
        end_line = getattr(e, "end_lineno", None) or line
        end_col = getattr(e, "end_offset", None) or 0
        return max(line, 1), max(col, 1), max(end_line, 1), max(end_col, 0), str(e.msg)
    except (ValueError, OverflowError, RecursionError, MemoryError) as e:
        return 1, 1, 1, 0, str(e)
    return None


def _module(name):
    if name.split(".")[0] not in MODULES:
        return None
    try:
        return importlib.import_module(name)
    except Exception:
        return None


def _imports(source):
    """Importierte Namen; auch in Code, der gerade nicht übersetzbar ist."""
    names = {}
    for m in re.finditer(r"^[ \t]*import[ \t]+([^\n#;]+)", source, re.M):
        for part in m.group(1).split(","):
            words = part.split()
            if len(words) == 3 and words[1] == "as":
                names[words[2]] = _module(words[0])
            elif len(words) == 1:
                module = _module(words[0])
                names[words[0].split(".")[0]] = sys.modules.get(words[0].split(".")[0]) if module else None
    for m in re.finditer(r"^[ \t]*from[ \t]+([\w.]+)[ \t]+import[ \t]*(\([^)]*\)?|[^\n#;]+)", source, re.M):
        module = _module(m.group(1))
        for part in m.group(2).strip("() \t\n").split(","):
            words = part.split()
            if words and module is not None:
                if words[0] == "*":
                    names.update((n, getattr(module, n)) for n in dir(module) if not n.startswith("_"))
                else:
                    names[words[-1]] = getattr(module, words[0], None)
    return names


class _Instance:
    """Ein Wert, von dem nur die Klasse bekannt ist."""

    def __init__(self, cls):
        self.cls = cls


def _names(value):
    """dir() ohne die alten snake_case-Namen der API, die es auch in camelCase gibt."""
    names = dir(value)
    if value is not sys.modules.get("betterGE"):
        return names
    known = set(names)
    return [n for n in names if "_" not in n or re.sub(r"_(\w)", lambda m: m.group(1).upper(), n) not in known - {n}]


def _member(value, name):
    if isinstance(value, _Instance):
        return inspect.getattr_static(value.cls, name, None)
    if inspect.ismodule(value):
        return getattr(value, name, None)
    return inspect.getattr_static(value, name, None) if inspect.isclass(value) else None


def _called(receiver, function, name):
    """Ergebnis eines Aufrufs, soweit ohne Ausführen bekannt."""
    if inspect.isclass(function):
        return _Instance(function)
    ge = sys.modules.get("betterGE")
    if ge is not None and isinstance(receiver, _Instance) and issubclass(receiver.cls, ge.Container):
        return _Instance(ge.Container if name in ("row", "column", "group", "footer") else ge.Widget)
    return None


def _resolve(path, source, imports, depth=0):
    parts = path.split(".")
    value = imports.get(parts[0])
    if value is None:
        value = _variable(parts[0], source, imports, depth)
    if value is None:
        value = getattr(builtins, parts[0], None)
        value = value if inspect.isclass(value) else None
    for part in parts[1:]:
        if value is None:
            return None
        value = _member(value, part)
    return value


def _variable(name, source, imports, depth):
    """Typ der letzten Zuweisung „name = …“: Literale, Klassen und Container von Skriptfenstern."""
    if depth > 8:
        return None
    found = re.findall(r"^[ \t]*%s[ \t]*=(?!=)[ \t]*([^\n]+)" % re.escape(name), source, re.M)
    if not found:
        return None
    value = found[-1]
    for pattern, cls in LITERALS:
        if pattern.match(value):
            return _Instance(cls)
    call = re.match(r"([^\W\d][\w.]*)\(", value)
    if not call:
        return None
    path = call.group(1)
    receiver, _, method = path.rpartition(".")
    return _called(_resolve(receiver, source, imports, depth + 1) if receiver else None,
                   _resolve(path, source, imports, depth + 1), method)


def _describe(value):
    """(Art, Zusatz): Signatur bei Funktionen und Klassen."""
    kind = "class" if inspect.isclass(value) else "module" if inspect.ismodule(value) else \
        "function" if callable(value) or isinstance(value, (staticmethod, classmethod)) else "value"
    detail = ""
    if kind in ("function", "class"):
        try:
            sig = inspect.signature(getattr(value, "__func__", value))
            detail = "(" + ", ".join(str(p) for n, p in sig.parameters.items() if n not in ("self", "cls")) + ")"
        except (ValueError, TypeError):
            pass
    return kind, detail


def complete(source, before):
    """Vorschläge [(Name, Art, Zusatz)] für die Stelle nach `before` (Text bis zum Cursor) im ganzen Text `source`.
    Ist das getippte Wort selbst schon ein bekannter Name, steht es an erster Stelle."""
    line = before[before.rfind("\n") + 1:]
    prefix = re.search(r"\w*$", line).group()
    head = line[:len(line) - len(prefix)]
    imports = _imports(source)
    out = {}

    def add(name, kind, detail=""):
        if name.lower().startswith(prefix.lower()) and (prefix.startswith("_") or not name.startswith("_")):
            out.setdefault(name, (kind, detail))

    m = re.match(r"\s*from\s+([\w.]+)\s+import\s+[\w\s,(]*$", head)
    if m:
        value = _module(m.group(1))
        for name in _names(value) if value is not None else ():
            add(name, *_describe(getattr(value, name, None)))
    elif re.match(r"\s*(?:from|import)\s+(?:[\w\s,]*,\s*)?$", head):
        for name in MODULES:
            add(name, "module")
    elif head.rstrip().endswith("."):
        if re.search(r"(?<![\w.])\d+\.$", head):
            return []
        path = re.search(r"([^\W\d]\w*(?:\.\w+)*)\.$", head)
        value = _resolve(path.group(1), source, imports) if path else None
        if value is not None:
            target = value.cls if isinstance(value, _Instance) else value
            for name in _names(target):
                # getattr_static: keine Eigenschaften (property) des Nutzers oder der Bibliothek auslösen
                item = getattr(value, name, None) if inspect.ismodule(value) else inspect.getattr_static(target, name, None)
                add(name, *_describe(item))
        else:
            words = re.findall(r"\.([^\W\d]\w*)", NOISE.sub(" ", source))
            for name in words:
                if name != prefix or words.count(name) > 1:
                    add(name, "value")
    else:
        code = NOISE.sub(" ", source)
        functions = set(re.findall(r"\bdef\s+(\w+)", code))
        classes = set(re.findall(r"\bclass\s+(\w+)", code))
        for name, value in imports.items():
            if value is not None:
                add(name, *_describe(value))
        words = IDENT.findall(re.sub(r"\.\s*\w+", " ", code))
        for name in words:
            # Das gerade getippte Wort zählt nur, wenn es noch anderswo steht.
            if name == prefix and words.count(name) < 2:
                continue
            if not keyword.iskeyword(name) and not hasattr(builtins, name):
                add(name, "function" if name in functions else "class" if name in classes else "value")
        for name in keyword.kwlist:
            add(name, "keyword")
        for name in dir(builtins):
            add(name, *_describe(getattr(builtins, name)))
    names = sorted(out, key=lambda n: (n != prefix, not n.startswith(prefix), out[n][0] == "keyword" and len(prefix) < 2, n.lower()))
    return [(n, *out[n]) for n in names[:200]]

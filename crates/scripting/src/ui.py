# Fenster-API von betterGE (wird beim Registrieren des Moduls im Modul-Namensraum ausgeführt).
#
#   win = ge.Window("Titel", width=400, onClose=None)
#   text = win.textArea("", height=300, readOnly=True)
#   row = win.row()
#   row.button("OK", lambda: print("geklickt"))
#   text.setValue("neu")
#
# Aussehen wie die Editor-Dialoge: Titelleiste, Esc schließt, Größe änderbar. win.footer() ist die Fußleiste
# (Buttons rechts, button(..., primary=True) = Hauptaktion in Akzentfarbe). Eine textArea ohne height füllt den
# restlichen Platz.
#
# Container (Window, row(), column(), group(), footer()) haben die Methoden label, button, textArea, textField, checkbox,
# number, choice, separator, row, column, group. Alle Widgets: getValue(), setValue(v), setEnabled(b),
# setTooltip(t). number(..., live=False) meldet Änderungen erst nach dem Ziehen. onChange-Callbacks bekommen den neuen Wert, onClick und onClose nichts.
# Ein neues Fenster mit gleichem Titel ersetzt das alte (erneuter Skriptlauf).


class Widget:
    """Ein Element eines Skriptfensters."""

    def __init__(self, window, wid):
        self.window = window
        self.id = wid

    def getValue(self):
        return _uiGet(self.window._id, self.id)

    def setValue(self, value):
        _uiSet(self.window._id, self.id, "value", value)

    def setEnabled(self, enabled=True):
        _uiSet(self.window._id, self.id, "enabled", enabled)

    def setTooltip(self, text):
        _uiSet(self.window._id, self.id, "tooltip", text)

    def setOptions(self, options):
        _uiSet(self.window._id, self.id, "options", list(options))

    def __repr__(self):
        return f"<betterGE.Widget {self.id} in {self.window!r}>"


class Container(Widget):
    """Spalte, Zeile oder Gruppe; neue Widgets werden ans Ende angehängt."""

    def _add(self, kind, cls=Widget, callback=None, changed=False, **kw):
        w = cls(self.window, _uiAdd(self.window._id, self.id, kind, **kw))
        if callback is not None:
            fn = (lambda: callback(w.getValue())) if changed else callback
            _uiSetCallback(self.window._id, w.id, fn)
        return w

    def label(self, text, width=None, tooltip=""):
        return self._add("label", text=str(text), width=width, tooltip=tooltip)

    def button(self, text, onClick=None, width=None, height=None, tooltip="", primary=False):
        return self._add("button", callback=onClick, text=str(text), width=width, height=height, tooltip=tooltip,
                         primary=primary)

    def textArea(self, value="", readOnly=False, onChange=None, width=None, height=None, tooltip=""):
        return self._add("textArea", callback=onChange, changed=True, value=value, read_only=readOnly,
                         width=width, height=height, tooltip=tooltip)

    def textField(self, text="", value="", onChange=None, width=None, tooltip=""):
        return self._add("textField", callback=onChange, changed=True, text=str(text), value=value, width=width,
                         tooltip=tooltip)

    def checkbox(self, text, value=False, onChange=None, tooltip=""):
        return self._add("checkbox", callback=onChange, changed=True, text=str(text), value=bool(value),
                         tooltip=tooltip)

    def number(self, text="", value=0.0, min=None, max=None, decimals=2, onChange=None, width=None, tooltip="",
               live=True):
        """live=False: onChange erst nach dem Ziehen bzw. beim Verlassen des Felds (für teure Callbacks)."""
        return self._add("number", callback=onChange, changed=True, text=str(text), value=float(value), min=min,
                         max=max, decimals=decimals, width=width, tooltip=tooltip, live=bool(live))

    def choice(self, text, options, selected=0, onChange=None, width=None, tooltip=""):
        return self._add("choice", callback=onChange, changed=True, text=str(text), value=int(selected),
                         options=[str(o) for o in options], width=width, tooltip=tooltip)

    def separator(self):
        return self._add("separator")

    def row(self, width=None):
        return self._add("row", cls=Container, width=width)

    def column(self, width=None):
        return self._add("column", cls=Container, width=width)

    def group(self, title, width=None):
        return self._add("group", cls=Container, text=str(title), width=width)


class Window(Container):
    """Ein schwebendes Fenster im Editor. Bleibt nach dem Skriptende offen."""

    def __init__(self, title, width=None, height=None, onClose=None):
        self._id = _uiWindow(str(title), width, height)
        self.title = str(title)
        super().__init__(self, 0)
        if onClose is not None:
            _uiSetCallback(self._id, None, onClose)

    def footer(self):
        """Fußleiste wie bei den Editor-Dialogen: Buttons rechtsbündig, andere Widgets links."""
        return self._add("footer", cls=Container)

    def close(self):
        _uiClose(self._id)

    def isOpen(self):
        return _uiIsOpen(self._id)

    def __repr__(self):
        return f"<betterGE.Window {self.title!r}>"

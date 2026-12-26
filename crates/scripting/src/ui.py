# Window API of betterGE (executed in the module namespace when the module is registered).
#
#   win = ge.Window("Title", width=400, onClose=None)
#   text = win.textArea("", height=300, readOnly=True)
#   row = win.row()
#   row.button("OK", lambda: print("clicked"))
#   text.setValue("new")
#
# Looks like the editor dialogs: title bar, Esc closes, resizable. win.footer() is the footer
# (buttons on the right, button(..., primary=True) = main action in the accent color). A textArea without height fills
# the remaining space.
#
# Containers (Window, row(), column(), group(), footer()) have the methods label, button, textArea, textField,
# checkbox, number, choice, separator, row, column, group. All widgets: getValue(), setValue(v), setEnabled(b),
# setTooltip(t). number(..., live=False) reports changes only after dragging. onChange callbacks receive the new
# value, onClick and onClose nothing. A new window with the same title replaces the old one (script run again).


class Widget:
    """An element of a script window."""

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
    """Column, row or group; new widgets are appended at the end."""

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
        """live=False: onChange only after dragging or when leaving the field (for expensive callbacks)."""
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
    """A floating window in the editor. Stays open after the script ends."""

    def __init__(self, title, width=None, height=None, onClose=None):
        self._id = _uiWindow(str(title), width, height)
        self.title = str(title)
        super().__init__(self, 0)
        if onClose is not None:
            _uiSetCallback(self._id, None, onClose)

    def footer(self):
        """Footer as in the editor dialogs: buttons on the right, other widgets on the left."""
        return self._add("footer", cls=Container)

    def close(self):
        _uiClose(self._id)

    def isOpen(self):
        return _uiIsOpen(self._id)

    def __repr__(self):
        return f"<betterGE.Window {self.title!r}>"

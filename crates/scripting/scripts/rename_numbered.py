# Name: Rename Numbered
# Description: Renames the selection or its children with consecutive numbers, e.g. lightNode001, lightNode002, …
#
# Extends the GE script “Name.lua” (Max) with a window for prefix, start number, digits and preview.

import betterGE as ge


def main():
    win = ge.Window("Rename Numbered", width=430, height=440)
    g = win.group("Objects")
    target = g.choice("Target", ["Selection", "Direct children of the selection"], 1 if len(ge.getSelected()) == 1 else 0,
                      onChange=lambda _: show())
    order = g.choice("Order", ["As in the scene tree", "As selected"], 0, onChange=lambda _: show())
    g = win.group("Name")
    prefix = g.textField("Prefix", "lightNode", onChange=lambda _: show())
    suffix = g.textField("Suffix", "", onChange=lambda _: show())
    start = g.number("First number", 1, min=0, max=1000000, decimals=0, onChange=lambda _: show())
    digits = g.number("Digits", 3, min=1, max=9, decimals=0, onChange=lambda _: show(), tooltip="Padded with zeros, e.g. 3 for 001")
    restart = g.checkbox("Restart the numbers for each parent", False)
    info = win.label("")

    def nodes():
        """Groups of nodes that are numbered together."""
        chosen = ge.getSelected()
        chosen = ge.sortByHierarchy(chosen) if order.getValue() == 0 else chosen
        return [ge.getChildren(n) for n in chosen] if target.getValue() == 1 else [chosen]

    def name(i):
        return f"{prefix.getValue()}{int(start.getValue()) + i:0{int(digits.getValue())}d}{suffix.getValue()}"

    def show():
        order.setEnabled(target.getValue() == 0 or len(ge.getSelected()) > 1)
        restart.setEnabled(target.getValue() == 1)
        n = sum(len(g) for g in nodes())
        info.setValue(f"{n} object(s), e.g. {name(0)}" if n else "Nothing to rename selected")

    def run():
        i = total = 0
        for group in nodes():
            if restart.getValue() and target.getValue() == 1:
                i = 0
            for n in group:
                if ge.getName(n) != name(i):
                    ge.setName(n, name(i))
                    total += 1
                i += 1
        show()
        print(f"{total} object(s) renamed" if total or i else "Nothing to rename selected")

    bar = win.footer()
    bar.button("Close", win.close)
    bar.button("Rename", run, primary=True)
    show()


main()

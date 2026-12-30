"""What a Word file holds, in reading order: paragraphs, tables, pictures."""
import zipfile
from dataclasses import dataclass, field

from lxml import etree

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
FALLBACK = "{http://schemas.openxmlformats.org/markup-compatibility/2006}Fallback"
A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"


@dataclass
class Par:
    text: str
    sizes: list  # points, one per character
    in_table: bool


@dataclass
class Word:
    pars: list = field(default_factory=list)
    tables: list = field(default_factory=list)  # each: rows of cell texts, merged cells once
    pictures: int = 0
    repeated: str = ""  # what Word itself repeats on every page: headers, footers, head rows of tables
    sections: list = field(default_factory=list)  # (width, height) in mm


def _paragraph(p, out, in_table, default):
    text, sizes = [], []

    def walk(node, size):
        for n in node:
            if n.tag == W + "r":
                s = n.find(f"{W}rPr/{W}sz")
                now = float(s.get(W + "val")) / 2 if s is not None else size
                for x in n:
                    if x.tag == W + "t" and x.text:
                        text.append(x.text)
                        sizes.extend([now] * len(x.text))
                    elif x.tag in (W + "tab", W + "br", W + "cr", W + "ptab"):
                        text.append(" ")
                        sizes.append(now)
                    elif x.tag == W + "noBreakHyphen":
                        text.append("-")
                        sizes.append(now)
                    elif x.tag != W + "rPr":
                        boxes(x)
            elif n.tag in (W + "hyperlink", W + "ins", W + "smartTag", W + "sdt", W + "sdtContent", W + "fldSimple"):
                walk(n, size)

    held = []

    def boxes(node):
        if node.tag == FALLBACK:
            return
        if node.tag == W + "txbxContent":
            held.append(node)
            return
        for c in node:
            boxes(c)
    walk(p, default)
    out.pars.append(Par("".join(text), sizes, in_table))
    for h in held:
        _blocks(h, out, in_table, default)


def _table(t, out, default):
    grid, above = [], {}
    for r in t.iter(W + "tr"):
        # Rows of nested tables come with their own table.
        if next(r.iterancestors(W + "tbl")) is not t:
            continue
        row, col = [], 0
        before = r.find(f"{W}trPr/{W}gridBefore")
        col += int(before.get(W + "val")) if before is not None else 0
        for c in r.findall(W + "tc") + r.findall(f"{W}sdt/{W}sdtContent/{W}tc"):
            span = c.find(f"{W}tcPr/{W}gridSpan")
            span = int(span.get(W + "val")) if span is not None else 1
            merge = c.find(f"{W}tcPr/{W}vMerge")
            start = len(out.pars)
            _blocks(c, out, True, default)
            text = " ".join(p.text for p in out.pars[start:]).strip()
            if r.find(f"{W}trPr/{W}tblHeader") is not None:
                out.repeated += "\n".join(p.text for p in out.pars[start:]) + "\n"
            if merge is not None and merge.get(W + "val") != "restart" and col in above:
                cell = above[col]
                cell["rs"] += 1
            else:
                cell = {"text": text, "row": len(grid), "col": col, "cs": span, "rs": 1}
                row.append(cell)
            for k in range(col, col + span):
                above[k] = cell
            col += span
        grid.append(row)
    out.tables.append(grid)


def _blocks(node, out, in_table, default):
    for n in node:
        if n.tag == W + "p":
            _paragraph(n, out, in_table, default)
        elif n.tag == W + "tbl":
            _table(n, out, default)
        elif n.tag in (W + "sdt", W + "sdtContent", W + "ins"):
            _blocks(n, out, in_table, default)


def read(path):
    out = Word()
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        default = 10.0
        if "word/styles.xml" in names:
            s = etree.fromstring(z.read("word/styles.xml")).find(f"{W}docDefaults/{W}rPrDefault/{W}rPr/{W}sz")
            default = float(s.get(W + "val")) / 2 if s is not None else 10.0
        parts = sorted(n for n in names if n.startswith("word/header")) + ["word/document.xml"]
        parts += sorted(n for n in names if n.startswith("word/foot"))
        for name in parts:
            root = etree.fromstring(z.read(name))
            body = root.find(W + "body") if name.endswith("document.xml") else root
            if "notes" in name:
                body = [x for note in root for x in note]
            start = len(out.pars)
            _blocks(body, out, False, default)
            if "header" in name or "footer" in name:
                out.repeated += "\n".join(p.text for p in out.pars[start:]) + "\n"
            out.pictures += sum(1 for _ in root.iter(A + "blip"))
            for s in root.iter(W + "pgSz"):
                out.sections.append((float(s.get(W + "w")) / 56.7, float(s.get(W + "h")) / 56.7))
    return out

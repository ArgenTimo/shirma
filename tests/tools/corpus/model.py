"""One description of a page, two forms of it: HTML (for PDF, scans and photos) and Word.

Text markup: [[TYPE|text]] confidential, ~~text~~ handwriting, **bold**, //italic//,
{{40|text}} text on a ruled line of 40 mm (empty text: an empty line).
"""
import base64
import html
import io
import re
from dataclasses import dataclass, field

MARK = re.compile(r"(\[\[[A-Z_]+\||\]\]|~~|\*\*|//|\{\{\d+\||\}\})")


@dataclass
class P:
    text: str
    align: str = "left"
    size: float = 11
    bold: bool = False
    indent: float = 0
    after: float = 1.5
    left: float = 0
    spaced: float = 0
    colour: str = "#111111"


@dataclass
class Cell:
    content: object
    cs: int = 1
    rs: int = 1
    align: str = ""
    bold: bool = False
    fill: str = ""
    turned: bool = False


@dataclass
class T:
    """`layout`: a borderless table which only places things; it is not scored as a table. `border`: True, False or
    "rows" for lines under the rows only."""
    rows: list
    widths: list
    border: object = True
    layout: bool = False
    size: float = 10
    after: float = 2
    aligns: list = field(default_factory=list)


@dataclass
class Gap:
    mm: float


@dataclass
class Rule:
    after: float = 2


@dataclass
class Img:
    """A picture over the text. `kind`: stamp, signature, logo, photo. Millimetres from the page corner."""
    kind: str
    png: bytes
    x: float
    y: float
    w: float
    h: float
    text: str = ""
    # ("line" or "cell", number): x and y are then the shift from the middle of that empty line or cell.
    at: tuple = ()


@dataclass
class Page:
    blocks: list
    images: list = field(default_factory=list)
    w: float = 210
    h: float = 297
    margin: tuple = (18, 18, 15, 22)  # top right bottom left
    font: str = "Liberation Serif"
    border: bool = False


@dataclass
class Doc:
    name: str
    lang: str
    kind: str
    pages: list
    keep: list = field(default_factory=list)


def columns(left, right, widths, size=11, after=2):
    return T([[Cell(left), Cell(right)]], widths, border=False, layout=True, size=size, after=after)


def runs(text):
    """(text, {type, hand, bold, italic, line}) in order."""
    state = {"type": None, "hand": False, "bold": False, "italic": False, "line": 0}
    out = []
    for piece in MARK.split(text):
        if not piece:
            continue
        if piece.startswith("[[") and piece.endswith("|"):
            state = {**state, "type": piece[2:-1]}
        elif piece == "]]":
            state = {**state, "type": None}
        elif piece == "~~":
            state = {**state, "hand": not state["hand"]}
        elif piece == "**":
            state = {**state, "bold": not state["bold"]}
        elif piece == "//":
            state = {**state, "italic": not state["italic"]}
        elif piece.startswith("{{"):
            state = {**state, "line": int(piece[2:-1])}
            out.append(("", {**state, "open": True}))
        elif piece == "}}":
            out.append(("", {**state, "close": True}))
            state = {**state, "line": 0}
        else:
            out.append((piece, dict(state)))
    return out


# --- HTML ---------------------------------------------------------------

CSS = """
*{box-sizing:border-box} body{margin:0}
.page{position:relative;overflow:hidden;break-after:page;background:#fff;color:#111}
.b{margin:0;white-space:pre-wrap;line-height:1.16}
.h{font-family:Hand;font-size:1.25em;line-height:.8;color:#1b2f7d}
.l{display:inline-block;border-bottom:.25mm solid #222;text-align:center;vertical-align:baseline;line-height:1.05;min-height:1em}
table{border-collapse:collapse;table-layout:fixed}
td{vertical-align:top;padding:.6mm 1.2mm;overflow-wrap:break-word}
table.g td{border:.25mm solid #222}
table.u td{border-bottom:.2mm solid #444}
table.y>tbody>tr>td{padding:0 2mm 0 0}
.i{position:absolute;mix-blend-mode:multiply}
"""


def html_runs(text):
    out = []
    for t, s in runs(text):
        if s.get("open"):
            out.append(f'<span class="l" style="min-width:{s["line"]}mm">')
            continue
        if s.get("close"):
            out.append("</span>")
            continue
        body = html.escape(t)
        if s["bold"]:
            body = f"<b>{body}</b>"
        if s["italic"]:
            body = f"<i>{body}</i>"
        cls = "h" if s["hand"] else ""
        out.append(f'<span class="{cls}" data-t="{s["type"] or ""}">{body}</span>')
    return "".join(out)


def html_p(p, align=""):
    style = f"text-align:{p.align if p.align != 'left' else align or 'left'};font-size:{p.size}pt;margin-bottom:{p.after}mm;"
    style += f"text-indent:{p.indent}mm;margin-left:{p.left}mm;letter-spacing:{p.spaced}pt;color:{p.colour};"
    if p.bold:
        style += "font-weight:bold;"
    return f'<p class="b" style="{style}">{html_runs(p.text)}</p>'


def cell(c):
    return c if isinstance(c, Cell) else Cell(c)


def content(c, size):
    """The content of a cell as blocks."""
    c = cell(c)
    if isinstance(c.content, list):
        return c.content
    if isinstance(c.content, P):
        return [c.content]
    return [P(str(c.content), size=size, bold=c.bold, after=0)]


def html_cell(c):
    style = f"background:{c.fill};" if c.fill else ""
    style += "writing-mode:vertical-rl;transform:rotate(180deg);vertical-align:middle;" if c.turned else ""
    return f' style="{style}"' if style else ""


def html_block(b):
    if isinstance(b, P):
        return html_p(b)
    if isinstance(b, Gap):
        return f'<div style="height:{b.mm}mm"></div>'
    if isinstance(b, Rule):
        return f'<div style="border-top:.35mm solid #111;margin-bottom:{b.after}mm"></div>'
    out = [f'<table class="{"u" if b.border == "rows" else "g" if b.border else ""} {"y" if b.layout else "t"}" data-layout="{int(b.layout)}"'
           f' style="width:{sum(b.widths)}mm;margin-bottom:{b.after}mm">']
    out.append("<colgroup>" + "".join(f'<col style="width:{w}mm">' for w in b.widths) + "</colgroup>")
    for row in b.rows:
        out.append("<tr>")
        for i, c in enumerate(row):
            c = cell(c)
            align = c.align or (b.aligns[i] if i < len(b.aligns) else "")
            inner = "".join(html_p(x, align) if isinstance(x, P) else html_block(x) for x in content(c, b.size))
            out.append(f'<td colspan="{c.cs}" rowspan="{c.rs}"{html_cell(c)}>{inner}</td>')
        out.append("</tr>")
    out.append("</table>")
    return "".join(out)


def to_html(doc, hand_font):
    sizes = "".join(f"@page p{i}{{size:{p.w}mm {p.h}mm;margin:0}}" for i, p in enumerate(doc.pages))
    out = [f'<!doctype html><meta charset="utf-8"><style>@font-face{{font-family:Hand;src:url("{hand_font}")}}{sizes}{CSS}</style>']
    for i, p in enumerate(doc.pages):
        t, r, b, l = p.margin
        out.append(f'<div class="page" style="page:p{i};width:{p.w}mm;height:{p.h}mm;padding:{t}mm {r}mm {b}mm {l}mm;font-family:\'{p.font}\'">')
        if p.border:
            out.append('<div style="position:absolute;inset:7mm;border:.6mm double #333"></div>')
        out.extend(html_block(x) for x in p.blocks)
        for im in p.images:
            data = base64.b64encode(im.png).decode()
            out.append(f'<img class="i" data-kind="{im.kind}" data-text="{html.escape(im.text)}" src="data:image/{"png" if im.png[:4] == b"\x89PNG" else "jpeg"};base64,{data}"'
                       f' style="left:{im.x}mm;top:{im.y}mm;width:{im.w}mm;height:{im.h}mm">')
        out.append("</div>")
    return "".join(out)


# Reads the laid out page back: what stands where, line by line.
READ = r"""
() => {
 const mm = 25.4/96, pages = [];
 for (const pg of document.querySelectorAll('.page')) {
  const o = pg.getBoundingClientRect();
  const box = r => [r.left-o.left, r.top-o.top, r.right-o.left, r.bottom-o.top].map(v => Math.round(v*mm*100)/100);
  const page = {w: Math.round(o.width*mm*10)/10, h: Math.round(o.height*mm*10)/10, blocks: [], tables: [], regions: [], over: 0};
  let low = 0;
  const blocks = [...pg.querySelectorAll('.b')];
  blocks.forEach((b, n) => {
   const lines = [];
   const walk = document.createTreeWalker(b, NodeFilter.SHOW_TEXT);
   while (walk.nextNode()) {
    const node = walk.currentNode, s = node.parentElement.closest('[data-t]');
    const hand = !!node.parentElement.closest('.h'), type = s ? s.dataset.t : '';
    for (const m of node.data.matchAll(/\S+/g)) {
     const r = document.createRange(); r.setStart(node, m.index); r.setEnd(node, m.index+m[0].length);
     const parts = [...r.getClientRects()].filter(q => q.width > 0);
     if (!parts.length) continue;
     const q = {left: Math.min(...parts.map(x=>x.left)), right: Math.max(...parts.map(x=>x.right)), top: parts[0].top, bottom: parts[parts.length-1].bottom};
     const mid = (parts[0].top+parts[0].bottom)/2;
     let line = lines[lines.length-1];
     if (!line || Math.abs(line.mid-mid) > 0.55*Math.max(8, parts[0].height)) { line = {mid, words: []}; lines.push(line); }
     const glue = m.index === 0 && line.words.length && node.previousSibling === null
        && Math.abs(line.words[line.words.length-1].r.right - q.left) < 0.6;
     line.words.push({t: m[0], hand, type, r: q, glue});
     low = Math.max(low, q.bottom-o.top, q.right-o.left > o.width ? 1e6 : 0);
    }
   }
   b.dataset.n = n;
   const st = getComputedStyle(b);
   page.blocks.push({n, size: Math.round(parseFloat(st.fontSize)*0.75*10)/10, bold: +st.fontWeight > 500, align: st.textAlign,
    in_table: !!b.closest('table.t'),
    lines: lines.map(l => ({box: box({left: Math.min(...l.words.map(w=>w.r.left)), right: Math.max(...l.words.map(w=>w.r.right)),
      top: Math.min(...l.words.map(w=>w.r.top)), bottom: Math.max(...l.words.map(w=>w.r.bottom))}),
      words: l.words.map(w => ({t: w.t, hand: w.hand, type: w.type, glue: w.glue, box: box(w.r)}))}))});
  });
  for (const t of pg.querySelectorAll('table.t')) {
   page.tables.push({box: box(t.getBoundingClientRect()), border: t.classList.contains('g'), rows: [...t.rows].map(r => [...r.cells].map(c =>
     ({cs: c.colSpan, rs: c.rowSpan, blocks: [...c.querySelectorAll('.b')].map(b => +b.dataset.n)})))});
  }
  for (const i of pg.querySelectorAll('.i')) page.regions.push({kind: i.dataset.kind, text: i.dataset.text, box: box(i.getBoundingClientRect())});
  page.empty = {
   line: [...pg.querySelectorAll('.l')].filter(l => !l.textContent.trim()).map(l => box(l.getBoundingClientRect())),
   cell: [...pg.querySelectorAll('table.t td')].filter(c => !c.textContent.trim()).map(c => box(c.getBoundingClientRect()))};
  page.over = low > o.height ? Math.round((low-o.height)*mm) : 0;
  pages.push(page);
 }
 return pages;
}
"""


def settle(doc, pages):
    """Puts the anchored pictures at their lines and cells."""
    for page, laid in zip(doc.pages, pages):
        for im in page.images:
            if im.at:
                x0, y0, x1, y1 = laid["empty"][im.at[0]][im.at[1]]
                middle = y1 - 0.15 * im.h if im.at[0] == "line" and im.kind == "signature" else (y0 + y1) / 2
                im.x, im.y, im.at = im.x + (x0 + x1 - im.w) / 2, im.y + middle - im.h / 2, ()


# --- Word ---------------------------------------------------------------

def to_docx(doc, path):
    from docx import Document
    from docx.enum.section import WD_ORIENT, WD_SECTION
    from docx.enum.text import WD_ALIGN_PARAGRAPH as A
    from docx.oxml import OxmlElement, parse_xml
    from docx.oxml.ns import qn
    from docx.shared import Mm, Pt, RGBColor

    word = Document()
    word.core_properties.author = ""
    aligns = {"left": A.LEFT, "center": A.CENTER, "right": A.RIGHT, "justify": A.JUSTIFY}
    names = {"Liberation Serif": "Times New Roman", "Liberation Sans": "Arial", "Carlito": "Calibri"}

    def fill(p, b, font, align=""):
        p.alignment = aligns[b.align if b.align != "left" else align or "left"]
        f = p.paragraph_format
        f.space_after, f.space_before, f.line_spacing = Mm(b.after), Pt(0), 1.0
        if b.indent:
            f.first_line_indent = Mm(b.indent)
        if b.left:
            f.left_indent = Mm(b.left)
        for t, s in runs(b.text):
            # Printed forms fill a ruled line with underscores when nothing stands on it.
            if s.get("open"):
                start = len(p.runs)
                continue
            if s.get("close"):
                if len(p.runs) == start:
                    r = p.add_run("_" * max(3, int(s["line"] / (b.size * 0.176))))
                    r.font.size, r.font.name = Pt(b.size), names[font]
                continue
            r = p.add_run(t)
            r.font.size, r.font.name = Pt(b.size), names[font]
            r._r.get_or_add_rPr().get_or_add_rFonts().set(qn("w:cs"), names[font])
            if b.colour != "#111111":
                r.font.color.rgb = RGBColor.from_string(b.colour[1:].upper())
            r.bold, r.italic = b.bold or s["bold"] or None, s["italic"] or None
            if s["line"]:
                r.underline = True
            if s["hand"]:
                r.font.color.rgb = RGBColor(0x1B, 0x2F, 0x7D)

    def put(box, blocks, font, size, align="", first=None):
        for b in blocks:
            if isinstance(b, P):
                fill(first if first is not None else box.add_paragraph(), b, font, align)
                first = None
            elif isinstance(b, (Gap, Rule)):
                p = first if first is not None else box.add_paragraph()
                first = None
                p.paragraph_format.space_after = Mm(b.mm if isinstance(b, Gap) else b.after)
                p.paragraph_format.line_spacing = Pt(1)
                if isinstance(b, Rule):
                    pr = p._p.get_or_add_pPr()
                    pr.append(parse_xml('<w:pBdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                                        '<w:bottom w:val="single" w:sz="8" w:space="1" w:color="111111"/></w:pBdr>'))
            else:
                if first is not None:
                    # A cell begins with a paragraph; before a table it is only in the way.
                    first.paragraph_format.space_after, first.paragraph_format.line_spacing = Mm(0), Pt(1)
                    first = None
                table(box, b, font)
        return first

    def table(box, b, font):
        n = len(b.widths)
        try:
            t = box.add_table(rows=len(b.rows), cols=n)
        except TypeError:
            t = box.add_table(rows=len(b.rows), cols=n, width=Mm(sum(b.widths)))
        t.autofit = False
        if b.border == "rows":
            line = '<w:{} w:val="single" w:sz="4" w:space="0" w:color="444444"/>'
            t._tbl.tblPr.append(parse_xml('<w:tblBorders xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                                          + line.format("bottom") + line.format("insideH") + "</w:tblBorders>"))
        elif b.border:
            t.style = "Table Grid"
        for c, w in zip(t.columns, b.widths):
            c.width = Mm(w)
        taken = set()
        for i, row in enumerate(b.rows):
            j = 0
            for k, c in enumerate(row):
                c = cell(c)
                while (i, j) in taken:
                    j += 1
                for x in range(c.rs):
                    for y in range(c.cs):
                        taken.add((i + x, j + y))
                a = t.cell(i, j)
                if c.cs > 1 or c.rs > 1:
                    a = a.merge(t.cell(i + c.rs - 1, j + c.cs - 1))
                a.width = Mm(sum(b.widths[j:j + c.cs]))
                align = c.align or (b.aligns[k] if k < len(b.aligns) else "")
                blocks = content(c, b.size)
                put(a, blocks, font, b.size, align, a.paragraphs[0])
                if isinstance(blocks[-1], T):
                    a.add_paragraph()
                for tag, on, value in (("shd", c.fill, {"val": "clear", "color": "auto", "fill": c.fill[1:]}), ("textDirection", c.turned, {"val": "btLr"})):
                    if on:
                        e = OxmlElement(f"w:{tag}")
                        for name, v in value.items():
                            e.set(qn(f"w:{name}"), v)
                        a._tc.get_or_add_tcPr().append(e)
                j += c.cs
        if box is word:
            tail = word.add_paragraph()
            tail.paragraph_format.space_after, tail.paragraph_format.line_spacing = Mm(0), Pt(max(1, b.after * 2.8))

    def anchor(p, im, number):
        shape = p.add_run().add_picture(io.BytesIO(im.png), Mm(im.w), Mm(im.h))
        inline = shape._inline
        emu = lambda v: int(v * 36000)
        a = parse_xml(
            '<wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" distT="0" distB="0" distL="0"'
            f' distR="0" simplePos="0" relativeHeight="{number + 10}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">'
            f'<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{emu(im.x)}</wp:posOffset></wp:positionH>'
            f'<wp:positionV relativeFrom="page"><wp:posOffset>{emu(im.y)}</wp:posOffset></wp:positionV></wp:anchor>')
        for child in list(inline):
            a.append(child)
            if child.tag == qn("wp:extent"):
                a.append(parse_xml('<wp:wrapNone xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"/>'))
        inline.getparent().replace(inline, a)

    for i, page in enumerate(doc.pages):
        s = word.sections[0] if i == 0 else word.add_section(WD_SECTION.NEW_PAGE)
        s.page_width, s.page_height = Mm(page.w), Mm(page.h)
        s.orientation = WD_ORIENT.LANDSCAPE if page.w > page.h else WD_ORIENT.PORTRAIT
        s.top_margin, s.right_margin, s.bottom_margin, s.left_margin = map(Mm, page.margin)
        s.header_distance = s.footer_distance = Mm(5)
        first = word.add_paragraph()
        first.paragraph_format.space_after, first.paragraph_format.line_spacing = Mm(0), Pt(1)
        for k, im in enumerate(page.images):
            anchor(first, im, i * 50 + k)
        put(word, page.blocks, page.font, 11)
    word.save(path)

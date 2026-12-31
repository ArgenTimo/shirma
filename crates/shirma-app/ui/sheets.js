"use strict";
/* Draws a Word document made by this program the way Word will show it: sheet by sheet, with tables, pictures and headers.
   It draws what `blocks.rs` writes. A document that a person has saved in Word says the same in many more ways: `plainly`
   puts it into those words first, so there is one way of drawing. What it leaves out is only missing in this picture,
   never in the document. Lines and pages are broken by the browser itself: the text
   of a section stands in columns as large as the text area of its sheet, and one column is one sheet.
   Text goes in only through textContent. */

const Sheets = (() => {
  const W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main", R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
  const U = 2; // pixels in a point: twice the usual size, so that rounding does not move the lines
  const px = v => `${v * U}px`, twips = v => (+v || 0) / 20, emu = v => (+v || 0) / 12700;
  const kids = (e, name) => e ? [...e.children].filter(c => c.localName === name) : [];
  const kid = (e, name) => kids(e, name)[0];
  const at = (e, name) => e ? e.getAttributeNS(W, name) : null;
  const val = (e, name) => at(kid(e, name), "val");
  const color = v => /^[0-9A-F]{6}$/i.test(v || "") ? `#${v}` : "";
  const node = (tag, css = {}, ...inside) => { const e = document.createElement(tag); Object.assign(e.style, css); e.append(...inside); return e; };
  const pen = document.createElement("canvas").getContext("2d");

  /* Line height of the fonts for size 1. */
  const LINE = { "Courier New": 1.133, "Calibri": 1.221, "Cambria": 1.172, "Verdana": 1.215, "Tahoma": 1.207, "Georgia": 1.136, "Consolas": 1.17 };

  const marker = v => ({ green: "lime", darkYellow: "olive", none: "" })[v] ?? v ?? "";
  function look(rPr) {
    const raise = val(rPr, "vertAlign");
    return {
      font: at(kid(rPr, "rFonts"), "ascii") || "Times New Roman", size: (+val(rPr, "sz") || 22) / 2, bold: !!kid(rPr, "b"), italic: !!kid(rPr, "i"),
      strike: !!kid(rPr, "strike"), under: !!kid(rPr, "u"), color: color(val(rPr, "color")), back: color(at(kid(rPr, "shd"), "fill")) || marker(val(rPr, "highlight")),
      caps: !!kid(rPr, "caps"), small: !!kid(rPr, "smallCaps"),
      spacing: twips(val(rPr, "spacing")), stretch: (+val(rPr, "w") || 100) / 100, raise,
    };
  }
  /* The width of a text, and the distance between its letters: a stretched font is shown with wider or narrower gaps. */
  function measure(text, l) {
    const size = l.size * (l.raise ? .65 : 1);
    pen.font = `${l.italic ? "italic " : ""}${l.bold ? "bold " : ""}${size * U}px "${l.font}"`;
    pen.fontKerning = "none";
    pen.textRendering = "geometricPrecision";
    const n = [...text].length || 1, own = pen.measureText(l.caps ? text.toUpperCase() : text).width / U;
    const gap = l.spacing + own * (l.stretch - 1) / n;
    return { gap, width: own + gap * n };
  }
  function style(l, gap) {
    return {
      fontFamily: `"${l.font}"`, fontSize: px(l.size * (l.raise ? .65 : 1)), fontWeight: l.bold ? 700 : 400, fontStyle: l.italic ? "italic" : "normal",
      textDecoration: [l.under && "underline", l.strike && "line-through"].filter(Boolean).join(" ") || "none", color: l.color || "#000", backgroundColor: l.back, textTransform: l.caps ? "uppercase" : "", fontVariantCaps: l.small ? "small-caps" : "",
      letterSpacing: px(gap), verticalAlign: l.raise === "superscript" ? "super" : l.raise === "subscript" ? "sub" : "",
    };
  }

  /* Everything drawn carries the number of its thing among those of the same kind in the part: a paragraph `n`, a table
     `t`, a row `r`, a drawing `d`. The core counts them in the same way. */
  function named(e, kind, of, make) {
    const gone = of.closest("[ghost]");
    // A removed thing has no number: it is only shown where it was.
    if (gone) e.dataset.gone = gone.getAttribute("ghost"); else { e.dataset[kind] = make.numbers.get(of); e.dataset.part = make.part; }
    return e;
  }
  /* What was removed. On the sheet it is drawn at its place, to be seen as an outline; in the text only the line is
     marked before which it stood, so nothing moves. The core has left a mark with its number in the document. */
  function ghosts(doc, name, gone) {
    const marks = [], all = doc.createNodeIterator(doc, NodeFilter.SHOW_PROCESSING_INSTRUCTION);
    for (let m = all.nextNode(); m; m = all.nextNode()) if (/^sh-(gone|away)$/.test(m.target)) marks.push(m);
    const spaces = [...doc.documentElement.attributes].filter(a => a.name.startsWith("xmlns")).map(a => `${a.name}="${a.value}"`).join(" ");
    for (const m of marks) {
      const g = gone.find(g => g.id === +m.data && g.part === name);
      if (!g) continue;
      if (g.away) {
        const e = new DOMParser().parseFromString(`<a ${spaces}>${g.xml}</a>`, "application/xml").documentElement;
        if (e.localName !== "a" || e.getElementsByTagName("parsererror").length) continue;
        for (const c of [...e.children]) { c.setAttribute("ghost", g.id); m.parentNode.insertBefore(doc.importNode(c, true), m); }
        continue;
      }
      const first = e => !e ? null : e.localName === "p" ? e : e.getElementsByTagNameNS(W, "p")[0];
      let near = m.nextSibling, last = m.previousSibling;
      while (near && !(near.nodeType === 1 && first(near))) near = near.nextSibling;
      while (last && !(last.nodeType === 1 && first(last))) last = last.previousSibling;
      const inside = m.parentNode.closest("p"), p = inside || first(near) || first(last);
      if (p) p.setAttribute(!inside && !near ? "ends" : "was", `${p.getAttribute(!inside && !near ? "ends" : "was") || ""} ${g.id}`.trim());
    }
  }

  /* `make.part` is the part being drawn, `make.width` the room for its text. */
  function paragraph(p, make) {
    const pPr = kid(p, "pPr"), ind = kid(pPr, "ind"), gaps = kid(pPr, "spacing");
    const left = twips(at(ind, "left")), right = twips(at(ind, "right")), first = twips(at(ind, "firstLine")) - twips(at(ind, "hanging"));
    const mark = look(kid(pPr, "rPr")), align = val(pPr, "jc"), rule = at(gaps, "lineRule"), line = +at(gaps, "line") || 0;
    const out = node("p", {
      margin: `${px(twips(at(gaps, "before")))} ${px(right)} ${px(twips(at(gaps, "after")))} ${px(left)}`, textIndent: px(first),
      textAlign: { both: "justify", center: "center", right: "right" }[align] || "left", backgroundColor: color(at(kid(pPr, "shd"), "fill")),
      breakBefore: kid(pPr, "pageBreakBefore") ? "column" : "",
    });
    for (const [side, name] of [["top", "borderTop"], ["bottom", "borderBottom"]]) out.style[name] = border(kid(kid(pPr, "pBdr"), side));
    // Pieces of the text in order: words, tabs, ends of lines and pictures.
    const list = [];
    let field = "", told = false;
    for (const r of kids(p, "r")) {
      const l = look(kid(r, "rPr"));
      for (const c of r.children) {
        // Word keeps the last value of a field beside it: the number of the page is counted here, any other value is shown.
        if (c.localName === "fldChar") { field = at(c, "fldCharType"); if (field === "begin") told = false; }
        else if (c.localName === "instrText") { const code = c.textContent.trim().split(/\s/)[0]; if (/^(PAGE|NUMPAGES)$/.test(code)) { told = true; list.push({ l, field: code, text: "0" }); } }
        else if (told && field === "separate") continue;
        else if (c.localName === "t") list.push({ l, text: c.textContent });
        else if (c.localName === "tab") list.push({ l, tab: true });
        else if (c.localName === "br") list.push({ l, end: true, page: at(c, "type") === "page" });
        else if (c.localName === "cr") list.push({ l, end: true });
        else if (c.localName === "noBreakHyphen") list.push({ l, text: "\u2011" });
        else if (c.localName === "drawing") list.push({ l, drawing: c.firstElementChild });
        else if (c.localName === "AlternateContent") { const d = kid(kid(c, "Choice"), "drawing")?.firstElementChild; if (d) list.push({ l, drawing: d }); }
      }
    }
    const written = list.filter(x => x.text);
    const least = written.length ? Math.min(...written.map(x => x.l.size)) : mark.size;
    const exact = rule === "exact", times = line && rule === "auto" ? line / 240 : 0;
    Object.assign(out.style, { fontFamily: `"${(written[0] || { l: mark }).l.font}"`, fontSize: px(least), lineHeight: exact || rule === "atLeast" ? px(twips(line)) : times ? times * (LINE[mark.font] || 1.15) : "normal" });
    out.style.textUnderlineOffset = ".12em";
    const inner = exact ? "0" : l => times ? String(times * (LINE[l.font] || 1.15)) : "normal";
    const stops = kids(kid(pPr, "tabs"), "tab").map(t => ({ at: twips(at(t, "pos")), kind: at(t, "val"), leader: (l => l === "none" ? "" : l)(at(t, "leader")) })).sort((a, b) => a.at - b.at);
    const room = make.width - right;
    const wide = [];
    let x = left + first, fits = true;
    const sizes = list.map(x => x.text ? measure(x.text, x.l) : null);
    list.forEach((it, i) => {
      if (it.text) {
        const s = node("span", { ...style(it.l, sizes[i].gap), lineHeight: it.l.raise ? "0" : typeof inner === "string" ? inner : inner(it.l) }, it.text);
        if (it.field) s.dataset.field = it.field;
        else if (it.l.stretch !== 1) wide.push([s, it.l, sizes[i].width]);
        out.append(s);
        x += sizes[i].width;
      } else if (it.end) {
        fits &&= x <= room;
        out.append(it.page ? node("span", { display: "block", breakAfter: "column" }) : node("br"));
        x = left;
      } else if (it.tab) {
        const stop = stops.find(t => t.at > x + .5) || (first < 0 && left > x + .5 ? { at: left } : { at: (Math.floor(x / 36 + .02) + 1) * 36 });
        let next = 0;
        for (let k = i + 1; k < list.length && !list[k].tab && !list[k].end; k++) next += sizes[k]?.width || 0;
        const width = Math.max(0, stop.at - x - (stop.kind === "right" ? next + .3 : stop.kind === "center" ? next / 2 : 0));
        const s = node("i", { display: "inline-block", textIndent: 0, width: px(width), borderBottom: stop.leader === "dot" ? `${px(.8)} dotted #000` : stop.leader || it.l.under ? `${px(.5)} solid #000` : "" });
        out.append(s);
        x += width;
      } else if (it.drawing) {
        x += drawing(it.drawing, out, make);
      }
    });
    fits &&= x <= room;
    // What fits in one line in Word stays in one line here, whatever a fraction of a pixel says.
    out.style.whiteSpace = fits && list.length ? "pre" : "pre-wrap";
    // A stretched font cannot be broken into lines, so it is really stretched only where nothing has to be broken.
    if (fits) for (const [s, l, width] of wide) Object.assign(s.style, { display: "inline-block", textIndent: 0, letterSpacing: px(l.spacing), transformOrigin: "0 0", transform: `scaleX(${l.stretch})`, marginRight: px(width - (width - l.spacing * s.textContent.length) / l.stretch - l.spacing * s.textContent.length) });
    // Word makes the spaces of a full line a little narrower when one more word fits in then.
    if (!fits && align === "both") out.style.wordSpacing = "-.07em";
    if (!written.length && !list.some(x => x.drawing?.localName === "inline")) out.append(node("br"));
    for (const [side, name] of [["top", "was"], ["bottom", "ends"]]) for (const id of p.getAttribute(name)?.split(" ") || []) {
      const strip = node("i", { position: "absolute", left: 0, right: 0, [side]: 0, height: 0, textIndent: 0 });
      strip.dataset.gone = id;
      strip.className = "strip";
      out.style.position = "relative";
      out.append(strip);
    }
    return named(out, "n", p, make);
  }
  function border(b) {
    const kind = at(b, "val");
    if (!b || kind === "nil" || kind === "none") return "none";
    return `${Math.max(1, (+at(b, "sz") || 4) / 8 * U)}px ${kind === "double" ? "double" : "solid"} ${color(at(b, "color")) || "#000"}`;
  }
  function drawing(d, out, make) {
    const size = kid(d, "extent"), w = emu(size.getAttribute("cx")), h = emu(size.getAttribute("cy"));
    const shape = kid(kid(kid(d, "graphic"), "graphicData"), "wsp"), link = shape ? null : d.getElementsByTagNameNS("*", "blip")[0]?.getAttributeNS(R, "embed");
    let img;
    if (kid(kid(shape, "txbx"), "txbxContent") && kid(shape, "bodyPr")) img = frame(shape, w, h, make);
    else {
      // A shape or a group: only its place is shown and what is written there.
      img = node(link ? "img" : "div", { width: px(w), height: px(h) }, ...link ? [] : blocks(d.getElementsByTagNameNS(W, "txbxContent")[0] || node("i"), { ...make, width: w }));
      if (link) { img.alt = ""; Object.assign(img.dataset, { part: make.part, link }); } else {
        const look = d.getElementsByTagNameNS("*", "spPr")[0], ink = e => color(kid(kid(e, "solidFill"), "srgbClr")?.getAttribute("val")), ln = kid(look, "ln"), edge = ink(ln), fill = ink(look);
        Object.assign(img.style, { display: "inline-block", textIndent: 0, boxSizing: "border-box" }, fill ? { background: fill, minWidth: "1px", minHeight: "1px" } : { [edge ? "border" : "outline"]: edge ? `${Math.max(1, emu(ln.getAttribute("w")) * U)}px solid ${edge}` : "1px solid #999" });
      }
    }
    named(img, "d", d.parentNode, make).dataset.name = kid(d, "docPr")?.getAttribute("name") || "";
    if (d.localName === "inline") { out.append(img); return w; }
    const place = name => emu(kid(kid(d, name), "posOffset")?.textContent), from = name => [kid(d, name)?.getAttribute("relativeFrom"), kid(kid(d, name), "align")?.textContent];
    const mark = node("i");
    out.append(mark);
    Object.assign(img.style, { position: "absolute", left: px(place("positionH")), top: px(place("positionV")) });
    make.loose.push({ mark, what: img, behind: d.getAttribute("behindDoc") === "1", across: from("positionH"), down: from("positionV"), size: [w, h] });
    return 0;
  }
  /* A text box at a place of the sheet. It lets the pointer through to what lies under it, its text does not. */
  function frame(shape, w, h, make) {
    const body = kid(shape, "bodyPr"), is = name => body.getAttribute(name), side = emu(is("lIns")), above = emu(is("tIns")), found = kid(body, "prstTxWarp"), warp = /^text(Plain|Circle|Arch(Up|Down))$/.test(found?.getAttribute("prst")) ? found : null;
    const turn = (+kid(kid(shape, "spPr"), "xfrm")?.getAttribute("rot") || 0) / 60000, sideways = /^vert(270)?$/.test(is("vert")), wrap = is("wrap") !== "none";
    const text = blocks(kid(kid(shape, "txbx"), "txbxContent"), { ...make, width: sideways ? h : w - 2 * side });
    const out = node("div", { width: px(w), height: px(h), boxSizing: "border-box", padding: `${px(above)} ${px(side)}`, overflow: wrap && !warp ? "hidden" : "visible", transform: turn ? `rotate(${turn}deg)` : "", pointerEvents: "none" });
    if (is("anchor") === "ctr") Object.assign(out.style, { display: "flex", flexDirection: "column", justifyContent: "center" });
    // Text on its side is an upright box turned around the same middle.
    out.append(...sideways ? [node("div", { position: "absolute", left: px((w - h) / 2), top: px((h - w) / 2), width: px(h), height: px(w), transform: `rotate(${is("vert") === "vert270" ? 270 : 90}deg)` }, ...text)] : text);
    for (const p of out.querySelectorAll("p")) {
      p.style.pointerEvents = "auto";
      if (warp?.getAttribute("prst") === "textPlain") fill(p, w * U, h * U);
      else if (warp) curve(p, warp, w * U);
      else if (!wrap) p.style.whiteSpace = "pre";
    }
    return out;
  }
  /* Letters that fill the box, as Word and LibreOffice stretch them. */
  function fill(p, w, h) {
    const inner = node("span", { display: "inline-block", whiteSpace: "pre", transformOrigin: "0 0", lineHeight: 1.15 }), lines = [[]];
    let em = 1;
    for (const e of [...p.childNodes]) {
      inner.append(e);
      for (const s of e.localName === "br" ? [e] : e.nodeType === 1 ? [e, ...e.querySelectorAll("br")] : []) if (s.localName === "br") lines.push([]);
      const f = e.style, size = parseFloat(f?.fontSize);
      if (!size) continue;
      em = Math.max(em, size);
      pen.font = `${f.fontStyle} ${f.fontWeight} ${size}px ${f.fontFamily}`;
      Object.assign(f, { transform: "", margin: 0, display: "inline", letterSpacing: 0 });
      lines.at(-1).push([e.textContent, pen.measureText(e.textContent).width]);
    }
    const wide = Math.max(1, ...lines.map(l => l.reduce((a, r) => a + r[1], 0))), text = l => l.map(r => r[0]).join("");
    const above = /[A-ZА-ЯЁ0-9bdfhkltбёйф]/.test(text(lines[0])) ? .73 : .53, below = /[gjpqyруф(),;]/.test(text(lines.at(-1))) ? .21 : 0;
    // The line stands .93 of the size under the top of its row.
    const high = (above + below + 1.15 * (lines.length - 1)) * em, y = h / high;
    inner.style.transform = `translate(0, ${-(.93 - above) * em * y}px) scale(${w / wide}, ${y})`;
    p.replaceChildren(inner);
    Object.assign(p.style, { position: "absolute", left: 0, top: 0, margin: 0, textIndent: 0, width: `${wide}px`, whiteSpace: "pre", textAlign: "center" });
  }
  /* Letters on a circle as wide as the box. Like in Word, the text stands in the middle of an arc and begins at the left
     of a full circle; what is longer than the line becomes smaller. */
  function curve(p, warp, size) {
    const begin = (+/\d+/.exec(kid(kid(warp, "avLst"), "gd")?.getAttribute("fmla"))?.[0] || 10800000) / 60000, kind = warp.getAttribute("prst"), down = kind === "textArchDown", full = kind === "textCircle";
    const letters = [];
    for (const s of p.querySelectorAll("span")) {
      const f = s.style, em = parseFloat(f.fontSize);
      pen.font = `${f.fontStyle} ${f.fontWeight} ${em}px ${f.fontFamily}`;
      pen.fontKerning = "none";
      const all = [...s.textContent].map(c => node("span", { position: "absolute", pointerEvents: "auto", whiteSpace: "pre", lineHeight: 1, letterSpacing: 0 }, c));
      all.forEach(c => letters.push({ c, em, width: pen.measureText(c.textContent).width + (parseFloat(f.letterSpacing) || 0) }));
      Object.assign(f, { display: "inline", transform: "", margin: 0 });
      s.replaceChildren(...all);
    }
    const whole = letters.reduce((a, l) => a + l.width, 0), radius = size / 2, sweep = full ? 360 : ((down ? 2 * (90 - begin) : 2 * (270 - begin)) + 720) % 360;
    const line = radius * sweep * Math.PI / 180, k = Math.min(1, line / (whole || 1)), degrees = v => v * k / radius * 180 / Math.PI;
    let at = full ? 180 : down ? 90 + degrees(whole) / 2 : 270 - degrees(whole) / 2;
    for (const { c, em, width } of letters) {
      const step = degrees(width) / 2 * (down ? -1 : 1), angle = (at + step) * Math.PI / 180, up = .84 * em; // from the top of a letter to its line
      at += 2 * step;
      Object.assign(c.style, { left: `${radius + radius * Math.cos(angle) - width / 2}px`, top: `${radius + radius * Math.sin(angle) - up}px`, width: `${width}px`, transformOrigin: `50% ${up}px`, transform: `rotate(${angle * 180 / Math.PI + (down ? -90 : 90)}deg) scale(${k})` });
    }
    Object.assign(p.style, { position: "absolute", inset: 0, margin: 0, textIndent: 0, pointerEvents: "none" });
  }
  function table(t, make) {
    const pr = kid(t, "tblPr"), widths = kids(kid(t, "tblGrid"), "gridCol").map(c => twips(at(c, "w"))), pads = kid(pr, "tblCellMar");
    const pad = [twips(at(kid(pads, "left"), "w")), twips(at(kid(pads, "right"), "w"))];
    const out = node("table", { tableLayout: "fixed", borderCollapse: "collapse", width: px(widths.reduce((a, b) => a + b, 0)), marginLeft: px(twips(at(kid(pr, "tblInd"), "w"))) });
    out.append(node("colgroup", {}, ...widths.map(w => node("col", { width: px(w) }))));
    const head = node("thead"), body = node("tbody"), merged = new Map();
    for (const r of kids(t, "tr")) {
      const trPr = kid(r, "trPr"), height = twips(val(trPr, "trHeight")), row = named(node("tr", { height: height ? px(height) : "" }), "r", r, make);
      let col = +val(trPr, "gridBefore") || 0;
      if (col) { row.append(node("td")); row.firstChild.colSpan = col; }
      for (const c of kids(r, "tc")) {
        const cPr = kid(c, "tcPr"), span = +val(cPr, "gridSpan") || 1, merge = kid(cPr, "vMerge"), from = col, sides = kid(cPr, "tcBorders");
        col += span;
        const lines = Object.fromEntries(["top", "right", "bottom", "left"].map(s => [s, border(kid(sides, s))]));
        if (merge && at(merge, "val") !== "restart") {
          const above = merged.get(from);
          if (above) { above.rowSpan++; above.style.borderBottom = lines.bottom; }
          continue;
        }
        const width = widths.slice(from, col).reduce((a, b) => a + b, 0);
        const cell = node("td", { padding: `0 ${px(pad[1])} 0 ${px(pad[0])}`, verticalAlign: { center: "middle", bottom: "bottom" }[val(cPr, "vAlign")] || "top", backgroundColor: color(at(kid(cPr, "shd"), "fill")) });
        for (const s in lines) cell.style[`border${s[0].toUpperCase()}${s.slice(1)}`] = lines[s];
        // A gradient towards a corner has its middle on the line between the two other corners.
        const across = [["tl2br", "to top right"], ["tr2bl", "to bottom right"]].map(([name, to]) => [kid(sides, name), to]).filter(([b]) => b && at(b, "val") !== "nil");
        cell.style.backgroundImage = across.map(([b, to]) => { const half = Math.max(1, (+at(b, "sz") || 4) / 8 * U) / 2, c = color(at(b, "color")) || "#000"; return `linear-gradient(${to}, transparent calc(50% - ${half}px), ${c} calc(50% - ${half}px), ${c} calc(50% + ${half}px), transparent calc(50% + ${half}px))`; }).join(", ");
        cell.colSpan = span;
        if (merge) merged.set(from, cell); else merged.delete(from);
        const turn = val(cPr, "textDirection"), inside = blocks(c, { ...make, width: turn ? height || 200 : width - pad[0] - pad[1] });
        // Text that runs up is text that runs down, turned over.
        cell.append(...turn ? [node("div", { writingMode: "vertical-rl", height: height ? px(height) : "", margin: "auto", transform: turn === "btLr" ? "rotate(180deg)" : "" }, ...inside)] : inside);
        row.append(cell);
      }
      (kid(trPr, "tblHeader") && !body.children.length ? head : body).append(row);
    }
    if (head.children.length) out.append(head);
    out.append(body);
    named(out, "t", t, make);
    const place = kid(pr, "tblpPr");
    if (!place) return out;
    const mark = node("div");
    Object.assign(out.style, { position: "absolute", marginLeft: 0, left: px(twips(at(place, "tblpX"))), top: px(twips(at(place, "tblpY"))) });
    make.loose.push({ mark, what: out, next: true, across: [at(place, "horzAnchor") || "text", at(place, "tblpXSpec")], down: [at(place, "vertAnchor") || "text", at(place, "tblpYSpec")], size: [widths.reduce((a, b) => a + b, 0), 0] });
    return mark;
  }
  /* A picture or a table that was moved in Word counts its place from the margins, from its paragraph or from the page. */
  function settle(x, area, y) {
    const one = (side, [from, align], size, start, room, whole, own) => {
      const base = from === "page" || !from ? 0 : own ?? start, wide = from === "page" ? whole : room;
      const part = { center: .5, right: 1, bottom: 1, left: 0, top: 0 }[align];
      if (part !== undefined) x.what.style[side] = px((from === "page" ? 0 : start) + (wide - size) * part);
      else if (base) x.what.style[side] = px(parseFloat(x.what.style[side]) / U + base);
    };
    one("left", x.across, x.size[0], area.left, area.room, area.width);
    one("top", x.down, x.size[1], area.top, area.high, area.height, x.down[0] === "margin" ? undefined : y);
  }
  const blocks = (from, make) => [...from.children].flatMap(b => b.localName === "p" ? [paragraph(b, make)] : b.localName === "tbl" ? [table(b, make)] : []);

  // ---- a document saved in Word

  const OFF = ["0", "false", "off", "none"], JOINED = ["ind", "spacing", "rFonts"], NESTED = ["pBdr", "tblBorders", "tblCellMar"];
  const SWITCHES = ["b", "i", "strike", "u", "caps", "smallCaps", "vanish", "pageBreakBefore", "tblHeader"];
  /* Properties `over` on top of `under`. Neither is changed. */
  function merge(under, over) {
    if (!under || !over) return (over || under)?.cloneNode(true) || null;
    const out = under.cloneNode(true);
    for (const c of over.children) {
      const old = kid(out, c.localName);
      if (!old) out.append(c.cloneNode(true));
      else if (c.localName === "tabs") {
        for (const t of c.children) { kids(old, "tab").find(o => at(o, "pos") === at(t, "pos"))?.remove(); if (val({ children: [t] }, "tab") !== "clear") old.append(t.cloneNode(true)); }
      } else if (JOINED.includes(c.localName)) {
        for (const a of c.attributes) {
          // One indent of the first line takes the place of the other.
          const other = { firstLine: "hanging", hanging: "firstLine" }[a.localName];
          if (other) old.removeAttributeNS(W, other);
          old.setAttributeNS(a.namespaceURI, a.name, a.value);
        }
      } else old.replaceWith(NESTED.includes(c.localName) ? merge(old, c) : c.cloneNode(true));
    }
    return out;
  }
  const roman = n => [[1000, "m"], [900, "cm"], [500, "d"], [400, "cd"], [100, "c"], [90, "xc"], [50, "l"], [40, "xl"], [10, "x"], [9, "ix"], [5, "v"], [4, "iv"], [1, "i"]].reduce((s, [v, t]) => { while (n >= v) { s += t; n -= v; } return s; }, "");
  const letter = (n, all) => all[(n - 1) % all.length].repeat(Math.ceil(n / all.length)), LATIN = "abcdefghijklmnopqrstuvwxyz", CYRILLIC = String.fromCharCode(...Array.from({ length: 32 }, (_, i) => 1072 + i).filter(c => ![1081, 1098, 1099, 1100].includes(c)));
  const count = (n, kind) => ({ lowerLetter: () => letter(n, LATIN), upperLetter: () => letter(n, LATIN).toUpperCase(), lowerRoman: () => roman(n), upperRoman: () => roman(n).toUpperCase(),
    russianLower: () => letter(n, CYRILLIC), russianUpper: () => letter(n, CYRILLIC).toUpperCase(), decimalZero: () => String(n).padStart(2, "0"), none: () => "" }[kind] || (() => String(n)))();

  function plainly(parts) {
    const xml = name => parts[name] ? new DOMParser().parseFromString(parts[name], "application/xml").documentElement : null;
    const sheet = xml("word/styles.xml"), lists = xml("word/numbering.xml");
    if (!sheet) return () => {};
    const styles = new Map(kids(sheet, "style").map(s => [at(s, "styleId"), s])), usual = type => kids(sheet, "style").find(s => at(s, "type") === type && at(s, "default") === "1");
    const known = new Map();
    /* All properties of a kind that a style has by itself and from the styles under it. */
    const style = (id, type, props) => {
      const key = `${id} ${type} ${props}`;
      if (known.has(key)) return known.get(key);
      const chain = [];
      for (let s = styles.get(id) || (type === "character" ? null : usual(type)); s && !chain.includes(s); s = styles.get(val(s, "basedOn"))) chain.unshift(s);
      const all = chain.reduce((sum, s) => merge(sum, kid(s, props)), null);
      known.set(key, all);
      return all;
    };
    const defaults = kid(sheet, "docDefaults"), base = { pPr: kid(kid(defaults, "pPrDefault"), "pPr"), rPr: kid(kid(defaults, "rPrDefault"), "rPr") };
    const levels = new Map(), counts = new Map(), begun = new Set();
    for (const n of kids(lists, "num")) {
      const kind = val(n, "abstractNumId"), own = kids(n, "lvlOverride");
      for (const l of kids(kids(lists, "abstractNum").find(a => at(a, "abstractNumId") === kind), "lvl")) {
        const i = at(l, "ilvl"), over = own.find(o => at(o, "ilvl") === i);
        levels.set(`${at(n, "numId")} ${i}`, { l: kid(over, "lvl") || l, kind, again: val(over, "startOverride") });
      }
    }
    /* The number or the sign before a paragraph of a list. */
    const label = (id, i) => {
      const level = levels.get(`${id} ${i}`);
      if (!level) return null;
      const now = counts.get(level.kind) || [], first = +(level.again ?? val(level.l, "start") ?? 1);
      counts.set(level.kind, now);
      if (level.again && !begun.has(`${id} ${i}`)) now[i] = undefined;
      begun.add(`${id} ${i}`);
      now[i] = (now[i] ?? first - 1) + 1;
      now.length = i + 1;
      if (val(level.l, "numFmt") === "bullet") return { level, text: (val(level.l, "lvlText") || "").replace(/[\ue000-\uf8ff]/g, "\u2022") };
      return { level, text: (val(level.l, "lvlText") || "").replace(/%(\d)/g, (_, k) => { const l = levels.get(`${id} ${k - 1}`)?.l; return count(now[k - 1] ?? +(val(l, "start") ?? 1), val(l, "numFmt")); }) };
    };
    const make = (doc, name, ...inside) => { const e = doc.createElementNS(W, `w:${name}`); e.append(...inside); return e; };
    const put = (e, name, props) => { kid(e, name)?.remove(); if (!props) return; for (const s of SWITCHES) if (OFF.includes(val(props, s))) kid(props, s).remove(); e.prepend(props); };
    return root => {
      const all = (...names) => names.flatMap(n => [...root.getElementsByTagNameNS("*", n)]);
      for (const e of all("AlternateContent")) { const [one, other] = ["Choice", "Fallback"].map(n => kid(e, n)); e.replaceWith(...(one?.getElementsByTagNameNS(W, "drawing").length ? one : other || one || e).childNodes); }
      for (const e of all("del", "moveFrom", "rPrChange", "pPrChange", "sectPrChange", "tblPrChange", "tcPrChange", "trPrChange", "tblGridChange")) if (e.namespaceURI === W) e.remove();
      for (const e of all("ins", "moveTo", "hyperlink", "smartTag", "customXml", "fldSimple", "sdt", "dir", "bdo")) if (e.namespaceURI === W && e.parentNode) e.replaceWith(...(e.localName === "sdt" ? kid(e, "sdtContent")?.childNodes || [] : e.childNodes));
      for (const t of all("tbl")) {
        const props = merge(style(val(kid(t, "tblPr"), "tblStyle"), "table", "tblPr"), kid(t, "tblPr")), sides = kid(props, "tblBorders"), rows = kids(t, "tr");
        put(t, "tblPr", props);
        if (sides) rows.forEach((r, y) => kids(r, "tc").forEach((c, x, row) => {
          const edge = { top: y ? "insideH" : "top", bottom: y < rows.length - 1 ? "insideH" : "bottom", left: x ? "insideV" : "left", right: x < row.length - 1 ? "insideV" : "right" };
          const lines = make(root.ownerDocument, "tcBorders");
          for (const [side, from] of Object.entries(edge)) {
            const b = kid(sides, from), line = b && make(root.ownerDocument, side);
            if (line) { for (const a of b.attributes) line.setAttributeNS(a.namespaceURI, a.name, a.value); lines.append(line); }
          }
          const pr = kid(c, "tcPr") || make(root.ownerDocument, "tcPr"), own = kid(pr, "tcBorders");
          for (const o of own ? own.children : []) { kid(lines, o.localName)?.remove(); lines.append(o.cloneNode(true)); }
          own?.remove();
          pr.append(lines);
          if (!pr.parentNode) c.prepend(pr);
        }));
      }
      for (const p of all("p")) {
        if (p.namespaceURI !== W) continue;
        const own = kid(p, "pPr"), id = val(own, "pStyle"), table = p.closest("tbl"), inTable = props => table && style(val(kid(table, "tblPr"), "tblStyle"), "table", props);
        const under = props => merge(merge(base[props], inTable(props)), style(id, "paragraph", props));
        let props = under("pPr");
        const text = under("rPr"), num = kid(merge(props, own), "numPr"), item = num && val(num, "numId") !== "0" && label(val(num, "numId"), +val(num, "ilvl") || 0);
        if (item) props = merge(props, kid(item.level.l, "pPr"));
        // The mark of the paragraph gives an empty line its height.
        const mark = merge(text, kid(own, "rPr"));
        props = merge(props, own);
        if (mark) { props ??= make(root.ownerDocument, "pPr"); kid(props, "rPr")?.remove(); const m = make(root.ownerDocument, "rPr"); m.append(...mark.childNodes); put(props, "rPr", m); }
        put(p, "pPr", props);
        for (const r of kids(p, "r")) {
          const direct = kid(r, "rPr");
          put(r, "rPr", merge(merge(text, style(val(direct, "rStyle"), "character", "rPr")), direct));
          if (kid(kid(r, "rPr"), "vanish")) r.remove();
        }
        if (item?.text) {
          const t = make(root.ownerDocument, "t"), run = make(root.ownerDocument, "r", t);
          t.textContent = item.text + (val(item.level.l, "suff") === "space" ? " " : "");
          if (!["space", "nothing"].includes(val(item.level.l, "suff"))) run.append(make(root.ownerDocument, "tab"));
          const face = merge(mark, kid(item.level.l, "rPr"));
          // The signs of Symbol and Wingdings are shown as a plain dot, in the font of the text.
          if (face && val(item.level.l, "numFmt") === "bullet") kid(face, "rFonts")?.remove();
          put(run, "rPr", face);
          (kid(p, "pPr") || p).after?.(run);
        }
      }
    };
  }

  // ---- one run of sheets

  const writer = new XMLSerializer(), COUNTED = { p: "n", tbl: "t", tr: "r", drawing: "d" };
  /* The first number of each kind among these blocks. */
  function firsts(group, numbers) {
    const out = {};
    for (const [name, key] of Object.entries(COUNTED)) for (const b of group) {
      const e = [b, ...b.getElementsByTagNameNS(W, name)].find(e => e.localName === name && numbers.has(e));
      if (e) { out[key] = numbers.get(e); break; }
    }
    return out;
  }
  /* A run drawn before stands behind another number of things now. */
  function renumber(g, first) {
    for (const key of Object.values(COUNTED)) {
      const by = first[key] - g.first?.[key];
      if (by) for (const root of [g.flow, ...g.loose.map(l => l.x.what)]) for (const e of [root, ...root.querySelectorAll(`[data-${key}]`)]) if (e.dataset[key] !== undefined) e.dataset[key] = +e.dataset[key] + by;
    }
    g.first = first;
  }
  function arrange(group, { numbers, holder, width, height, room, top, bottom, left, step }) {
    const loose = [], holds = node("w"), make = { part: "word/document.xml", numbers, width: room, loose };
    group.forEach(b => holds.append(...b.localName === "p" ? [paragraph(b, make)] : b.localName === "tbl" ? [table(b, make)] : []));
    const flow = node("div", { position: "absolute", left: px(left), top: px(top), width: px(room), height: px(Math.max(20, height - top - bottom)), columnWidth: px(room), columnGap: px(width), columnFill: "auto", widows: 1, orphans: 1 }, ...holds.childNodes);
    holder.append(flow);
    const start = flow.getBoundingClientRect();
    const count = Math.max(1, Math.round((flow.scrollWidth + width * U) / step));
    const column = r => Math.min(Math.max(0, Math.floor((r.left - start.left + step / 2 - room * U / 2) / step + .25)), count - 1);
    const lines = [...flow.querySelectorAll("p")].map(p => [p, [...new Set([...p.getClientRects()].map(column))]]), placed = [];
    for (const x of loose) {
      const mark = x.next ? x.mark.nextElementSibling || x.mark : x.mark, r = mark.getClientRects()[0], i = r ? column(r) : 0;
      settle(x, { left, room, width, top, high: height - top - bottom, height }, r ? top + (r.top - start.top) / U : top);
      placed.push({ x, i });
      for (const p of x.what.querySelectorAll("p")) lines.push([p, [i]]);
    }
    const images = [...flow.querySelectorAll("img")].map(img => [img, column(img.getClientRects()[0] || start)]);
    const fields = [...flow.querySelectorAll("[data-field]")].map(f => [f, column(f.getClientRects()[0] || start)]);
    flow.remove();
    return { flow, count, lines, loose: placed, images, fields };
  }

  /* `under` is a hidden place in the window: sizes are known only for what stands in it.
     Returns the sheets; `open(n)` gives a sheet to show, `where` tells on which sheets a paragraph stands.
     `before` is the last answer for the same document: sheets that have not changed are taken from it.
     `gone` are the removed things that can come back. */
  function lay(parts, under, before, gone = []) {
    const say = plainly(parts);
    const read = name => {
      const d = new DOMParser().parseFromString(parts[name], "application/xml"), numbers = new Map(["p", "tbl", "tr", "drawing"].flatMap(name => [...d.getElementsByTagNameNS(W, name)].map((e, i) => [e, i])));
      ghosts(d, name, gone);
      say(d.documentElement);
      return { root: d.documentElement, numbers };
    };
    const main = read("word/document.xml"), body = kid(main.root, "body"), targets = {};
    for (const l of new DOMParser().parseFromString(parts["word/_rels/document.xml.rels"] || "<a/>", "application/xml").documentElement.children) targets[l.getAttribute("Id")] = l.getAttribute("Target").replace(/^(?!\/)/, "word/").replace(/^\//, "");
    const sections = [];
    let some = [];
    for (const b of body.children) {
      if (b.localName === "sectPr") { sections.push({ pr: b, some }); break; }
      some.push(b);
      const pr = kid(kid(b, "pPr"), "sectPr");
      if (pr) { sections.push({ pr, some }); some = []; }
    }
    // The last text without a section of its own stands on an ordinary sheet.
    if (main.root.localName === "document" && some.length && !sections.some(s => s.some === some)) sections.push({ pr: null, some });
    // A section that goes on in the middle of a sheet is drawn with the one before it.
    for (let i = sections.length - 1; i > 0; i--) if (val(sections[i].pr, "type") === "continuous") { sections[i - 1].some.push(...sections[i].some); sections.splice(i, 1); }
    const known = before?.cache || new Map(), cache = new Map();
    const sheets = [], where = new Map(), holder = node("div", { position: "absolute", left: 0, top: 0, visibility: "hidden" });
    holder.className = "leaf";
    under.append(holder);
    const note = (p, n) => { if (p.dataset.n === undefined) return; const k = `${p.dataset.part} ${p.dataset.n}`; if (!where.has(k)) where.set(k, new Set()); where.get(k).add(n); };
    let number = 0, last = {};
    for (const { pr, some } of sections) {
      const size = kid(pr, "pgSz"), mar = kid(pr, "pgMar"), of = k => twips(at(mar, k));
      const width = twips(at(size, "w")) || 595, height = twips(at(size, "h")) || 842, room = width - of("left") - of("right");
      // A section without its own headers has those of the section before.
      const edges = { ...last };
      for (const kind of ["header", "footer"]) for (const ref of kids(pr, `${kind}Reference`)) {
        const name = targets[ref.getAttributeNS(R, "id")];
        if (!parts[name]) continue;
        const part = read(name), loose = [], box = node("div", { position: "absolute", left: px(of("left")), width: px(room) }, ...blocks(part.root, { part: name, numbers: part.numbers, width: room, loose }));
        box.style[kind === "header" ? "top" : "bottom"] = px(of(kind));
        box.style.display = "flow-root";
        holder.append(box);
        edges[kind + at(ref, "type")] = { box, loose, high: box.offsetHeight / U };
        for (const x of loose) settle(x, { left: of("left"), room, width, top: of("top"), high: height - of("top") - of("bottom"), height }, kind === "header" ? of(kind) : height - of(kind) - box.offsetHeight / U);
        box.remove();
      }
      if (parts["word/styles.xml"]) last = edges;
      const high = kind => Math.max(0, ...["default", "first"].map(t => edges[kind + t]?.high || 0));
      // A tall header moves the text down, as in Word.
      const top = Math.max(of("top"), high("header") > 2 ? of("header") + high("header") : 0), bottom = Math.max(of("bottom"), high("footer") > 2 ? of("footer") + high("footer") : 0);
      const from = at(kid(pr, "pgNumType"), "start"), step = (room + width) * U;
      if (from) number = +from - 1;
      // What begins on a new sheet does not depend on what stands before it, and is laid out by itself.
      const groups = [];
      for (const b of some) if (!groups.length || b.localName === "p" && kid(kid(b, "pPr"), "pageBreakBefore")) groups.push([b]); else groups.at(-1).push(b);
      if (!groups.length) groups.push([]);
      groups.forEach((group, k) => {
        const name = [width, height, room, top, bottom, of("left"), ...group.map(b => writer.serializeToString(b))].join("\n"), first = firsts(group, main.numbers);
        const g = known.get(name)?.pop() || arrange(group, { numbers: main.numbers, holder, width, height, room, top, bottom, left: of("left"), step });
        renumber(g, first);
        if (!cache.has(name)) cache.set(name, []);
        cache.get(name).push(g);
        const base = sheets.length;
        for (let i = 0; i < g.count; i++) sheets.push({ width, height, flow: g.flow, shift: i * step, left: px(of("left")), number: ++number, over: [], behind: [], edges: ["header", "footer"].map(e => edges[e + (k === 0 && i === 0 && kid(pr, "titlePg") ? "first" : "default")]).filter(Boolean) });
        for (const [p, list] of g.lines) for (const i of list) note(p, base + i);
        for (const { x, i } of g.loose) sheets[base + i][x.behind ? "behind" : "over"].push(x.what);
        for (const [img, i] of g.images) img.dataset.sheet = base + i;
        for (const [f, i] of g.fields) f.textContent = f.dataset.field === "PAGE" ? sheets[base + i].number : f.dataset.field;
        for (let i = base; i < sheets.length; i++) for (const e of sheets[i].edges) for (const p of e.box.querySelectorAll("p")) note(p, i);
      });
    }
    if (!sheets.length) throw new Error("no sheets"); // damaged XML: the caller goes on without the picture
    for (const s of sheets) for (const f of s.flow.querySelectorAll("[data-field=NUMPAGES]")) f.textContent = sheets.length;
    holder.remove();
    /* A sheet scaled to `scale`; the same text may stand on two sheets at once, so everything shown is a copy. */
    const open = (n, scale) => {
      const s = sheets[n], leaf = node("div", { width: px(s.width), height: px(s.height), transform: `scale(${scale / U})` }), window = node("div", { position: "absolute", inset: 0, overflow: "hidden" });
      leaf.className = "leaf";
      const flow = s.flow.cloneNode(true);
      flow.style.left = `calc(${s.left} - ${s.shift}px)`;
      window.append(flow);
      const edges = s.edges.flatMap(e => [...e.loose.map(x => x.what), e.box]).map(e => e.cloneNode(true));
      for (const e of edges) for (const f of e.querySelectorAll("[data-field]")) f.textContent = f.dataset.field === "PAGE" ? s.number : sheets.length;
      leaf.append(...edges, ...s.behind.map(e => e.cloneNode(true)), window, ...s.over.map(e => e.cloneNode(true)));
      const box = node("div", { width: `${s.width * scale}px`, height: `${s.height * scale}px` }, leaf);
      box.className = "leaves";
      box.pictures = [...leaf.querySelectorAll("img")].filter(i => i.dataset.sheet === undefined || +i.dataset.sheet === n);
      return box;
    };
    return { sheets, where, open, cache };
  }
  return { lay };
})();

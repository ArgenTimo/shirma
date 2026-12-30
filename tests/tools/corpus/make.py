"""Makes the set: python -m corpus.make <folder> [document...]; HAND_FONT is an OFL font with Cyrillic.

<folder>/<document>/truth.json and next to it the variants: digital.pdf, scan200.pdf, scan300.pdf, phone.pdf, rough.pdf,
garbage.pdf, mixed.pdf, office.pdf, sideways.pdf, page.jpg, page.png, source.docx. <folder>/set.json lists them.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import zlib
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import cv2
import numpy as np
import pymupdf
from playwright.sync_api import sync_playwright

from . import docs, holdout, papers, ink, spoil
from .model import READ, Doc, Img, P, Page, settle, to_docx, to_html

MM = 72 / 25.4
BUILDERS = docs.ALL + holdout.ALL + papers.ALL


def raster(pdf, dpi):
    out = []
    for page in pymupdf.open(pdf):
        p = page.get_pixmap(dpi=dpi, colorspace="rgb", alpha=False)
        out.append(np.frombuffer(p.samples, np.uint8).reshape(p.height, p.width, 3))
    return out


def wrap(pictures, path, dpi, sizes=None, under=None):
    """Pictures as a PDF, one per page; `under(page, n)` may put text under a picture."""
    pdf = pymupdf.open()
    for n, data in enumerate(pictures):
        image = cv2.imdecode(np.frombuffer(data, np.uint8), cv2.IMREAD_UNCHANGED)
        w, h = sizes[n] if sizes else (image.shape[1] / dpi * 72, image.shape[0] / dpi * 72)
        page = pdf.new_page(width=w, height=h)
        if under:
            under(page, n)
        page.insert_image(page.rect, stream=data, keep_proportion=False)
    pdf.save(path, garbage=3, deflate=True)


def garble(text, rng):
    """A hidden layer of rubbish, as a bad recogniser leaves it: letters, but no words."""
    letters = "abcdefghijklmnopqrstuvwxyz0123456789§¬|~^"
    return "".join(c if rng.random() < 0.12 and ord(c) < 128 else letters[rng.integers(len(letters))] if c != " " else " " for c in text)


def pieces_of(words):
    """Printed pieces between the handwriting: what must be there as text in any case."""
    pieces, now = [], ""
    for w in words:
        if w["hand"]:
            pieces.append(now)
            now = ""
        else:
            now += ("" if w["glue"] or not now else " ") + w["t"]
    return [x for x in pieces + [now] if any(c.isalnum() for c in x)]


def plain(truth_pages):
    """Rows, tables, regions and entities of the laid out pages in the final form."""
    pages, entities = [], {}
    for p in truth_pages:
        blocks = []
        for b in p["blocks"]:
            rows, hand = [], []
            for line in b["lines"]:
                text = ""
                for w in line["words"]:
                    text += ("" if w["glue"] or not text else " ") + w["t"]
                rows.append({"text": text, "printed": pieces_of(line["words"]), "box": line["box"], "hand": all(w["hand"] for w in line["words"])})
                run = []
                for w in line["words"] + [None]:
                    if w and w["hand"]:
                        run.append(w)
                    elif run:
                        box = [min(x["box"][0] for x in run), min(x["box"][1] for x in run), max(x["box"][2] for x in run), max(x["box"][3] for x in run)]
                        hand.append({"kind": "handwriting", "text": " ".join(x["t"] for x in run), "box": box})
                        run = []
            text = "".join((" " if i and not w["glue"] else "") + w["t"] for i, w in enumerate(w for line in b["lines"] for w in line["words"]))
            blocks.append({"n": b["n"], "text": text, "printed": pieces_of([w for line in b["lines"] for w in line["words"]]), "size": b["size"],
                           "bold": b["bold"], "align": b["align"], "in_table": b["in_table"], "rows": rows, "hand": hand})
        tables = [{"box": t["box"], "border": t["border"], "cells": [[{"text": " ".join(blocks[n]["text"] for n in c["blocks"]).strip(),
                   "cs": c["cs"], "rs": c["rs"]} for c in r] for r in t["rows"]]} for t in p["tables"]]
        regions = p["regions"] + [h for b in blocks for h in b["hand"]]
        for b in blocks:
            b.pop("hand")
        pages.append({"w": p["w"], "h": p["h"], "blocks": blocks, "tables": tables, "regions": regions})
    return pages


def marks(doc):
    """Confidential and protected text, from the markup itself."""
    from .model import runs
    found, keep = {}, list(doc.keep)

    def walk(x):
        if isinstance(x, P):
            for text, s in runs(x.text):
                if s["type"] == "KEEP" and text:
                    keep.append(text)
                elif s["type"] and text:
                    # One value may stand on several lines.
                    value = " ".join(text.split())
                    found[(s["type"], value)] = found.get((s["type"], value), 0) + 1
        elif hasattr(x, "rows"):
            for r in x.rows:
                for c in r:
                    walk(c)
        elif hasattr(x, "content"):
            walk(x.content)
        elif isinstance(x, list):
            for y in x:
                walk(y)
        elif isinstance(x, str):
            walk(P(x))
    for p in doc.pages:
        walk(p.blocks)
    return [{"type": t, "value": v, "count": n} for (t, v), n in found.items()], list(dict.fromkeys(keep))


def lay(browser, doc, font, path):
    tab = browser.new_page()
    # A file, not a string: only then may the page load the font.
    source = path.with_suffix(".html")
    for _ in range(2):
        source.write_text(to_html(doc, font))
        tab.goto(source.as_uri())
        tab.evaluate("document.fonts.ready.then(() => 0)")
        pages = tab.evaluate(READ)
        settle(doc, pages)
    source.unlink()
    tab.pdf(path=str(path), prefer_css_page_size=True, print_background=True)
    tab.close()
    for i, p in enumerate(pages):
        if p["over"]:
            sys.exit(f"{doc.name}: page {i + 1} is too long by {p['over']} mm")
    return plain(pages)


def office(source, target, pages):
    """Prints a Word file; the place of the text may differ a little, the number of pages may not."""
    with tempfile.TemporaryDirectory() as home:
        subprocess.run(["soffice", f"-env:UserInstallation=file://{home}/lo", "--headless", "--convert-to", "pdf", "--outdir", home, str(source)],
                       env={**os.environ, "LD_LIBRARY_PATH": "/usr/lib/libreoffice/program"}, capture_output=True, timeout=300)
        made = Path(home) / "source.pdf"
        if not made.exists() or len(pymupdf.open(made)) != pages:
            return False
        shutil.copy(made, target)
    return True


def make(browser, build, root, font):
    doc = build()
    out = root / doc.name
    out.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(zlib.crc32(doc.name.encode()))
    pages = lay(browser, doc, font, out / "digital.pdf")
    if len(pymupdf.open(out / "digital.pdf")) != len(doc.pages):
        sys.exit(f"{doc.name}: wrong number of pages in the PDF")
    entities, keep = marks(doc)
    truth = {"name": doc.name, "lang": doc.lang, "kind": doc.kind, "pages": pages, "entities": entities, "keep": keep, "variants": {}}
    to_docx(doc, out / "source.docx")

    def note(file, about, **more):
        truth["variants"][file] = {"about": about, "pages": list(range(len(doc.pages))), **more}
    note("digital.pdf", "digital")
    clean2, clean3 = raster(out / "digital.pdf", 200), raster(out / "digital.pdf", 300)
    for name, clean, dpi, grey, quality, tilt in (("scan200", clean2, 200, True, 62, (0.3, 0.9)), ("scan300", clean3, 300, False, 78, (0.8, 2.0))):
        pictures, tilts = [], []
        for i, rgb in enumerate(clean):
            back = clean[(i + 1) % len(clean)] if len(clean) > 1 else rgb[::-1]
            t = float(rng.uniform(*tilt) * rng.choice([-1, 1]))
            data, _ = spoil.scan(rgb, back, rng, t, grey, quality, fade=0.86 if grey else 0.97)
            pictures.append(data)
            tilts.append(round(t, 2))
        sizes = [(p.w * MM, p.h * MM) for p in doc.pages]
        wrap(pictures, out / f"{name}.pdf", dpi, sizes)
        note(f"{name}.pdf", "scan", tilt=tilts, dpi=dpi)
        if name == "scan200":
            pictures_grey = pictures

            def under(page, n):
                for b in pages[n]["blocks"]:
                    for r in b["rows"]:
                        x0, y0, _, y1 = (v * MM for v in r["box"])
                        page.insert_text((x0, y1), garble(r["text"], rng), fontsize=9, render_mode=3)
            wrap(pictures, out / "garbage.pdf", dpi, sizes, under)
            note("garbage.pdf", "scan", tilt=tilts, dpi=dpi)
    shots = [spoil.photo(rgb, rng, 0.8) for rgb in clean2]
    wrap([s[0] for s in shots], out / "phone.pdf", 200)
    note("phone.pdf", "photo", warp=[s[1].round(6).tolist() for s in shots])
    hurried = [spoil.rough(rgb, np.random.default_rng(zlib.crc32(f"{doc.name}{i}".encode())), p.w > p.h) for i, (rgb, p) in enumerate(zip(clean2, doc.pages))]
    wrap([s[0] for s in hurried], out / "rough.pdf", 144)
    note("rough.pdf", "photo", warp=[s[1].round(6).tolist() for s in hurried])
    (out / "page.jpg").write_bytes(shots[0][0])
    note("page.jpg", "photo", warp=[shots[0][1].round(6).tolist()])
    truth["variants"]["page.jpg"]["pages"] = [0]
    data, _ = spoil.scan(clean2[0], None, rng, 0.2, False, 95)
    (out / "page.png").write_bytes(cv2.imencode(".png", cv2.imdecode(np.frombuffer(data, np.uint8), 1), [cv2.IMWRITE_PNG_COMPRESSION, 6])[1].tobytes())
    note("page.png", "scan", dpi=200)
    truth["variants"]["page.png"]["pages"] = [0]

    # A digital page with a logo and a photo of the first page, then the digital pages themselves.
    ph, pw = cv2.imdecode(np.frombuffer(shots[0][0], np.uint8), 1).shape[:2]
    wide = min(150, 205 * pw / ph)
    head = {"ru": "Приложение 1. Копия документа", "be": "Дадатак 1. Копія дакумента", "uk": "Додаток 1. Копія документа",
            "it": "Allegato 1. Copia del documento", "en": "Appendix 1. Copy of the document"}[doc.lang]
    tail = {"ru": "Копия снята с оригинала и приложена к делу.", "be": "Копія знята з арыгінала і прыкладзена да справы.", "uk": "Копію знято з оригіналу та долучено до справи.",
            "it": "La copia è conforme all'originale ed è allegata alla pratica.", "en": "The copy was made from the original and attached to the file."}[doc.lang]
    cover = Doc(doc.name, doc.lang, "", [Page([P(head, "center", 13, True, after=2), P(tail, "justify", 11, indent=10, after=0)],
                [Img("logo", ink.logo(2), 20, 8, 16, 16), Img("photo", shots[0][0], (210 - wide) / 2, 45, wide, wide * ph / pw)], margin=(28, 18, 15, 22))])
    extra = lay(browser, cover, font, out / "cover.pdf")
    joined = pymupdf.open(out / "cover.pdf")
    joined.insert_pdf(pymupdf.open(out / "digital.pdf"))
    joined.save(out / "mixed.pdf", garbage=3, deflate=True)
    joined.close()
    (out / "cover.pdf").unlink()
    note("mixed.pdf", "mixed", first=extra[0])
    note("source.docx", "word")
    # The Word file printed by another program, and a sheet laid sideways on the scanner.
    if office(out / "source.docx", out / "office.pdf", len(doc.pages)):
        note("office.pdf", "digital")
    sideways = []
    for data in pictures_grey:
        image = cv2.rotate(cv2.imdecode(np.frombuffer(data, np.uint8), cv2.IMREAD_UNCHANGED), cv2.ROTATE_90_CLOCKWISE)
        sideways.append(cv2.imencode(".jpg", image, [cv2.IMWRITE_JPEG_QUALITY, 80])[1].tobytes())
    wrap(sideways, out / "sideways.pdf", 200, [(p.h * MM, p.w * MM) for p in doc.pages])
    note("sideways.pdf", "scan", dpi=200, turned=90)
    (out / "truth.json").write_text(json.dumps(truth, ensure_ascii=False, indent=1))
    return doc.name, {k: v["about"] for k, v in truth["variants"].items()}


def one(job):
    name, root, font = job
    with sync_playwright() as p:
        browser = p.chromium.launch(channel="chrome")
        try:
            return make(browser, next(b for b in BUILDERS if b.__name__ == name), root, font)
        finally:
            browser.close()


def main():
    root, only = Path(sys.argv[1]), sys.argv[2:]
    font = Path(os.environ["HAND_FONT"]).resolve().as_uri()
    root.mkdir(parents=True, exist_ok=True)
    listed = json.loads((root / "set.json").read_text()) if (root / "set.json").exists() else {}
    jobs = [(b.__name__, root, font) for b in (docs.ALL if not only else BUILDERS) if not only or b.__name__ in only]
    with ProcessPoolExecutor(4) as pool:
        for name, variants in pool.map(one, jobs):
            listed[name] = variants
            print(name, *variants, flush=True)
    (root / "set.json").write_text(json.dumps(listed, indent=1))


if __name__ == "__main__":
    cv2.setNumThreads(2)
    main()

"""Compares a Word file made by the program with the truth: python compare.py <truth.json> <variant> <out.docx> [out.pdf] [picture.png]

The PDF is the Word file rendered by LibreOffice; without it the page checks are skipped. Prints one JSON object.
All text measures ignore the order of blocks; the order has its own measure.
"""
import json
import re
import sys
import unicodedata
from pathlib import Path

import numpy as np
from rapidfuzz import fuzz
from rapidfuzz.distance import LCSseq, Levenshtein

import word_text

SAME = str.maketrans({"«": '"', "»": '"', "“": '"', "”": '"', "„": '"', "‟": '"', "’": "'", "‘": "'", "ʼ": "'", "`": "'", "–": "-", "—": "-", "−": "-",
                      "‑": "-", "\u00a0": " ", "\u202f": " ", "\u2009": " ", "…": ".", "\u00ad": "", "\ufeff": "", "\u200b": ""})
USED = "\ue000"


def norm(text):
    return unicodedata.normalize("NFC", text).translate(SAME)


def tight(text):
    # Dots to write on are a tab in Word, not letters.
    return "".join(c for c in re.sub(r"\.{4,}", "", norm(text)) if not c.isspace() and c != "_")


class Output:
    """The text of the Word file without spaces, with a note where the spaces and the ends of paragraphs were."""

    def __init__(self, word):
        self.letters, self.sizes, self.par = [], [], []
        self.gaps = {0}  # positions before which there is a space or a break
        self.underscores = 0
        for i, p in enumerate(word.pars):
            self.gaps.add(len(self.letters))
            raw = p.text.translate(SAME)
            sizes = p.sizes if len(raw) == len(p.sizes) else (p.sizes + [10] * len(raw))[:len(raw)]
            for c, s in zip(raw, sizes):
                if c.isspace() or c == "_":
                    self.underscores += c == "_"
                    self.gaps.add(len(self.letters))
                else:
                    self.letters.append(c)
                    self.sizes.append(s)
                    self.par.append(i)
        self.text = "".join(self.letters)
        self.free = list(self.text)

    def rest(self):
        return "".join(self.free)

    def take(self, a, b):
        self.free[a:b] = USED * (b - a)


def exact(rest, u):
    out, at = [], rest.find(u)
    while at >= 0:
        out.append(at)
        at = rest.find(u, at + 1)
    return out


def place(units, out):
    """Finds every printed piece in the output: unit -> (start, end) or None."""
    found = [None] * len(units)

    def expected(i):
        """Where the neighbours of the piece in the truth were found."""
        before = next((found[j][1] for j in range(i - 1, -1, -1) if found[j]), None)
        after = next((found[j][0] for j in range(i + 1, len(units)) if found[j]), None)
        return before, after

    def pick(i, spots):
        before, after = expected(i)
        marks = [m for m in (before, after) if m is not None] or [len(out.text) * i / max(1, len(units))]
        return min(spots, key=lambda s: min(abs(s - m) for m in marks))
    order = sorted(range(len(units)), key=lambda i: -len(units[i]))
    for i in order:
        if len(units[i]) >= 8:
            spots = exact(out.rest(), units[i])
            if spots:
                s = pick(i, spots)
                found[i] = (s, s + len(units[i]))
                out.take(*found[i])
    for i in order:
        u = units[i]
        if found[i] or len(u) < 5:
            continue
        spots = exact(out.rest(), u)
        if spots:
            s = pick(i, spots)
            found[i] = (s, s + len(u))
            out.take(*found[i])
            continue
        rest = out.rest()
        a = fuzz.partial_ratio_alignment(u, rest, score_cutoff=62 if len(u) >= 12 else 74)
        if a is None or a.dest_end <= a.dest_start:
            continue
        # The window of the best match has the length of the piece; the real one may be a little longer or shorter.
        best = None
        for s in range(max(0, a.dest_start - 3), min(a.dest_start + 4, len(rest))):
            for e in range(max(s + 1, a.dest_end - 4), min(len(rest), a.dest_end + 4) + 1):
                if USED in rest[s:e]:
                    continue
                d = Levenshtein.distance(u, rest[s:e])
                if best is None or (d, abs(e - s - len(u))) < best[0]:
                    best = ((d, abs(e - s - len(u))), s, e)
        if best and best[0][0] <= 0.5 * len(u):
            found[i] = best[1:]
            out.take(*found[i])
    for i in order:
        u = units[i]
        if found[i] or len(u) >= 5:
            continue
        before, after = expected(i)
        spots = [s for s in exact(out.rest(), u)
                 if (s in out.gaps or not u[0].isalnum()) and any(m is not None and abs(s - m) < 250 for m in (before, after))]
        if spots:
            s = pick(i, spots)
            found[i] = (s, s + len(u))
            out.take(*found[i])
    return found


def breaks(piece):
    """Positions of the spaces of a piece in its tight form."""
    out, n = set(), 0
    for c in norm(piece):
        if c.isspace() or c == "_":
            if n:
                out.add(n)
        else:
            n += 1
    out.discard(n)
    return out


def mapping(u, v):
    """Position in u -> position in v, over equal and replaced letters."""
    to = {}
    for op, a0, a1, b0, b1 in Levenshtein.opcodes(u, v):
        if op in ("equal", "replace"):
            to.update({a0 + k: b0 + k for k in range(a1 - a0)})
    return to


def interleaved(out, pages):
    """Paragraphs of the output in which two neighbouring lines of the page are mixed letter by letter."""
    pars = {}
    for i, (c, p) in enumerate(zip(out.free, out.par)):
        pars.setdefault(p, [[], 0])
        pars[p][0].append(out.letters[i])
        pars[p][1] += c != USED
    near = []
    for page in pages:
        rows = [(r["box"], tight(r["text"])) for b in page["blocks"] for r in b["rows"]]
        rows = [r for r in rows if len(r[1]) >= 6]
        for i, (x, a) in enumerate(rows):
            for y, b in rows[i + 1:]:
                if abs((x[1] + x[3]) - (y[1] + y[3])) / 2 < 9:
                    near.append((a, b))
    bad = 0
    for letters, left in pars.values():
        t = "".join(letters)
        if len(t) < 12 or left < 0.4 * len(t):
            continue
        for a, b in near:
            if abs(len(a) + len(b) - len(t)) < 0.35 * len(t) and min(fuzz.partial_ratio(a, t), fuzz.partial_ratio(b, t)) < 80 \
                    and LCSseq.similarity(a, t) > 0.8 * len(a) and LCSseq.similarity(b, t) > 0.8 * len(b) and a not in t and b not in t:
                bad += 1
                break
    return bad


def relations(cells):
    """Neighbours in a table: (text, text, direction). Empty cells are passed over."""
    at = {}
    for c in cells:
        for y in range(c["row"], c["row"] + c["rs"]):
            for x in range(c["col"], c["col"] + c["cs"]):
                at[y, x] = c
    out = []
    height, width = (max((k[i] for k in at), default=-1) + 1 for i in (0, 1))
    for c in cells:
        if not c["key"]:
            continue
        for dy, dx, name in ((0, 1, "right"), (1, 0, "down")):
            y, x = c["row"] + (c["rs"] - 1 if dy else 0), c["col"] + (c["cs"] - 1 if dx else 0)
            seen = set()
            sweep = range(c["row"], c["row"] + c["rs"]) if dx else range(c["col"], c["col"] + c["cs"])
            for s in sweep:
                a, b = (s, x + 1) if dx else (y + 1, s)
                while a < height and b < width:
                    n = at.get((a, b))
                    if n and n["key"]:
                        if id(n) not in seen:
                            seen.add(id(n))
                            out.append((c["key"], n["key"], name))
                        break
                    a, b = a + dy, b + dx
    return out


def grid(rows):
    """Cells of a truth table with their places."""
    taken, cells = set(), []
    for y, row in enumerate(rows):
        x = 0
        for c in row:
            while (y, x) in taken:
                x += 1
            cells.append({"key": tight(c["text"]), "row": y, "col": x, "cs": c["cs"], "rs": c["rs"]})
            taken.update((y + i, x + j) for i in range(c["rs"]) for j in range(c["cs"]))
            x += c["cs"]
    return cells


def tables(pages, word):
    truth = [grid(t["cells"]) for p in pages for t in p["tables"]]
    if not truth:
        return None
    names = {c["key"] for t in truth for c in t if c["key"]}
    want, got = {}, {}
    for t in truth:
        for r in relations(t):
            want[r] = want.get(r, 0) + 1
    memo = {}

    def known(text):
        key = tight(text)
        if key in names or not key:
            return key
        if key not in memo:
            best = max(names, key=lambda n: fuzz.ratio(n, key))
            memo[key] = best if fuzz.ratio(best, key) >= (75 if len(key) > 5 else 95) else key
        return memo[key]
    for t in word.tables:
        cells = [{**c, "key": known(c["text"])} for row in t for c in row]
        rel = relations(cells)
        # Tables which only place things are not judged.
        if sum(r in want for r in rel) < 0.2 * len(rel):
            continue
        for r in rel:
            got[r] = got.get(r, 0) + 1
    hit = sum(min(n, got.get(r, 0)) for r, n in want.items())
    return round(2 * hit / max(1, sum(want.values()) + sum(got.values())), 3)


def pictures(pages, pdf):
    """Boxes of the pictures of each page, in the millimetres of the truth."""
    out = []
    for n, page in enumerate(pages):
        area, pics = page["w"] * page["h"], []
        if n < len(pdf):
            sx, sy = page["w"] / pdf[n].rect.width, page["h"] / pdf[n].rect.height
            for i in pdf[n].get_image_info():
                x0, y0, x1, y1 = i["bbox"]
                pics.append((x0 * sx, y0 * sy, x1 * sx, y1 * sy))
        # A picture of the whole page is not a picture of the stamp.
        out.append([p for p in pics if (p[2] - p[0]) * (p[3] - p[1]) < 0.6 * area])
    return out


def covered(box, pics):
    x0, y0, x1, y1 = box
    return max((max(0, min(x1, p[2]) - max(x0, p[0])) * max(0, min(y1, p[3]) - max(y0, p[1])) for p in pics), default=0) / max(1e-6, (x1 - x0) * (y1 - y0))


def regions(pages, shown, images_only):
    """How many stamps, signatures, pictures and handwritten pieces are there as pictures at their places."""
    count = {}
    for page, pics in zip(pages, shown):
        for r in page["regions"]:
            x0, y0, x1, y1 = r["box"]
            ok = False
            for a0, b0, a1, b1 in pics:
                inside = max(0, min(x1, a1) - max(x0, a0)) * max(0, min(y1, b1) - max(y0, b0))
                size = ((a1 - a0) * (b1 - b0)) / max(1e-6, (x1 - x0) * (y1 - y0))
                off = max(abs(a0 + a1 - x0 - x1), abs(b0 + b1 - y0 - y1)) / 2
                ok |= inside > 0.55 * (x1 - x0) * (y1 - y0) or (off < 15 and 0.35 < size < 3)
            r["seen"] = ok
            if r["kind"] not in images_only:
                continue
            c = count.setdefault(r["kind"], [0, 0])
            c[0] += ok
            c[1] += 1
    return count


def ink(page, w=70, h=99):
    """Where there is something on the page: a grid of about 3 mm."""
    p = page.get_pixmap(dpi=60, colorspace="gray", alpha=False)
    a = np.frombuffer(p.samples, np.uint8).reshape(p.height, p.width)
    if page.rect.width > page.rect.height:
        w, h = h, w
    ys, xs = np.linspace(0, p.height, h + 1).astype(int), np.linspace(0, p.width, w + 1).astype(int)
    return np.array([[(a[ys[i]:ys[i + 1], xs[j]:xs[j + 1]] < 170).mean() > 0.04 for j in range(w)] for i in range(h)])


def spread(a):
    b = a.copy()
    b[1:] |= a[:-1]
    b[:-1] |= a[1:]
    b[:, 1:] |= a[:, :-1]
    b[:, :-1] |= a[:, 1:]
    return b


def look(clean, pdf, shown):
    """Share of the inked places which are inked in the other one too, one step of the grid allowed."""
    scores = []
    for n, k in enumerate(shown):
        if n >= len(pdf):
            scores.append(0.0)
            continue
        a, b = ink(clean[k]), ink(pdf[n])
        if a.shape != b.shape:
            scores.append(0.0)
            continue
        hit = (a & spread(b)).sum() / max(1, a.sum()) + (b & spread(a)).sum() / max(1, b.sum())
        scores.append(hit / 2)
    return round(float(np.mean(scores)), 3)


def picture(source, pdf, path, marks):
    """The pages side by side: above as given, below as made."""
    import pymupdf
    from PIL import Image, ImageDraw

    def pages(d):
        for p in d:
            x = p.get_pixmap(dpi=90 if p.rect.width < 1000 else 60, colorspace="rgb", alpha=False)
            im = Image.frombytes("RGB", (x.width, x.height), x.samples)
            yield im.resize((int(im.width * 1000 / im.height), 1000)) if im.height != 1000 else im
    top, low = list(pages(source)), list(pages(pdf))
    wide = max(sum(i.width + 10 for i in row) for row in (top, low))
    out = Image.new("RGB", (wide, 2050), (120, 120, 120))
    for y, row in ((20, top), (1040, low)):
        x = 0
        for i in row:
            out.paste(i, (x, y))
            x += i.width + 10
    ImageDraw.Draw(out).text((4, 4), marks, fill=(255, 255, 255))
    pymupdf.TOOLS.store_shrink(100)
    out.save(path)


def compare(truth, variant, docx, pdf=None, shot=None, folder=None):
    about = truth["variants"][variant]
    pages = [truth["pages"][k] for k in about["pages"]]
    if "first" in about:
        pages = about["first"] + pages if isinstance(about["first"], list) else [about["first"]] + pages
    word = word_text.read(docx)
    out = Output(word)
    pieces = [(p, b["size"], r["box"], n) for n, page in enumerate(pages) for b in page["blocks"] for r in b["rows"] for p in r["printed"]]
    units = [tight(p[0]) for p in pieces]
    made, shown = None, [[] for _ in pages]
    if pdf:
        import pymupdf
        made = pymupdf.open(pdf)
        shown = pictures(pages, made)
    repeated = tight(word.repeated)
    found = place(units, out)

    total, wrong, lost, lost_rows, torn, pictured = sum(map(len, units)), 0, 0, [], 0, 0
    glued = split = words = numbers = bad_numbers = off_size = sized = 0
    for i, (unit, spot) in enumerate(zip(units, found)):
        tokens = norm(pieces[i][0]).replace("_", " ").split()
        words += len(tokens)
        numbers += sum(any(c.isdigit() for c in t) for t in tokens)
        if spot is None:
            if len(unit) >= 3 and unit in repeated:
                continue
            # The words may be there, but torn apart by other text.
            left = len(unit)
            for t in sorted(map(tight, tokens), key=len, reverse=True):
                spots = exact(out.rest(), t) if len(t) >= 3 else []
                if spots:
                    out.take(spots[0], spots[0] + len(t))
                    left -= len(t)
            if left < 0.5 * len(unit):
                torn += 1
                wrong += left
            else:
                lost += left
                pictured += left if covered(pieces[i][2], shown[pieces[i][3]]) > 0.5 else 0
                lost_rows.append(pieces[i][0])
            continue
        got = out.text[spot[0]:spot[1]]
        wrong += Levenshtein.distance(unit, got)
        to = mapping(unit, got)
        want = breaks(pieces[i][0])
        have = {g - spot[0] for g in out.gaps if spot[0] < g < spot[1]}
        back = {v: k for k, v in to.items()}
        glued += sum(1 for w in want if w in to and to[w] not in have)
        split += sum(1 for h in have if h in back and back[h] not in want and not (unit[back[h] - 1:back[h]] in tuple("-/.,()№\"") or unit[back[h]:back[h] + 1] in tuple("-/.,()№\"")))
        at = 0
        for t in tokens:
            if any(c.isdigit() for c in t):
                same = all(at + k in to and got[to[at + k]] == c for k, c in enumerate(t) if c.isdigit())
                span = [to[at + k] for k in range(len(t)) if at + k in to]
                extra = sum(c.isdigit() for c in got[span[0]:span[-1] + 1]) if span else 0
                bad_numbers += not same or extra != sum(c.isdigit() for c in t)
            at += len(t)
        # Neighbouring lines of one paragraph run together.
        if i + 1 < len(units) and found[i + 1] and found[i + 1][0] == spot[1] and spot[1] not in out.gaps:
            if not unit.endswith("-"):
                glued += 1
        size = float(np.median(out.sizes[spot[0]:spot[1]])) if spot[1] > spot[0] else 0
        sized += 1
        off_size += abs(size / pieces[i][1] - 1) > 0.2
    known = [f[0] for f in found if f]
    ordered = sum(a < b for a, b in zip(known, known[1:])) / max(1, len(known) - 1)

    result = {"letters": total, "cer": round((wrong + lost) / max(1, total), 4), "misread": round(wrong / max(1, total - lost), 4),
              "lost": round(lost / max(1, total), 4), "pictured": round(pictured / max(1, total), 4), "words": words, "glued": glued, "split": split, "numbers": numbers, "wrong_numbers": bad_numbers,
              "torn": torn, "order": round(ordered, 3), "size_off": round(off_size / max(1, sized), 3), "underscores": out.underscores,
              "tables": tables(pages, word), "pictures": word.pictures}
    if pdf:
        result["regions"] = regions(pages, shown, ("stamp", "signature", "logo", "photo"))
        same = len(made) == len(pages) and all(abs(m.rect.width / 72 * 25.4 - p["w"]) < 4 and abs(m.rect.height / 72 * 25.4 - p["h"]) < 4 for m, p in zip(made, pages))
        result["pages"] = f"{len(made)}/{len(pages)}"
        result["page_size"] = same
    # Handwriting: right as text, or a picture at its place; otherwise it is lost or rubbish.
    hand = [r for page in pages for r in page["regions"] if r["kind"] == "handwriting"]
    as_text = as_picture = 0
    for r in hand:
        key = tight(r["text"])
        spots = exact(out.rest(), key)
        if spots:
            out.take(spots[0], spots[0] + len(key))
            as_text += 1
            continue
        if len(key) >= 5:
            a = fuzz.partial_ratio_alignment(key, out.rest(), score_cutoff=90)
            if a and USED not in out.rest()[a.dest_start:a.dest_end]:
                out.take(a.dest_start, a.dest_end)
                as_text += 1
                continue
        as_picture += bool(r.get("seen"))
    result["hand"] = [as_text, as_picture, len(hand)]
    result["mixed"] = interleaved(out, pages)
    left = "".join(c if c.isalnum() else " " if c == USED else "" for c in out.free)
    result["invented"] = round(sum(c.isalnum() for c in left) / max(1, total), 4)
    result["examples"] = {"lost": sorted(lost_rows, key=len, reverse=True)[:6], "invented": sorted(re.findall(r"\S{3,}", left), key=len, reverse=True)[:6]}
    if pdf and folder:
        clean = Path(folder) / "digital.pdf"
        if about["about"] in ("scan", "photo") and clean.exists():
            result["look"] = look(pymupdf.open(clean), made, about["pages"])
        else:
            result["look"] = look(pymupdf.open(Path(folder) / variant), made, range(len(pages)))
        if shot:
            source = pymupdf.open(Path(folder) / variant)
            picture(source, made, shot, f"{truth['name']} {variant}: above the source, below the Word file")
    return result


if __name__ == "__main__":
    truth_path = Path(sys.argv[1])
    print(json.dumps(compare(json.loads(truth_path.read_text()), sys.argv[2], sys.argv[3], *(sys.argv[4:6] + [None, None])[:2], truth_path.parent), ensure_ascii=False, indent=1))

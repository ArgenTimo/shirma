"""Judges what `shirma-cli hide` and `restore` did with a Word file of the set.

  python hiding.py hidden <truth.json> <source.docx> <hidden.docx>
  python hiding.py same <source.docx> <restored.docx>      text and formatting must be equal
"""
import json
import re
import sys
import zipfile
from difflib import SequenceMatcher
from pathlib import Path

from lxml import etree

import word_text
from compare import norm

W = word_text.W
WORD = re.compile(r"[^\W_]+")
# Words which say what an institution or an address is, not which one. They may stay.
GENERIC = set("""учреждение учреждения учреждении образования образование государственный медицинский университет здравоохранения центральная районная больница
городская поликлиника общество с ограниченной ответственностью ооо тов уз црб руб рувд г ул д кв каб пом ип буд м вул
коммунальное предприятие коммунального камунальнае прадпрыемства колледж колледжа каледж речного рачнога флота флоту отделение судовых машин судоремонтной мастерской мастерская при пристани пристань
клуб водных путешествий лодочная станция заказник участок ремонтный
установа адукацыі дзяржаўны медыцынскі універсітэт ўніверсітэт районний суд відділом державної реєстрації актів цивільного стану у місті
comune di al piazza della ltd lane rise via dott ssa the of серії і от мая марта листопада року marzo ore bg n no example com e mail pec а no""".split())
# Towns and offices which may be hidden or not.
EITHER = set("минск минска минске мінск мінску львів львова львові bergamo leeds york зарэчча заречье озёрск".split())


def words(text):
    return [(m.group().lower(), m.start(), m.end()) for m in WORD.finditer(norm(text))]


def spans(text, entities):
    """(start, end, type) of the confidential values in a paragraph."""
    out = []
    text = norm(text)
    for e in sorted(entities, key=lambda e: -len(e["value"])):
        pattern = r"\s+".join(re.escape(w) for w in norm(e["value"]).split())
        for m in re.finditer(pattern, text):
            if not any(a < m.end() and m.start() < b for a, b, _ in out) and not text[m.end():m.end() + 1].isalnum() and not text[max(0, m.start() - 1):m.start()].isalnum():
                out.append((m.start(), m.end(), e["type"]))
    return out


def hidden(truth, source, made):
    a, b = word_text.read(source), word_text.read(made)
    result = {"paragraphs": [len(a.pars), len(b.pars)], "secret": 0, "left": 0, "ordinary": 0, "harmed": 0, "by_type": {}, "left_examples": [], "harmed_examples": []}
    if len(a.pars) != len(b.pars):
        return {**result, "error": "the paragraphs do not match"}
    for p, q in zip(a.pars, b.pars):
        x, y = words(p.text), words(q.text)
        kept = [False] * len(x)
        for m in SequenceMatcher(None, [w for w, *_ in x], [w for w, *_ in y], autojunk=False).get_matching_blocks():
            for k in range(m.size):
                kept[m.a + k] = True
        marks = spans(p.text, truth["entities"])
        for (w, s, e), same in zip(x, kept):
            kind = next((t for i, j, t in marks if i <= s < j), None)
            if w in EITHER:
                continue
            if kind:
                if w in GENERIC or (len(w) < 2 and not w.isdigit()):
                    continue
                result["secret"] += 1
                c = result["by_type"].setdefault(kind, [0, 0])
                c[1] += 1
                if same:
                    result["left"] += 1
                    c[0] += 1
                    result["left_examples"].append(f"{kind}: {w}")
            else:
                result["ordinary"] += 1
                if not same:
                    result["harmed"] += 1
                    result["harmed_examples"].append(w)
    before, after = (norm(" ".join(" ".join(p.text.split()) for p in w.pars)) for w in (a, b))
    result["keep_broken"] = [k for k in truth["keep"] if (x := norm(" ".join(k.split()))) in before and x not in after]
    return result


def shape(path):
    """Formatting: per paragraph its properties and per letter the properties of its run; the other parts as they are."""
    pars, parts = [], {}
    with zipfile.ZipFile(path) as z:
        for n in z.namelist():
            data = z.read(n)
            if not n.endswith(".xml") or not n.startswith("word/"):
                if n.startswith("word/media"):
                    parts[n] = hash(data)
                continue
            root = etree.fromstring(data)
            for r in root.iter():
                for key in [k for k in r.attrib if "rsid" in k or "paraId" in k or "textId" in k]:
                    del r.attrib[key]
            if n in ("word/document.xml", "word/footnotes.xml") or "header" in n or "footer" in n:
                for p in root.iter(W + "p"):
                    props = p.find(W + "pPr")
                    letters = []
                    for r in p.iter(W + "r"):
                        if next(r.iterancestors(W + "p")) is not p:
                            continue
                        pr = r.find(W + "rPr")
                        look = etree.tostring(pr, method="c14n").decode() if pr is not None and len(pr) else ""
                        for t in r:
                            if t.tag == W + "t":
                                letters += [(c, look) for c in t.text or ""]
                            elif t.tag != W + "rPr":
                                letters.append((etree.QName(t).localname, look))
                    pars.append((etree.tostring(props, method="c14n").decode() if props is not None else "", letters))
                rest = [etree.tostring(x, method="c14n") for tag in ("tblPr", "tblGrid", "tcPr", "trPr", "sectPr") for x in root.iter(W + tag)]
                parts[n] = hash(tuple(rest))
            else:
                parts[n] = hash(etree.tostring(root, method="c14n"))
    return pars, parts


def same(source, made):
    (a, pa), (b, pb) = shape(source), shape(made)
    out = {"paragraphs": [len(a), len(b)], "text": 0, "paragraph_properties": 0, "letter_formats": 0, "examples": []}
    for x, y in zip(a, b):
        tx, ty = "".join(c for c, _ in x[1] if len(c) == 1), "".join(c for c, _ in y[1] if len(c) == 1)
        if tx != ty:
            out["text"] += 1
            m = SequenceMatcher(None, tx, ty, autojunk=False)
            out["examples"] += [[tx[i:j], ty[k:n]] for op, i, j, k, n in m.get_opcodes() if op != "equal"][:2]
        out["paragraph_properties"] += x[0] != y[0]
        if tx == ty:
            out["letter_formats"] += x[1] != y[1]
    out["parts_changed"] = sorted(n for n in pa if pa[n] != pb.get(n))
    return out


if __name__ == "__main__":
    kind, *rest = sys.argv[1:]
    r = hidden(json.loads(Path(rest[0]).read_text()), rest[1], rest[2]) if kind == "hidden" else same(*rest)
    print(json.dumps(r, ensure_ascii=False, indent=1))

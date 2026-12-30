"""Hides every Word file of the set, brings the data back from an unchanged and from a rewritten file, prints one table.

  python hide_all.py <shirma-cli> <corpus> <out> [document...]
Needs SHIRMA_SERVER, SHIRMA_MODEL, SHIRMA_DEVICE. GPU_LOCK: a file to lock around each run of the model.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time
import zipfile
from pathlib import Path

import hiding

LETTERS = dict(zip("абвгдежзийклмнопрстуфхцчшщъыьэюяёіїєґў", "a b v g d e zh z i i k l m n o p r s t u f kh ts ch sh shch - y - e yu ya e i yi ye g u".split()))


def run(command, env):
    started = time.time()
    r = subprocess.run(command, capture_output=True, text=True, env=env, timeout=7200)
    return r, time.time() - started


def rewrite(source, hidden, target):
    """A stand-in for a translation: ordinary words become other words, everything the program put in stays letter for letter."""
    a, b = (zipfile.ZipFile(p).read("word/document.xml").decode() for p in (source, hidden))
    known = {w.lower() for w in hiding.WORD.findall(re.sub(r"<[^>]+>", " ", a))}

    def word(m):
        w = m.group()
        if w.lower() not in known or w.isdigit() or not w.islower() or len(w) < 3:
            return w
        return "".join(LETTERS.get(c, c) for c in w).replace("-", "") if any(c in LETTERS for c in w) else w[::-1]
    done = re.sub(r"(<w:t(?: [^>]*)?>)([^<]*)(</w:t>)", lambda m: m[1] + hiding.WORD.sub(word, m[2]) + m[3], b)
    with zipfile.ZipFile(hidden) as z, zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as o:
        for n in z.namelist():
            o.writestr(n, done if n == "word/document.xml" else z.read(n))


def main():
    cli, corpus, out, only = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4:]
    out.mkdir(parents=True, exist_ok=True)
    names = [n for n in json.loads((corpus / "set.json").read_text()) if not only or n in only]
    lock = ["flock", os.environ["GPU_LOCK"]] if "GPU_LOCK" in os.environ else []
    print("| document | secret words left | ordinary words harmed | keep list broken | back: paragraphs with other text | formats changed | rewritten: brought back | s |\n|" + "---|" * 8)
    sums = [0, 0, 0, 0]
    for n in names:
        truth = json.loads((corpus / n / "truth.json").read_text())
        source, made, back, new, home = corpus / n / "source.docx", out / f"{n}-hidden.docx", out / f"{n}-back.docx", out / f"{n}-rewritten.docx", out / f"{n}-home"
        shutil.rmtree(home, ignore_errors=True)
        home.mkdir()
        env = {**os.environ, "SHIRMA_HOME": str(home)}
        r, spent = run([*lock, cli, "hide", str(source), str(made), "--reviewed"], env)
        (out / f"{n}-hide.log").write_text(r.stdout + r.stderr)
        if r.returncode:
            print(f"| {n} | {(r.stderr.strip().splitlines() or ['failed'])[-1][:90]} |||||| {spent:.0f} |", flush=True)
            continue
        h = hiding.hidden(truth, source, made)
        b, _ = run([cli, "restore", str(made), str(back)], env)
        s = hiding.same(source, back) if b.returncode == 0 else {"error": b.stderr[-200:], "text": "failed", "paragraph_properties": 0, "letter_formats": 0, "parts_changed": []}
        rewrite(source, made, new)
        t, _ = run([cli, "restore", str(new), str(out / f"{n}-rewritten-back.docx")], env)
        got = re.search(r"restored (\d+) of (\d+)", t.stdout)
        (out / f"{n}-hide.json").write_text(json.dumps({"hidden": h, "back": s, "rewritten": (t.stdout + t.stderr)[-500:]}, ensure_ascii=False, indent=1))
        for i, k in enumerate(("left", "secret", "harmed", "ordinary")):
            sums[i] += h[k]
        print(f"| {n} | {h['left']}/{h['secret']} | {h['harmed']}/{h['ordinary']} ({100 * h['harmed'] / max(1, h['ordinary']):.1f} %) | {len(h.get('keep_broken', []))}/{len(truth['keep'])} | "
              f"{s['text']} | {s['paragraph_properties'] + s['letter_formats']}{' + parts' if s['parts_changed'] else ''} | {'/'.join(got.groups()) if got else 'failed'} | {spent:.0f} |", flush=True)
    print(f"| **all** | {sums[0]}/{sums[1]} | {sums[2]}/{sums[3]} ({100 * sums[2] / max(1, sums[3]):.1f} %) |||||")


main()

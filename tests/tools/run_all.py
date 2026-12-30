"""See run_all.sh."""
import json
import os
import subprocess
import sys
import time
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor
from pathlib import Path

import compare

COLUMNS = ("file", "CER %", "misread %", "lost %", "of it in a picture %", "invented %", "glued", "split", "torn+mixed rows", "numbers wrong", "order", "tables", "size off %",
           "stamps", "signs", "logo/photo", "hand text+pic/all", "pages", "size ok", "look", "s")


def convert(cli, source, target):
    started = time.time()
    try:
        r = subprocess.run([cli, "pdf", str(source), str(target)], capture_output=True, text=True, timeout=600)
        problem = "" if r.returncode == 0 and target.exists() else (r.stderr.strip().splitlines() or ["failed"])[-1][:80]
    except subprocess.TimeoutExpired:
        problem = "longer than 10 minutes"
    return problem, time.time() - started


def render(files, out):
    """All Word files to PDF in one LibreOffice of our own."""
    office = Path(os.environ.get("LO_PROFILE", out / "lo")).resolve()
    env = {**os.environ, "LD_LIBRARY_PATH": "/usr/lib/libreoffice/program"}
    for i in range(0, len(files), 12):
        subprocess.run(["soffice", f"-env:UserInstallation=file://{office}", "--headless", "--convert-to", "pdf", "--outdir", str(out), *map(str, files[i:i + 12])],
                       env=env, capture_output=True, timeout=600)


def judge(job):
    corpus, name, variant, out, seconds = job
    truth = json.loads((corpus / name / "truth.json").read_text())
    stem = out / f"{name}-{variant.replace('.', '-')}"
    pdf = stem.with_suffix(".pdf")
    r = compare.compare(truth, variant, stem.with_suffix(".docx"), pdf if pdf.exists() else None, stem.with_suffix(".png") if pdf.exists() else None, corpus / name)
    r["seconds"] = round(seconds, 1)
    stem.with_suffix(".json").write_text(json.dumps(r, ensure_ascii=False, indent=1))
    return name, variant, r


def row(name, r):
    of = lambda *k: "/".join(str(sum(r.get("regions", {}).get(x, [0, 0])[i] for x in k)) for i in (0, 1))
    pc = lambda k: f"{100 * r[k]:.1f}"
    return [name, pc("cer"), pc("misread"), pc("lost"), pc("pictured"), pc("invented"), r["glued"], r["split"], f"{r['torn']}+{r['mixed']}", f"{r['wrong_numbers']}/{r['numbers']}", r["order"],
            "-" if r["tables"] is None else r["tables"], pc("size_off"), of("stamp"), of("signature"), of("logo", "photo"), f"{r['hand'][0]}+{r['hand'][1]}/{r['hand'][2]}",
            r.get("pages", "?"), "yes" if r.get("page_size") else "NO", r.get("look", "?"), r["seconds"]]


def mean(rows):
    n = len(rows)
    out = {k: sum(r[k] for r in rows) / n for k in ("cer", "misread", "lost", "pictured", "invented", "size_off", "order", "look")}
    out.update({k: sum(r[k] for r in rows) for k in ("glued", "split", "torn", "mixed", "wrong_numbers", "numbers", "seconds")})
    tables = [r["tables"] for r in rows if r["tables"] is not None]
    out["tables"] = round(sum(tables) / len(tables), 3) if tables else None
    out["order"], out["look"], out["seconds"] = round(out["order"], 3), round(out["look"], 3), round(out["seconds"], 1)
    out["regions"] = {}
    for r in rows:
        for k, (a, b) in r.get("regions", {}).items():
            c = out["regions"].setdefault(k, [0, 0])
            c[0], c[1] = c[0] + a, c[1] + b
    out["hand"] = [sum(r["hand"][i] for r in rows) for i in range(3)]
    right = sum(r.get("pages", "0/1").split("/")[0] == r.get("pages", "0/1").split("/")[1] for r in rows)
    out["pages"], out["page_size"] = f"{right}/{n} files", all(r.get("page_size") for r in rows)
    return out


def main():
    cli, corpus, out, only = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4:]
    out.mkdir(parents=True, exist_ok=True)
    listed = json.loads((corpus / "set.json").read_text())
    jobs = [(name, v) for v in ("digital.pdf", "scan200.pdf", "scan300.pdf", "garbage.pdf", "phone.pdf", "rough.pdf", "mixed.pdf", "office.pdf", "sideways.pdf", "page.jpg", "page.png") for name in listed
            if v in listed[name]]
    names, variants = [o for o in only if o in listed], [o for o in only if o not in listed]
    jobs = [(n, v) for n, v in jobs if (not names or n in names) and (not variants or any(v.startswith(x) for x in variants))]
    stems = {j: out / f"{j[0]}-{j[1].replace('.', '-')}" for j in jobs}
    for s in stems.values() if not os.environ.get("REJUDGE") else ():
        for end in (".docx", ".pdf", ".png", ".json"):
            s.with_suffix(end).unlink(missing_ok=True)
    # REJUDGE=1: the Word files are already there.
    if os.environ.get("REJUDGE"):
        states = {j: ("" if stems[j].with_suffix(".docx").exists() else "no file", 0) for j in jobs}
        report(states, jobs, corpus, out, stems)
        return
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "2"))) as pool:
        states = dict(zip(jobs, pool.map(lambda j: convert(cli, corpus / j[0] / j[1], stems[j].with_suffix(".docx")), jobs)))
    render([stems[j].with_suffix(".docx") for j in jobs if not states[j][0]], out)
    report(states, jobs, corpus, out, stems)


def report(states, jobs, corpus, out, stems):
    good = [j for j in jobs if not states[j][0]]
    with ProcessPoolExecutor(4) as pool:
        results = {(n, v): r for n, v, r in pool.map(judge, [(corpus, n, v, out, states[n, v][1]) for n, v in good])}
    print("| " + " | ".join(COLUMNS) + " |\n|" + "---|" * len(COLUMNS))
    line = lambda cells: print("| " + " | ".join(map(str, cells)) + " |")
    if os.environ.get("BRIEF"):
        line_all, line = line, lambda cells: line_all(cells) if str(cells[0]).startswith("**") else None
    for v in dict.fromkeys(v for _, v in jobs):
        part = [results[j] for j in jobs if j[1] == v and j in results]
        for j in jobs:
            if j[1] == v:
                line(row(f"{j[0]} {v}", results[j]) if j in results else [f"{j[0]} {v}", states[j][0]] + [""] * (len(COLUMNS) - 2))
        if part:
            line(row(f"**all {v}**", mean(part)))


if __name__ == "__main__":
    main()

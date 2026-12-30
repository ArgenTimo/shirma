"""Makes crates/shirma-core/src/english.txt and surnames.txt: ordinary English words without surnames.

  python english.py <SCOWL list> [<SCOWL list> ...] <Names_2010Census.csv>

The lists of SCOWL are in the packages wamerican and wbritish of Debian (licence: packaging/licenses/SCOWL.txt). The
surnames of 2010 come from www.census.gov, "Frequently Occurring Surnames from the 2010 Census", a work of the US
government: every surname with 100 people or more. No surname is in english.txt; surnames.txt holds the ordinary words
that are frequent surnames too, because the other lists know some of them.
"""
import csv
import re
import sys
from pathlib import Path

SOURCE = Path(__file__).parents[2] / "crates/shirma-core/src"
# Borne by so many people that a word alone in a cell is asked about, whatever the other lists say.
FREQUENT = 1000
WIDTH = 118


def read(name):
    return set((SOURCE / name).read_text(encoding="utf-8").lower().split())


def write(name, words):
    lines, line = [], ""
    for w in sorted(words):
        if len(line) + len(w) + 1 > WIDTH:
            lines.append(line)
            line = ""
        line = f"{line} {w}".strip()
    (SOURCE / name).write_text("\n".join([*lines, line]) + "\n", encoding="utf-8")


def main(lists, census):
    small, names = set(), set()
    for path in lists:
        for w in Path(path).read_text(encoding="utf-8").split():
            if not w.endswith("'s"):
                (names if w[0].isupper() else small).add(w.lower())
    with open(census, encoding="latin-1", newline="") as f:
        people = {r["name"].lower(): int(r["count"]) for r in csv.DictReader(f) if r["name"] != "ALL OTHER NAMES"}
    names |= {w for w in read("given.txt")}
    answers = read("answers.txt")
    other = set().union(*map(read, ("common.txt", "generic.txt", "heads.txt", "nouns.txt")))
    words = {w for w in small if re.fullmatch(r"[a-z]{3,}", w)} - names - people.keys() - answers - other
    write("english.txt", words)
    frequent = {w for w in (small | other) - answers if len(w) > 2 and people.get(w, 0) >= FREQUENT}
    write("surnames.txt", frequent)
    print(f"{len(words)} words, {len(frequent)} words that are frequent surnames")


main(sys.argv[1:-1], sys.argv[-1])

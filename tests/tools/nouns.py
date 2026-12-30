"""Makes crates/shirma-core/src/nouns.txt from Wikidata (CC0): Italian nouns and adjectives with their plurals, without
every form that is also the label of a family name, a first name or a settlement.

  python nouns.py <nouns.txt>        needs the network, about two minutes; only words of the dictionary are sent
"""
import re
import sys
import time
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ITALIAN, NOUN, ADJECTIVE = "Q652", "Q1084", "Q34698"
LISTS = Path(__file__).parents[2] / "crates/shirma-core/src"
# "torinese", "romano": they point at a town.
OF_A_PLACE = re.compile(r"(ese|ano|ino|ense|asco|igno|otto|eno|ita|ota|esco)$")
NAMES = "wd:Q101352 wd:Q202444 wd:Q12308941 wd:Q11879590 wd:Q3409032 wd:Q747074 wd:Q954172 wd:Q1134686 wd:Q515 wd:Q532 wd:Q486972"


def query(text):
    data = urllib.parse.urlencode({"query": text}).encode()
    head = {"User-Agent": "wordlist-builder/1.0", "Accept": "text/tab-separated-values"}
    for wait in (5, 10, 20, None):
        try:
            answer = urllib.request.urlopen(urllib.request.Request("https://query.wikidata.org/sparql", data=data, headers=head), timeout=90)
            return {line.split('"')[1] for line in answer.read().decode().splitlines()[1:] if '"' in line}
        except OSError:
            if wait is None:
                raise
            time.sleep(wait)


def lemmas(category):
    found = query(f"SELECT DISTINCT ?w WHERE {{ ?l dct:language wd:{ITALIAN}; wikibase:lexicalCategory wd:{category}; wikibase:lemma ?w }}")
    return {w for w in found if re.fullmatch(r"[a-zàèéìíòóùú]{4,}", w)}


def forms(w):
    if w.endswith(("co", "go")):
        return {w, w[:-1] + "hi", w[:-1] + "i"}
    if w.endswith("io"):
        return {w, w[:-1]}
    if w.endswith(("ca", "ga")):
        return {w, w[:-1] + "he"}
    if w.endswith(("cia", "gia")):
        return {w, w[:-2] + "e", w[:-1] + "e"}
    if w.endswith("a"):
        return {w, w[:-1] + "e"}
    return {w, w[:-1] + "i"} if w.endswith(("o", "e")) else {w}


def names(words):
    labels = " ".join(f'"{w[0].upper() + w[1:]}"@{lang}' for w in words for lang in ("it", "en"))
    found = query(f"SELECT DISTINCT ?l WHERE {{ VALUES ?l {{ {labels} }} ?i rdfs:label ?l . {{ VALUES ?t {{ {NAMES} }} ?i wdt:P31 ?t }} UNION {{ ?i wdt:P1082 ?people }} }}")
    return {w.lower() for w in found}


def main():
    words = set().union(*map(forms, lemmas(NOUN)))
    for w in lemmas(ADJECTIVE):
        if not OF_A_PLACE.search(w):
            words |= forms(w) | (forms(w[:-1] + "a") if w.endswith("o") else set())
    listed = set(" ".join((LISTS / f).read_text() for f in ("common.txt", "generic.txt", "heads.txt")).split())
    words = sorted(w for w in words if len(w) <= 16)
    parts = [words[i:i + 400] for i in range(0, len(words), 400)]
    with ThreadPoolExecutor(4) as pool:
        taken = set().union(*pool.map(names, parts))
    out = [w for w in words if w not in taken and w not in listed]
    Path(sys.argv[1]).write_text("\n".join(out) + "\n")
    print(len(out), "words")


main()

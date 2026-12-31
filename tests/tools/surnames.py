"""Makes crates/shirma-core/src/surnames_east.txt from Wikidata (CC0): labels of family names in Cyrillic, in Russian,
Ukrainian and Belarusian, in the first case and in small letters.

  python surnames.py <surnames_east.txt>        needs the network, about a minute; nothing is sent but the question
"""
import re
import sys
import time
import urllib.parse
import urllib.request
from http.client import HTTPException
from pathlib import Path

# The languages of the names. All names at once are too much for the server.
OWN = ["Q7737", "Q8798", "Q9091"]
# German, Yiddish, Polish, Lithuanian, Korean, Georgian, Armenian: people of the same countries.
NEAR = ["Q188", "Q8641", "Q809", "Q9083", "Q9176", "Q8108", "Q8785"]
# Surnames that are ordinary words and have no page of their own in Wikidata.
EXTRA = {"дуб", "полоз", "верба", "сковорода"}


def query(text):
    # With ORDER BY a question that takes too long is an error. Without it the server just stops in the middle.
    data = urllib.parse.urlencode({"query": text}).encode()
    head = {"User-Agent": "wordlist-builder/1.0", "Accept": "text/tab-separated-values"}
    for wait in (5, 10, 20, None):
        try:
            answer = urllib.request.urlopen(urllib.request.Request("https://query.wikidata.org/sparql", data=data, headers=head), timeout=90)
            return [line.split('"')[1] for line in answer.read().decode().splitlines()[1:] if '"' in line]
        except (OSError, HTTPException):
            if wait is None:
                raise
            time.sleep(wait)


def main():
    found = set(EXTRA)
    for lang, item in [(lang, item) for item in OWN for lang in ("ru", "uk", "be")] + [("ru", item) for item in NEAR]:
        labels = query(f'SELECT DISTINCT ?l WHERE {{ ?x wdt:P31 wd:Q101352; rdfs:label ?l; wdt:P407 wd:{item}. FILTER(LANG(?l)="{lang}") }} ORDER BY ?l')
        # "Ким (фамилия)"; double names and names of two letters are of no use here.
        words = {label.split(" (")[0].replace("’", "'") for label in labels}
        words = {w.lower() for w in words if re.fullmatch(r"[А-ЯЁІЇЄҐЎ][а-яёіїєґў']{2,}", w)}
        print(lang, len(words), flush=True)
        found |= words
    Path(sys.argv[1]).write_text("\n".join(sorted(found)) + "\n", encoding="utf-8")
    print(len(found))


main()

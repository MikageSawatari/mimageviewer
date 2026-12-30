"""Add the UniDic words that build.py drops to its migemo-dict.

build.py keeps only "kanji" or "kanji + hiragana" and cuts the trailing hiragana from
both sides (taberu -> key "ta", value "食"), and its kanji range has no "々".

usage: python -I extend_dict.py <migemo-dict> <lex.csv> <out> <okurigana|mixed>
  okurigana: also keep "kanji + hiragana" whole (taberu -> 食べる)
  mixed    : also keep every word that holds a kanji (佐々木, 鎌ヶ谷, 歩み寄る, 消しゴム)
"""

import csv
import re
import sys
from collections import defaultdict

KATA = {c: c - 0x60 for c in range(ord("ァ"), ord("ヶ") + 1)}
KEY = re.compile("[ぁ-ゖー]+")
OKURIGANA = re.compile("[一-鿐]+[ぁ-ん]+")
HAS_KANJI = re.compile("[一-鿿]")
TEXT = re.compile("[一-鿿々〆ぁ-ゖァ-ヺー]+")


def main(base: str, lex: str, out: str, mode: str) -> None:
    words = defaultdict(set)
    with open(base, encoding="utf-8") as f:
        for line in f:
            key, *values = line.rstrip("\n").split("\t")
            words[key].update(values)
    before = sum(map(len, words.values()))
    with open(lex, encoding="utf-8", newline="") as f:
        for row in csv.reader(f):
            word, key = row[0], row[24].translate(KATA)
            if not KEY.fullmatch(key):
                continue
            if mode == "okurigana":
                keep = OKURIGANA.fullmatch(word)
            else:
                keep = TEXT.fullmatch(word) and HAS_KANJI.search(word)
            if keep:
                words[key].add(word)
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        for key in sorted(words):
            f.write("\t".join([key, *sorted(words[key])]) + "\n")
    after = sum(map(len, words.values()))
    print(f"{mode}: keys={len(words)} pairs={before}->{after}")


if __name__ == "__main__":
    main(*sys.argv[1:5])

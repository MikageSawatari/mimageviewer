"""Write the entries of a compiled MeCab dictionary (sys.dic) back out as lex.csv.

The public UniDic "light" package has no lex*.csv, only the sys.dic compiled from it.
yet-another-migemo-dict/build.py reads column 0 (surface) and column 24 (kana), so
the connection ids and the cost are written as 0.

usage: python -I dump_mecab_dic.py <sys.dic> <lex.csv>
"""

import struct
import sys
from array import array

HEADER = struct.Struct("<10I32s")


def main(src: str, dst: str) -> None:
    with open(src, "rb") as f:
        data = f.read()
    (_magic, version, _type, lexsize, _l, _r, dsize, tsize, fsize, _dummy, charset) = (
        HEADER.unpack_from(data, 0)
    )
    charset = charset.split(b"\0", 1)[0].decode("ascii")
    assert version == 102, version
    assert tsize == lexsize * 16
    assert HEADER.size + dsize + tsize + fsize == len(data)
    da_at = HEADER.size
    token_at = da_at + dsize
    feature_at = token_at + tsize

    # Darts double array: (int32 base, uint32 check). A child of the node with base b
    # sits at b + byte + 1 and stores check == b; a value sits at b with a negative base.
    units = array("i")
    assert units.itemsize == 4
    units.frombytes(data[da_at:token_at])
    base = units[0::2]
    check = units[1::2]
    root = base[0]
    parent = {}
    values = []
    for p in range(len(base)):
        if base[p] < 0:
            if check[p] == p:
                values.append(p)
        elif p != 0 and check[p] != 0:
            assert base[p] not in parent, "two nodes share a base"
            parent[base[p]] = p

    written = 0
    with open(dst, "w", encoding="utf-8", newline="\n") as out:
        for v in values:
            key = bytearray()
            b = v
            while b != root:
                p = parent[b]
                key.append(p - check[p] - 1)
                b = check[p]
            key.reverse()
            surface = key.decode(charset)
            if any(c in surface for c in ',"\r\n'):
                surface = '"' + surface.replace('"', '""') + '"'
            packed = -base[v] - 1
            count, first = packed & 0xFF, packed >> 8
            for t in range(first, first + count):
                at = struct.unpack_from("<I", data, token_at + t * 16 + 8)[0]
                start = feature_at + at
                feature = data[start : data.index(b"\0", start)].decode(charset)
                out.write(f"{surface},0,0,0,{feature}\n")
                written += 1
    print(f"lexsize={lexsize} written={written} surfaces={len(values)}")
    assert written == lexsize


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])

"""Fetches exactly the files of instrument-downloads.csv into a new folder and checks them (backlog 1.1412).

Any difference in number, size or git hash stops it. Writes instrument-sha256.csv beside this script.
    python -I fetch_instruments.py <new empty folder>
"""
import csv
import hashlib
import sys
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HOST = "https://raw.githubusercontent.com/sgossner/VSCO-2-CE/"
here, target = Path(__file__).parent, Path(sys.argv[1])
rows = list(csv.DictReader(open(here / "instrument-downloads.csv", encoding="utf-8")))
assert (len(rows), sum(int(r["bytes"]) for r in rows)) == (99, 203554550), "not the approved list"
target.mkdir(parents=True)  # fails if it exists


def fetch(row):
    assert row["url"].startswith(HOST), row["url"]
    commit, path = row["url"][len(HOST):].split("/", 1)
    path = urllib.parse.unquote(path)
    file = (target / path).resolve()
    assert file.is_relative_to(target.resolve()), path
    limit = int(row["bytes"])
    with urllib.request.urlopen(row["url"], timeout=60) as reply:
        assert reply.url == row["url"], reply.url
        data = reply.read(limit + 1)
    assert len(data) == limit, f"{path}: {len(data)} bytes, expected {limit}"
    blob = hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()
    assert blob == row["git_blob_sha1"], f"{path}: git hash differs"
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_bytes(data)
    return path, commit, limit, hashlib.sha256(data).hexdigest()


with ThreadPoolExecutor(6) as pool:
    done = list(pool.map(fetch, rows))
with open(here / "instrument-sha256.csv", "w", encoding="utf-8", newline="\n") as out:
    out.write("path,commit,bytes,sha256\n")
    out.writelines(",".join(map(str, d)) + "\n" for d in done)
print(len(done), "files,", sum(d[2] for d in done), "bytes, all match")

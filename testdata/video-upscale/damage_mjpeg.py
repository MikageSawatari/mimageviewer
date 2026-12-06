"""Corrupt selected 1-based MJPEG packets in our synthetic AVI (no real footage)."""
import struct
import sys
from pathlib import Path

source, target = map(Path, sys.argv[1:3])
frames = {int(value) for value in sys.argv[3].split(",")}
data = bytearray(source.read_bytes())
packet = 0


def walk(start, end):
    global packet
    offset = start
    while offset + 8 <= end:
        tag = data[offset:offset + 4]
        size = struct.unpack_from("<I", data, offset + 4)[0]
        payload = offset + 8
        assert payload + size <= end
        if tag in (b"RIFF", b"LIST"):
            walk(payload + 4, payload + size)
        elif tag == b"00dc" and data[payload:payload + 2] == b"\xff\xd8":
            packet += 1
            if packet in frames:
                assert size >= 600
                data[payload:payload + 600] = bytes(600)
        offset = payload + size + (size & 1)


walk(0, len(data))
assert packet == 30 and frames <= set(range(1, packet + 1))
target.write_bytes(data)
print(f"{target.name}: {len(data)} bytes, damaged packets {sorted(frames)}")

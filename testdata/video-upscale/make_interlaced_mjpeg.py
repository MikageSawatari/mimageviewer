"""Build synthetic two-field MJPEG AVIs; FFmpeg CLI and Python 3 only."""
from pathlib import Path
import struct
import subprocess

root = Path(__file__).resolve().parent
frame_count = 6
command = [
    "ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i",
    "nullsrc=size=640x240:rate=30000/1001,geq=lum='32+N*15':cb=128:cr=128",
    "-frames:v", str(frame_count * 2), "-c:v", "mjpeg", "-q:v", "31",
    "-pix_fmt", "yuvj420p", "-threads:v", "1", "-f", "image2pipe", "pipe:1",
]
jpegs = subprocess.run(command, check=True, capture_output=True).stdout
fields = []
offset = 0
while offset < len(jpegs):
    assert jpegs[offset:offset + 2] == b"\xff\xd8"
    end = jpegs.index(b"\xff\xd9", offset) + 2
    fields.append(jpegs[offset:end])
    offset = end
assert len(fields) == frame_count * 2


def chunk(tag, payload):
    return tag + struct.pack("<I", len(payload)) + payload + bytes(len(payload) & 1)


def avi(packets):
    suggested_size = max(map(len, packets))
    avih = struct.pack("<14I", 33367, 0, 0, 0x10, frame_count, 0, 1,
                       suggested_size, 640, 480, 0, 0, 0, 0)
    strh = struct.pack("<4s4sIHH8I4h", b"vids", b"MJPG", 0, 0, 0,
                       0, 1001, 30000, 0, frame_count, suggested_size,
                       0xFFFFFFFF, 0, 0, 0, 640, 480)
    strf = struct.pack("<IiiHH4sIiiII", 40, 640, 480, 1, 24, b"MJPG",
                       640 * 480 * 3, 0, 0, 0, 0)
    hdrl = chunk(b"LIST", b"hdrl" + chunk(b"avih", avih)
                 + chunk(b"LIST", b"strl" + chunk(b"strh", strh) + chunk(b"strf", strf)))
    movi = bytearray(b"movi")
    index = bytearray()
    for packet in packets:
        index += struct.pack("<4sIII", b"00dc", 0x10, len(movi), len(packet))
        movi += chunk(b"00dc", packet)
    return chunk(b"RIFF", b"AVI " + hdrl + chunk(b"LIST", movi) + chunk(b"idx1", index))


packets = [fields[i] + fields[i + 1] for i in range(0, len(fields), 2)]
clean = avi(packets)
# Packet 3: leave its first field intact, but make the second SOF height invalid.
# Erasing the entire second JPEG header can silently drop it during resync;
# keeping the SOF marker makes the decoder actually report InvalidData.
second_field = bytearray(fields[5])
sof = second_field.index(b"\xff\xc0")
assert second_field[sof + 5:sof + 7] == b"\x00\xf0"
second_field[sof + 5:sof + 7] = b"\x00\x00"
packets[2] = fields[4] + second_field
damaged = avi(packets)
assert len(clean) == len(damaged) < 100_000
for name, data in [("mjpeg-interlaced-clean.avi", clean),
                   ("mjpeg-interlaced-damaged.avi", damaged)]:
    (root / name).write_bytes(data)
    print(f"{name}: {len(data)} bytes, {frame_count} two-field packets")

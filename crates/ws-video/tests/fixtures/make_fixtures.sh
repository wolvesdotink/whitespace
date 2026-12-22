#!/usr/bin/env bash
# Generates the test fixtures for ws-video from synthetic ffmpeg sources.
# Not run in CI; the fixtures are committed. Run it to regenerate them.
#
# ffmpeg version: n9.1-7-gb19b76de55-20261203 (see ffmpeg -version)
# All sources are lavfi synthetic: testsrc for video, sine for audio.
set -euo pipefail
cd "$(dirname "$0")"

FFMPEG_VERSION=$(ffmpeg -version 2>&1 | head -1)
echo "ffmpeg: $FFMPEG_VERSION"

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

# -- raw ffmpeg outputs ------------------------------------------------------

ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -level 3.1 -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest \
  -map_metadata -1 -fflags +bitexact \
  -movflags +faststart "$TMP/good.mp4"

ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -map_metadata -1 -fflags +bitexact \
  -movflags +faststart "$TMP/no_audio.mp4"

ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest \
  -map_metadata -1 -fflags +bitexact \
  -f mov "$TMP/quicktime.mov"

# with_udta keeps the default ffmpeg output (free and udta present)
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -level 3.1 -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest with_udta.mp4

ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -movflags +frag_keyframe+empty_moov fragmented.mp4

ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -c:v libx265 -pix_fmt yuv420p \
  -map_metadata -1 -fflags +bitexact hevc.mp4

ffmpeg -y -f lavfi -i testsrc=duration=1:size=2560x1440:rate=30 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p -preset ultrafast \
  -map_metadata -1 -fflags +bitexact \
  -movflags +faststart "$TMP/over_dimension.mp4"

ffmpeg -y -f lavfi -i testsrc=duration=1:size=240x320:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest \
  -map_metadata -1 -fflags +bitexact \
  -movflags +faststart "$TMP/rotated.mp4"

# -- post-processing: strip free/skip/wide, patch rotation, make co64 --------

python3 -I - "$TMP" <<'PYEOF'
import struct, sys, os

tmp = sys.argv[1]

def walk_boxes(data, start, end):
    pos = start
    while pos + 8 <= end:
        sz = struct.unpack(">I", data[pos:pos+4])[0]
        bt = bytes(data[pos+4:pos+8])
        if sz == 0: sz = end - pos
        elif sz == 1 and pos + 16 <= end:
            sz = struct.unpack(">Q", data[pos+8:pos+16])[0]
        if sz < 8: break
        yield pos, sz, bt
        pos += sz

def strip_free(data):
    """Remove free/skip/wide boxes from top level and inside moov."""
    result = bytearray()
    for pos, sz, bt in walk_boxes(data, 0, len(data)):
        if bt in (b"free", b"skip", b"wide"):
            continue
        if bt == b"moov":
            inner = bytearray()
            for ip, isz, ibt in walk_boxes(data, pos + 8, pos + sz):
                if ibt not in (b"free", b"skip", b"wide"):
                    inner.extend(data[ip:ip + isz])
            result.extend(struct.pack(">I", 8 + len(inner)) + b"moov" + inner)
        else:
            result.extend(data[pos:pos + sz])
    return bytes(result)

def find_mdat_off(data):
    for pos, _, bt in walk_boxes(data, 0, len(data)):
        if bt == b"mdat":
            return pos
    return None

def find_box(data, tag, start=0, end=None):
    if end is None: end = len(data)
    for pos, sz, bt in walk_boxes(data, start, end):
        if bt == tag:
            return pos, sz
        if bt in (b"moov", b"trak", b"mdia", b"minf", b"stbl"):
            r = find_box(data, tag, pos + 8, pos + sz)
            if r is not None:
                return r
    return None

def fix_chunk_offsets(data, start, end, delta):
    for pos, sz, bt in walk_boxes(data, start, end):
        if bt == b"stco":
            body = pos + 8
            cnt = struct.unpack(">I", data[body+4:body+8])[0]
            for i in range(cnt):
                off = body + 8 + i * 4
                val = struct.unpack(">I", data[off:off+4])[0]
                data[off:off+4] = struct.pack(">I", val + delta)
        elif bt == b"co64":
            body = pos + 8
            cnt = struct.unpack(">I", data[body+4:body+8])[0]
            for i in range(cnt):
                off = body + 8 + i * 8
                val = struct.unpack(">Q", data[off:off+8])[0]
                data[off:off+8] = struct.pack(">Q", val + delta)
        elif bt in (b"moov", b"trak", b"mdia", b"minf", b"stbl"):
            fix_chunk_offsets(data, pos + 8, pos + sz, delta)

def clean_file(src, dst):
    d = open(src, "rb").read()
    old_mdat = find_mdat_off(d)
    cleaned = bytearray(strip_free(d))
    new_mdat = find_mdat_off(bytes(cleaned))
    delta = new_mdat - old_mdat
    if delta != 0:
        fix_chunk_offsets(cleaned, 0, len(cleaned), delta)
    open(dst, "wb").write(bytes(cleaned))
    return delta

# Strip free/skip/wide from clean fixtures
for name in ["good.mp4", "no_audio.mp4", "over_dimension.mp4"]:
    delta = clean_file(tmp + "/" + name, name)
    print(f"  {name}: delta={delta}")

# quicktime.mov has wide before mdat
delta = clean_file(tmp + "/quicktime.mov", "quicktime.mov")
print(f"  quicktime.mov: delta={delta}")

# rotated.mp4: strip, then patch tkhd matrix to 90 CW
delta = clean_file(tmp + "/rotated.mp4", "rotated.mp4")
d = bytearray(open("rotated.mp4", "rb").read())
idx = d.find(b"tkhd")
version = d[idx + 4]
moff = idx + 4 + 4 + (36 if version == 0 else 48)
ONE = 0x00010000
NEG = (-ONE) & 0xFFFFFFFF
H = 320
mat = struct.pack(">9I", 0, ONE, 0, NEG, 0, 0, H * 65536, 0, 0x40000000)
d[moff:moff+36] = mat
open("rotated.mp4", "wb").write(bytes(d))
print(f"  rotated.mp4: delta={delta}, matrix patched to 90 CW")

# co64.mp4: take no_audio.mp4 and convert stco to co64
d = bytearray(open("no_audio.mp4", "rb").read())
r = find_box(d, b"stco")
stco_pos, stco_sz = r
body_start = stco_pos + 8
vf = bytes(d[body_start:body_start+4])
count = struct.unpack(">I", d[body_start+4:body_start+8])[0]
offsets = []
for i in range(count):
    o = struct.unpack(">I", d[body_start+8+i*4:body_start+12+i*4])[0]
    offsets.append(o)
co64_body = vf + struct.pack(">I", count)
for o in offsets:
    co64_body += struct.pack(">Q", o)
co64_box = struct.pack(">I", 8 + len(co64_body)) + b"co64" + co64_body
co64_delta = len(co64_box) - stco_sz
nd = bytearray(d[:stco_pos]) + bytearray(co64_box) + bytearray(d[stco_pos+stco_sz:])
for tag in (b"stbl", b"minf", b"mdia", b"trak", b"moov"):
    r = find_box(nd, tag)
    if r is not None:
        pos, sz = r
        if pos < stco_pos < pos + sz + co64_delta:
            nd[pos:pos+4] = struct.pack(">I", sz + co64_delta)
r = find_box(nd, b"co64")
if r is not None:
    pos, _ = r
    body = pos + 8
    cnt = struct.unpack(">I", nd[body+4:body+8])[0]
    for i in range(cnt):
        off = body + 8 + i * 8
        val = struct.unpack(">Q", nd[off:off+8])[0]
        nd[off:off+8] = struct.pack(">Q", val + co64_delta)
open("co64.mp4", "wb").write(bytes(nd))
print(f"  co64.mp4: stco->co64, delta={co64_delta}")

# he_aac.mp4: patch AudioSpecificConfig AOT from 2 to 5 (HE-AAC)
d = bytearray(open("with_udta.mp4", "rb").read())
idx = d.find(b"esds")
pos = idx + 8
while pos < len(d) - 2:
    if d[pos] == 5:
        lp = pos + 1
        while d[lp] & 0x80:
            lp += 1
        lp += 1
        d[lp] = (5 << 3) | (d[lp] & 0x07)
        break
    pos += 1
open("he_aac.mp4", "wb").write(bytes(d))
print("  he_aac.mp4: AOT patched to 5")
PYEOF

echo ""
echo "Verifying valid fixtures decode:"
for f in good.mp4 no_audio.mp4 quicktime.mov rotated.mp4 co64.mp4 over_dimension.mp4; do
  printf "  %s: " "$f"
  if ffmpeg -v error -i "$f" -f null - 2>&1; then
    echo "ok"
  else
    echo "FAILED"
  fi
done

echo ""
echo "Fixtures:"
ls -la *.mp4 *.mov 2>/dev/null
echo ""
du -sh .

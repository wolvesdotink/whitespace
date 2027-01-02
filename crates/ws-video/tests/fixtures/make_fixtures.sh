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

# with_udta keeps the default ffmpeg output (udta and other boxes present)
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -level 3.1 -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest with_udta.mp4

# sound.m4a holds what a person or a tool may write beside the sound: names, a
# comment, a place, a cover, and the encoder's name in the first frame.
ffmpeg -y -f lavfi -i color=size=16x16:duration=0.04 -frames:v 1 "$TMP/cover.png"
ffmpeg -y -f lavfi -i sine=duration=1:frequency=440:sample_rate=48000 \
  -i "$TMP/cover.png" -map 0 -map 1 \
  -c:a aac -b:a 64k -ac 2 -c:v copy -disposition:v attached_pic \
  -metadata title="a marked title" -metadata comment="a marked comment" \
  -metadata artist="a marked name" -metadata location="+52.5+013.4/" \
  sound.m4a

# loud_quiet.m4a: a second each at nine tenths of the full height, silent, at
# one tenth and at a half. No encoder's name, so each frame begins with its sound.
ffmpeg -y -f lavfi \
  -i "aevalsrc='sin(880*PI*t)*(0.9*lt(t,1)+0.1*between(t,2,3)+0.5*gte(t,3))':d=4:s=48000" \
  -c:a aac -b:a 32k -ac 1 -map_metadata -1 -fflags +bitexact -flags:a +bitexact loud_quiet.m4a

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

# colours_beside.mp4 states its colours, those of older video, in the sample
# entry alone. The pictures leave them open.
ffmpeg -y -f lavfi -i smptebars=duration=1:size=320x240:rate=30 \
  -vf "scale=out_color_matrix=smpte170m:out_range=tv,format=yuv420p,setparams=color_primaries=smpte170m:color_trc=smpte170m:colorspace=smpte170m:range=tv" \
  -c:v libx264 \
  -bsf:v h264_metadata=colour_primaries=2:transfer_characteristics=2:matrix_coefficients=2 \
  -map_metadata -1 -fflags +bitexact \
  -movflags +faststart+write_colr colours_beside.mp4

# A video for a story, 9:16.
ffmpeg -y -f lavfi -i testsrc=duration=1:size=180x320:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -level 3.1 -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest portrait.mp4
# Its first picture, as its poster.
ffmpeg -y -i portrait.mp4 -frames:v 1 -q:v 12 -map_metadata -1 -bitexact portrait.jpg

# rendition.mp4 stands for what the service that converts videos returns for a
# video of ten seconds with a segment that starts after six: Main profile,
# B-frames, and no key picture but at 0 and 6 seconds.
ffmpeg -y -f lavfi -i testsrc=duration=10:size=320x240:rate=3 \
  -vf scale=160:120 -c:v libx264 -profile:v main -pix_fmt yuv420p \
  -force_key_frames 6 -sc_threshold 0 -g 999 \
  -map_metadata -1 -fflags +bitexact rendition.mp4

# -- post-processing: strip non-allowlist boxes, patch rotation, make co64 ---

python3 -I - "$TMP" <<'PYEOF'
import struct, sys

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

# Allowlist per container level, matching ws-video's schemas.
ALLOWLIST = {
    b"_top":  {b"ftyp", b"moov", b"mdat"},
    b"moov":  {b"mvhd", b"trak"},
    b"trak":  {b"tkhd", b"mdia", b"edts"},
    b"mdia":  {b"mdhd", b"hdlr", b"minf"},
    b"minf":  {b"vmhd", b"smhd", b"dinf", b"stbl"},
    b"dinf":  {b"dref"},
    b"edts":  {b"elst"},
    b"stbl":  {b"stsd", b"stts", b"ctts", b"stss", b"stsc", b"stsz",
               b"stco", b"co64"},
    b"avc1":  {b"avcC", b"colr", b"pasp"},
    b"mp4a":  {b"esds", b"wave"},
    b"wave":  {b"esds"},
}
CONTAINERS = {b"moov", b"trak", b"mdia", b"minf", b"dinf", b"edts", b"stbl",
              b"wave"}

# Sample entries have fixed-size headers before their child boxes.
SAMPLE_ENTRY_HEADER = {b"avc1": 78, b"mp4a": 28}

def strip_non_allowlist(data, start, end, parent_type):
    """Recursively remove boxes not in the allowlist."""
    allowed = ALLOWLIST.get(parent_type, set())
    result = bytearray()
    for pos, sz, bt in walk_boxes(data, start, end):
        if bt not in allowed:
            continue
        if bt in CONTAINERS:
            inner = strip_non_allowlist(data, pos + 8, pos + sz, bt)
            result.extend(struct.pack(">I", 8 + len(inner)) + bt + inner)
        elif bt == b"stsd":
            # stsd: version(4) + count(4) + entries; walk each entry
            result.extend(strip_stsd(data, pos, sz))
        else:
            result.extend(data[pos:pos + sz])
    return bytes(result)

def strip_stsd(data, pos, sz):
    """Strip non-allowlist children from sample entries inside stsd."""
    body_start = pos + 8
    # version(1) + flags(3) + count(4) = 8 bytes of full box header
    hdr = data[body_start:body_start + 8]
    entry_start = body_start + 8
    entry_end = pos + sz
    result = bytearray()
    while entry_start + 8 <= entry_end:
        esz = struct.unpack(">I", data[entry_start:entry_start+4])[0]
        etype = bytes(data[entry_start+4:entry_start+8])
        if esz < 8: break
        if etype in SAMPLE_ENTRY_HEADER:
            fixed = SAMPLE_ENTRY_HEADER[etype]
            # For mp4a version 1, the header is 44 bytes
            if etype == b"mp4a" and entry_start + 8 + 10 <= entry_start + esz:
                ver = struct.unpack(">H", data[entry_start+8+8:entry_start+8+10])[0]
                if ver >= 1:
                    fixed = 44
            # Keep the fixed header and strip children
            fixed_data = data[entry_start+8:entry_start+8+fixed]
            children_start = entry_start + 8 + fixed
            children_end = entry_start + esz
            inner = strip_non_allowlist(data, children_start, children_end, etype)
            new_sz = 8 + fixed + len(inner)
            result.extend(struct.pack(">I", new_sz) + etype + fixed_data + inner)
        else:
            result.extend(data[entry_start:entry_start+esz])
        entry_start += esz
    new_stsd_sz = 8 + len(hdr) + len(result)
    return struct.pack(">I", new_stsd_sz) + b"stsd" + hdr + bytes(result)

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
        if bt in CONTAINERS:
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
        elif bt in CONTAINERS:
            fix_chunk_offsets(data, pos + 8, pos + sz, delta)

def clean_file(src, dst):
    d = open(src, "rb").read()
    old_mdat = find_mdat_off(d)
    cleaned = bytearray(strip_non_allowlist(d, 0, len(d), b"_top"))
    new_mdat = find_mdat_off(bytes(cleaned))
    delta = new_mdat - old_mdat
    if delta != 0:
        fix_chunk_offsets(cleaned, 0, len(cleaned), delta)
    open(dst, "wb").write(bytes(cleaned))
    return delta

# Strip non-allowlist boxes from clean fixtures.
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
for f in good.mp4 no_audio.mp4 quicktime.mov rotated.mp4 co64.mp4 over_dimension.mp4 sound.m4a loud_quiet.m4a portrait.mp4 rendition.mp4; do
  printf "  %s: " "$f"
  if ffmpeg -v error -i "$f" -f null - 2>&1; then
    echo "ok"
  else
    echo "FAILED"
  fi
done

echo ""
echo "Fixtures:"
ls -la *.mp4 *.mov *.m4a 2>/dev/null
echo ""
du -sh .

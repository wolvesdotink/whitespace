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

# 1. Plain H.264 High + AAC-LC, then strip free/udta for a clean file
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -level 3.1 -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest good_raw.mp4

# 2. No audio
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p no_audio_raw.mp4

# 3. QuickTime .mov
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest -f mov quicktime_raw.mov

# 4. With udta (default ffmpeg output, kept as-is)
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -level 3.1 -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest with_udta.mp4

# 5. Fragmented MP4
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -movflags +frag_keyframe fragmented.mp4

# 6. HEVC (to be refused)
ffmpeg -y -f lavfi -i testsrc=duration=1:size=320x240:rate=30 \
  -c:v libx265 -pix_fmt yuv420p hevc.mp4

# 7. Over dimension limit
ffmpeg -y -f lavfi -i testsrc=duration=1:size=2560x1440:rate=30 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p -preset ultrafast \
  over_dimension.mp4

# 8. Rotated 90 CW: generate a portrait video, then patch the tkhd matrix
ffmpeg -y -f lavfi -i testsrc=duration=1:size=240x320:rate=30 \
  -f lavfi -i sine=duration=1:frequency=440:sample_rate=44100 \
  -c:v libx264 -profile:v high -pix_fmt yuv420p \
  -c:a aac -b:a 64k -shortest rotated_raw.mp4

# Strip free/udta from clean fixtures, patch rotation and co64, patch HE-AAC
python3 - <<'PYEOF'
import struct

def strip_boxes(data, remove_types):
    result = bytearray()
    pos = 0
    while pos < len(data):
        if pos + 8 > len(data): break
        size = struct.unpack('>I', data[pos:pos+4])[0]
        btype = data[pos+4:pos+8]
        if size == 0: size = len(data) - pos
        elif size == 1: size = struct.unpack('>Q', data[pos+8:pos+16])[0]
        if btype in remove_types:
            pos += size; continue
        if btype == b'moov':
            ip = pos + 8; me = pos + size; ch = bytearray()
            while ip < me:
                if ip + 8 > me: break
                csz = struct.unpack('>I', data[ip:ip+4])[0]
                ct = data[ip+4:ip+8]
                if csz == 0: csz = me - ip
                if ct not in remove_types: ch.extend(data[ip:ip+csz])
                ip += csz
            result.extend(struct.pack('>I', 8+len(ch)) + b'moov' + ch)
        else:
            result.extend(data[pos:pos+size])
        pos += size
    return bytes(result)

RM = {b'free', b'skip', b'wide', b'udta'}
for src, dst in [('good_raw.mp4','good.mp4'),('no_audio_raw.mp4','no_audio.mp4'),
                  ('quicktime_raw.mov','quicktime.mov')]:
    d = open(src,'rb').read()
    open(dst,'wb').write(strip_boxes(d, RM))

# Rotated: strip, then patch tkhd matrix to 90 CW
d = bytearray(strip_boxes(open('rotated_raw.mp4','rb').read(), RM))
idx = d.find(b'tkhd')
if idx > 0:
    version = d[idx+4]
    moff = idx + 4 + (40 if version == 0 else 52)
    ONE = 0x00010000; NEG = 0xFFFF0000; H = 320
    mat = struct.pack('>9I', 0, ONE, 0, NEG, 0, 0, H*65536, 0, 0x40000000)
    d[moff:moff+36] = mat
open('rotated.mp4','wb').write(bytes(d))

# co64: copy no_audio.mp4, convert stco to co64
d = bytearray(open('no_audio.mp4','rb').read())
idx = d.find(b'stco')
bs = idx - 4; old_sz = struct.unpack('>I', d[bs:idx])[0]
body = idx + 4; count = struct.unpack('>I', d[body+4:body+8])[0]
offs = [struct.unpack('>I', d[body+8+i*4:body+12+i*4])[0] for i in range(count)]
co64 = bytes([d[body],0,0,0]) + struct.pack('>I', count)
for o in offs: co64 += struct.pack('>Q', o)
co64_box = struct.pack('>I', 8+len(co64)) + b'co64' + co64
delta = len(co64_box) - old_sz
nd = d[:bs] + bytearray(co64_box) + d[bs+old_sz:]
for tag in [b'moov', b'trak', b'mdia', b'minf', b'stbl']:
    i = nd.find(tag)
    while i > 0:
        ts = i - 4; sz = struct.unpack('>I', nd[ts:i])[0]
        if ts < bs + delta and ts + sz + delta >= bs + len(co64_box):
            nd[ts:i] = struct.pack('>I', sz + delta)
        i = nd.find(tag, i + 4)
open('co64.mp4','wb').write(bytes(nd))

# HE-AAC: copy with_udta.mp4, patch AudioSpecificConfig AOT from 2 to 5
d = bytearray(open('with_udta.mp4','rb').read())
idx = d.find(b'esds')
pos = idx + 8
while pos < len(d) - 2:
    if d[pos] == 5:
        lp = pos + 1
        while d[lp] & 0x80: lp += 1
        lp += 1
        d[lp] = (5 << 3) | (d[lp] & 0x07)
        break
    pos += 1
open('he_aac.mp4','wb').write(bytes(d))

import os
for f in ['good_raw.mp4','no_audio_raw.mp4','quicktime_raw.mov','rotated_raw.mp4']:
    os.remove(f)

print('Done')
PYEOF

echo "Fixtures:"
ls -la *.mp4 *.mov
du -sh .

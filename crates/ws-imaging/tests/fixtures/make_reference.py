"""Writes reference.txt: small images of each kind the hub accepts, with
the pixels a second decoder gives for them, for src/reference.rs.

Run from this directory with Python 3 and Pillow:

    python3 -I make_reference.py > reference.txt

It ran once with Python 3.14 and Pillow 12.1.1, which decodes JPEG with
libjpeg-turbo 2.1.5, PNG with zlib 1.3.1 and its own filters, and WebP
with libwebp 1.5.0. Browsers use libjpeg-turbo and libwebp too.

Pillow writes some of the images. Kinds Pillow cannot write, such as JPEGs
with unusual sampling, scan scripts or colour transforms, and PNGs of every
bit depth and interlacing, come from the small encoders below. Each line of
the output is:

    <type> <name> <check> <width> <height> <input hex>

where <check> is one of:

- `near:<tolerance>:<edge>:<hex>`: the RGB pixels Pillow decodes. Each
  channel of the crate's pixels may differ by at most the tolerance, and
  in the last row and the last column by at most the edge tolerance: there
  zune-jpeg blends the padding of a subsampled block into the edge pixel
  when the image ends at an even edge inside the block, where libjpeg
  repeats the edge sample. The edge tolerance is the tolerance where that
  cannot happen, 48 levels for padding as encoders write it (42 was the
  most measured), and 255 for hostile padding (188 measured).
- `same:<fnv1a>`: the FNV-1a hash of the RGBA pixels Pillow decodes; the
  crate's pixels, as RGBA, must hash the same.
- `spec:<fnv1a>`: the same, for pixels computed here from the PNG
  specification, where Pillow's own result is wrong (see the comment on
  each).
- `refused:<code>`: the walk must refuse the image, because the crate's
  decoder shows it otherwise than the reference does.

Animations are compared by their first frame, which is what the hub uses.
"""

import io
import math
import struct
import zlib

from PIL import Image

# A small JPEG encoder: any sampling factors, sequential or progressive
# scan scripts with spectral selection and successive approximation,
# restart intervals, chosen component identifiers, an Adobe segment, 16-bit
# quantisation tables, fill bytes before markers, and chosen values in the
# padding of each component's blocks, past its last real sample, where an
# encoder usually repeats the edge. Huffman tables are optimal for each
# scan. Accuracy is that of a float DCT.

ZIGZAG = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5,
    12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
]
LUMA = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55,
    14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62,
    18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92,
    49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
]
CHROMA = [17, 18, 24, 47] + [99] * 4 + [18, 21, 26, 66] + [99] * 4
CHROMA += [24, 26, 56] + [99] * 5 + [47, 66] + [99] * 6 + [99] * 32


def scaled(table, quality):
    scale = 5000 // quality if quality < 50 else 200 - quality * 2
    return [min(255, max(1, (v * scale + 50) // 100)) for v in table]


QUANT = {0: scaled(LUMA, 85), 1: scaled(CHROMA, 85)}
BASIS = [
    [(math.sqrt(0.5) if u == 0 else 1) * math.cos((2 * x + 1) * u * math.pi / 16) / 2 for x in range(8)]
    for u in range(8)
]


def dct(block):
    rows = [[sum(BASIS[u][x] * block[y][x] for x in range(8)) for u in range(8)] for y in range(8)]
    return [[sum(BASIS[v][y] * rows[y][u] for y in range(8)) for u in range(8)] for v in range(8)]


def bits_of(value):
    return abs(value).bit_length()


def extra(value, size):
    return value if value >= 0 else value + (1 << size) - 1


def code_lengths(freq):
    """Code lengths limited to 16 bits (JPEG annex K.2)."""
    freq = dict(freq)
    freq[256] = 1
    size = {s: 0 for s in freq}
    other = {s: None for s in freq}
    weight = dict(freq)
    while True:
        live = sorted((s for s in weight if weight[s] > 0), key=lambda s: (weight[s], -s))
        if len(live) < 2:
            break
        a, b = live[0], live[1]
        weight[a] += weight[b]
        weight[b] = 0
        for start in (a, b):
            s = start
            size[s] += 1
            while other[s] is not None:
                s = other[s]
                size[s] += 1
        s = a
        while other[s] is not None:
            s = other[s]
        other[s] = b
    counts = [0] * 33
    for s in freq:
        if size[s]:
            counts[size[s]] += 1
    i = 32
    while i > 16:
        while counts[i] > 0:
            j = i - 2
            while counts[j] == 0:
                j -= 1
            counts[i] -= 2
            counts[i - 1] += 1
            counts[j + 1] += 2
            counts[j] -= 1
        i -= 1
    while counts[i] == 0:
        i -= 1
    counts[i] -= 1
    symbols = sorted((s for s in freq if s != 256 and size[s]), key=lambda s: (size[s], s))
    return counts[1:17], symbols


def codes_of(lengths, symbols):
    codes, code, k = {}, 0, 0
    for length in range(1, 17):
        for _ in range(lengths[length - 1]):
            codes[symbols[k]] = (code, length)
            code += 1
            k += 1
        code <<= 1
    return codes


class Bits:
    def __init__(self):
        self.out = bytearray()
        self.acc = 0
        self.n = 0

    def put(self, value, n):
        for i in range(n - 1, -1, -1):
            self.acc = (self.acc << 1) | ((value >> i) & 1)
            self.n += 1
            if self.n == 8:
                self.out.append(self.acc)
                if self.acc == 0xFF:
                    self.out.append(0)
                self.acc = self.n = 0

    def flush(self):
        if self.n:
            self.put((1 << (8 - self.n)) - 1, 8 - self.n)
        out, self.out = bytes(self.out), bytearray()
        return out


def segment(marker, body):
    return bytes([0xFF, marker]) + struct.pack(">H", len(body) + 2) + bytes(body)


def encode_jpeg(width, height, planes, scans, progressive=False, restart=0, adobe=None, jfif=True, sof=None,
                pad=None, q16=False, app=b"", fill=0):
    """planes: (id, h, v, table, f(x, y) -> sample). scans: (components,
    Ss, Se, Ah, Al). pad: a value per plane for the samples past its edge,
    or None to repeat the edge. fill: 0xFF bytes before each restart marker
    and the end marker."""
    h_max = max(p[1] for p in planes)
    v_max = max(p[2] for p in planes)
    mcus_x = -(-width // (8 * h_max))
    mcus_y = -(-height // (8 * v_max))
    comps = []
    for k, (ident, h, v, table, f) in enumerate(planes):
        cw, ch = -(-width * h // h_max), -(-height * v // v_max)

        def sample(x, y, h=h, v=v, f=f, cw=cw, ch=ch, k=k):
            if pad is not None and (x >= cw or y >= ch):
                return pad[k]
            x, y = min(x, cw - 1), min(y, ch - 1)
            x0, y0 = x * h_max // h, y * v_max // v
            x1, y1 = max(x0 + 1, (x + 1) * h_max // h), max(y0 + 1, (y + 1) * v_max // v)
            values = [f(i, j) for j in range(y0, min(y1, height)) for i in range(x0, min(x1, width))]
            return sum(values) / len(values)

        q = QUANT[table]
        blocks = {}
        for by in range(mcus_y * v):
            for bx in range(mcus_x * h):
                d = dct([[sample(bx * 8 + i, by * 8 + j) - 128 for i in range(8)] for j in range(8)])
                blocks[(bx, by)] = [int(round(d[ZIGZAG[k] // 8][ZIGZAG[k] % 8] / q[ZIGZAG[k]])) for k in range(64)]
        comps.append(dict(id=ident, h=h, v=v, table=table, blocks=blocks, bw=-(-cw // 8), bh=-(-ch // 8)))
    out = bytearray(b"\xFF\xD8")
    if jfif:
        out += segment(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0")
    if adobe is not None:
        out += segment(0xEE, b"Adobe" + bytes([0, 100, 0, 0, 0, 0, adobe]))
    out += app
    for table in sorted({c["table"] for c in comps}):
        if q16:
            values = b"".join(struct.pack(">H", QUANT[table][ZIGZAG[k]]) for k in range(64))
            out += segment(0xDB, bytes([0x10 | table]) + values)
        else:
            out += segment(0xDB, bytes([table]) + bytes(QUANT[table][ZIGZAG[k]] for k in range(64)))
    marker = sof or (0xC2 if progressive else 0xC0)
    frame = bytes([8]) + struct.pack(">HH", height, width) + bytes([len(comps)])
    for c in comps:
        frame += bytes([c["id"], (c["h"] << 4) | c["v"], c["table"]])
    out += segment(marker, frame)
    if restart:
        out += segment(0xDD, struct.pack(">H", restart))
    for indices, ss, se, ah, al in scans:
        units = []
        if len(indices) == 1:
            c = indices[0]
            units = [[(c, bx, by)] for by in range(comps[c]["bh"]) for bx in range(comps[c]["bw"])]
        else:
            for my in range(mcus_y):
                for mx in range(mcus_x):
                    units.append([
                        (c, mx * comps[c]["h"] + x, my * comps[c]["v"] + y)
                        for c in indices for y in range(comps[c]["v"]) for x in range(comps[c]["h"])
                    ])
        dc_freq, ac_freq = {}, {}
        scan_data(comps, units, ss, se, ah, al, restart, progressive, None, dc_freq, ac_freq)
        dht = bytearray()
        dc_codes = ac_codes = None
        if dc_freq:
            lengths, symbols = code_lengths(dc_freq)
            dc_codes = codes_of(lengths, symbols)
            dht += bytes([0x00]) + bytes(lengths) + bytes(symbols)
        if ac_freq:
            lengths, symbols = code_lengths(ac_freq)
            ac_codes = codes_of(lengths, symbols)
            dht += bytes([0x10]) + bytes(lengths) + bytes(symbols)
        out += segment(0xC4, dht)
        sos = bytes([len(indices)]) + b"".join(bytes([comps[c]["id"], 0]) for c in indices)
        out += segment(0xDA, sos + bytes([ss, se, (ah << 4) | al]))
        out += scan_data(comps, units, ss, se, ah, al, restart, progressive, (dc_codes, ac_codes), None, None, fill)
    return bytes(out + b"\xFF" * fill + b"\xFF\xD9")


def scan_data(comps, units, ss, se, ah, al, restart, progressive, codes, dc_freq, ac_freq, fill=0):
    """Counts the symbols of a scan when `codes` is None, else writes it,
    as libjpeg's jchuff.c and jcphuff.c do."""
    bits = Bits()
    out = bytearray()
    state = {"eobrun": 0, "pending": []}

    def dc(symbol):
        if codes is None:
            dc_freq[symbol] = dc_freq.get(symbol, 0) + 1
        else:
            bits.put(*codes[0][symbol])

    def ac(symbol):
        if codes is None:
            ac_freq[symbol] = ac_freq.get(symbol, 0) + 1
        else:
            bits.put(*codes[1][symbol])

    def raw(value, n):
        if codes is not None and n:
            bits.put(value, n)

    def flush_eob():
        run = state["eobrun"]
        if run:
            n = run.bit_length() - 1
            ac(n << 4)
            raw(run & ((1 << n) - 1), n)
            for b in state["pending"]:
                raw(b, 1)
            state["eobrun"], state["pending"] = 0, []

    prediction = {}
    for u, unit in enumerate(units):
        if restart and u and u % restart == 0:
            flush_eob()
            if codes is not None:
                out.extend(bits.flush())
                out.extend([0xFF] * fill + [0xFF, 0xD0 + (u // restart - 1) % 8])
            prediction.clear()
        for c, bx, by in unit:
            q = comps[c]["blocks"][(bx, by)]
            if not progressive or ss == 0:
                if progressive and ah:
                    raw((q[0] >> al) & 1, 1)
                else:
                    value = q[0] >> al
                    diff = value - prediction.get(c, 0)
                    prediction[c] = value
                    dc(bits_of(diff))
                    raw(extra(diff, bits_of(diff)), bits_of(diff))
                if progressive:
                    continue
                run = 0
                for k in range(1, 64):
                    if q[k] == 0:
                        run += 1
                        continue
                    while run > 15:
                        ac(0xF0)
                        run -= 16
                    ac((run << 4) | bits_of(q[k]))
                    raw(extra(q[k], bits_of(q[k])), bits_of(q[k]))
                    run = 0
                if run:
                    ac(0x00)
            elif ah == 0:
                run = 0
                for k in range(ss, se + 1):
                    value = (abs(q[k]) >> al) * (1 if q[k] >= 0 else -1)
                    if value == 0:
                        run += 1
                        continue
                    flush_eob()
                    while run > 15:
                        ac(0xF0)
                        run -= 16
                    ac((run << 4) | bits_of(value))
                    raw(extra(value, bits_of(value)), bits_of(value))
                    run = 0
                if run:
                    state["eobrun"] += 1
                    if state["eobrun"] == 0x7FFF:
                        flush_eob()
            else:
                absolute = [abs(q[k]) >> al for k in range(64)]
                last_new = max([k for k in range(ss, se + 1) if absolute[k] == 1], default=0)
                run, corrections = 0, []
                for k in range(ss, se + 1):
                    value = absolute[k]
                    if value == 0:
                        run += 1
                        continue
                    while run > 15 and k <= last_new:
                        flush_eob()
                        ac(0xF0)
                        run -= 16
                        for b in corrections:
                            raw(b, 1)
                        corrections = []
                    if value > 1:
                        corrections.append(value & 1)
                        continue
                    flush_eob()
                    ac((run << 4) + 1)
                    raw(1 if q[k] >= 0 else 0, 1)
                    for b in corrections:
                        raw(b, 1)
                    corrections, run = [], 0
                if run or corrections:
                    state["eobrun"] += 1
                    state["pending"] += corrections
                    if state["eobrun"] == 0x7FFF or len(state["pending"]) > 937:
                        flush_eob()
    flush_eob()
    if codes is not None:
        out.extend(bits.flush())
    return bytes(out)


# The test picture: red grows to the right, green downwards, and blue
# stripes alternate between blocks of 5 by 3 pixels.
def picture(width, height):
    def rgb(x, y):
        return (x * 255 // max(1, width - 1), y * 255 // max(1, height - 1), 230 if (x // 5 + y // 3) % 2 else 30)

    return rgb


def ycc(width, height):
    rgb = picture(width, height)
    return (
        lambda x, y: 0.299 * rgb(x, y)[0] + 0.587 * rgb(x, y)[1] + 0.114 * rgb(x, y)[2],
        lambda x, y: 128 - 0.168736 * rgb(x, y)[0] - 0.331264 * rgb(x, y)[1] + 0.5 * rgb(x, y)[2],
        lambda x, y: 128 + 0.5 * rgb(x, y)[0] - 0.418688 * rgb(x, y)[1] - 0.081312 * rgb(x, y)[2],
    )


def colour_jpeg(width, height, sampling, scans=None, ids=(1, 2, 3), **options):
    y, cb, cr = ycc(width, height)
    planes = [(ids[0], *sampling[0], 0, y), (ids[1], *sampling[1], 1, cb), (ids[2], *sampling[2], 1, cr)]
    return encode_jpeg(width, height, planes, scans or [([0, 1, 2], 0, 63, 0, 0)], **options)


def grey_jpeg(width, height, scans=None, **options):
    y = ycc(width, height)[0]
    return encode_jpeg(width, height, [(1, 1, 1, 0, y)], scans or [([0], 0, 63, 0, 0)], **options)


# libjpeg's jpeg_simple_progression, and a script in the style of mozjpeg:
# DC per component, then bands, one refined. The walk refuses both.
SIMPLE3 = [([0, 1, 2], 0, 0, 0, 1), ([0], 1, 5, 0, 2), ([2], 1, 63, 0, 1), ([1], 1, 63, 0, 1),
           ([0], 6, 63, 0, 2), ([0], 1, 63, 2, 1), ([0, 1, 2], 0, 0, 1, 0), ([2], 1, 63, 1, 0),
           ([1], 1, 63, 1, 0), ([0], 1, 63, 1, 0)]
SIMPLE1 = [([0], 0, 0, 0, 1), ([0], 1, 5, 0, 2), ([0], 6, 63, 0, 2), ([0], 1, 63, 2, 1),
           ([0], 0, 0, 1, 0), ([0], 1, 63, 1, 0)]
MOZ3 = [([0], 0, 0, 0, 0), ([1], 0, 0, 0, 0), ([2], 0, 0, 0, 0), ([0], 1, 2, 0, 1), ([0], 3, 63, 0, 1),
        ([0], 1, 63, 1, 0), ([1], 1, 63, 0, 0), ([2], 1, 63, 0, 0)]


# A small PNG encoder for every colour type, bit depth and interlacing.

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


ADAM7 = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]
CHANNELS = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}


def pack(samples, depth):
    if depth == 8:
        return bytes(samples)
    if depth == 16:
        return b"".join(struct.pack(">H", s) for s in samples)
    out, acc, n = bytearray(), 0, 0
    for s in samples:
        acc, n = (acc << depth) | s, n + depth
        if n == 8:
            out.append(acc)
            acc = n = 0
    if n:
        out.append(acc << (8 - n))
    return bytes(out)


def encode_png(width, height, colour_type, depth, pixel, interlaced=False, before_data=b"", palette=None):
    raw = bytearray()
    for x0, y0, dx, dy in ADAM7 if interlaced else [(0, 0, 1, 1)]:
        xs, ys = range(x0, width, dx), range(y0, height, dy)
        if not xs or not ys:
            continue
        previous = None
        for y in ys:
            row = pack([s for x in xs for s in pixel(x, y)], depth)
            # Filter 2 (up) on every other row, to exercise unfiltering.
            if y % 2 and previous is not None:
                raw += b"\x02" + bytes((a - b) & 255 for a, b in zip(row, previous))
            else:
                raw += b"\x00" + row
            previous = row
    header = struct.pack(">IIBBBBB", width, height, depth, colour_type, 0, 0, int(interlaced))
    out = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
    if palette:
        out += chunk(b"PLTE", palette)
    return out + before_data + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def fnv1a(data):
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


def decoded(data, mode):
    image = Image.open(io.BytesIO(data))
    image.load()
    return image.size, image.convert(mode).tobytes()


def line(kind, name, data, check, size):
    print(f"{kind} {name} {check} {size[0]} {size[1]} {data.hex()}")


def jpeg(name, data, edge=4):
    size, pixels = decoded(data, "RGB")
    line("jpeg", name, data, f"near:4:{edge}:{pixels.hex()}", size)


def same(kind, name, data):
    size, pixels = decoded(data, "RGBA")
    line(kind, name, data, f"same:{fnv1a(pixels)}", size)


def refused(kind, name, data, code, size):
    line(kind, name, data, f"refused:{code}", size)


def pillow(image, **options):
    out = io.BytesIO()
    image.save(out, **options)
    return out.getvalue()


SAMPLINGS = [("444", [(1, 1)] * 3), ("422", [(2, 1), (1, 1), (1, 1)]), ("420", [(2, 2), (1, 1), (1, 1)]),
             ("440", [(1, 2), (1, 1), (1, 1)]), ("411", [(4, 1), (1, 1), (1, 1)]), ("410", [(4, 2), (1, 1), (1, 1)]),
             ("y22-cb12-cr21", [(2, 2), (1, 2), (2, 1)]), ("y13-cb11-cr13", [(1, 3), (1, 1), (1, 3)]),
             ("y41-cb21-cr11", [(4, 1), (2, 1), (1, 1)]), ("y22-cb22-cr11", [(2, 2), (2, 2), (1, 1)])]
# Padding far from the picture's chroma, the most the edge can show.
HOSTILE = [255, 255, 0]


def subsampled(sampling):
    """Whether a component is upsampled smoothly: at half luma's rate across
    or down, where zune-jpeg can blend a block's padding into the edge."""
    h_max, v_max = sampling[0]
    return any(h_max // h == 2 or v_max // v == 2 for h, v in sampling[1:])


def edge_of(sampling, width, height, hostile=False):
    if not subsampled(sampling) or (width % 2 and height % 2):
        return 4
    return 255 if hostile else 48


def pillow_picture(width, height):
    image = Image.new("RGB", (width, height))
    image.putdata([picture(width, height)(x, y) for y in range(height) for x in range(width)])
    return image


def exif_orientation(value):
    tiff = b"II*\0" + struct.pack("<IH", 8, 1) + struct.pack("<HHII", 0x112, 3, 1, value) + struct.pack("<I", 0)
    return segment(0xE1, b"Exif\0\0" + tiff)


def main():
    w, h = 17, 9
    jpeg("grey", grey_jpeg(w, h))
    for name, sampling in SAMPLINGS:
        jpeg(name, colour_jpeg(w, h, sampling))
    s420 = [(2, 2), (1, 1), (1, 1)]
    s422 = [(2, 1), (1, 1), (1, 1)]
    jpeg("420-7x5", colour_jpeg(7, 5, s420))
    jpeg("420-extended", colour_jpeg(w, h, s420, sof=0xC1))
    jpeg("420-extended-16-bit-tables", colour_jpeg(w, h, s420, sof=0xC1, q16=True))
    jpeg("420-ids-0-1-2", colour_jpeg(w, h, s420, ids=(0, 1, 2)))
    jpeg("420-ids-9-200-7", colour_jpeg(w, h, s420, ids=(9, 200, 7)))
    jpeg("420-adobe-transform-1", colour_jpeg(w, h, s420, adobe=1))
    jpeg("420-restart-1", colour_jpeg(w, h, s420, restart=1))
    jpeg("422-restart-2", colour_jpeg(w, h, s422, restart=2))
    # 37 pixels across are 3 MCUs of 16: an interval of one MCU row, and
    # one longer than the scan, which needs no marker.
    jpeg("420-restart-row", colour_jpeg(37, 29, s420, restart=3))
    jpeg("420-restart-longer-than-scan", colour_jpeg(37, 29, s420, restart=100))
    jpeg("420-restart-fill-bytes", colour_jpeg(37, 29, s420, restart=2, fill=3))
    # The stored pixels with each EXIF orientation, at odd and even sizes;
    # the crate turns them as the orientation test pins.
    for orientation in range(1, 9):
        jpeg(f"420-orientation-{orientation}-17x11", colour_jpeg(17, 11, s420, app=exif_orientation(orientation)))
        jpeg(f"420-orientation-{orientation}-18x12", colour_jpeg(18, 12, s420, app=exif_orientation(orientation)),
             edge_of(s420, 18, 12))
    # Even sizes, whole MCUs and not, where the last row and column of
    # subsampled chroma can differ, with padding as encoders write it and
    # with hostile padding.
    for name, sampling in SAMPLINGS:
        for width, height in [(8, 8), (26, 14)]:
            jpeg(f"{name}-{width}x{height}", colour_jpeg(width, height, sampling), edge_of(sampling, width, height))
            jpeg(f"{name}-{width}x{height}-hostile-padding", colour_jpeg(width, height, sampling, pad=HOSTILE),
                 edge_of(sampling, width, height, True))
        jpeg(f"{name}-24x24", colour_jpeg(24, 24, sampling), edge_of(sampling, 24, 24))
    jpeg("440-100x100", colour_jpeg(100, 100, [(1, 2), (1, 1), (1, 1)]), 48)
    # The narrowest images libjpeg smooths: chroma at half luma's rate
    # across, 3 samples wide.
    for name, sampling in SAMPLINGS[1:3]:
        jpeg(f"{name}-5x7", colour_jpeg(5, 7, sampling))
        jpeg(f"{name}-5x8-hostile-padding", colour_jpeg(5, 8, sampling, pad=HOSTILE), edge_of(sampling, 5, 8, True))
    jpeg("440-1x8", colour_jpeg(1, 8, [(1, 2), (1, 1), (1, 1)]), 48)
    jpeg("pillow-rgb", pillow(pillow_picture(w, h), format="JPEG", quality=90, keep_rgb=True))
    jpeg("pillow-grey", pillow(pillow_picture(w, h).convert("L"), format="JPEG", quality=90))
    # Pillow at each quality and subsampling, odd and even.
    for width, height in [(17, 9), (18, 10)]:
        image = pillow_picture(width, height)
        for quality in [1, 50, 95, 100]:
            for sub in [0, 1, 2]:
                sampling = {0: [(1, 1)] * 3, 1: s422, 2: s420}[sub]
                jpeg(f"pillow-q{quality}-subsampling-{sub}-{width}x{height}",
                     pillow(image, format="JPEG", quality=quality, subsampling=sub),
                     edge_of(sampling, width, height))
        jpeg(f"pillow-q95-optimize-{width}x{height}", pillow(image, format="JPEG", quality=95, optimize=True),
             edge_of(s420, width, height))
    # Pillow's default output at sizes from the review.
    jpeg("pillow-200x150", pillow(pillow_picture(200, 150), format="JPEG"), 48)
    jpeg("pillow-100x100", pillow(pillow_picture(100, 100), format="JPEG"), 48)
    jpeg("pillow-subsampling-1-100x100", pillow(pillow_picture(100, 100), format="JPEG", subsampling=1), 48)
    # What zune-jpeg 0.5.15 shows otherwise than libjpeg.
    refused("jpeg", "one-scan-per-component", colour_jpeg(32, 32, s420, [([0], 0, 63, 0, 0), ([1], 0, 63, 0, 0), ([2], 0, 63, 0, 0)]), "malformed", (32, 32))
    refused("jpeg", "chroma-wider-than-luma", colour_jpeg(w, h, [(1, 1), (2, 1), (2, 1)]), "malformed", (w, h))
    # Chroma at half luma's rate across, 2 samples wide or less: libjpeg
    # repeats each sample, zune-jpeg smooths.
    for name, sampling in SAMPLINGS[1:3]:
        refused("jpeg", f"{name}-4x7", colour_jpeg(4, 7, sampling), "malformed", (4, 7))
        refused("jpeg", f"{name}-1x1", colour_jpeg(1, 1, sampling), "malformed", (1, 1))
    for width, height in [(3, 3), (4, 7)]:
        refused("jpeg", f"pillow-{width}x{height}", pillow(pillow_picture(width, height), format="JPEG"), "malformed", (width, height))
    refused("jpeg", "pillow-subsampling-1-4x64", pillow(pillow_picture(4, 64), format="JPEG", subsampling=1), "malformed", (4, 64))
    # Progressive JPEGs: zune-jpeg and libjpeg show damaged scans
    # differently, so the walk refuses every progressive file, complete or
    # not.
    image = pillow_picture(w, h)
    refused("jpeg", "grey-progressive", grey_jpeg(w, h, SIMPLE1, progressive=True), "malformed", (w, h))
    refused("jpeg", "420-progressive", colour_jpeg(w, h, s420, SIMPLE3, progressive=True), "malformed", (w, h))
    refused("jpeg", "420-progressive-mozjpeg-style", colour_jpeg(w, h, s420, MOZ3, progressive=True), "malformed", (w, h))
    refused("jpeg", "pillow-444-progressive", pillow(image, format="JPEG", quality=90, subsampling=0, progressive=True), "malformed", (w, h))
    refused("jpeg", "progressive-dc-only", colour_jpeg(w, h, s420, [([0, 1, 2], 0, 0, 0, 0)], progressive=True), "malformed", (w, h))
    rgb = picture(w, h)
    planes = [(i + 1, 1, 1, 0, lambda x, y, i=i: rgb(x, y)[i]) for i in range(3)]
    planes.append((4, 1, 1, 0, lambda x, y: 255 - y * 20))
    refused("jpeg", "cmyk-adobe-transform-1", encode_jpeg(w, h, planes, [([0, 1, 2, 3], 0, 63, 0, 0)], adobe=1, jfif=False), "malformed", (w, h))
    rgb_planes = [(i + 1, 1, 1, 0, lambda x, y, i=i: rgb(x, y)[i]) for i in range(3)]
    refused("jpeg", "rgb-adobe-transform-0-with-jfif", encode_jpeg(w, h, rgb_planes, [([0, 1, 2], 0, 63, 0, 0)], adobe=0), "malformed", (w, h))

    w, h = 13, 11
    for interlaced in [False, True]:
        i = "-interlaced" if interlaced else ""
        for depth in [1, 2, 4, 8, 16]:
            top = (1 << depth) - 1
            # Levels spread over the whole range, with 3 among them, the
            # transparent level of the tRNS chunk.
            grey = lambda x, y, top=top: (3 % (top + 1) if (x, y) == (0, 1) else (x * 7 + y * 3) * top // 114 % (top + 1),)
            plain = encode_png(w, h, 0, depth, grey, interlaced)
            trns = encode_png(w, h, 0, depth, grey, interlaced, chunk(b"tRNS", struct.pack(">H", 3 % (top + 1))))
            if depth in (2, 4, 16):
                # Pillow compares the tRNS value of a 2- or 4-bit image with
                # the samples scaled to 8 bits, so it shows nothing
                # transparent, and turns 16-bit grey into 8 bits by cutting
                # at 255. The PNG specification compares the stored samples
                # and scales them; libpng's png_set_strip_16 keeps the high
                # byte, as the png crate does.
                cases = [(f"grey-{depth}-trns{i}", 3 % (top + 1))]
                if depth == 16:
                    cases.append((f"grey-{depth}{i}", None))
                else:
                    same("png", f"grey-{depth}{i}", plain)
                for name, transparent in cases:
                    pixels = bytearray()
                    for y in range(h):
                        for x in range(w):
                            v = grey(x, y)[0]
                            level = v >> 8 if depth == 16 else v * 255 // top
                            pixels += bytes([level] * 3 + [0 if v == transparent else 255])
                    line("png", name, trns if transparent is not None else plain, f"spec:{fnv1a(pixels)}", (w, h))
            else:
                same("png", f"grey-{depth}{i}", plain)
                same("png", f"grey-{depth}-trns{i}", trns)
            if depth >= 8:
                rgb = lambda x, y, top=top: (x * top // (w - 1), y * top // (h - 1), (x + y) * top // 20 % (top + 1))
                same("png", f"rgb-{depth}{i}", encode_png(w, h, 2, depth, rgb, interlaced))
                trns = encode_png(w, h, 2, depth, rgb, interlaced, chunk(b"tRNS", struct.pack(">HHH", *rgb(3, 4))))
                if depth == 16:
                    # Pillow compares the 16-bit tRNS colour with the samples
                    # cut to 8 bits; the specification compares the stored
                    # samples, and the png crate keeps the high byte.
                    pixels = bytearray()
                    for y in range(h):
                        for x in range(w):
                            c = rgb(x, y)
                            pixels += bytes([v >> 8 for v in c] + [0 if c == rgb(3, 4) else 255])
                    line("png", f"rgb-16-trns{i}", trns, f"spec:{fnv1a(pixels)}", (w, h))
                else:
                    same("png", f"rgb-{depth}-trns{i}", trns)
                ga = lambda x, y, top=top: (x * top // (w - 1), y * top // (h - 1))
                same("png", f"grey-alpha-{depth}{i}", encode_png(w, h, 4, depth, ga, interlaced))
                rgba = lambda x, y, top=top: (x * top // (w - 1), y * top // (h - 1), x * y * top // 120 % (top + 1), (x + 2 * y) * top // 36 % (top + 1))
                same("png", f"rgba-{depth}{i}", encode_png(w, h, 6, depth, rgba, interlaced))
            if depth <= 8:
                n = 1 << depth
                palette = bytes(v for k in range(n) for v in (k * 37 % 256, k * 91 % 256, (255 - k * 13) % 256))
                index = lambda x, y, n=n: ((x + 2 * y) % n,)
                same("png", f"palette-{depth}{i}", encode_png(w, h, 3, depth, index, interlaced, palette=palette))
                alpha = chunk(b"tRNS", bytes(k * 50 % 256 for k in range(min(n, 3))))
                same("png", f"palette-{depth}-trns{i}", encode_png(w, h, 3, depth, index, interlaced, alpha, palette))
    rgb8 = lambda x, y: (x * 255 // (w - 1), y * 255 // (h - 1), 77)
    # The crate does no colour management: it reads these as sRGB, as
    # Pillow does. A gamma of 1.0, which a browser applies, is refused.
    same("png", "rgb-8-gama-1-2.2", encode_png(w, h, 2, 8, rgb8, before_data=chunk(b"gAMA", struct.pack(">I", 45455))))
    same("png", "rgb-8-srgb", encode_png(w, h, 2, 8, rgb8, before_data=chunk(b"sRGB", b"\0")))
    refused("png", "rgb-8-gama-1.0", encode_png(w, h, 2, 8, rgb8, before_data=chunk(b"gAMA", struct.pack(">I", 100000))), "malformed", (w, h))

    w, h = 17, 9
    rgba = Image.new("RGBA", (w, h))
    rgba.putdata([picture(w, h)(x, y) + (x * 255 // (w - 1),) for y in range(h) for x in range(w)])
    opaque = rgba.convert("RGB")
    same("webp", "lossy", pillow(opaque, format="WEBP", quality=75))
    same("webp", "lossy-7x5", pillow(opaque.crop((0, 0, 7, 5)), format="WEBP", quality=75))
    same("webp", "lossy-alpha", pillow(rgba, format="WEBP", quality=75))
    same("webp", "lossless", pillow(opaque, format="WEBP", lossless=True))
    same("webp", "lossless-alpha", pillow(rgba, format="WEBP", lossless=True, exact=True))
    for n in [2, 3, 16]:
        colours = [(k * 53 % 256, k * 97 % 256, k * 31 % 256) for k in range(n)]
        image = Image.new("RGB", (w, h))
        image.putdata([colours[(x + 3 * y) % n] for y in range(h) for x in range(w)])
        same("webp", f"lossless-palette-{n}", pillow(image, format="WEBP", lossless=True))
    frame = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    frame.paste(opaque.crop((0, 0, 5, 4)), (6, 2))
    for lossless in [False, True]:
        kind = "lossless" if lossless else "lossy"
        same("webp", f"animation-{kind}", pillow(rgba, format="WEBP", save_all=True, append_images=[frame], duration=[100, 100], lossless=lossless, quality=80))
    # A raw alpha plane with each filter, written by hand into the lossy
    # file with alpha.
    data = pillow(rgba, format="WEBP", quality=75)
    alpha = Image.open(io.BytesIO(data)).convert("RGBA").getchannel("A").tobytes()
    for method in [0, 1, 2, 3]:
        same("webp", f"lossy-raw-alpha-filter-{method}", with_raw_alpha(data, alpha, w, h, method))


def with_raw_alpha(webp, alpha, width, height, method):
    chunks, at = [], 12
    while at + 8 <= len(webp):
        kind, size = webp[at:at + 4], struct.unpack("<I", webp[at + 4:at + 8])[0]
        chunks.append((kind, webp[at + 8:at + 8 + size]))
        at += 8 + size + (size & 1)
    rows = [alpha[y * width:(y + 1) * width] for y in range(height)]
    plane = bytearray([method << 2])
    for y in range(height):
        for x in range(width):
            if method == 0 or (x == 0 and y == 0):
                predicted = 0
            elif y == 0:
                predicted = rows[0][x - 1]
            elif x == 0:
                predicted = rows[y - 1][0]
            elif method == 1:
                predicted = rows[y][x - 1]
            elif method == 2:
                predicted = rows[y - 1][x]
            elif method == 3:
                predicted = max(0, min(255, rows[y][x - 1] + rows[y - 1][x] - rows[y - 1][x - 1]))
            plane.append((rows[y][x] - predicted) & 255)
    body = b"WEBP"
    for kind, data in chunks:
        data = bytes(plane) if kind == b"ALPH" else data
        body += kind + struct.pack("<I", len(data)) + data + (b"\0" if len(data) & 1 else b"")
    return b"RIFF" + struct.pack("<I", len(body)) + body


if __name__ == "__main__":
    main()

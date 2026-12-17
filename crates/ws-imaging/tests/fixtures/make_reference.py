"""Writes reference.txt: small images of each kind the hub accepts, with
the pixels a second decoder gives for them, for src/reference.rs.

Run from this directory with Python 3 and Pillow:

    python3 -I make_reference.py > reference.txt

It ran once with Python 3.14 and Pillow 12.1.1, which decodes JPEG with
libjpeg-turbo 2.1.5, PNG with zlib 1.3.1 and its own filters, and WebP
with libwebp 1.5.0. Browsers use libjpeg-turbo and libwebp too.

Pillow writes some of the images. Kinds Pillow cannot write, such as JPEGs
with unusual sampling, chosen coefficients and tables, scan scripts or
colour transforms, and PNGs of every bit depth and interlacing, come from
the small encoders below. Pillow decodes JPEG with libjpeg-turbo's defaults:
the accurate integer inverse DCT, fancy upsampling, no scaling and no draft
mode. Each line of the output is:

    <type> <name> <check> <width> <height> <input hex>

where <check> is one of:

- `same:<fnv1a>`: the FNV-1a hash of the RGBA pixels Pillow decodes; the
  crate's pixels, as RGBA, must hash the same, so every pixel must be
  equal.
- `spec:<fnv1a>`: the same, for pixels computed here from the PNG
  specification, where Pillow's own result is wrong (see the comment on
  each).
- `refused:<code>`: the walk must refuse the image: a kind the crate does
  not decode, or a block outside the bounds where every decoder agrees.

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
                pad=None, q16=False, app=b"", fill=0, quant=None, coefficients=None):
    """planes: (id, h, v, table, f(x, y) -> sample). scans: (components,
    Ss, Se, Ah, Al). pad: a value per plane for the samples past its edge,
    or None to repeat the edge. fill: 0xFF bytes before each restart marker
    and the end marker. quant: the quantisation tables by number, in
    natural order, as QUANT holds them.
    coefficients: f(plane, bx, by, block) -> the block's 64 quantised
    coefficients in zigzag order, given those the encoder computed."""
    quant = quant or QUANT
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

        q = quant[table]
        blocks = {}
        for by in range(mcus_y * v):
            for bx in range(mcus_x * h):
                d = dct([[sample(bx * 8 + i, by * 8 + j) - 128 for i in range(8)] for j in range(8)])
                blocks[(bx, by)] = [int(round(d[ZIGZAG[k] // 8][ZIGZAG[k] % 8] / max(1, q[ZIGZAG[k]]))) for k in range(64)]
                if coefficients is not None:
                    blocks[(bx, by)] = coefficients(k, bx, by, blocks[(bx, by)])
        comps.append(dict(id=ident, h=h, v=v, table=table, blocks=blocks, bw=-(-cw // 8), bh=-(-ch // 8)))
    out = bytearray(b"\xFF\xD8")
    if jfif:
        out += segment(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0")
    if adobe is not None:
        out += segment(0xEE, b"Adobe" + bytes([0, 100, 0, 0, 0, 0, adobe]))
    out += app
    for table in sorted({c["table"] for c in comps}):
        if q16 or max(quant[table]) > 255:
            values = b"".join(struct.pack(">H", quant[table][ZIGZAG[k]]) for k in range(64))
            out += segment(0xDB, bytes([0x10 | table]) + values)
        else:
            out += segment(0xDB, bytes([table]) + bytes(quant[table][ZIGZAG[k]] for k in range(64)))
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


def natural_to_zigzag(block):
    return [block[ZIGZAG[k]] for k in range(64)]


def grey_blocks(blocks, table, width=8, height=8, restart=0):
    """A grey JPEG whose blocks, row by row and repeated as needed, hold
    these coefficients, and whose quantisation table is this one, both in
    natural order."""
    across = -(-width // 8)

    def coefficients(_plane, bx, by, _computed):
        return natural_to_zigzag(blocks[(by * across + bx) % len(blocks)])

    return encode_jpeg(width, height, [(1, 1, 1, 0, lambda x, y: 128)], [([0], 0, 63, 0, 0)],
                       quant={0: table}, coefficients=coefficients, restart=restart)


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


def jpeg(name, data):
    same("jpeg", name, data)


def same(kind, name, data):
    size, pixels = decoded(data, "RGBA")
    line(kind, name, data, f"same:{fnv1a(pixels)}", size)


def refused(kind, name, data, code, size):
    line(kind, name, data, f"refused:{code}", size)


def pillow_decides(name, data, size=(8, 8)):
    """`same` if Pillow decodes the JPEG, `refused` if it raises."""
    try:
        decoded(data, "RGBA")
    except OSError:
        refused("jpeg", name, data, "malformed", size)
        return
    jpeg(name, data)


def dht_table(class_and_id, symbols):
    """A DHT table: up to 255 codes of each length from 9 bits on. The
    first code, nine 0 bits, is the first symbol's."""
    counts = [0] * 16
    rest = len(symbols)
    for length in range(9, 17):
        counts[length - 1] = min(255, rest)
        rest -= counts[length - 1]
    return bytes([class_and_id] + counts) + bytes(symbols)


def tables_jpeg(before, after=(), select=0x00, sof=0xC0, quant_id=0, data=b"\x00\x00\x3F"):
    """An 8 by 8 grey JPEG with these DHT bodies before and after its scan.
    The one block is by default the first code of the DC and of the AC
    table the scan selects, eighteen 0 bits: a DC difference of 0 and the
    end of block, when both first symbols are 0 and both codes 9 bits."""
    out = b"\xFF\xD8" + segment(0xDB, bytes([quant_id]) + bytes([1] * 64))
    out += segment(sof, bytes([8, 0, 8, 0, 8, 1, 1, 0x11, quant_id]))
    for body in before:
        out += segment(0xC4, body)
    out += segment(0xDA, bytes([1, 1, select, 0, 63, 0])) + data
    for body in after:
        out += segment(0xC4, body)
    return out + b"\xFF\xD9"


def pillow(image, **options):
    out = io.BytesIO()
    image.save(out, **options)
    return out.getvalue()


SAMPLINGS = [("444", [(1, 1)] * 3), ("422", [(2, 1), (1, 1), (1, 1)]), ("420", [(2, 2), (1, 1), (1, 1)]),
             ("440", [(1, 2), (1, 1), (1, 1)]), ("y41-c21", [(4, 1), (2, 1), (2, 1)]),
             ("y14-c12", [(1, 4), (1, 2), (1, 2)]), ("y22-c12", [(2, 2), (1, 2), (1, 2)]),
             ("y21-c21", [(2, 1)] * 3)]
# Samplings libjpeg decodes with routines the crate does not follow.
OTHER_SAMPLINGS = [("411", [(4, 1), (1, 1), (1, 1)]), ("410", [(4, 2), (1, 1), (1, 1)]),
                   ("y22-cb12-cr21", [(2, 2), (1, 2), (2, 1)]), ("y13-cb11-cr13", [(1, 3), (1, 1), (1, 3)]),
                   ("y22-cb22-cr11", [(2, 2), (2, 2), (1, 1)])]
# Padding far from the picture's chroma.
HOSTILE = [255, 255, 0]


def pillow_picture(width, height):
    image = Image.new("RGB", (width, height))
    image.putdata([picture(width, height)(x, y) for y in range(height) for x in range(width)])
    return image


def renumber_restarts(data, number):
    """The JPEG with its k-th restart marker, from 0, made 0xFF, 0xD0 +
    number(k)."""
    out = bytearray(data)
    start = out.index(b"\xFF\xDA")
    i = start + 2 + struct.unpack(">H", out[start + 2:start + 4])[0]
    k = 0
    while i < len(out) - 1:
        if out[i] == 0xFF and 0xD0 <= out[i + 1] <= 0xD7:
            out[i + 1] = 0xD0 + number(k)
            k += 1
        i += 2 if out[i] == 0xFF else 1
    return bytes(out)


def exif_orientation(value):
    tiff = b"II*\0" + struct.pack("<IH", 8, 1) + struct.pack("<HHII", 0x112, 3, 1, value) + struct.pack("<I", 0)
    return segment(0xE1, b"Exif\0\0" + tiff)


def flat(q):
    return [q] * 64


def main():
    w, h = 17, 9
    jpeg("grey", grey_jpeg(w, h))
    jpeg("grey-22", encode_jpeg(w, h, [(1, 2, 2, 0, ycc(w, h)[0])], [([0], 0, 63, 0, 0)]))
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
    jpeg("444-rgb-ids", colour_jpeg(w, h, [(1, 1)] * 3, ids=(82, 71, 66), jfif=False))
    jpeg("420-rgb-ids-adobe-transform-0", colour_jpeg(w, h, s420, ids=(82, 71, 66), jfif=False, adobe=0))
    jpeg("420-restart-1", colour_jpeg(w, h, s420, restart=1))
    jpeg("422-restart-2", colour_jpeg(w, h, s422, restart=2))
    # 37 pixels across are 3 MCUs of 16: an interval of one MCU row, and
    # one longer than the scan, which needs no marker.
    jpeg("420-restart-row", colour_jpeg(37, 29, s420, restart=3))
    jpeg("420-restart-longer-than-scan", colour_jpeg(37, 29, s420, restart=100))
    jpeg("420-restart-fill-bytes", colour_jpeg(37, 29, s420, restart=2, fill=3))
    # 37 by 29 pixels at 4:4:4 are 20 MCUs: 20 intervals of one, whose
    # markers run from RST0 to RST7 twice, then RST0 to RST2. Numbered on
    # past RST7 instead, the ninth marker is 0xFFD8, start of image, and
    # the walk refuses it as a restart marker out of place.
    s444 = [(1, 1)] * 3
    jpeg("444-restart-1-wraps", colour_jpeg(37, 29, s444, restart=1))
    unwrapped = renumber_restarts(colour_jpeg(37, 29, s444, restart=1), lambda k: k % 16)
    refused("jpeg", "444-restart-numbered-past-rst7", unwrapped, "malformed", (37, 29))
    # The stored pixels with each EXIF orientation, at odd and even sizes;
    # the crate turns them as the orientation test pins.
    for orientation in range(1, 9):
        jpeg(f"420-orientation-{orientation}-17x11", colour_jpeg(17, 11, s420, app=exif_orientation(orientation)))
        jpeg(f"420-orientation-{orientation}-18x12", colour_jpeg(18, 12, s420, app=exif_orientation(orientation)))
    # Even sizes, whole MCUs and not, with padding as encoders write it and
    # with hostile padding, which no upsampler may read.
    for name, sampling in SAMPLINGS:
        for width, height in [(8, 8), (26, 14)]:
            jpeg(f"{name}-{width}x{height}", colour_jpeg(width, height, sampling))
            jpeg(f"{name}-{width}x{height}-hostile-padding", colour_jpeg(width, height, sampling, pad=HOSTILE))
        jpeg(f"{name}-24x24", colour_jpeg(24, 24, sampling))
    jpeg("440-100x100", colour_jpeg(100, 100, [(1, 2), (1, 1), (1, 1)]))
    # Narrow images, where libjpeg repeats chroma 2 samples wide or less
    # and smooths it from 3 samples on.
    for name, sampling in [("422", s422), ("420", s420)]:
        for width, height in [(1, 1), (2, 7), (3, 3), (4, 7), (5, 7)]:
            jpeg(f"{name}-{width}x{height}", colour_jpeg(width, height, sampling))
        jpeg(f"{name}-4x8-hostile-padding", colour_jpeg(4, 8, sampling, pad=HOSTILE))
        jpeg(f"{name}-5x8-hostile-padding", colour_jpeg(5, 8, sampling, pad=HOSTILE))
    jpeg("440-1x8", colour_jpeg(1, 8, [(1, 2), (1, 1), (1, 1)]))
    jpeg("pillow-rgb", pillow(pillow_picture(w, h), format="JPEG", quality=90, keep_rgb=True))
    jpeg("pillow-grey", pillow(pillow_picture(w, h).convert("L"), format="JPEG", quality=90))
    # Pillow at each quality and subsampling, odd and even.
    for width, height in [(17, 9), (18, 10)]:
        image = pillow_picture(width, height)
        for quality in [1, 50, 95, 100]:
            for sub in [0, 1, 2]:
                jpeg(f"pillow-q{quality}-subsampling-{sub}-{width}x{height}",
                     pillow(image, format="JPEG", quality=quality, subsampling=sub))
        jpeg(f"pillow-q95-optimize-{width}x{height}", pillow(image, format="JPEG", quality=95, optimize=True))
    # Pillow's default output at sizes from the reviews.
    jpeg("pillow-200x150", pillow(pillow_picture(200, 150), format="JPEG"))
    jpeg("pillow-100x100", pillow(pillow_picture(100, 100), format="JPEG"))
    jpeg("pillow-subsampling-1-100x100", pillow(pillow_picture(100, 100), format="JPEG", subsampling=1))
    for width, height in [(3, 3), (4, 7)]:
        jpeg(f"pillow-{width}x{height}", pillow(pillow_picture(width, height), format="JPEG"))
    jpeg("pillow-subsampling-1-4x64", pillow(pillow_picture(4, 64), format="JPEG", subsampling=1))
    # The bounds of the inverse DCT. A DC-only block with a step of 8 gives
    # 511 and -512 before the range limit, inside the span libjpeg clamps,
    # and 512 and -513 outside it.
    for dc in [511, -512]:
        jpeg(f"output-bound-dc-{dc}-step-8", grey_blocks([[dc] + [0] * 63], flat(8)))
    for dc in [512, -513]:
        refused("jpeg", f"output-bound-dc-{dc}-step-8", grey_blocks([[dc] + [0] * 63], flat(8)), "malformed", (8, 8))
    # The DC range, 1023 and -1024 inside, also as a prediction from one to
    # the other; 1024 and -1025 outside.
    jpeg("dc-1023-then--1024", grey_blocks([[1023] + [0] * 63, [-1024] + [0] * 63], flat(1), 16, 8))
    for dc in [1024, -1025]:
        refused("jpeg", f"dc-{dc}", grey_blocks([[dc] + [0] * 63], flat(1)), "malformed", (8, 8))
    # An AC coefficient at the edge of the output bound: the first across,
    # with a step of 3, stays inside at 983 and leaves at 984.
    for c, accepted in [(983, True), (984, False)]:
        block = [0] * 64
        block[1] = c
        data = grey_blocks([block], flat(3))
        if accepted:
            jpeg(f"ac-01-{c}", data)
        else:
            refused("jpeg", f"ac-01-{c}", data, "malformed", (8, 8))
    # Quantisation table entries of 32767 pass, of 32768 and 0 do not.
    table = flat(4)
    table[63] = 32767
    jpeg("table-entry-32767", grey_blocks([[100] + [0] * 63], table))
    for entry in [32768, 65535, 0]:
        table = flat(4)
        table[63] = entry
        refused("jpeg", f"table-entry-{entry}", grey_blocks([[100] + [0] * 63], table), "malformed", (8, 8))
    # The kinds review round 6 found, now outside the bounds of
    # baseline.rs: a disc whose every DC value has 1024 added with a step
    # of 8, grey blocks of DC 2000 with a step of 8, DC 1023 with 255, DC
    # 2047 with 16, AC 1023 with 255, and 16-bit tables of 32767, 32768 and
    # 65535 under a DC of 1.
    disc = lambda x, y: 40 if (x - 32) ** 2 + (y - 32) ** 2 < 400 else 220
    refused("jpeg", "disc-dc-plus-1024", encode_jpeg(64, 64, [(1, 1, 1, 0, disc)], [([0], 0, 63, 0, 0)],
            quant={0: flat(8)}, coefficients=lambda _p, _x, _y, b: [b[0] + 1024] + b[1:]), "malformed", (64, 64))
    for dc, q in [(2000, 8), (1023, 255), (2047, 16)]:
        refused("jpeg", f"dc-{dc}-step-{q}", grey_blocks([[dc] + [0] * 63], flat(q)), "malformed", (8, 8))
    ac = [0] * 64
    ac[1] = 1023
    refused("jpeg", "ac-1023-step-255", grey_blocks([ac], flat(255)), "malformed", (8, 8))
    for entry in [32767, 32768, 65535]:
        refused("jpeg", f"dc-1-table-{entry}", grey_blocks([[1] + [0] * 63], flat(entry)), "malformed", (8, 8))
    # Each bound in a chroma block, just inside and just outside, and in a
    # block an interleaved MCU carries past the edge of its component:
    # with luma 2 by 1 or 2 by 2, chroma 2 by 1 or 1 by 2 is 8 samples wide
    # or high in an 8 by 8 image, and its MCU codes a second block beyond.
    flat8 = {0: flat(8), 1: flat(8)}

    def chroma(sampling, plane, at, block, quant=flat8):
        def coefficients(k, bx, by, computed):
            return natural_to_zigzag(block) if (k, (bx, by)) == (plane, at) else computed

        return colour_jpeg(8, 8, sampling, quant=quant, coefficients=coefficients)

    def dc(value):
        return [value] + [0] * 63

    for value, accepted in [(511, True), (512, False), (-512, True), (-513, False)]:
        for plane, name in [(1, "cb"), (2, "cr")]:
            data = chroma(s444, plane, (0, 0), dc(value))
            if accepted:
                jpeg(f"{name}-output-bound-dc-{value}-step-8", data)
            else:
                refused("jpeg", f"{name}-output-bound-dc-{value}-step-8", data, "malformed", (8, 8))
    for c, accepted in [(983, True), (984, False)]:
        block = [0] * 64
        block[1] = c
        data = chroma(s444, 1, (0, 0), block, {0: flat(3), 1: flat(3)})
        if accepted:
            jpeg(f"cb-ac-01-{c}", data)
        else:
            refused("jpeg", f"cb-ac-01-{c}", data, "malformed", (8, 8))
    refused("jpeg", "cr-dc-1023-step-255", chroma(s444, 2, (0, 0), dc(1023), {0: flat(8), 1: flat(255)}),
            "malformed", (8, 8))
    for sampling, name, plane, at in [([(2, 1)] * 3, "y21-c21-cb", 1, (1, 0)),
                                      ([(2, 2), (1, 2), (1, 2)], "y22-c12-cr", 2, (0, 1))]:
        jpeg(f"{name}-dummy-block-dc-511", chroma(sampling, plane, at, dc(511)))
        refused("jpeg", f"{name}-dummy-block-dc-512", chroma(sampling, plane, at, dc(512)), "malformed", (8, 8))
        refused("jpeg", f"{name}-dummy-block-dc--513", chroma(sampling, plane, at, dc(-513)), "malformed", (8, 8))
    # Huffman tables at the edges of what libjpeg-turbo 2.1.5 refuses
    # (get_dht in jdmarker.c, jpeg_make_d_derived_tbl in jdhuff.c), as
    # Pillow decides: more than 256 symbols in any table, used, unused or
    # after the scan; a symbol above 15 in a DC table the scan selects,
    # used or not; a class or id outside DC and AC 0 to 3; a scan selecting
    # a table defined only in the other class or not at all; and code
    # counts that overfill a length.
    dc0, ac0 = dht_table(0x00, [0]), dht_table(0x10, [0])
    pillow_decides("huffman-ac-256-symbols", tables_jpeg([dc0, dht_table(0x10, [0] * 256)]))
    pillow_decides("huffman-ac-257-symbols", tables_jpeg([dc0, dht_table(0x10, [0] * 257)]))
    pillow_decides("huffman-ac-2040-symbols", tables_jpeg([dc0, dht_table(0x10, [0] * 2040)]))
    pillow_decides("huffman-unused-257-symbols", tables_jpeg([dc0, ac0, dht_table(0x11, [0] * 257)]))
    pillow_decides("huffman-unused-256-symbols", tables_jpeg([dc0, ac0, dht_table(0x11, [0] * 256)]))
    pillow_decides("huffman-late-257-symbols", tables_jpeg([dc0, ac0], [dht_table(0x11, [0] * 257)]))
    pillow_decides("huffman-late-256-symbols", tables_jpeg([dc0, ac0], [dht_table(0x11, [0] * 256)]))
    for symbol in [15, 16, 200]:
        pillow_decides(f"huffman-dc-symbol-{symbol}", tables_jpeg([dht_table(0x00, [0, symbol]), ac0]))
        pillow_decides(f"huffman-unused-dc-symbol-{symbol}", tables_jpeg([dc0, ac0, dht_table(0x01, [0, symbol])]))
        pillow_decides(f"huffman-late-dc-symbol-{symbol}", tables_jpeg([dc0, ac0], [dht_table(0x00, [0, symbol])]))
    pillow_decides("huffman-dc-redefined-before-scan", tables_jpeg([dht_table(0x00, [0, 16]), ac0, dc0]))
    for index in [0x04, 0x14, 0x20, 0x30, 0x40, 0xF0]:
        pillow_decides(f"huffman-index-{index:02x}", tables_jpeg([dc0, ac0, dht_table(index, [0])]))
    pillow_decides("huffman-ids-3-in-baseline", tables_jpeg([dht_table(0x03, [0]), dht_table(0x13, [0])], select=0x33))
    pillow_decides("huffman-ids-2-in-extended", tables_jpeg([dht_table(0x02, [0]), dht_table(0x12, [0])], select=0x22,
                                                            sof=0xC1))
    pillow_decides("huffman-dc-selects-ac-only", tables_jpeg([dc0, ac0, dht_table(0x12, [0])], select=0x20))
    pillow_decides("huffman-ac-selects-dc-only", tables_jpeg([dc0, ac0, dht_table(0x02, [0])], select=0x02))
    pillow_decides("huffman-select-undefined-3", tables_jpeg([dc0, ac0], select=0x33))
    pillow_decides("huffman-select-4", tables_jpeg([dc0, ac0, dht_table(0x14, [0])], select=0x04))
    overfull = bytes([0x10, 2] + [0] * 15) + bytes([0, 1])
    pillow_decides("huffman-counts-overfill", tables_jpeg([dc0, overfull]))
    full = bytes([0x10, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]) + bytes(16)
    # The end of block is the 1-bit code 0 here: ten 0 bits in all.
    pillow_decides("huffman-counts-all-lengths-one-each", tables_jpeg([dc0, full], data=b"\x00\x3F"))
    # libjpeg-turbo takes its standard tables for DC and AC 0 and 1 when a
    # file defines none (motion JPEG); the walk refuses a scan without its
    # tables.
    refused("jpeg", "huffman-none-defined", tables_jpeg([]), "malformed", (8, 8))
    # Kinds the crate does not decode.
    for name, sampling in OTHER_SAMPLINGS:
        refused("jpeg", name, colour_jpeg(w, h, sampling), "malformed", (w, h))
    refused("jpeg", "one-scan-per-component", colour_jpeg(32, 32, s420, [([0], 0, 63, 0, 0), ([1], 0, 63, 0, 0), ([2], 0, 63, 0, 0)]), "malformed", (32, 32))
    refused("jpeg", "chroma-wider-than-luma", colour_jpeg(w, h, [(1, 1), (2, 1), (2, 1)]), "malformed", (w, h))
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
    # libwebp writes the second frame with blending on. A lossy frame
    # without alpha does not blend; a lossless one does, which image-webp
    # 0.2.5 cannot always do, so the walk refuses it (see the crate README).
    for lossless in [False, True]:
        kind = "lossless" if lossless else "lossy"
        data = pillow(rgba, format="WEBP", save_all=True, append_images=[frame], duration=[100, 100], lossless=lossless, quality=80)
        if lossless:
            refused("webp", f"animation-{kind}", data, "malformed", (w, h))
        else:
            same("webp", f"animation-{kind}", data)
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

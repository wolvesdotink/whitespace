"""Computes the expected display hints of the known-answer tests in
tests/hints.rs, independently of the Rust code.

Run with Python 3 and no other package:

    python3 -I hints_reference.py

The blurhash follows the reference encoder at
https://github.com/woltapp/blurhash (TypeScript, encode.ts and utils.ts),
with the platform's math.cos and pow instead of tables. The images are
drawn with the same formulas as tests/common/mod.rs, except for grey.jpg,
whose decoded pixels are listed below.
"""

import math

BASE83 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~"


def encode83(value, length):
    return "".join(BASE83[(value // 83 ** i) % 83] for i in reversed(range(length)))


def srgb_to_linear(level):
    v = level / 255
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def linear_to_srgb(value):
    v = max(0.0, min(1.0, value))
    if v <= 0.0031308:
        return int(v * 12.92 * 255 + 0.5)
    return int((1.055 * v ** (1 / 2.4) - 0.055) * 255 + 0.5)


def sign_pow(v, e):
    return math.copysign(abs(v) ** e, v)


def blurhash(pixels, width, height, cx, cy):
    factors = []
    for j in range(cy):
        for i in range(cx):
            norm = 1 if i == 0 and j == 0 else 2
            r = g = b = 0.0
            for y in range(height):
                for x in range(width):
                    basis = norm * math.cos(math.pi * i * x / width) * math.cos(math.pi * j * y / height)
                    p = pixels[y * width + x]
                    r += basis * srgb_to_linear(p[0])
                    g += basis * srgb_to_linear(p[1])
                    b += basis * srgb_to_linear(p[2])
            scale = 1 / (width * height)
            factors.append((r * scale, g * scale, b * scale))
    dc, ac = factors[0], factors[1:]
    out = encode83((cx - 1) + (cy - 1) * 9, 1)
    if ac:
        actual = max(abs(c) for f in ac for c in f)
        quantised = int(max(0, min(82, math.floor(actual * 166 - 0.5))))
        maximum = (quantised + 1) / 166
        out += encode83(quantised, 1)
    else:
        maximum = 1
        out += encode83(0, 1)
    out += encode83((linear_to_srgb(dc[0]) << 16) + (linear_to_srgb(dc[1]) << 8) + linear_to_srgb(dc[2]), 4)
    for f in ac:
        q = [int(max(0, min(18, math.floor(sign_pow(c / maximum, 0.5) * 9 + 9.5)))) for c in f]
        out += encode83(q[0] * 19 * 19 + q[1] * 19 + q[2], 2)
    return out


def components(width, height):
    if width > height:
        return 4, 3
    if height > width:
        return 3, 4
    return 4, 4


def dominant_and_luminance(pixels):
    cells = {}
    weight = 0
    lum = 0.0
    for r, g, b, a in pixels:
        key = ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4)
        c = cells.setdefault(key, [0, 0, 0, 0])
        c[0] += a
        c[1] += a * r
        c[2] += a * g
        c[3] += a * b
        weight += a
        lum += a * (0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b))
    if weight == 0:
        return (0, 0, 0), 0
    best = min(cells, key=lambda k: (-cells[k][0], k))
    w, r, g, b = cells[best]
    return ((r + w // 2) // w, (g + w // 2) // w, (b + w // 2) // w), int(lum / weight * 1000 + 0.5)


def flatten(pixels, bg):
    return [tuple((c * p[3] + k * (255 - p[3]) + 127) // 255 for c, k in zip(p[:3], bg)) for p in pixels]


def gradient(width, height):
    return [
        (x * 255 // max(width - 1, 1), y * 255 // max(height - 1, 1), 128, 255)
        for y in range(height)
        for x in range(width)
    ]


def grey_gradient(width, height):
    return [
        ((x * 255 // (width - 1) + y * 255 // (height - 1)) // 2,) * 3 + (255,)
        for y in range(height)
        for x in range(width)
    ]


# The 16 by 12 grey levels of grey.jpg as Pillow 12.1.1 (libjpeg) decodes
# them. zune-jpeg 0.5.15 decodes the same levels.
GREY_JPEG = [
    15, 19, 25, 30, 35, 40, 46, 50, 55, 59, 65, 70, 75, 80, 86, 90,
    28, 32, 38, 43, 48, 53, 59, 63, 69, 74, 79, 84, 89, 94, 100, 104,
    43, 47, 53, 58, 62, 68, 73, 77, 83, 87, 93, 98, 103, 108, 114, 118,
    56, 60, 66, 71, 76, 81, 87, 91, 96, 100, 106, 111, 115, 121, 126, 130,
    69, 73, 79, 84, 89, 94, 100, 104, 111, 115, 120, 126, 130, 135, 141, 145,
    83, 87, 92, 98, 102, 107, 113, 117, 123, 127, 133, 138, 143, 148, 154, 158,
    97, 101, 107, 112, 117, 122, 128, 132, 137, 141, 147, 152, 157, 162, 167, 172,
    110, 114, 120, 125, 130, 135, 141, 145, 151, 155, 161, 166, 171, 176, 182, 186,
    124, 128, 134, 139, 144, 149, 155, 159, 164, 168, 174, 179, 184, 189, 195, 199,
    136, 140, 146, 151, 156, 162, 167, 171, 179, 183, 188, 194, 198, 203, 209, 213,
    152, 156, 162, 167, 172, 177, 183, 187, 191, 195, 201, 206, 211, 216, 222, 226,
    163, 167, 173, 178, 183, 188, 194, 198, 204, 208, 214, 219, 224, 229, 235, 239,
]


def box_average(pixels, width, height, tw, th):
    """Box average weighted by alpha, as raster.rs does."""
    sums = [[0] * 5 for _ in range(tw * th)]
    for y in range(height):
        for x in range(width):
            r, g, b, a = pixels[y * width + x]
            cell = sums[(y * th // height) * tw + (x * tw // width)]
            cell[0] += 1
            cell[1] += a
            cell[2] += a * r
            cell[3] += a * g
            cell[4] += a * b
    out = []
    for count, a, r, g, b in sums:
        if a == 0:
            out.append((0, 0, 0, 0))
        else:
            out.append(((r + a // 2) // a, (g + a // 2) // a, (b + a // 2) // a, (a + count // 2) // count))
    return out


def hints(name, pixels, width, height, shown=None):
    shown_w, shown_h = shown or (width, height)
    dominant, lum = dominant_and_luminance(pixels)
    flat = flatten(pixels, dominant)
    cx, cy = components(shown_w, shown_h)
    print(f'{name}: blurhash "{blurhash(flat, width, height, cx, cy)}", dominant {dominant}, luminance {lum}')


def main():
    hints("solid red 8x8", [(255, 0, 0, 255)] * 64, 8, 8)
    hints("solid grey 6x4", [(128, 128, 128, 255)] * 24, 6, 4)
    hints("gradient 32x24", gradient(32, 24), 32, 24)
    hints("gradient 24x32", gradient(24, 32), 24, 32)
    two = [(0, 0, 255, 255)] * 12 + [(255, 255, 255, 255)] * 4
    hints("blue and white 4x4", two, 4, 4)
    hints("transparent 4x4", [(200, 10, 10, 0)] * 16, 4, 4)
    half = [(255, 255, 255, 255) if x < 2 else (0, 0, 0, 0) for y in range(4) for x in range(4)]
    hints("white and transparent 4x4", half, 4, 4)
    hints("gradient 256x192", box_average(gradient(256, 192), 256, 192, 128, 96), 128, 96, (256, 192))
    hints("grey gradient 32x24", grey_gradient(32, 24), 32, 24)
    # Stored with 16 bits per sample; the decoder keeps the high byte.
    hints("16-bit gradient 32x24", gradient(32, 24), 32, 24)
    hints("grey.jpg", [(v, v, v, 255) for v in GREY_JPEG], 16, 12)


if __name__ == "__main__":
    main()

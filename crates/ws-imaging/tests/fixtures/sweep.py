"""Compares the crate's JPEG pixels with Pillow's, byte for byte.

Run from this directory with Python 3, Pillow and a Rust toolchain:

    python3 -I sweep.py sweep          # the fixed sweep
    python3 -I sweep.py fuzz 1200      # the differential fuzz, for seconds

It writes JPEG files into a scratch directory (the first free one of
`sweep-<n>` under $TMPDIR), runs the ignored test `reference::sweep`, which
writes the crate's pixels or its refusal beside each file, and checks each
file against Pillow 12.1.1 (libjpeg-turbo 2.1.5) decoding it with its
defaults: the accurate integer IDCT, fancy upsampling, no scaling and no
draft mode. Every file the crate accepts must decode to exactly Pillow's
pixels; a file the sweep expects to be accepted must be; a file it expects
to be refused must be. It prints a summary, the largest dequantised
coefficient, 16-bit lane and output of the inverse DCT that the honest
files reached, and every failure, and writes each failing file to the
current directory as `failure-<n>.jpg`.
"""

import io
import os
import random
import struct
import subprocess
import sys
import tempfile
import time

from PIL import Image, ImageDraw

# -I leaves this directory off the path.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import make_reference as mr  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

ACCEPTED = {
    "grey": [(1, 1)],
    "grey-22": [(2, 2)],
    "grey-13": [(1, 3)],
    "444": [(1, 1)] * 3,
    "422": [(2, 1), (1, 1), (1, 1)],
    "420": [(2, 2), (1, 1), (1, 1)],
    "440": [(1, 2), (1, 1), (1, 1)],
    "y41-c21": [(4, 1), (2, 1), (2, 1)],
    "y14-c12": [(1, 4), (1, 2), (1, 2)],
    "y22-c12": [(2, 2), (1, 2), (1, 2)],
    "y21-c21": [(2, 1)] * 3,
    "y31-c31": [(3, 1)] * 3,
}
REFUSED = {
    "411": [(4, 1), (1, 1), (1, 1)],
    "410": [(4, 2), (1, 1), (1, 1)],
    "y22-cb12-cr21": [(2, 2), (1, 2), (2, 1)],
    "y13-cb11-cr13": [(1, 3), (1, 1), (1, 3)],
    "y22-cb22-cr11": [(2, 2), (2, 2), (1, 1)],
    "y11-c21": [(1, 1), (2, 1), (2, 1)],
    "y31-c11": [(3, 1), (1, 1), (1, 1)],
}


def sampled_jpeg(width, height, sampling, **options):
    if len(sampling) == 1:
        y = mr.ycc(width, height)[0]
        return mr.encode_jpeg(width, height, [(1, *sampling[0], 0, y)], [([0], 0, 63, 0, 0)], **options)
    return mr.colour_jpeg(width, height, sampling, **options)


# The pictures of the Pillow part: hard edges, where ringing is largest.
def pictures(width, height, seed):
    rng = random.Random(seed)
    gradient = mr.pillow_picture(width, height)
    text = Image.new("RGB", (width, height), (255, 255, 255))
    draw = ImageDraw.Draw(text)
    for row in range(0, height, 11):
        draw.text((1, row), "Whitespace 0123 AaBb", fill=(0, 0, 0))
    checker = Image.new("RGB", (width, height))
    checker.putdata([(255, 255, 255) if (x + y) % 2 else (0, 0, 0) for y in range(height) for x in range(width)])
    blocks = Image.new("RGB", (width, height))
    blocks.putdata([(255, 0, 0) if (x // 4 + y // 4) % 2 else (0, 0, 255) for y in range(height) for x in range(width)])
    primaries = Image.new("RGB", (width, height))
    colours = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0), (0, 255, 255), (255, 0, 255), (0, 0, 0), (255, 255, 255)]
    primaries.putdata([colours[(x // 3 + y // 5) % 8] for y in range(height) for x in range(width)])
    noise = Image.new("RGB", (width, height))
    noise.putdata([(rng.randrange(256), rng.randrange(256), rng.randrange(256)) for _ in range(width * height)])
    return {"gradient": gradient, "text": text, "checker": checker, "blocks": blocks, "primaries": primaries,
            "noise": noise}


def pillow_jpeg(image, **options):
    out = io.BytesIO()
    image.save(out, format="JPEG", **options)
    return out.getvalue()


# libjpeg-turbo's jpeg_idct_islow in Python, to build blocks near the bounds
# and to tell which bound a block breaks first.
FIX = dict(f0298=2446, f0390=3196, f0541=4433, f0765=6270, f0899=7373, f1175=9633, f1501=12299, f1847=15137,
           f1961=16069, f2053=16819, f2562=20995, f3072=25172)


def descale(x, n):
    return (x + (1 << (n - 1))) >> n


def one_pass(i, lanes):
    i0, i1, i2, i3, i4, i5, i6, i7 = i
    z1 = (i2 + i6) * FIX["f0541"]
    tmp2 = z1 - i6 * FIX["f1847"]
    tmp3 = z1 + i2 * FIX["f0765"]
    lanes += [i0 + i4, i0 - i4, i7 + i3, i5 + i1]
    tmp0, tmp1 = (i0 + i4) << 13, (i0 - i4) << 13
    t10, t13, t11, t12 = tmp0 + tmp3, tmp0 - tmp3, tmp1 + tmp2, tmp1 - tmp2
    z1, z2, z3, z4 = i7 + i1, i5 + i3, i7 + i3, i5 + i1
    z5 = (z3 + z4) * FIX["f1175"]
    z1, z2 = -z1 * FIX["f0899"], -z2 * FIX["f2562"]
    z3, z4 = -z3 * FIX["f1961"] + z5, -z4 * FIX["f0390"] + z5
    o0 = i7 * FIX["f0298"] + z1 + z3
    o1 = i5 * FIX["f2053"] + z2 + z4
    o2 = i3 * FIX["f3072"] + z2 + z3
    o3 = i1 * FIX["f1501"] + z1 + z4
    return [t10 + o3, t11 + o2, t12 + o1, t13 + o0, t13 - o0, t12 - o1, t11 - o2, t10 - o3]


def first_break(block, table):
    """The first bound the block breaks in the crate's order, or None."""
    d = [c * q for c, q in zip(block, table)]
    if any(not -32768 <= v <= 32767 for v in d):
        return "dequantised"
    lanes = []
    work = [0] * 64
    for col in range(8):
        out = one_pass([d[r * 8 + col] for r in range(8)], lanes)
        if any(not -32768 <= v <= 32767 for v in lanes):
            return "lane"
        for r in range(8):
            work[r * 8 + col] = descale(out[r], 11)
            if not -32768 <= work[r * 8 + col] <= 32767:
                return "lane"
    for row in range(8):
        lanes = []
        out = one_pass(work[row * 8:row * 8 + 8], lanes)
        if any(not -32768 <= v <= 32767 for v in lanes):
            return "lane"
        if any(not -512 <= descale(v, 18) <= 511 for v in out):
            return "output"
    return None


REASONS = {
    "dc": "a JPEG DC coefficient outside the range of 8-bit samples",
    "dequantised": "a JPEG coefficient that leaves 16 bits when dequantised",
    "lane": "a JPEG block whose inverse DCT leaves 16 bits",
    "output": "a JPEG block whose samples leave the range where libjpeg clamps them",
    "table": "a JPEG quantisation table entry outside 1 to 32767",
}


def bound_cases():
    """Hand-built coefficient streams just inside and just outside each
    bound: (name, data, expected) with expected "equal" or a reason."""
    cases = []
    # The output bound: a DC-only block gives DESCALE(DESCALE(dc q << 13,
    # 11) << 13, 18): 511 and -512 are inside, 512 and -513 outside.
    for dc, expected in [(511, "equal"), (512, "output"), (-512, "equal"), (-513, "output")]:
        block = [dc] + [0] * 63
        cases.append((f"output-dc-{dc}-q8", mr.grey_blocks([block], mr.flat(8)), expected))
    # The DC range: 1023 and -1024 inside with a step of 1 (a sample of 128
    # and of 0), 1024 and -1025 outside, also through a prediction.
    for dc, expected in [(1023, "equal"), (1024, "dc"), (-1024, "equal"), (-1025, "dc")]:
        cases.append((f"dc-{dc}", mr.grey_blocks([[dc] + [0] * 63], mr.flat(1)), expected))
    cases.append(("dc-1023-then--1024", mr.grey_blocks([[1023] + [0] * 63, [-1024] + [0] * 63], mr.flat(1), 16, 8),
                  "equal"))
    # The dequantised bound: 32767 inside (then the transform's own bounds
    # refuse it), 32768 and -32769 outside.
    table = mr.flat(1)
    table[63] = 32767
    for c, expected in [(1, "lane"), (2, "dequantised"), (-2, "dequantised"), (-1, "lane")]:
        block = [0] * 64
        block[63] = c
        cases.append((f"dequantised-{c}x32767", mr.grey_blocks([block], table), expected))
    # Table entries: 32767 inside, 32768 and 65535 outside, 0 outside.
    for entry, expected in [(32767, "equal"), (32768, "table"), (65535, "table"), (0, "table")]:
        table = mr.flat(4)
        table[63] = entry
        cases.append((f"table-{entry}", mr.grey_blocks([[100] + [0] * 63], table), expected))
    # Each AC position alone, and pairs, scaled to the last step inside the
    # output bound and the first outside it, with a step of 1 and of 7.
    rng = random.Random(4)
    shapes = [[(k, 1)] for k in range(1, 64)]
    shapes += [[(rng.randrange(64), rng.choice([-1, 1])) for _ in range(rng.randrange(2, 9))] for _ in range(60)]
    for n, shape in enumerate(shapes):
        for q in [1, 7]:
            def block_of(scale):
                block = [0] * 64
                for k, sign in shape:
                    block[k] += sign * scale
                return block

            lo, hi = 0, 1
            while first_break(block_of(hi), mr.flat(q)) is None and hi < 4096:
                lo, hi = hi, hi * 2
            while hi - lo > 1:
                mid = (lo + hi) // 2
                lo, hi = (mid, hi) if first_break(block_of(mid), mr.flat(q)) is None else (lo, mid)
            for scale in [lo, hi]:
                block = block_of(scale)
                if any(abs(c) > 1023 for c in block[1:]) or not -1024 <= block[0] <= 1023:
                    continue
                broken = first_break(block, mr.flat(q))
                cases.append((f"ac-shape-{n}-q{q}-scale-{scale}", mr.grey_blocks([block], mr.flat(q)), broken or "equal"))
    # The kinds round 6 found, now refused: a disc whose every DC value has
    # 1024 added with a step of 8, grey blocks of DC 2000 with a step of 8,
    # DC 1023 with 255, DC 2047 with 16, AC 1023 with 255, and 16-bit tables
    # of 32767, 32768 and 65535.
    disc = lambda x, y: 40 if (x - 32) ** 2 + (y - 32) ** 2 < 400 else 220
    def add_1024(_plane, _bx, _by, block):
        return [block[0] + 1024] + block[1:]
    cases.append(("round-6-disc-dc-plus-1024", mr.encode_jpeg(64, 64, [(1, 1, 1, 0, disc)], [([0], 0, 63, 0, 0)],
                                                              quant={0: mr.flat(8)}, coefficients=add_1024), "refused"))
    for dc, q in [(2000, 8), (1023, 255), (2047, 16)]:
        cases.append((f"round-6-dc-{dc}-q{q}", mr.grey_blocks([[dc] + [0] * 63], mr.flat(q)), "refused"))
    ac = [0] * 64
    ac[1] = 1023
    cases.append(("round-6-ac-1023-q255", mr.grey_blocks([ac], mr.flat(255)), "refused"))
    for entry in [32767, 32768, 65535]:
        cases.append((f"round-6-table-{entry}", mr.grey_blocks([[1] + [0] * 63], mr.flat(entry)), "refused"))
    return cases


def fixed_cases():
    cases = []
    rng = random.Random(1)
    hostile = [255, 255, 0]
    # Every size from 1 by 1 to 20 by 20, each sampling, with padding as
    # encoders write it and with hostile padding.
    for name, sampling in list(ACCEPTED.items()) + list(REFUSED.items()):
        expected = "equal" if name in ACCEPTED else "refused"
        for width in range(1, 21):
            for height in range(1, 21):
                cases.append((f"{name}-{width}x{height}", sampled_jpeg(width, height, sampling), expected))
                if name in ACCEPTED:
                    pad = hostile[:len(sampling)]
                    cases.append((f"{name}-{width}x{height}-hostile", sampled_jpeg(width, height, sampling, pad=pad),
                                  expected))
        for width, height in [(31, 33), (32, 32), (47, 13), (64, 48), (100, 75), (128, 96), (199, 151), (17, 300),
                              (301, 17), (255, 1), (1, 255)]:
            cases.append((f"{name}-{width}x{height}", sampled_jpeg(width, height, sampling), expected))
            if name in ACCEPTED:
                pad = [rng.randrange(256) for _ in sampling]
                cases.append((f"{name}-{width}x{height}-random-padding",
                              sampled_jpeg(width, height, sampling, pad=pad), expected))
    # Restart intervals, fill bytes, 16-bit tables, SOF1, identifiers,
    # transforms and EXIF orientations.
    for name in ["grey", "444", "422", "420", "440"]:
        sampling = ACCEPTED[name]
        for width, height in [(37, 29), (16, 16), (5, 3)]:
            for restart in [1, 2, 3, 7]:
                cases.append((f"{name}-{width}x{height}-restart-{restart}",
                              sampled_jpeg(width, height, sampling, restart=restart, fill=restart % 2), "equal"))
            cases.append((f"{name}-{width}x{height}-16-bit", sampled_jpeg(width, height, sampling, q16=True), "equal"))
            cases.append((f"{name}-{width}x{height}-sof1", sampled_jpeg(width, height, sampling, sof=0xC1), "equal"))
    for ids, options, expected in [((0, 1, 2), {}, "equal"), ((9, 200, 7), {}, "equal"),
                                   ((82, 71, 66), {"jfif": False}, "equal"),
                                   ((82, 71, 66), {"jfif": False, "adobe": 0}, "equal"),
                                   ((1, 2, 3), {"adobe": 1}, "equal"), ((1, 2, 3), {"jfif": False}, "equal"),
                                   ((82, 71, 66), {}, "refused"), ((1, 2, 3), {"adobe": 0, "jfif": False}, "refused"),
                                   ((1, 2, 3), {"adobe": 2, "jfif": False}, "refused")]:
        for name in ["444", "420", "422"]:
            cases.append((f"{name}-ids-{ids}-{options}", mr.colour_jpeg(23, 17, ACCEPTED[name], ids=ids, **options),
                          expected))
    for orientation in range(1, 9):
        for width, height in [(17, 11), (18, 12)]:
            cases.append((f"420-orientation-{orientation}-{width}x{height}",
                          mr.colour_jpeg(width, height, ACCEPTED["420"], app=mr.exif_orientation(orientation)),
                          "equal"))
    # Pillow at every quality and subsampling, with and without optimised
    # tables, on pictures with hard edges.
    for width, height in [(64, 48), (37, 29)]:
        for picture, image in pictures(width, height, width).items():
            for quality in range(1, 101):
                for subsampling in [0, 1, 2]:
                    for optimize in [False, True]:
                        cases.append((f"pillow-{picture}-{width}x{height}-q{quality}-s{subsampling}-o{optimize}",
                                      pillow_jpeg(image, quality=quality, subsampling=subsampling,
                                                  optimize=optimize), "honest"))
            for quality in [1, 50, 90, 100]:
                cases.append((f"pillow-{picture}-{width}x{height}-q{quality}-grey",
                              pillow_jpeg(image.convert("L"), quality=quality), "honest"))
                cases.append((f"pillow-{picture}-{width}x{height}-q{quality}-keep-rgb",
                              pillow_jpeg(image, quality=quality, keep_rgb=True), "honest"))
    for width, height in [(1, 1), (2, 2), (3, 7), (4, 64), (5, 5), (1024, 768)]:
        image = pictures(width, height, 9)["noise" if width < 100 else "gradient"]
        for subsampling in [0, 1, 2]:
            cases.append((f"pillow-{width}x{height}-s{subsampling}",
                          pillow_jpeg(image, quality=95, subsampling=subsampling), "honest"))
    return cases + bound_cases()


def fuzz_case(rng, n):
    """A random file: from Pillow, or from the small encoder with random
    sampling, tables, coefficients and padding."""
    width, height = rng.choice([(rng.randrange(1, 40), rng.randrange(1, 40)), (rng.randrange(1, 300), rng.randrange(1, 60))])
    if rng.random() < 0.4:
        picture = rng.choice(list(pictures(width, height, n).values()))
        if rng.random() < 0.15:
            picture = picture.convert("L")
        options = dict(quality=rng.randrange(1, 101), optimize=rng.random() < 0.5)
        if picture.mode == "RGB":
            options["subsampling"] = rng.choice([0, 1, 2])
        return f"fuzz-{n}-pillow-{width}x{height}-{options}", pillow_jpeg(picture, **options)
    name, sampling = rng.choice(list(ACCEPTED.items()) + list(REFUSED.items())[:2])
    quant = None
    if rng.random() < 0.5:
        quant = {t: [rng.choice([1, 2, 8, 16, 99, 255, 1000, 32767, 32768, 0]) if rng.random() < 0.1 else
                     rng.randrange(1, 256) for _ in range(64)] for t in (0, 1)}
    mutate = rng.random() < 0.6
    rate = rng.choice([0.001, 0.01, 0.05])

    def coefficients(_plane, _bx, _by, block):
        if not mutate:
            return block
        block = list(block)
        for k in range(64):
            if rng.random() < rate:
                if k == 0:
                    block[0] = rng.choice([rng.randrange(-1024, 1024), block[0] + rng.randrange(-300, 300),
                                           1023, -1024, 1024, -1025])
                else:
                    block[k] = rng.choice([rng.randrange(-1023, 1024), block[k] * rng.randrange(2, 20), 1023, -1023])
        block[1:] = [max(-1023, min(1023, c)) for c in block[1:]]
        return block

    pad = [rng.randrange(256) for _ in sampling] if rng.random() < 0.5 else None
    options = dict(pad=pad, restart=rng.choice([0, 0, 1, 3]), q16=rng.random() < 0.1, quant=quant,
                   coefficients=coefficients)
    try:
        data = sampled_jpeg(width, height, sampling, **options)
    except (KeyError, struct.error, ValueError):
        # A DC difference past 11 bits has no code in the encoder's tables.
        return None
    return f"fuzz-{n}-{name}-{width}x{height}-q{quant is not None}-m{mutate}-{rate}", data


def run(directory):
    env = dict(os.environ, WS_IMAGING_SWEEP=directory)
    subprocess.run(["cargo", "test", "-q", "--release", "--locked", "-p", "ws-imaging", "--lib", "reference::sweep",
                    "--", "--ignored"], cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL)


def check(cases, directory, summary, failures):
    for k, (name, data, _) in enumerate(cases):
        with open(os.path.join(directory, f"{k:06}.jpg"), "wb") as f:
            f.write(data)
    run(directory)
    for k, (name, data, expected) in enumerate(cases):
        base = os.path.join(directory, f"{k:06}")
        with open(base + ".out", "rb") as f:
            ours = f.read()
        peaks = None
        if os.path.exists(base + ".peaks"):
            with open(base + ".peaks") as f:
                peaks = [int(v) for v in f.read().split()]
        for suffix in (".jpg", ".out", ".peaks"):
            if os.path.exists(base + suffix):
                os.remove(base + suffix)
        refused = ours.startswith(b"refused ")
        summary["files"] += 1
        problem = None
        if refused:
            summary["refused"] += 1
            reason = ours.decode()
            if expected in ("equal", "honest"):
                problem = f"refused: {reason}"
            elif expected in REASONS and not reason.endswith(REASONS[expected]):
                problem = f"refused for another reason: {reason}"
        else:
            summary["accepted"] += 1
            try:
                theirs = Image.open(io.BytesIO(data)).convert("RGB").tobytes()
            except Exception as error:
                theirs = None
                problem = f"accepted, and Pillow fails: {error}"
            if theirs is not None:
                if theirs == ours:
                    summary["equal"] += 1
                else:
                    differences = [abs(a - b) for a, b in zip(ours, theirs) if a != b]
                    problem = f"differs in {len(differences)} samples, by up to {max(differences or [0])}"
            if expected not in ("equal", "honest", "either"):
                problem = problem or f"accepted, expected {expected}"
            if expected == "honest" and peaks:
                for i, v in enumerate(peaks):
                    if v > summary["peaks"][i][0]:
                        summary["peaks"][i] = (v, name)
        if problem:
            failures.append((name, problem, data))


def main():
    mode = sys.argv[1] if len(sys.argv) > 1 else "sweep"
    summary = {"files": 0, "accepted": 0, "equal": 0, "refused": 0, "peaks": [(0, ""), (0, ""), (0, "")]}
    failures = []
    directory = tempfile.mkdtemp(prefix="sweep-")
    if mode in ("sweep", "bounds"):
        cases = fixed_cases() if mode == "sweep" else bound_cases()
        for start in range(0, len(cases), 4000):
            check(cases[start:start + 4000], directory, summary, failures)
    else:
        seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 60
        seed = int(sys.argv[3]) if len(sys.argv) > 3 else int(time.time())
        rng = random.Random(seed)
        print(f"seed {seed}")
        end = time.time() + seconds
        n = 0
        while time.time() < end:
            batch = []
            while len(batch) < 500:
                case = fuzz_case(rng, n)
                n += 1
                if case:
                    batch.append((case[0], case[1], "either"))
            check(batch, directory, summary, failures)
    os.rmdir(directory)
    print(f"{summary['files']} files, {summary['accepted']} accepted, {summary['equal']} equal, "
          f"{summary['refused']} refused")
    for label, (value, name) in zip(["dequantised", "lane", "output"], summary["peaks"]):
        print(f"largest {label} in an honest file: {value} ({name})")
    for k, (name, problem, data) in enumerate(failures):
        print(f"FAIL {name}: {problem}")
        with open(f"failure-{k}.jpg", "wb") as f:
            f.write(data)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())

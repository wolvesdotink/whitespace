# 0003: Library for decoding images on the hub

Status: proposed, 2026-12-16; JPEG decoding revised the same day (see "JPEG: our own decoder"), smaller versions added on 2026-12-23 and made AVIF on 2027-01-01, AVIF originals on 2027-01-02 ([decision 0017](0017-modern-photo-formats.md)). Applies to `crates/ws-imaging`.

## Decision

We decode images in pure Rust: JPEG with a baseline decoder of our own in `ws-imaging` that computes exactly what libjpeg-turbo 2.1.5 computes, PNG and APNG with `png` 0.18.1, and WebP with `image-webp` 0.2.5, which also encodes the previews. `jpeg-encoder` 0.7.1 encodes the smaller versions of photos where the hub has no AVIF encoder ([decision 0017](0017-modern-photo-formats.md)). The crate, both decoders and the encoders forbid unsafe code. `ws-imaging` puts them behind the `MediaProcessor` trait of the plan, so a swap touches one crate.

The plan first named libvips. We do not use it now: it is C code that parses bytes from strangers inside the hub, the CI image lacks it, and its output depends on the library versions each host installs.

The cost: AVIF and HEIC, two of the five image types of storage section 7.1, have no memory-safe decoder today. HEIC is refused with `unsupported_type`. Because the hub must decode an original before it publishes a post (posts section 12.1, step 6), posts with HEIC originals cannot be published until that changes. AVIF is decoded by a C program in a process of its own, where the server has one ([decision 0017](0017-modern-photo-formats.md), section 5). The composer crops and re-encodes every photo before upload (posts section 10.5), so it can write JPEG.

## Criteria

1. Memory safety on hostile input. The code runs inside the hub on bytes anyone can upload.
2. The image types of the protocol: `image/jpeg`, `image/png`, `image/webp`, `image/avif` and `image/heic` (storage section 7.1, posts section 10.2).
3. Licences that pass `cargo deny check` under `deny.toml`.
4. No system library the CI image lacks, unless we add it to CI with a reason.
5. Determinism: the same input gives the same output bytes on every run and platform, because the hub stores and serves what it derives and tests pin it.
6. Speed: decoding a phone photo must not dominate the publish path.

## Comparison

| | Pure Rust: zune-jpeg (since replaced by our own decoder), png, image-webp | `image` 0.25 (pure Rust umbrella) | libvips 8 through Rust bindings |
|---|---|---|---|
| 1. Memory safety | The decoders forbid unsafe code (M, from source); the JPEG decoder is the crate's own (zune-jpeg, used at first, built with its `x86` and `neon` features off). Unsafe remains in SIMD checksum helpers (`crc32fast`, `simd-adler32`) and in `flate2`, which png uses only to compress, never to decompress (M) | Its JPEG feature turns on zune-jpeg's default features, which add unsafe SIMD code that we cannot turn off through `image` (M, from its manifest) | C. Its loaders are C libraries too: libjpeg-turbo, libpng, libwebp, libheif with libde265 and dav1d. libwebp had CVE-2023-4863, a heap overflow in lossless decoding that was exploited in the wild (R) |
| 2. Types | JPEG, PNG, WebP. No AVIF, no HEIC | JPEG, PNG, WebP. AVIF only through the C library dav1d. No HEIC | All five, AVIF and HEIC through libheif (R) |
| 3. Licences | MIT, Apache-2.0, Zlib, 0BSD, Unlicense options; `cargo deny check` passes (M) | Same family, plus `moxcms` and `pxfm` (R) | libvips is LGPL-2.1-or-later, libheif and libde265 LGPL-3.0 (R). Compatible with AGPL-3.0, but outside what `cargo deny` sees, since the bindings crate is MIT |
| 4. CI | Nothing to install (M) | Nothing to install | `libvips-dev` and its loaders on every CI job and developer machine; the CI image does not have them (M, `.github/workflows/ci.yml`) |
| 5. Determinism | Without SIMD, the decoders run the same integer code on every CPU. Versions are pinned by `Cargo.lock` (M, pinned fingerprints in `tests/hints.rs`) | zune-jpeg picks SIMD or scalar code at run time by CPU | Output depends on the libvips and loader versions the host OS ships, which the lock file does not pin (R) |
| 6. Speed, 4000 by 3000, release build, one core of a Ryzen 7 5800X | inspect: baseline JPEG 79 ms, PNG 81 ms, lossy WebP 267 ms; derive adds about 45 ms (M) | Not measured | Not measured here, libvips is not installed. As a stand-in, Pillow with the same C loaders decoded the same files in 74, 144 and 251 ms (M) |

M: measured in this repository on 2026-12-16. R: read in upstream docs, source or advisories, not checked here.

The inspect times above predate the walk's passes before decoding and the JPEG decoder of our own: inspecting a baseline 4:2:0 JPEG of that size now takes about 290 ms, and the second inflate adds about 90 ms to a PNG (M, on a busy machine, rough); WebP did not change. Progressive JPEGs, measured at 170 ms then, are now refused (the crate README's decision 17).

## Dependencies this adds

Eleven crates, none with a network or filesystem feature. `zune-jpeg` and `zune-core`, which decoded JPEG at first, are gone:

- `png`, with `fdeflate`, `flate2`, `miniz_oxide`, `crc32fast`, `simd-adler32` and `adler2`: PNG decoding and the checksums. `flate2` 1.1.9 is pinned in the lock file because 1.1.11 pulls a second `miniz_oxide` and `zlib-rs`.
- `image-webp`, with `byteorder-lite` and `quick-error`: WebP decoding and the lossy WebP encoder for previews.
- `jpeg-encoder`, without its feature `simd`, which holds all its unsafe code. Its licence is "(MIT OR Apache-2.0) AND IJG": `deny.toml` allows IJG for it. The IJG asks that the documentation of a program names its work, as the README does, and nothing of the AGPL stands against that.

`ws-imaging` also depends on `miniz_oxide` directly, the version png already brings, without default features. The walk uses it to inflate PNG image data and `iCCP` profiles, because it reports exactly how many input bytes a stream used. It adds no crate to the lock file.

## JPEG: our own decoder

The first version decoded JPEG with zune-jpeg, compared its pixels with Pillow's (libjpeg-turbo 2.1.5) within a tolerance of 4 levels, and refused each kind of file the two showed differently. Four review findings in a row found another such kind, each fixed by one more refusal rule:

1. Round 4: sequential JPEGs of more than one scan, which zune-jpeg decoded wrongly without an error (up to 255 levels).
2. Round 4, after that fix: chroma sampled more finely than luma, four components, and colour transforms the two read by different rules.
3. Round 5: progressive files with damaged scans (255 levels), images at most 4 pixels wide (66), and the last row and column of subsampled images (up to 188 with hostile padding), which the crate accepted as a documented band.
4. Round 6, on the small set that remained, baseline with one interleaved scan: coefficients whose dequantised value or inverse DCT leaves the range libjpeg-turbo handles. libjpeg-turbo wraps such samples through its range-limit table and reads 16-bit table entries of 32768 and above as negative, where zune-jpeg clamps: a dark disc on a light ground, with 1024 added to every DC value, showed as uniform white to the hub and as the disc to Pillow.

Each fix assumed that one more rule would make the two decoders agree on everything the walk accepts. The walk already read every Huffman code of the scan; what a baseline decoder adds is arithmetic on blocks of 64 values. So the crate now does that arithmetic itself, following libjpeg-turbo 2.1.5's default path routine by routine: `jpeg_idct_islow` for the inverse DCT, the range-limit table of `prepare_range_limit_table`, the smooth and plain upsamplers of `jdsample.c` with `jinit_upsampler`'s choice between them, and the colour conversion of `jdcolor.c`. The walk refuses every block outside the bounds where libjpeg-turbo's C and SIMD routines agree: a DC value outside 11 bits, a dequantised coefficient or 16-bit sum outside 16 bits, and an output of the inverse DCT outside -512 to 511. The output bound implies the 16-bit ones; the crate README gives the proof. A comparison with Pillow of 20,539 files found every accepted file equal, byte for byte, and a differential fuzz found no difference (M, the crate README gives the numbers). Files Pillow writes at every quality with its own tables stay far inside the bounds: the largest output of the inverse DCT was 376 of 511 (M). libjpeg's own encoder with 16-bit tables at about quality 12 and RGB coding wrote a few hostile pictures of saturated colours past the output bound, 2 to 8 of 600, which are refused (M).

This software is based in part on the work of the Independent JPEG Group. The routines were written in Rust from libjpeg-turbo's source, which is under the IJG licence; none of its source is copied or built, and `crates/ws-imaging/licenses/libjpeg-turbo` holds the IJG README file and the notices of the files followed.

Rejected:

- **zune-jpeg with more refusal rules**: four findings in a row, listed above, showed the rules would not end, and each rule refused valid files.
- **Binding libjpeg-turbo itself**: C code parsing bytes from strangers inside the hub, against criterion 1.
- **Refusing JPEG**: every platform encoder writes it, and lossy WebP encoders are missing on some platforms the app supports.
- **Another Rust decoder**: none claims libjpeg-turbo's exact output, so each would need the same rules.

Costs:

- **Speed** (M, on a busy machine, so roughly): a 12-megapixel 4:2:0 photo takes about 290 ms to inspect, against about 70 ms for zune-jpeg alone; at 4:4:4, 470 ms against 140 ms. The largest allowed JPEG, 2^26 pixels of noise at 4:4:4, takes about 4.5 s against 0.9 s. The decoder is scalar code, and the scan is read twice, by the walk and by the decoder.
- **Licence**: IJG-licensed code in the crate, the one exception to AGPL-3.0 only. Source distributions must carry `README.ijg` unaltered with the statement of changes, and the documentation accompanying a binary of the hub must say it is based in part on the work of the Independent JPEG Group. The licence is permissive and GPL-compatible, but `cargo deny` does not see it (crate README, decision 22).
- **Code we own**: about 700 lines of arithmetic in `src/baseline.rs`, which must stay exact. The reference test, unit tests of every constant, bound and rounding step, and the comparison script pin it; a perturbation of each step in a scratch copy failed a test, apart from one change that alters no output.
- **Memory** went down: the decoder holds three rows of MCUs per component besides the output. The estimate adds 19,712 bytes for the tables and lists, derived from the sizes of the structures, and lies 14 to 18 KB above a counted peak at 8192 by 8192 pixels (M).

What stays open:

- **Viewers on other paths.** The hub's pixels equal libjpeg-turbo's default decode exactly. Firefox, Android without subsampled decoding, and Chrome when it decodes to RGB use that path (R, from the browsers' sources, read in review). Chrome also decodes to YUV planes and upsamples and converts colour on the GPU when the whole file has arrived and no decode-time colour transform is needed, and decodes at a reduced scale under its memory limit; Android scales by DCT when asked for a subsampled bitmap. Viewers on other paths differ by their upsampling and colour conversion, and cannot be shown a different picture, only different chroma smoothing: every accepted file's samples stay where clamping is unambiguous, and the luma plane is the same for all of them up to the rounding of their inverse DCT. A viewer with another upsampler can differ by more than rounding: one that repeats chroma samples instead of smoothing them differs by up to a quarter of the chroma step between neighbouring samples, about 113 levels of blue on a hostile file. How far Apple's ImageIO and GPU conversion differ was not measured.
- **Other libjpeg-turbo versions.** Its change log up to 2.1.5 names two changes for an accepted sampling, both for 4:4:0: versions before 1.5.1 repeat its chroma rows instead of smoothing them, up to about 64 chroma levels off on alternating rows, and 2.0.3 changed the smoothing's rounding by up to 1 level. The walk accepts 4:4:0 (crate README, decision 23). From 2.1.5 to 3.2.1 and the untagged 3.2.2 of the main branch, the files the decoder follows compute the same on the 8-bit path; 3.2 adds RISC-V Vector routines, which were not read (M, diffs read on 2026-12-16).

## Why pure Rust

libvips fails criteria 1 and 4 and meets 2 only by adding more C parsers. It also weakens 5. Its one clear advantage is AVIF and HEIC. We prefer refusing two types for now over parsing every upload with C code in the hub's process. The `image` crate would add nothing over its parts except unsafe SIMD code we cannot turn off and a colour management library we do not use yet.

## Gaps we accept

- No HEIC. Posts with such originals cannot be published. AVIF needs the process of decision 0017.
- No independent audit of the three decoders. They are fuzzed upstream; we add our own property tests and a cargo-fuzz target.
- Unsafe code in the checksum helpers, which compute CRC-32 and Adler-32 with SIMD instructions. Their results do not depend on the path taken.
- No colour management: an image with a Display P3 profile gets hints and a preview computed as if it were sRGB. They are placeholders, so slightly wrong colours do no harm. The walk refuses ICC profiles that are not display profiles or hold lookup tables, PNG `cICP` other than sRGB and PNG gamma far from sRGB's. A hostile matrix or tone curve in a display profile, or PNG `cHRM`, can still make the hub see near black where viewers see a picture (the crate README's decision 20).
- Files the hub cannot show as browsers do are refused, though they are valid: sequential JPEGs of more than one scan, JPEG samplings the decoder does not compute, JPEG blocks outside the bounds of the decoder, four-component JPEGs, colour transforms readers read differently, progressive JPEGs, and APNGs whose image data is no frame. Phones and Pillow in their default settings write none of them, apart from CMYK; mozjpeg and many web tools write progressive JPEGs by default, which must be re-encoded before upload. The crate README lists each kind.
- A viewer with another upsampler can differ by more than rounding: one that repeats chroma samples instead of smoothing them differs by up to a quarter of the chroma step between neighbouring samples, about 113 levels of blue on a hostile file. How far Apple's ImageIO and GPU conversion differ was not measured.
- The decoders run in the hub's process. A decoder bug that loops or exhausts memory despite the limits affects the worker that runs it. Process isolation is listed as not done in the crate README.
- The decoders allocate their own buffers, so `ws-imaging` estimates them before decoding, from their source and checked against measured peaks (M); the crate README lists the measurements. image-webp builds the Huffman tables of every group a lossless image names before it decodes a pixel, up to 65536 groups: a 4.7 MB file of 1 by 1 pixels made it hold 689 MB (M). The estimate bounds the tables by the size of the lossless data, which refuses WebPs with more than about 1.8 MB of it at the default limit. image-webp also decodes a whole lossy frame before it compares its size with the canvas or the animation frame, so the walk compares the size in each bitstream header first; and it allocates each lossy partition after the first at its declared size, up to 16 MiB, before it reads it, which the estimate leaves out (R, from source).

## Revisit when

- A memory-safe AV1 or HEVC decoder is mature enough to decode untrusted files. For AVIF the process of decision 0017 could then go.
- An advisory hits png or image-webp that a patch release does not fix, or a defect is found in our JPEG decoder.
- image-webp builds Huffman tables only for the groups an image uses, as libwebp does. Then the bound on lossless WebP can go.
- libjpeg-turbo changes the arithmetic of its default path for an accepted sampling. Then the decoder follows, or the walk refuses that sampling.
- A Rust encoder writes AVIF of a photo as well and as fast as libaom. Then the process beside the hub can go, see [decision 0017](0017-modern-photo-formats.md).

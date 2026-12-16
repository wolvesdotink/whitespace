# 0003: Library for decoding images on the hub

Status: proposed, 2026-12-16. Applies to `crates/ws-imaging`.

## Decision

We decode images with pure Rust crates: `zune-jpeg` 0.5.15 for JPEG, `png` 0.18.1 for PNG and APNG, and `image-webp` 0.2.5 for WebP, which also encodes the previews. Each of the three decoders forbids unsafe code in the configuration we build. `ws-imaging` puts them behind the `MediaProcessor` trait of the plan, so a swap touches one crate.

The plan names libvips. We do not use it now: it is C code that parses bytes from strangers inside the hub, the CI image lacks it, and its output depends on the library versions each host installs.

The cost: AVIF and HEIC, two of the five image types of storage section 7.1, have no memory-safe decoder today. `ws-imaging` refuses them with `unsupported_type`. Because the hub must decode an original before it publishes a post (posts section 12.1, step 6), posts with AVIF or HEIC originals cannot be published until that changes. The composer crops and re-encodes every photo before upload (posts section 10.5), so it can write JPEG.

## Criteria

1. Memory safety on hostile input. The code runs inside the hub on bytes anyone can upload.
2. The image types of the protocol: `image/jpeg`, `image/png`, `image/webp`, `image/avif` and `image/heic` (storage section 7.1, posts section 10.2).
3. Licences that pass `cargo deny check` under `deny.toml`.
4. No system library the CI image lacks, unless we add it to CI with a reason.
5. Determinism: the same input gives the same output bytes on every run and platform, because the hub stores and serves what it derives and tests pin it.
6. Speed: decoding a phone photo must not dominate the publish path.

## Comparison

| | Pure Rust: zune-jpeg, png, image-webp | `image` 0.25 (pure Rust umbrella) | libvips 8 through Rust bindings |
|---|---|---|---|
| 1. Memory safety | The three decoders forbid unsafe code, zune-jpeg only with its `x86` and `neon` features off, as we build it (M, from source). Unsafe remains in SIMD checksum helpers (`crc32fast`, `simd-adler32`) and in `flate2`, which png uses only to compress, never to decompress (M) | Its JPEG feature turns on zune-jpeg's default features, which add unsafe SIMD code that we cannot turn off through `image` (M, from its manifest) | C. Its loaders are C libraries too: libjpeg-turbo, libpng, libwebp, libheif with libde265 and dav1d. libwebp had CVE-2023-4863, a heap overflow in lossless decoding that was exploited in the wild (R) |
| 2. Types | JPEG, PNG, WebP. No AVIF, no HEIC | JPEG, PNG, WebP. AVIF only through the C library dav1d. No HEIC | All five, AVIF and HEIC through libheif (R) |
| 3. Licences | MIT, Apache-2.0, Zlib, 0BSD, Unlicense options; `cargo deny check` passes (M) | Same family, plus `moxcms` and `pxfm` (R) | libvips is LGPL-2.1-or-later, libheif and libde265 LGPL-3.0 (R). Compatible with AGPL-3.0, but outside what `cargo deny` sees, since the bindings crate is MIT |
| 4. CI | Nothing to install (M) | Nothing to install | `libvips-dev` and its loaders on every CI job and developer machine; the CI image does not have them (M, `.github/workflows/ci.yml`) |
| 5. Determinism | Without SIMD, the decoders run the same integer code on every CPU. Versions are pinned by `Cargo.lock` (M, pinned fingerprints in `tests/hints.rs`) | zune-jpeg picks SIMD or scalar code at run time by CPU | Output depends on the libvips and loader versions the host OS ships, which the lock file does not pin (R) |
| 6. Speed, 4000 by 3000, release build, one core of a Ryzen 7 5800X | inspect: baseline JPEG 79 ms, PNG 81 ms, lossy WebP 267 ms; derive adds about 45 ms (M) | Not measured | Not measured here, libvips is not installed. As a stand-in, Pillow with the same C loaders decoded the same files in 74, 144 and 251 ms (M) |

M: measured in this repository on 2026-12-16. R: read in upstream docs, source or advisories, not checked here.

The inspect times above predate two passes the walk now makes before decoding: it reads every Huffman code of a baseline JPEG scan, and it inflates PNG image data a second time to find where each stream ends. On a busy machine these added about 40 ms to a baseline JPEG and about 90 ms to a PNG of the same size (M, rough); WebP did not change. Progressive JPEGs, measured at 170 ms then, are now refused (the crate README's decision 17).

## Dependencies this adds

Twelve crates, none with a network or filesystem feature:

- `zune-jpeg` and `zune-core`: JPEG decoding, with default features off, so no SIMD and no unsafe code in the decoder.
- `png`, with `fdeflate`, `flate2`, `miniz_oxide`, `crc32fast`, `simd-adler32` and `adler2`: PNG decoding and the checksums. `flate2` 1.1.9 is pinned in the lock file because 1.1.11 pulls a second `miniz_oxide` and `zlib-rs`.
- `image-webp`, with `byteorder-lite` and `quick-error`: WebP decoding and the lossy WebP encoder for previews.

`ws-imaging` also depends on `miniz_oxide` directly, the version png already brings, without default features. The walk uses it to inflate PNG image data and `iCCP` profiles, because it reports exactly how many input bytes a stream used. It adds no crate to the lock file.

`zune-jpeg` 0.5.17 and `zune-core` 0.5.5 came out the day before this record and add arithmetic-coded and lossless JPEG decoding, new parser code we do not need (M, from the source diff). The lock file holds 0.5.15 and 0.5.4 until we review that code. The fuzz target's own lock file holds the same versions.

## Why pure Rust

libvips fails criteria 1 and 4 and meets 2 only by adding more C parsers. It also weakens 5. Its one clear advantage is AVIF and HEIC. We prefer refusing two types for now over parsing every upload with C code in the hub's process. The `image` crate would add nothing over its parts except unsafe SIMD code we cannot turn off and a colour management library we do not use yet.

## Gaps we accept

- No AVIF and no HEIC. Posts with such originals cannot be published.
- No independent audit of the three decoders. They are fuzzed upstream; we add our own property tests and a cargo-fuzz target.
- Unsafe code in the checksum helpers, which compute CRC-32 and Adler-32 with SIMD instructions. Their results do not depend on the path taken.
- No colour management: an image with a Display P3 profile gets hints and a preview computed as if it were sRGB. They are placeholders, so slightly wrong colours do no harm. The walk refuses ICC profiles that are not display profiles or hold lookup tables, PNG `cICP` other than sRGB and PNG gamma far from sRGB's. A hostile matrix or tone curve in a display profile, or PNG `cHRM`, can still make the hub see near black where viewers see a picture (the crate README's decision 20).
- Files that zune-jpeg or png decode otherwise than browsers do are refused, though they are valid. A comparison against Pillow, which decodes with libjpeg-turbo and libwebp as browsers do, found them (M, the crate README lists each kind). zune-jpeg decodes a sequential JPEG of more than one scan wrongly in strict mode, without an error: at 4:2:0 with one scan per component, a 16 by 16 file differs from libjpeg in every pixel by up to 255 levels. It also misplaces chroma sampled more finely than luma across, smooths the chroma of images up to 4 pixels wide where libjpeg-turbo repeats it, and reads some colour transforms otherwise than libjpeg. So the walk refuses sequential JPEGs of more than one scan, sampling that luma does not lead, 4:2:2 and 4:2:0 and their kin at 4 pixels wide or less, JPEGs of four components, colour transforms the two read differently, every progressive JPEG (libjpeg smooths blocks that incomplete scans leave, zune-jpeg does not, and the walk does not read progressive codes), and APNGs whose image data is no frame. The last row and column of a subsampled JPEG of even width or height can still differ, by up to about 190 levels, because zune-jpeg blends the padding of the edge block into them; the crate README's decision 21 accepts that. Rejected: decoding such files and trusting the result, which lets a file look black to the hub's scan and show a picture to viewers. Phones and Pillow in their default settings write none of these kinds, apart from CMYK and images 4 pixels wide or less; mozjpeg and many web tools write progressive JPEGs by default, which must be re-encoded before upload. The comparison is kept as a test in `src/reference.rs` that needs no Pillow. Nothing has been reported upstream yet; the crate README describes the two smallest files that show the bugs.
- The decoders run in the hub's process. A decoder bug that loops or exhausts memory despite the limits affects the worker that runs it. Process isolation is listed as not done in the crate README.
- The decoders allocate their own buffers, so `ws-imaging` estimates them before decoding, from their source and checked against measured peaks (M); the crate README lists the measurements. image-webp builds the Huffman tables of every group a lossless image names before it decodes a pixel, up to 65536 groups: a 4.7 MB file of 1 by 1 pixels made it hold 689 MB (M). The estimate bounds the tables by the size of the lossless data, which refuses WebPs with more than about 1.8 MB of it at the default limit. image-webp also decodes a whole lossy frame before it compares its size with the canvas or the animation frame, so the walk compares the size in each bitstream header first; and it allocates each lossy partition after the first at its declared size, up to 16 MiB, before it reads it, which the estimate leaves out (R, from source).

## Revisit when

- A memory-safe AV1 or HEVC decoder is mature enough to decode untrusted files, or we isolate decoders in a separate process with a sandbox, which would make a C decoder acceptable for AVIF and HEIC.
- An advisory hits zune-jpeg, png or image-webp that a patch release does not fix.
- image-webp builds Huffman tables only for the groups an image uses, as libwebp does. Then the bound on lossless WebP can go.
- zune-jpeg decodes sequential JPEGs of several scans and chroma sampled more finely than luma as libjpeg does. Then the walk can accept them, after the comparison in `src/reference.rs` is run again with such files.
- Full-size renditions need encoders or speed that pure Rust cannot give, such as AVIF encoding at scale. Renditions are a separate task and may use a separate library behind the same trait.

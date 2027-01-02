# ws-imaging

Inspects untrusted image bytes for the hub, derives display hints and a small preview from them, and makes smaller versions of photos. The media module calls it in the publish gate (storage protocol section 8). The media module keeps the pixel size and the display hints that `derive` returns with each verdict, and the posts module reads them through ws-core for the aspect ratio check and serves the hints (posts protocol sections 10.4, 10.5 and 12.1). The posts module does not call this crate.

The crate has no I/O and no state. Every call is synchronous. A 12-megapixel photo takes from about 0.1 to 0.5 seconds of CPU time, and an image at the largest allowed size several seconds (a JPEG of 2^26 pixels of noise up to about 4.5), and the decoder holds memory up to the `max_decoded_bytes` estimate (see "Limits" for what it covers), so callers on the async runtime run it on a blocking thread (`tokio::task::spawn_blocking`) and bound how many run at once. The fingerprints take about 0.05 seconds of that for a photo of 12 megapixels and about 0.25 for an image of 2^26 pixels, measured in a release build on a busy machine.

## The trait

```rust
pub trait MediaProcessor: Send + Sync {
    fn inspect(&self, bytes: &[u8], declared: ImageType) -> Result<ImageInfo, Refusal>;
    fn derive(&self, bytes: &[u8], declared: ImageType) -> Result<Derived, DeriveError>;
    fn renditions(&self, photo: &[u8], declared: ImageType) -> Result<Vec<Picture>, DeriveError>;
}
```

- `inspect` checks that the bytes are a well-formed image of the declared type, within the limits, without metadata the hub refuses. It decodes every frame to do so. `ImageInfo` gives the stored size, the EXIF orientation and the shown size, alpha, the frame count, the colour model, bit depth and whether there is an ICC profile, and which accepted metadata is present.
- `derive` does the same and returns the display hints, the preview and the fingerprints.
- `renditions` does the same with a JPEG or an AVIF and returns it scaled down for its smaller versions, see "Smaller versions". The media module calls it after the post is out.

`RustProcessor` implements it on pure Rust decoders, and hands the AV1 stream of an AVIF to the `Av1Decoder` that the caller gave it with `with_av1`. [Decision record 0003](../../docs/decisions/0003-image-library.md) says why, and what would make us change. `ImageType` mirrors the image codes of storage section 7.1, so the crate does not depend on `ws-protocol`.

## What it accepts

| Type | Decoded | Notes |
|---|---|---|
| `image/jpeg` | yes | Baseline and extended sequential Huffman coding, one scan, 8 bits, grey or three components, decoded by the crate's own decoder exactly as libjpeg-turbo's default path decodes them. Progressive, arithmetic, lossless and hierarchical JPEGs, other precisions, four components, samplings other than those under "Samplings", blocks outside the bounds under "Bounds" and the other kinds under "Pixels as viewers show them" are refused as malformed |
| `image/png` | yes | Every colour type and bit depth, interlaced or not, APNG whose image data is its first frame |
| `image/webp` | yes | Lossy, lossless, with alpha, animated |
| `image/avif` | by the caller's `Av1Decoder` | One still picture of at most 2160 pixels a side, 8 bits, 4:2:0, full range, in a file that is to the byte what `Picture::avif` writes, with or without an ICC profile. Without a decoder `unsupported_type` |
| `image/heic` | no | `unsupported_type`, see "Not here yet" |

Before any decoder runs, a walk of our own reads the structure of the file in one pass: JPEG markers, PNG chunks or RIFF chunks. It enforces the limits it can read there, accepts only the metadata blocks listed under "Metadata" and parses them, checks that every segment or chunk it accepts is as long as its fields, and checks that the file ends where its format says. Per format it also checks that the image data holds one image and ends where that image ends:

- JPEG: the file is sequential and has exactly one scan, with every component in the frame's order. The walk reads every Huffman code of that scan, without decoding pixels, and refuses data after the last block of the scan or of a restart interval, a scan that ends before its last block, and a restart marker that is out of order, missing, extra, or present without a restart interval. Application segments must come before the frame header, quantisation tables before the scan, and the restart interval, at most once, before the scan too. Huffman tables are refused where libjpeg-turbo refuses them: a table of more than 256 symbols wherever it is defined, also after the scan or unused, and a DC table the scan selects with a symbol above 15, also one no code of the scan uses. Progressive JPEGs are refused (decision 17). The coefficients of every block must lie inside the bounds under "Bounds".
- PNG: after the limits are checked, it inflates each zlib stream of image data once more with `miniz_oxide`, into a ring buffer of 32 KiB, and refuses a stream that does not give exactly the rows of its frame, does not end with its last chunk, names a preset dictionary, or whose Adler-32 checksum is wrong. The png crate stops reading once it has the rows and ignores the rest, so without this a second image could follow the first in the image data. The png crate also ignores the checksum by default, so on that point the walk is stricter than the decoder.
- WebP: a still image holds exactly one `VP8 ` or `VP8L` chunk, after at most one `ALPH` chunk and only before a `VP8 `, and an `ALPH` chunk only when the extended header announces alpha; a simple WebP holds nothing else; an animation holds image chunks only inside its frames, one in each, and each frame lies inside the canvas. The walk reads the header of every bitstream: a `VP8 ` key frame with its start code and a first partition that fits in the chunk, or a `VP8L` signature with version 0. The size in that header must equal the canvas of an extended still image or the frame of an animation, since image-webp decodes a whole lossy frame before it compares the sizes; a simple WebP takes its size from it. A raw alpha plane must hold exactly one byte per pixel, and reserved bits in the extended, alpha and frame headers must be 0. The byte that pads an odd-sized chunk must be 0, and the flags of the extended header must name exactly the `ICCP`, `EXIF`, `XMP ` and `ANIM` chunks present, as libwebp writes them.

Only then does the decoder run. The extra passes cost time. The JPEG decoder reads the scan the walk has read: on a 12-megapixel 4:2:0 photo the walk takes about 90 ms of about 290 ms. The second inflate adds about 90 ms to a PNG decode of about 65 ms. Both were measured on a busy machine, so roughly.

## Pixels as viewers show them

The hub scans the pixels its decoders give and derives the hints and the preview from them, so those must be the pixels viewers see: otherwise a client could upload a picture that the hub sees as black and viewers see as something else. Browsers decode WebP with libwebp, and PNG by the rules libpng follows. PNG and WebP decoding is specified to the bit, and the png crate and image-webp follow it. JPEG decoding is not: each decoder rounds its inverse DCT, chroma upsampling and colour conversion its own way, and treats values outside the sample range its own way. So the crate decodes JPEG with a decoder of its own that computes what libjpeg-turbo's default path computes (decision 22), and the walk refuses every JPEG that this decoder does not decode exactly as that path does.

For JPEG this means: the hub's pixels equal libjpeg-turbo's default decode exactly, with the accurate integer inverse DCT, smooth chroma upsampling and no scaling. Firefox, Android without subsampled decoding, and Chrome when it decodes to RGB use this path, so they show these pixels. Viewers on other paths differ by their chroma upsampling and colour conversion: one that repeats chroma samples instead of smoothing them differs by up to a quarter of the chroma step between neighbouring samples, about 113 levels of blue on a hostile file. They cannot be shown a different picture, only a different smoothing of the chroma. That bound holds because every accepted file's samples stay in the range where clamping is unambiguous (the output bound under "Bounds"), so no decoder wraps a sample where another clamps it, and the luma plane and the chroma samples before upsampling are the same for all of them up to the rounding of their inverse DCT. "Not compared" lists the paths not measured.

### The JPEG decoder

`src/baseline.rs` computes what libjpeg-turbo 2.1.5 computes in its default path, the one Pillow uses: the accurate integer inverse DCT, smooth ("fancy") chroma upsampling and no scaling. Each step follows one libjpeg-turbo routine, with its constants and its rounding:

| Step | libjpeg-turbo routine |
|---|---|
| Dequantisation and inverse DCT | `jpeg_idct_islow` in `jidctint.c` |
| Range limit | the table of `prepare_range_limit_table` in `jdmaster.c` |
| Chroma upsampling | `h2v1_fancy_upsample`, `h2v2_fancy_upsample` and `h1v2_fancy_upsample` in `jdsample.c`, and its plain `h2v1_upsample` and `h2v2_upsample` for chroma at most 2 samples wide, as `jinit_upsampler` picks them. The row above the first and the row below the last are those rows themselves, as `jdmainct.c` sets them (`make_funny_pointers`, `set_bottom_pointers`), and no upsampler reads a sample past the component's own width or height |
| Colour conversion | `ycc_rgb_convert` with the tables of `build_ycc_rgb_table` in `jdcolor.c`, and `rgb_rgb_convert` for a file coded as RGB; grey is copied |

The walk reads every Huffman code of the scan and checks the coefficients of every block the scan codes against the bounds below. The decoder then reads the scan a second time, one row of MCUs after another, and holds three rows of MCUs per component, never the coefficients of the whole image. libjpeg-turbo's source was read to write it; none of it is in the crate or its build.

The crate is under the repository's panic lints (`docs/engineering.md`): outside tests, no index, slice, arithmetic or cast may panic or wrap. The decoder keeps libjpeg-turbo's arithmetic without wrapping any of it, because `jidctint.c` computes in 64-bit `JLONG` and never relies on a wrap: each value a 16-bit bound applies to is narrowed into an `i16`, which is the bound check itself, so the sums and products after it start from 16-bit inputs, stay below 2^40, and are checked where the compiler cannot drop the check. The colour tables are built at compile time, where an overflow fails the build. Sizes compared against the limits saturate, which every limit refuses. A state the walk rules out (a missing component, buffer or row, rows of another length than the plan, or a refusal from the decoder after the walk accepted the file) returns `Refusal::Defect` (decision 24) instead of a default; the property tests and the fuzz target check that no input gets it. One lint has one exception, in `src/table.rs`: a byte indexes a table of 256 entries, which no type shows the compiler.

### Samplings

The walk accepts a sampling when luma has the largest factors, both chroma components have the same ratio to luma, that ratio is 1 or 2 each way, and an MCU holds at most 10 blocks, as libjpeg requires:

| Luma over chroma | Examples | libjpeg-turbo routine | Walk |
|---|---|---|---|
| Grey | any factors | none | Accepts |
| 1 each way | 4:4:4, and equal factors for all three, such as 2x1 | `fullsize_upsample` | Accepts |
| 2 across | 4:2:2; Y 4x1 with chroma 2x1 | `h2v1_fancy_upsample`, or `h2v1_upsample` for chroma at most 2 samples wide | Accepts |
| 2 across and down | 4:2:0 | `h2v2_fancy_upsample`, or `h2v2_upsample` for chroma at most 2 samples wide | Accepts |
| 2 down | 4:4:0; Y 1x4 with chroma 1x2; Y 2x2 with chroma 2x1 | `h1v2_fancy_upsample` | Accepts |
| 3 or 4 | 4:1:1, 4:1:0, Y 3x1 with chroma 1x1 | `int_upsample`, which repeats samples | Refuses: one more routine to keep exact, for samplings phones and Pillow do not write |
| Other | chroma components at different ratios, such as Y 2x2 with Cb 1x2 and Cr 2x1; chroma finer than luma; factors that do not divide luma's | different routines; libjpeg refuses some | Refuses |

The reason given is "a JPEG chroma sampling other than 4:4:4, 4:2:2, 4:2:0 and 4:4:0".

### Bounds

libjpeg-turbo computes the inverse DCT one way in C and another in its SIMD routines. libjpeg-turbo's SIMD routines hold values in 16-bit lanes: their multiplications and sums wrap there, and their narrowing steps saturate, where the C routine keeps 32 bits and masks only its output into the range-limit table. The x86 routines multiply and add with `pmullw` and `paddw` and narrow with `packssdw` after the first pass and `packsswb` at the output. The Arm Neon routine (`simd/arm/jidctint-neon.c`) multiplies, adds and shifts with `vmul_s16`, `vadd_s16` and `vshl_n_s16`, which wrap, narrows the first pass with `vrshrn_n_s32`, and narrows the second with `vaddhn_s32` and `vqrshrn_n_s16`, which saturates to the output range. Inside the bounds below every path is exact: the C code, the SIMD code and the crate agree on a block while its values stay inside them. The walk refuses as malformed a block outside any of them, dummy blocks of the last MCUs included, with a reason that names the bound:

- **The DC coefficient**, after prediction, from -1024 to 1023 ("a JPEG DC coefficient outside the range of 8-bit samples"). The forward DCT of 8-bit samples, shifted to -128 to 127, gives a DC of an eighth of the sum of the 64 samples, so -1024 to 1016, and the standard codes DC differences of up to 11 bits (table F.1). The bound is stricter than exactness needs: a DC of 1120 with a table entry of 1 is refused, while a DC of 560 with an entry of 2, the same dequantised value and the same pixels, is accepted.
- **Each dequantised coefficient**, the coefficient times its table entry, from -32768 to 32767 ("a JPEG coefficient that leaves 16 bits when dequantised"). The SIMD routines multiply in 16-bit lanes (`pmullw`). Table entries must be 1 to 32767: the standard forbids 0, and libjpeg-turbo's SIMD build holds entries as signed 16-bit numbers (`ISLOW_MULT_TYPE` is `short`), so it reads 32768 and above as negative.
- **The sums the inverse DCT forms in 16 bits**, in0 + in4, in0 - in4, in7 + in3 and in5 + in1 in both passes, and the outputs of the first pass, from -32768 to 32767 ("a JPEG block whose inverse DCT leaves 16 bits"). The x86 routines add them with `paddw` and pack the first pass with `packssdw`; Neon adds them with `vadd_s16` and narrows the first pass with `vrshrn_n_s32`.
- **The outputs of the second pass**, before the range limit, from -512 to 511 ("a JPEG block whose samples leave the range where libjpeg clamps them"). The C routine looks an output `x` up as `range_limit[x & RANGE_MASK]`, with `RANGE_MASK` 1023, in the table that `prepare_range_limit_table` builds. That table clamps `x` to 0 to 255 after the level shift for `x` from -512 to 511 and wraps outside it, so 512 shows as black; the SIMD routines saturate instead.

Pillow's output at its defaults stays far inside; libjpeg's own encoder with the standard tables scaled by 400% (about quality 12), unclamped 16-bit tables as it writes them when baseline is not forced, and RGB coding wrote 2, 4 and 8 of 600 hostile pictures of saturated colours past the output bound, in three patterns, which are refused; with YCbCr coding it wrote none of 600 in each. Across Pillow's output at every quality from 1 to 100, with each subsampling and with and without optimised tables, on six pictures with hard edges (text, a checkerboard, blocks of colour, the primaries, noise and a gradient), the largest dequantised coefficient was 1,024 of 32,767, the largest 16-bit value 6,808 of 32,767, and the largest output of the second pass 376 of 511, a margin of 135.

The output bound implies the 16-bit bounds. The second pass is a scaled orthonormal 1-D transform: an output is sqrt(8) times the inverse DCT of a row w of first-pass outputs, divided by 32. In fixed point, with the constants of `jidctint.c`, the singular values of that transform lie within 0.008% of 2^13 times sqrt(8). An output from -512 to 511 means that the sum it is descaled from is below 512.5 times 2^18 in magnitude, so the 2-norm of a row w is at most 16,402, and so is every first-pass output; a second-pass sum of two of them is at most sqrt(2) times that, 23,195. By Parseval over the columns, with the first pass's rounding, the dequantised coefficients of a block have a 2-norm of at most 4,101, and a first-pass sum of two of them is at most 5,800. All are below 32,767, so a block that breaks the lane or the dequantised bound breaks the output bound too, and those two checks change only which reason a refused block gets. They stay, because they are cheap and tested, and a second line if this proof has a gap. The DC bound is not implied: it bounds the coefficient before dequantisation.

The walk skips the transform for a block whose dequantised magnitudes sum to at most 1536, which cannot reach any bound (`SMALL` in `src/baseline.rs`). The decoder runs the full transform on every real block and checks the bounds again, but the walk has refused any file that breaks one before the decoder allocates.

### The comparison

`tests/fixtures/sweep.py` writes JPEG files, has the crate decode each (the ignored test `reference::sweep`) and compares the result with Pillow 12.1.1, which decodes with libjpeg-turbo 2.1.5. Pillow's decoder (`JpegDecode.c`) changes the DCT method and the upsampling only in draft mode and scales only when asked; the comparison asks for neither, so Pillow runs libjpeg-turbo's default path. Every file the crate accepts must decode to Pillow's pixels byte for byte, and every file the sweep expects the walk to refuse must be refused, for the expected reason where it names one.

The sweep, on 2026-12-16: 20,539 files. The crate accepted 17,473, each equal to Pillow, and refused 3,066, each as expected. The files: every sampling of the table above, accepted and refused, at every size from 1 by 1 to 20 by 20 and at 11 larger sizes up to 301 by 17 and 199 by 151, with the padding of edge blocks as encoders write it, hostile and random; restart intervals of 1, 2, 3 and 7 MCUs, with fill bytes before the markers; 16-bit tables; extended sequential (SOF1) frames; component identifiers with and without JFIF and Adobe segments; EXIF orientations 1 to 8; Pillow's output as above, also in grey and as RGB; and blocks just inside and just outside each bound.

A differential fuzz (`sweep.py fuzz`) ran for 25 minutes on 2026-12-16, with seed 20261216, on 81,000 random files: Pillow's output at random sizes, qualities and subsamplings, and files from the small encoder with random samplings, tables, padding, restart intervals and coefficients pushed towards the bounds. The crate accepted 43,213, each equal to Pillow, and refused 37,787. No file decoded otherwise.

`src/reference.rs` keeps 235 cases, with a hash of Pillow's pixels for each, as a test that needs no Pillow; `tests/fixtures/make_reference.py` made them and writes `reference.txt` again byte for byte. They include every accepted sampling at small and odd sizes, 20 restart intervals whose markers wrap from RST7 to RST0, and the same file numbered on past RST7, which is refused, narrow images at the boundary of libjpeg's plain upsampling, and the files just inside and just outside each bound.

### Equality with the earlier code

Bringing the crate under the panic lints rewrote every module, and was to change no output byte. On 2026-12-16 a harness outside the repository built the code before the rewrite and after it side by side, with overflow checks and debug assertions on, ran both on the same files and compared the verdict, the reason of each refusal, the size, every decoded byte, the hints and the preview:

| Files | Count | Accepted | Equal in every byte | Refused for the same reason | Differences |
|---|---|---|---|---|---|
| JPEGs from a generator | 1,200,000 | 830,345 | 830,345 | 369,655 | 0 |
| Those cut at every offset (one in 200) | 4,228,738 | 0 | 0 | 4,228,738 | 0 |
| Those with random bytes changed | 1,200,000 | 85,446 | 85,446 | 1,114,554 | 0 |
| JPEG, PNG and WebP files of the sweep and the reference test | 37,803 | 27,289 | 27,289 | 10,514 | 0 |
| The same with `max_frames` 4 | 37,803 | 27,471 | 27,471 | 10,332 | 0 |
| Those cut, at every offset for one small file in 25 and at 32 random ones otherwise | 2,389,210 | 0 | 0 | 2,389,210 | 0 |
| Those with random bytes changed, 20 each | 756,060 | 75,386 | 75,386 | 680,674 | 0 |
| All | 9,849,614 | 1,045,937 | 1,045,937 | 8,803,677 | 0 |

The generator writes every sampling, accepted and refused, at sizes from 1 by 1 up and around multiples of the MCU; restart intervals with fill bytes; tables of every shape it allows, optimal and near the standard ones, 8 and 16 bits; coefficients at and just inside the DC range, the dequantised bound, the 16-bit sums and the output span, and one in seven files hostile; JFIF and Adobe segments, SOF1 frames and EXIF orientations. The other files are those `tests/fixtures/sweep.py` and `make_reference.py` write, and PNGs and WebPs of each kind "Other kinds of file" lists. No file panicked, and none got either refusal that then marked a defect of the crate. Pillow 12.1.1 decoded one accepted JPEG in four of the run, 259,841 files, to the same pixels as the crate, with no failure.

Review round 1 of the rewrite ran its own generator over 95 million files with 0 differences. Its fixes changed the decoder's kernels for speed and gave defects a refusal of their own, `defect`. On 2026-12-16 a second harness compared the code before the rewrite (a5e80c9) with the code after the fixes, once in a release build and once with overflow checks and debug assertions on, each with seeds of its own. It compared the same as above, and counted a `defect` refusal as a difference:

| Files | Release build | Accepted | Differences | Checked build | Accepted | Differences |
|---|---|---|---|---|---|---|
| JPEGs from a generator | 999,996 | 218,291 | 0 | 999,996 | 218,118 | 0 |
| Those cut at a random offset, twice each | 1,999,992 | 0 | 0 | 1,999,992 | 0 | 0 |
| Those with 1 to 3 random bytes changed, twice each | 1,999,992 | 84,292 | 0 | 1,999,992 | 83,970 | 0 |
| JPEG, PNG and WebP files of the sweep and the reference test, PNGs of every colour type, bit depth and interlacing, and WebPs of each kind, with `max_frames` 1 and 4 | 3,368 | 3,156 | 0 | 3,368 | 3,156 | 0 |
| Those cut at a random offset, 200 times each | 673,600 | 0 | 0 | 673,600 | 0 | 0 |
| Those with 1 to 3 random bytes changed, 200 times each | 673,600 | 58,694 | 0 | 673,600 | 58,789 | 0 |
| All | 6,350,548 | 364,433 | 0 | 6,350,548 | 364,033 | 0 |

This generator writes every sampling, accepted and refused, at sizes from 1 by 1 to 24 by 24, around multiples of the MCU up to 770, from 25 by 25 to 400 by 400, and strips of 1 to 4 pixels by 100 to 1,500, which reach every remainder of the preview's boxes; restart intervals; Huffman tables built for the data and skewed ones, so that codes of 1 to 16 bits take both the table lookup and the longer path; blocks of DC terms only, of low frequencies, sparse and noise, and blocks on both sides of each bound; and padding blocks that are hostile in one file in seven. No file panicked. Pillow 12.1.1 then decoded 25,000 JPEGs that the code after the fixes accepted, 9,946 grey and 15,054 in colour, to the same pixels as the crate.

Review round 2 changed the reader of Huffman codes longer than 9 bits and the verdicts on animations (decision 6). On 2026-12-17 a third harness compared a5e80c9 with the code after those fixes, once in a release build and once with overflow checks and debug assertions on, each with seeds of its own, and compared the same as above. Its JPEG generator writes the samplings under "Samplings" and refused ones, at sizes from 1 by 1 to 199 by 199 and strips of 1 to 4 pixels by 100 to 600, restart intervals, coefficients from DC terms only to noise past the bounds, and Huffman tables of five kinds: built for the data, with a code of every length from 10 to 16 bits, with every AC code 10 to 16 bits long so that most codes take the longer path, limited to 10 bits, and damaged after the scan was written; one file in five is changed or cut. It also writes PNGs and WebPs, and WebP animations and APNGs of one to three frames, with and without alpha, with blending on and off, at `max_frames` 1 to 4. A difference that decision 6 makes on purpose counts apart: an animation refused at `max_frames` 1, and a WebP frame that blends with alpha refused under a raised limit. Every other difference, and any `defect` or failed preview, would count as one:

| Files | Release build | Accepted | Refused by decision 6 | Other differences | Checked build | Accepted | Refused by decision 6 | Other differences |
|---|---|---|---|---|---|---|---|---|
| JPEGs from the generator | 2,334,005 | 1,423,362 | 0 | 0 | 2,332,686 | 1,422,891 | 0 | 0 |
| Those with a Huffman table damaged | 778,168 | 113,153 | 0 | 0 | 778,958 | 113,727 | 0 | 0 |
| Those with bytes changed, inserted or cut | 777,982 | 69,831 | 0 | 0 | 777,474 | 69,514 | 0 | 0 |
| Still PNGs, one in three changed | 161,748 | 105,299 | 0 | 0 | 162,081 | 105,571 | 0 | 0 |
| Still WebPs, one in three changed | 161,515 | 115,662 | 0 | 0 | 161,210 | 115,839 | 0 | 0 |
| WebP animations, one in five changed | 593,361 | 112,780 | 248,643 | 0 | 593,455 | 112,463 | 248,723 | 0 |
| APNGs, one in five changed | 593,221 | 235,513 | 73,829 | 0 | 594,136 | 235,720 | 74,228 | 0 |
| All | 5,400,000 | 2,175,600 | 322,472 | 0 | 5,400,000 | 2,175,725 | 322,951 | 0 |

The accepted counts are the code after the fixes. Of the files refused by decision 6, the code before accepted 274,419 in the release build and refused the rest for another reason; in the checked build it accepted 237,836, panicked inside image-webp's blend on 37,159 and refused the rest. No file panicked in the code after the fixes. Pillow 12.1.1 decoded 20,000 JPEGs of the release run that the code after the fixes accepted, 6,470 grey and 13,530 in colour, to the same pixels as the crate.

### Other kinds of file

| Kind | Against Pillow | What the walk does |
|---|---|---|
| JPEG with restart intervals, also with fill bytes before the markers | equal | Accepts |
| JPEG coded as RGB, with the identifiers `R`, `G`, `B`, as Pillow writes it with `keep_rgb` | equal | Accepts |
| JPEG with EXIF orientation 1 to 8 | the same pixels, turned as Pillow's `exif_transpose` turns them | Accepts, applies the orientation |
| JPEG progressive | not decoded | Refuses, malformed (decision 17) |
| JPEG sequential of more than one scan, such as one scan per component | not decoded: the decoder reads one scan with every component | Refuses, malformed |
| JPEG scan whose components are out of the frame's order | libjpeg refuses it | Refuses, malformed |
| JPEG of three components whose headers readers take for different colour codings: the identifiers `R`, `G`, `B` with a JFIF header or an Adobe transform other than 0, or other identifiers with an Adobe transform other than 1 | libjpeg chooses by its own rules (`jdapimin.c`), other readers by theirs | Refuses, malformed |
| JPEG of four components, CMYK or YCCK | viewers convert it with the embedded profile, which the hub does not apply | Refuses, malformed |
| JPEG application segment after the frame header | libjpeg reads it up to the scan; the walk takes the orientation, the profile and the colour transform only from before the frame header | Refuses, malformed |
| JPEG quantisation table or restart interval after the scan, or a second restart interval | no encoder writes them | Refuses, malformed |
| PNG of colour types 0, 2, 3, 4 and 6 at every bit depth they allow, interlaced or not, with `tRNS` | equal, against the specification where Pillow is wrong | Accepts |
| PNG with `sRGB`, `cHRM`, `iCCP`, a `gAMA` near sRGB's or a `cICP` that names sRGB | equal: Pillow does no colour management either | Accepts, see below |
| APNG whose image data is its first frame | equal, first frame | Accepts when `max_frames` is 2 or more |
| APNG whose image data is not a frame | the decoder gives the image data, which APNG viewers skip | Refuses, malformed |
| WebP lossy, lossy with alpha (lossless or raw, every filter), lossless, lossless with a palette of 2, 3, 4, 16 or 17 colours and with its transforms, at quality 30 to 100 and sizes from 1 by 1 | equal | Accepts |
| WebP animation, lossy or lossless, with alpha, each frame with blending off or without alpha | equal, first frame | Accepts when `max_frames` is 2 or more |
| WebP animation with a frame that blends with alpha, such as the second frame of a lossless animation libwebp writes | not decoded: image-webp 0.2.5 cannot always blend it | Refuses, malformed (see "Limits") |

The PNG and WebP rows come from an earlier run of the same comparison, with libwebp 1.5.0. Two things Pillow gets wrong, so these cases are checked against the PNG specification instead: a `tRNS` value in a grey PNG of 2 or 4 bits, which Pillow compares with the samples scaled to 8 bits, and in a 16-bit PNG, which Pillow compares after cutting the samples to 8 bits. Pillow also turns 16-bit grey into 8 bits by cutting at 255 rather than by scaling; the crate keeps the high byte, as libpng's `png_set_strip_16` does.

### Not compared

- **Browsers themselves.** Pillow stands in for them. Firefox and Chrome set libjpeg-turbo's default path (`JDCT_ISLOW`, fancy upsampling). Chrome also decodes to YUV planes and upsamples and converts colour on the GPU when the whole file has arrived and no decode-time colour transform is needed, and it decodes at a reduced scale under its memory limit. Android scales by DCT when asked for a subsampled bitmap. How far those paths differ from the hub was not measured.
- **Viewers with another upsampler or decoder.** A viewer with another upsampler can differ by more than rounding: one that repeats chroma samples instead of smoothing them differs by up to a quarter of the chroma step between neighbouring samples, about 113 levels of blue on a hostile file. How far Apple's ImageIO and GPU conversion differ was not measured.
- **Other versions of libjpeg-turbo.** Its change log up to 2.1.5 names two changes to what the decoder computes for an accepted sampling, both for 4:4:0: 1.5.1 added smooth upsampling for it, where earlier versions repeated each chroma row, and 2.0.3 changed its rounding to alternate as 4:2:2's does, by at most 1 level. So against 2.0.0 to 2.0.2 the hub differs by rounding, and against versions before 1.5.1 (2016) by up to a quarter of the chroma step (decision 23). From 2.1.5 to 3.2.1, and the main branch, which names itself 3.2.2 and has no release tag yet, the 8-bit path of `jidctint.c`, `jdsample.c`, `jdcolor.c`, `jdcolext.c`, `jdmainct.c`, `jdapimin.c` and `prepare_range_limit_table` in `jdmaster.c` computes the same: the diffs rename types for the 12- and 16-bit builds, add a scaling factor for 12-bit output only, add lossless paths and move the SIMD dispatch (read on 2026-12-16). 3.2 adds RISC-V Vector routines, which were not read.
- **JPEG files written by phone cameras and editors**, which use the same samplings and tables; PNG `sBIT` and `bKGD`, which viewers ignore for display; and animation frames after the first, which the hub decodes to check but never scans (decision 6). Colour management is not compared; see below.

### Colour management

The crate reads every pixel as sRGB and ignores `gAMA`, `cHRM`, `cICP` and ICC profiles (decision 9). Browsers apply them, so a file can show viewers another picture than the hub sees. The walk refuses the cheap routes to that (decision 20):

- an ICC profile, in any format, whose device class is not a display (`mntr`), or that holds a lookup table or another transform browsers apply in preference to the matrix: `A2B0` to `A2B2`, `B2A0` to `B2A2`, `B2D0` to `B2D3`, `D2B0` to `D2B3`, `gamt`, `pre0` to `pre2` and `cicp`;
- a PNG `cICP` chunk other than BT.709 or unspecified primaries, the sRGB or unspecified transfer function, the RGB matrix and full range, so PQ, HLG, other primaries and narrow range are refused;
- a PNG `gAMA` outside 1/2.5 to 1/1.8 (40000 to 55556). Between those, a tone moves by at most 19 levels against the sRGB curve the hub assumes. Browsers ignore `gAMA` when the PNG holds `sRGB`, `iCCP` or `cICP`, so the bound is stricter than they need there.

Routes left open: the matrix columns and tone curves of a display profile, which can swap primaries or make levels the hub sees as near black show bright; and PNG `cHRM`, which can move the primaries. A Display P3 photo uses such a profile: it looks slightly less saturated to the hub than to a viewer, and is accepted.

## Refusals

`Refusal::code()` gives a stable code. The texts of `Display` may change.

| Code | When |
|---|---|
| `type_mismatch` | The bytes do not start like the declared type |
| `unsupported_type` | HEIC, and AVIF without a decoder for it |
| `over_limit` | Above one of the limits below, including the bytes of accepted metadata. The variant names which |
| `truncated` | The bytes end before the image does, including a cut inside the signature; a JPEG scan ends before its last block; or a PNG stream gives fewer rows than its frame |
| `trailing_data` | Bytes follow the end of the image |
| `malformed` | Anything else that does not parse or decode, including a WebP bitstream whose size differs from its canvas or frame, a broken EXIF block or ICC profile, bytes in either that nothing refers to, an EXIF pointer that occurs twice or is not one offset, an EXIF tag that occurs twice in a directory, an accepted EXIF tag of the wrong type or count, bytes after the end of an EXIF text, data after the last block of a JPEG scan, a restart marker out of place, a progressive JPEG ("a progressive JPEG, which the hub does not accept"), a JPEG of more than one scan, a JPEG sampling the decoder does not compute, a JPEG block outside the bounds of the decoder, a second or late restart interval, a JPEG of four components, a kind of JPEG or APNG under "Pixels as viewers show them", an ICC tag that occurs twice, an ICC profile other than a display profile or with a lookup table, a PNG `gAMA` far from sRGB's, a PNG `cICP` other than sRGB, a second image chunk or stream, a segment or chunk longer than its fields, a WebP pad byte other than 0 or extended-header flags that differ from the chunks, a WebP animation frame that blends with alpha (see "Limits"), and a reserved JPEG marker |
| `unsupported_orientation` | A PNG or WebP with an EXIF orientation other than 1 |
| `location_metadata` | EXIF GPS data beyond the GPS version |
| `personal_metadata` | An EXIF or ICC tag outside the accepted lists, a refused EXIF field, an EXIF or JFIF thumbnail, XMP, IPTC, a PNG `Author` text, or any metadata block outside the lists under "Metadata". The variant names which |
| `not_decoded` | Not a verdict on the image: the caller's AV1 decoder gave no whole picture. It may have been out of memory or time, or the stream may be broken: the crate cannot tell. The caller keeps no verdict |
| `defect` | Not a verdict on the image: the crate met a state no input should reach, a defect of the crate (decision 24). The caller answers it as an internal error, logs the detail and keeps no verdict, as for a panic |

## Metadata

Each walk accepts a short list of blocks and refuses every other block as `personal_metadata` with the kind `unchecked`, because the hub cannot tell what an unknown block holds. Where the walk recognises a refused block, it gives its own kind instead.

| Type | Accepted | Refused with their own kind |
|---|---|---|
| JPEG | APP0 `JFIF\0` without a thumbnail, APP1 starting with exactly `Exif\0\0`, APP2 `ICC_PROFILE\0`, APP14 `Adobe` once, all before the frame header; comments anywhere | APP0 `JFXX\0` and a JFIF thumbnail (`thumbnail`), APP1 XMP and XMP extension (`xmp`), APP13 `Photoshop 3.0\0` and `Adobe_Photoshop2.5:` (`iptc`) |
| PNG | The critical chunks, `tRNS`, `iCCP`, `sRGB`, `gAMA`, `cHRM`, `cICP`, `pHYs`, `sBIT`, `bKGD`, `eXIf`, the text chunks, and `acTL`, `fcTL` and `fdAT` for APNG | Text with the keyword `Author` (`owner`), `XML:com.adobe.xmp` (`xmp`) or `Raw profile type` followed by `xmp`, `iptc` or `8bim`, in any case; `Raw profile type` with any other suffix (`unchecked`) |
| WebP | `VP8 `, `VP8L`, `VP8X`, `ALPH`, `ANIM`, `ANMF`, `ICCP`, `EXIF`; inside a frame, only `VP8 `, `VP8L` and `ALPH` | `XMP ` (`xmp`) |

JPEG markers other than the frame headers, tables, restart interval, scans, application segments and comments are refused as malformed. Our composer must write only accepted blocks: it drops gain maps before encoding (`Bitmap.setGainmap(null)` on Android) and writes JPEG, because iOS PNG output can hold `iDOT`, which is refused. "What the composer must do" lists every requirement.

Every accepted block counts towards `max_metadata_bytes`, 64 KiB by default, as stored in the file: the EXIF block, the ICC profile (compressed, in a PNG), JPEG comments and PNG text chunks. The hub does not decode these bytes, so the limit bounds what they can carry.

### EXIF

The EXIF reader reads the first directory, every directory on its next-directory chain, and the EXIF, GPS and interoperability directories wherever they are pointed to, at most 8 in all, none twice. Each of the three pointers may occur once in the block, as one offset. The EXIF, GPS and interoperability directories must have 0 in their next-directory field, since readers do not follow it there. The reader follows no other pointer: a SubIFD pointer, for one, is refused as `unchecked`.

Every tag in those directories must be on the list below, with one of the types the list gives, and at most once in its directory; any other tag is refused. A tag whose count the EXIF standard fixes, such as the orientation (1) or `ExifVersion` (4), must have exactly that count; any other tag at least the list's minimum, 1 for all but `SubjectArea`, and at most its bound. A GPS directory with any tag beyond the version is `location_metadata`. Every byte of the block must belong to the header, a directory or the value of an accepted tag, apart from up to 3 bytes of padding after each, so the block cannot carry a file in bytes nothing refers to. Text ends at its first NUL, and only NULs may follow it up to the count. A value of up to 4 bytes sits in its entry, and the bytes it leaves there must be 0. Only the first directory's orientation counts.

Files written by cameras and editors can break these rules, with a tag off the list or a count the list does not allow; the hub then refuses them. The rules are built for the composer's own output.

The list is a decision for the owner (decision 15). The reasons:

| Tags | Passes because |
|---|---|
| `ImageWidth`, `ImageLength`, `Orientation`, `XResolution`, `YResolution`, `ResolutionUnit`, `YCbCrPositioning`, `ExifVersion`, `ComponentsConfiguration`, `FlashpixVersion`, `ColorSpace`, `PixelXDimension`, `PixelYDimension` | They describe the pixels and say nothing about a person. Phones and plain encoders write them |
| `Make`, `Model`, `Software`, `LensMake`, `LensModel`, at most 256 bytes each, once per directory | They name a kind of device or program, which many people share. The serial numbers that tell one device from another are refused. `Software` can hold any short text |
| `DateTime`, `DateTimeOriginal`, `DateTimeDigitized`, `OffsetTime`, `OffsetTimeOriginal`, `OffsetTimeDigitized`, `SubSecTime`, `SubSecTimeOriginal`, `SubSecTimeDigitized` | When the photo was taken. The offsets give the time zone, a coarse hint of where. A creator may want the date on the file, and the composer can leave it out; refusing it would refuse most phone photos that kept their EXIF |
| `ExposureTime`, `FNumber`, `ExposureProgram`, `PhotographicSensitivity`, `SensitivityType`, `ShutterSpeedValue`, `ApertureValue`, `BrightnessValue`, `ExposureBiasValue`, `MaxApertureValue`, `MeteringMode`, `LightSource`, `Flash`, `FocalLength`, `SubjectArea`, `SensingMethod`, `SceneType`, `CustomRendered`, `ExposureMode`, `WhiteBalance`, `DigitalZoomRatio`, `FocalLengthIn35mmFilm`, `SceneCaptureType`, `LensSpecification` | Camera settings, numbers only, each with a fixed count except `PhotographicSensitivity` (1 or 2) and `SubjectArea` (2 to 4) |
| `ImageDescription`, `Copyright`, `UserComment` | Free text, which the hub cannot judge (decision 4). Bounded only by `max_metadata_bytes` |
| The EXIF, GPS and interoperability pointers; in the interoperability directory, `InteroperabilityIndex` and `InteroperabilityVersion`; in the GPS directory, `GPSVersionID` | Structure, followed and checked as above |

Tags the reader names when it refuses them:

- `Artist`, `CameraOwnerName`, `Photographer`, `ImageEditor`, and `XPAuthor` and `XPComment`, which Windows Explorer writes from a file's Authors and Comments fields (`owner`);
- `BodySerialNumber`, `LensSerialNumber`, the DNG `CameraSerialNumber` and `ImageUniqueID` (`serial_number`);
- `MakerNote` (`maker_note`);
- `XMLPacket` (`xmp`), and `IPTC-NAA` and the Photoshop image resources (`iptc`);
- `StripOffsets`, `TileOffsets` and `JPEGInterchangeFormat` with its length, which locate a thumbnail (`thumbnail`).

Every other tag, such as `HostComputer`, `XPSubject` or a private tag, is `unchecked`.

### ICC profiles

The walk assembles a JPEG profile from its APP2 pieces, numbered from 1 to their count, and inflates a PNG `iCCP` profile within the metadata limit. It then checks the header and the tag table, not the tags' data: the size field equals the profile's length, the reserved header bytes are zero, every tag lies inside the profile, tags overlap only by sharing the same data, and no byte lies outside the header, the table and the tags beyond 3 bytes of padding after each. Only the tags of the ICC specification pass (ICC.1:2022, and the version 2 tags of ICC.1:2001-04); the `meta` tag, a dictionary of free keys and values, and private tags such as Apple's `mmod` are `unchecked`. Each tag that holds text (`desc`, `cprt`, `dmnd`, `dmdd`, `vued`, `scrd`, `targ`, `pseq`, `psid`, `crdi`) may hold at most 4096 bytes. The device class must be a display (`mntr`), and the tags that transform colours other than by a matrix and tone curves are refused, as listed under "Colour management".

Profiles checked against this walk with the default limits: of the 14 profiles that ship with Ghostscript, the 10 display profiles pass, RGB and grey; three are refused for their class (CMYK, Lab, grey to black) and the default CMYK profile, at 187 KB, for the metadata limit. The 38 profiles that ship with colord are all refused: each holds a `meta` dictionary, most hold copyright and device texts in many languages, 4.5 to 20 KB per tag, and some are above the metadata limit or not display profiles. The sRGB profile that Little CMS 2.17 builds passes, in a PNG and in a JPEG. None of these 52 profiles lists a tag twice, which the walk refuses; 40 share data between tags, which it allows. The profiles that phones and editors embed were not checked; see "What the composer must do".

The specification requires `desc` and `cprt`, so they cannot be refused: their text passes within that bound, and can name a person, as can `dmnd` and `dmdd`, the device maker and model.

### What an accepted image can still carry

The hub decodes every pixel and parses the structure above, but some bytes it accepts without decoding, and some accepted data can describe a person.

Bytes the hub does not decode:

- **Accepted metadata, up to `max_metadata_bytes` (64 KiB) together**: the values of accepted EXIF tags, the data of ICC tags, JPEG comments and PNG text chunks. Free text passes as it is; any bytes can sit in it.
- **JPEG coding tables, up to 64 KiB together**: a Huffman table's symbols, up to 256 a table, and a quantisation table's values can be any bytes, also in tables no scan uses; only a DC table the scan selects is limited to symbols from 0 to 15.
- **Slack inside WebP image data**, up to the input limit: a `VP8 ` chunk's last partition, a `VP8L` chunk or a lossless `ALPH` chunk can hold bytes after the end of the data the decoder reads. The walk reads only the headers of these bitstreams.
- **Small fixed fields, order and padding**: up to 7 padding bits after each JPEG scan or restart interval, any number of 0xFF fill bytes before a JPEG marker, up to 3 bytes of padding in EXIF and ICC structures, NUL bytes after an EXIF text up to its count, the order of the entries in an EXIF directory (the reader does not require ascending tags, which some writers do not keep) and of the directories and values in the block, the numbers in accepted EXIF tags, fixed header fields such as the density of a JFIF header, the version and flags of an Adobe segment, the component identifiers of a JPEG frame other than `R`, `G`, `B`, the values of PNG `sRGB`, `pHYs`, `gAMA`, `cHRM`, `cICP`, `sBIT` and `bKGD`, the profile ID, date and creator of an ICC profile, the version, display and scaling bits of a `VP8 ` frame header, the alpha hint of a `VP8L` header, the alpha flag of a WebP extended header for an image without alpha data, the preprocessing hint of an alpha header, the background colour and loop count of a WebP animation and the duration, blending and disposal bits of each frame, and palette entries no pixel uses.
- **The pixels themselves**: they are decoded, but their values can hide data that a decoder cannot see.
- **A picture held only in the alpha channel**: the hints and the preview composite over the dominant colour, but the fingerprints are taken over white and over black, or a list of known pictures would miss a picture drawn in transparency alone.
- **Frames after the first**, when `max_frames` allows them: they are decoded but never reach the scan (decision 6).
- **What colour data leaves open**: a display profile's matrix and curves, and PNG `cHRM` (see "Colour management").

Data that can describe a person:

- the date, time and time zone of the photo, the make and model of the camera and lens, and the software, from EXIF;
- free text in EXIF (`ImageDescription`, `Copyright`, `UserComment`), JPEG comments, PNG text other than `Author`, and the ICC description, copyright and device texts;
- what the picture shows.

## Limits

The walk checks width, height, the frames of an animation and the metadata as it reads them; a WebP's width and height come from its extended header or, in a simple WebP, from its bitstream header. Pixels, total pixels, decoded bytes and the single frame of a still image are checked after that, before any pixel is decoded. A JPEG has one frame, and the frame header settles its size and the decoder's layout, so the walk checks all of these there, before it reads the scan: a scan of the largest size takes seconds to read.

| Limit | Default | Why |
|---|---|---|
| `max_input_bytes` | 64 MiB | A 50-megapixel phone JPEG at high quality is of the order of 20 MB, and the composer uploads a cropped, re-encoded image. The protocol allows originals up to 4 GiB for video, which this crate never sees |
| `max_width`, `max_height` | 16384 | The largest texture size of current phone GPUs, so a viewer could not show a wider image as one texture anyway. A still WebP cannot be larger. A JPEG wider or taller than 65,500 pixels is refused whatever the limit, since libjpeg-turbo refuses it |
| `max_pixels` | 2^26, about 67 million | Covers the 48 and 50 megapixel sensors of current phones with room to spare |
| `max_total_pixels` | 2^26 | The pixels of all frames together, so raising `max_frames` does not multiply the work. With `max_frames` at 1 it equals `max_pixels` |
| `max_decoded_bytes` | 512 MiB | 2^26 pixels at 4 bytes is 256 MiB, and a lossy WebP needs more for its planes. The hub runs only a few decodes at once |
| `max_frames` | 1 | 0 refuses every image. 1 accepts still images and refuses every animation, a WebP with an `ANIM` chunk or a PNG with an `acTL` chunk, whatever its number of frames, also 1: the walk refuses it at that chunk, before a decoder reads a frame. 2 or more accepts animations of up to that many frames. See decisions 6 and 14. Frames after the first are decoded but never reach the scan, so raising it lets them through unscanned, and it hands WebP frames to image-webp's compositing, see below |
| `max_metadata_bytes` | 64 KiB | Bounds what accepted metadata can carry, see "Metadata". A phone's EXIF block takes 1 to 3 KB without its thumbnail, an ICC profile 0.5 to 4 KB; a printer profile with lookup tables takes about 120 KB and is refused |

Raising `max_frames` above 1 hands WebP animations to image-webp 0.2.5, which composites each frame onto its canvas (`read_frame` in `decoder.rs`, `composite_frame` in `extended.rs`). It blends a frame over the canvas when the frame's blending bit is on and the frame has alpha, which for image-webp means a `VP8L` chunk or an `ALPH` chunk. Its blend (`alpha_blending.rs`) fails the `debug_assert!` at line 23 in one case: a pixel of alpha 1 with a colour channel of 255 over a canvas pixel of alpha 0, whatever the canvas colour. A check of every source alpha from 1 to 254 (0 and 255 skip the blend), every canvas alpha and every pair of channel values found no other case and no wrap: the u32 product stays below 2^32, and the assertion is one too strict, because it floors 2^32 divided by the scale. So a build without debug assertions computes for that pixel what libwebp computes, and a build with them panics. The first frame of an animation lies over a canvas of alpha 0, so an animation of one such frame does it. The walk does not decode pixels, so with the limit raised it refuses every frame that reaches the blend, a frame with blending on and a `VP8L` or `ALPH` chunk, as malformed. That refuses most animations with alpha: libwebp writes a frame after the first with blending on when that is smaller, and image-webp counts every lossless frame as having alpha, so of the two animations Pillow writes for the reference test the lossless one is refused. Frames with blending off, and lossy frames without an `ALPH` chunk, pass. With the default of 1 the walk refuses every animation at its `ANIM` chunk, before image-webp decodes a frame. The tests `an_animation_image_webp_cannot_blend_is_refused_by_default` and `an_animation_of_one_frame_is_refused_by_default` check both. image-webp 0.2.5 is its latest release (2026-12-16); to accept these animations, the hub must update image-webp once a release fixes the assertion, or composite frames itself.

The decoded-bytes estimate counts the buffers of the pinned decoder versions that grow with the image, read from their source and checked against measured peaks. Per format it adds:

- JPEG: the output, 3 bytes per pixel of RGB or 1 of grey; for each component, three rows of MCUs of its samples across the blocks the scan codes in a row of MCUs; one row of the image for each chroma component, upsampled; and 19,712 bytes for what does not grow with the image (`FIXED_BYTES` in `src/baseline.rs` derives it from the sizes of the structures): nine Huffman tables of at most 1,280 bytes each, 1,024 of lookup and up to 256 symbols, the most libjpeg-turbo accepts in a table, since the walk holds the eight a file can define and builds a ninth while a definition replaces one, and at the scan keeps only the tables the scan selects; a list of at most 255 ICC pieces, 6,144 bytes; and 2,048 bytes for the short lists of the frame, the plan and the scan. A file built to reach each part peaked at 17,688 bytes (see "Measured peaks"). The decoder allocates nothing else, so the estimate is exact but for that last term. It leaves out the metadata the walk parses before the decoder allocates, one block at a time: the assembled ICC profile, at most `max_metadata_bytes`, with two lists of at most 63 entries for its tags, 2,016 bytes, since a longer tag table is refused before they are built; or the EXIF directories, read in place, with a range of 16 bytes for each accepted value, under 8 KB for 54 accepted tags in each of 8 directories. So it leaves out at most `max_metadata_bytes` and 2,016 bytes. For all of `inspect` of a 1 by 1 JPEG, a 65,000-byte profile with 63 tags peaked at 69,234 bytes, one with a table of 5,405 tags at 67,314, and a 64 KB EXIF block of 5,400 entries at 2,306.
- PNG: the output, 1 to 4 bytes per pixel: grey or RGB at 8 bits, with alpha when the image has an alpha channel or a `tRNS` chunk; 32 raw rows; and 256 KiB.
- WebP: for a still lossless image, the output plus 1 byte per pixel, and 4 more when it has no alpha, since the decoder then decodes RGBA and converts; for a still lossy image, 448 bytes per macroblock of 16 by 16 pixels for its planes and state, the output, and 6 bytes per pixel when it has an alpha plane. For an animation, the output and a 4-byte canvas per pixel, and for its largest frame 5 bytes per pixel if lossless, or 448 bytes per macroblock plus 3 bytes per pixel if lossy, 5 with alpha. In every case, 288 bytes per byte of the largest chunk in the lossless format (a `VP8L` chunk or an `ALPH` chunk that uses it), for the Huffman tables, see decision 13; and 3 bytes per byte of the largest `VP8 ` chunk, which the decoder copies into its partitions and reads with `read_to_end` into a vector that can grow to twice the data.

It leaves out the input, buffers of fixed size, such as the ring buffer of the PNG stream check, the images of 128 and 512 pixels that derive scales to (the larger needs about 13 MB while it is made), and image-webp's buffer for one lossy partition after the first, up to 16 MiB at the size the data declares, which it frees when the data is shorter. The walk checks that the first partition fits in its chunk, but the number of partitions is coded inside the first partition, which it does not decode.

### Measured peaks

The peak of live heap bytes during `inspect`, from a counting allocator, against the estimate, on 2026-12-16 with the pinned versions. Inputs are random noise unless named, so the compressed data is as large as it gets. The estimate was at or above every peak.

| Input | Peak | Estimate |
|---|---|---|
| JPEG 4:2:0, 8192 by 8192, 32 MB | 201.94 MB | 201.95 MB (+14.5 KB) |
| JPEG 4:2:2, 8192 by 8192, 42 MB | 201.74 MB | 201.76 MB (+14.5 KB) |
| JPEG 4:4:4, 8192 by 8192, 66 MB | 201.94 MB | 201.95 MB (+14.5 KB) |
| JPEG grey, 8192 by 8192, 45 MB | 67.31 MB | 67.33 MB (+17.2 KB) |
| JPEG 4:4:0, flat, 8192 by 8192 | 202.13 MB | 202.15 MB (+16.9 KB) |
| JPEG Y 1x4 with chroma 1x2, flat, 8192 by 8192 | 202.92 MB | 202.94 MB (+16.9 KB) |
| JPEG 4:2:0, flat, 16384 by 4096 | 202.54 MB | 202.56 MB (+16.9 KB) |
| JPEG 4:4:0, flat, 16384 by 4096 | 202.94 MB | 202.95 MB (+16.9 KB) |
| JPEG Y 1x4 with chroma 1x2, flat, 16384 by 4096 | 204.51 MB | 204.52 MB (+16.9 KB) |
| JPEG grey, flat, 16384 by 4096 | 67.50 MB | 67.52 MB (+17.4 KB) |
| JPEG grey, 1 by 1, eight Huffman tables of 256 symbols | 10.4 KB | 19.9 KB (+9.5 KB) |
| JPEG grey, 1 by 1, nine Huffman tables of 256 symbols, one replacing another, and 255 ICC pieces | 17.7 KB | 19.9 KB (+2.2 KB) |
| PNG RGB, 8192 by 8192 | 201.6 MB | 202.4 MB (+0.4%) |
| PNG RGBA, 8192 by 8192 | 268.7 MB | 269.7 MB (+0.4%) |
| PNG palette, 8192 by 8192 | 201.6 MB | 201.9 MB (+0.1%) |
| PNG interlaced RGB, 4096 by 4096 | 50.6 MB | 51.0 MB (+0.7%) |
| APNG of 2 RGB frames, 4096 by 4096 | 50.6 MB | 51.0 MB (+0.7%) |
| WebP lossy, quality 100, 8192 by 8192, 197 MB | 767.4 MB | 909.6 MB (+18.5%) |
| WebP lossy, quality 75, 4096 by 4096, 15 MB | 106.8 MB | 123.2 MB (+15.4%) |
| WebP lossy with raw alpha, 8192 by 8192 | 610.9 MB | 1111.0 MB (+82%) |
| WebP lossy with lossless alpha, 8192 by 8192 | 704.6 MB | 20466 MB (Huffman bound) |
| WebP lossless, a screenshot with a 2048-pixel photo, 8192 by 8192, 31 MB | 469.8 MB | 9601 MB (Huffman bound) |
| WebP animation of 2 lossy frames, 4096 by 4096 | 192.9 MB | 225.1 MB (+16.7%) |
| WebP animation of 2 lossy frames with alpha, 4096 by 4096 | 243.3 MB | 275.9 MB (+13.4%) |

The Huffman term can be many times the real tables, which are small in ordinary files, so the default limit refuses large lossless WebPs (decision 13).

The output buffer is allocated with `try_reserve`, so failing to get it is a refusal and not an abort. The decoders allocate their own buffers without that check, which is why the estimate must cover them.

### Missing JPEG data

The walk reads every code of the one scan to the last block before the decoder allocates, so a scan cut short is refused as truncated, with or without an end marker appended, and a 140-byte file that declares 8192 by 8192 pixels costs no more than its header; since the one scan holds every component, none can be missing. Progressive JPEGs, whose scans the walk does not read, are refused.

### Time

CPU time of `inspect`, release build, on 2026-12-17, on a machine busy with other work (a load of 31 to 36 on 16 cores), so roughly: the median of the CPU time of the calling thread over 9 calls. zune-jpeg 0.5.15 alone, without the walk, is the decoder the crate used before. The photo-like picture is drawn for the measurement: colour gradients, 300 shapes with soft edges and fine grain, written by Pillow at quality 90; photos with more detail take longer.

| Input | This crate | zune-jpeg alone |
|---|---|---|
| A photo-like picture of 4000 by 3000 pixels, 4:2:0, 2.3 MB | 168 ms (71 megapixels a second) | 46 ms |
| The same, 4:2:2 | 178 ms | 47 ms |
| The same, 4:4:4 | 193 ms (62 megapixels a second) | 50 ms |
| The same, grey | 111 ms | 41 ms |
| Noise, 8192 by 8192, 4:2:0, Pillow at quality 52, 28 MB | 1.72 s | 0.38 s |
| Noise, 8192 by 8192, 4:4:4, Pillow at quality 52, 59 MB: the largest accepted JPEG | 3.67 s | 0.64 s |
| Noise, 8192 by 8192, grey, Pillow at quality 52, 24 MB | 1.28 s | 0.32 s |

A harness outside the repository decoded each file below with the code before the rewrite under the panic lints (commit a5e80c9) and the code after it, in turns in one process, 15 times each in a release build, on 2026-12-17 at a load of 31 to 36 on 16 cores. Apart from the two files of the table above, the files come from a small encoder: quantisation table entry (i, j) 3 + 2(i + j), the DC term a random walk in steps of up to 6 within ±120, each AC term not 0 with the probability given, and Huffman tables built for the data (annex K.2). Medians of the CPU time of `inspect`:

| Input | Before | After | Change |
|---|---|---|---|
| 4000 by 3000, 4:2:0, the photo-like picture above | 182.7 ms | 167.2 ms | -8.5% |
| 4000 by 3000, 4:2:0, low frequencies: the first 5 AC terms, 0.8 MB | 126.6 ms | 117.6 ms | -7.1% |
| 4000 by 3000, 4:2:0, few coefficients: up to 3 AC terms, 0.3 MB | 97.7 ms | 81.3 ms | -16.7% |
| 4000 by 3000, 4:2:0, noisy: AC terms at 60% up to ±4, chroma at 30%, 6.1 MB | 336.7 ms | 330.6 ms | -1.8% |
| 8192 by 8192, grey, low frequencies, 3.5 MB | 342.1 ms | 342.5 ms | +0.1% |
| 8192 by 8192, grey, AC terms at 25% of ±3, 11.9 MB | 641.7 ms | 672.2 ms | +4.8% |
| 8192 by 8192, grey, AC terms at 25% of 1 to 7 bits, quantisation entries 1, 21.8 MB | 695.9 ms | 724.6 ms | +4.1% |
| 8192 by 8192, grey, AC terms at 25% of ±3, every AC code 10 to 16 bits long, 26.4 MB | 675.6 ms | 697.3 ms | +3.2% |
| 8192 by 8192, grey, dense: AC terms at 90% up to ±2, 24.5 MB | 1528.2 ms | 1494.6 ms | -2.2% |
| 8192 by 8192, 4:4:4, DC terms only, 2.0 MB | 615.3 ms | 433.4 ms | -29.6% |
| 8192 by 8192, 4:4:4, AC terms at 25% of ±3, chroma at 8%, 23.0 MB | 1665.5 ms | 1725.2 ms | +3.6% |
| 8192 by 8192, 4:4:4, AC terms at 30% up to ±3, chroma at 12% up to ±2, 30.4 MB | 1857.1 ms | 1957.6 ms | +5.4% |
| 8192 by 8192, 4:4:4, the noise of the table above, 59 MB | 3621.1 ms | 3659.8 ms | +1.1% |

No kind is more than 5.4% slower. The kinds with many AC terms are 3 to 5% slower, the others as fast or faster: a block of only a DC term takes the column and row shortcuts of `jidctint.c` at once, and the upsamplers compute in types in which the compiler sees that no sum saturates. The file whose every AC code is longer than 9 bits reads each one through the loop over the code lengths that the table of 9-bit peeks does not hold. In the same run that file was 27.3% slower with that loop over three tables of 17 entries, zipped and skipped, and is 3.2% slower with one array of the seven lengths from 10 to 16, each entry with its shift and the offset of its symbols. Under heavier load (35 to 41) a second harness measured files of only long AC codes, among them one with every AC code 16 bits long, at 6 to 7% slower.

The decoder is scalar code without SIMD. The entropy-coded data is read twice, once by the walk and once by the decoder.

## Display hints

Posts section 10.4 says the hub supplies pixel width and height, a blurhash, a dominant colour and luminance, and does not fix their encoding. This crate chooses:

- **Width and height**: as shown, after the EXIF orientation.
- **Blurhash**: the reference algorithm, with 4 components along the longer side and 3 along the shorter, 4 by 4 for a square. It is computed from the image scaled to at most 128 pixels on its longer side, with transparent parts over the dominant colour.
- **Dominant colour**: the mean colour of the most common of 4096 colour cells (16 levels per channel), each pixel counted by its alpha, ties to the lowest cell. Three sRGB bytes; the text form is `#rrggbb`. Black for an image with no visible pixel.
- **Luminance**: the mean relative luminance as in WCAG 2, weighted by alpha, in thousandths: 0 is black, 1000 is white.

Scaling averages boxes of pixels with integer arithmetic. The sRGB curve comes from tables, and the cosine of the blurhash is computed from additions and multiplications only. IEEE 754 defines those exactly, while `cos` and `powf` differ between C libraries, so the hints are the same on every platform.

## Preview

A lossy WebP at quality 60, at most 128 pixels on its longer side, as shown, opaque over the dominant colour, with no metadata. The smooth test images give under 1 KB and random noise, the worst case, 9 KB, far below the 64 KiB that storage section 7.2 allows for role preview. The crate never returns a larger one.

## Fingerprints

A list of known pictures does not get the picture but its PDQ hash: 256 bits that stay nearly the same when a picture is resized or saved again. Two pictures of at most 31 different bits count as the same. [Decision 0010](../../docs/decisions/0010-known-images.md) says what the hub asks; this crate only computes.

- **As shown**: after the orientation, over white, and for a picture with transparent parts a second time over black.
- **With and without plain edges**, `src/edges.rs`: bars beside a photo change its hash as much as another photo would. An edge is made of whole rows or columns of the colour of the first pixel or, if that one has none, of the last, within 8 levels as seen over white and over black, and of up to 16 more within 48, over which JPEG lets the picture bleed. Of 144 photos in frames of three colours, saved as JPEG at quality 50 and 85, the hash of the whole finds 5 and the two together 143. The rule cost no time that we could measure on a photo of 12 megapixels without edges.
- **The part inside is compared alone only if it is a picture**: at least 64 pixels on each side and an eighth of the whole, with the quality below, and with an edge of more than a hundredth of a side. 72 drawings, scanned pages and screenshots on white gave parts that differ from each other by 50 bits and more, and from the photos by 100.
- **None** for a picture PDQ gives a quality below 50, as PDQ advises, since flat pictures all look alike to it, and for one of fewer than 5 pixels on a side, also after scaling.
- **Equal to PDQ's own C++** bit for bit up to 512 pixels on the longer side. A larger picture is scaled down by averages first, where the C++ takes single pixels, and stays within the 10 bits that PDQ allows another implementation.
- **Not found**: a picture mirrored or turned by a quarter has another hash. So has one inside edges with a pattern, a blur or a text, inside two frames of different colours, or with a sky of the colour of its edges.

## Smaller versions

A photo of a post is up to 2160 pixels tall, and a phone in a feed shows fewer. `renditions` scales it to 1440 and 720 pixels on the longer side: the app shows a photo at most 720 points tall, so these are the screens of 2 pixels and of 1 pixel to a point, and the original serves 3. It leaves out a size that the photo does not exceed, so there can be none.

Each comes as a `Picture`, which becomes a file in one of two ways. The caller has an encoder that this crate does not hold turn `for_av1` into an AV1 stream, and `avif` has `ws-avif` write the file around it and compares what it shows; [decision 0017](../../docs/decisions/0017-modern-photo-formats.md) says which encoder and why. Or `jpeg` writes a JPEG at quality 80 here.

- **What the encoder answers** comes from C code that saw a stranger's pixels, so `avif` reads it as a stranger's: one whole still picture of this size, 8 bits, 4:2:0, full range. Then the caller's `Av1Decoder` decodes the stream, and there is a file only if it shows the picture that was sent.
- **The same picture** means that in each box of 8 by 8 values of each plane the mean moved by at most 8 of 255, and that the squares of the differences are on average at most 64 and a quarter of the variance of what was sent. Decision 0017, section 3, has the measurements behind both limits, and how small a swap they find. They fit the encoder's level of today: measure again before you change it.
- **A photo in shades of grey** gives nothing for the encoder, since its ICC profile does not fit a picture in colour.

- **As shown**: the EXIF orientation is in the pixels, and the version has none.
- **Colour**: the pixels keep their colour space, and the photo's ICC profile is copied byte for byte, so a viewer applies it as to the photo. The walk checked it. No other metadata is copied.
- **Scaling** takes the mean of the area each pixel covers, in integers. The preview's boxes of whole pixels would mix one and two pixels in turn at these sizes and break thin lines.
- **A JPEG it writes** is what this crate accepts: baseline, one interleaved scan, 4:2:0. The encoder's optimised Huffman tables would save a few percent, but with them it writes a scan for each component, which the crate refuses.
- **Memory**: beyond the decoded photo, two rows of sums, the scaled pixels and the encoder's samples of them. The `max_decoded_bytes` estimate leaves this out.

Measured on 2026-12-23 in a release build, on a computer busy with other work, so the times are the best of 42 runs. The pictures are two photos and a drawing, cropped and written at quality 90 as the app does, and one of the photos larger. The time includes decoding. The files are the JPEGs.

| Picture | Original | 1440 pixels | 720 pixels | Time for both |
|---|---|---|---|---|
| Photo with much detail, 1728 by 2160 | 1402 KB | 456 KB | 134 KB | 132 ms |
| Photo of leaves, 1728 by 2160 | 402 KB | 100 KB | 31 KB | 95 ms |
| Drawing, 1728 by 2160 | 445 KB | 109 KB | 16 KB | 92 ms |
| The first photo, 3000 by 3750 | 3007 KB | 461 KB | 132 KB | 291 ms |

## What the composer must do

The app's composer crops and re-encodes every photo before upload (posts section 10.5). For the hub to accept its output, it must:

- **Format**: write baseline JPEG, YCbCr or grey, with YCbCr coding and 8-bit quantisation tables (quality 25 or above, or forced baseline), in one interleaved scan, at 4:2:0, 4:2:2, 4:4:4 or 4:4:0, as libjpeg, Android and iOS do by default. Progressive JPEGs and 4:1:1 are refused. PNG is accepted, but iOS ImageIO PNG output commonly holds the Apple `iDOT` chunk, which is refused. Lossy WebP is accepted. Android writes lossless WebP at quality 100, which decision 13 refuses above about 1.8 MB of data, so write WebP below quality 100.
- **Gain maps and HDR**: drop gain maps before encoding (`Bitmap.setGainmap(null)` on Android). On Android 14 and later, `Bitmap.compress(JPEG)` on a bitmap that kept its gain map writes Ultra HDR: XMP, an MPF APP2 segment and a second JPEG after the end of the first, all refused. Write no HDR PNG chunks (`mDCV`, `cLLI`), which are refused.
- **Metadata**: write no XMP, IPTC, C2PA, MPF or thumbnails, and no EXIF tag outside the list under "EXIF". The simplest is no EXIF at all, or only the orientation. Leave out the date, the time zone and the device unless the creator chose to keep them. Keep accepted metadata under 64 KiB in total.
- **Orientation**: apply the orientation to the pixels and write orientation 1 or none. The hub accepts other orientations only for JPEG, and refuses them for PNG and WebP.
- **Colour**: write sRGB, or a display-class ICC profile of a matrix and tone curves, with only the tags of the ICC specification, no lookup table, no `meta` tag, and each text tag under 4096 bytes. A Display P3 profile built to that shape (version 4, `para` curves and `chad`) passes in the tests; the profiles iOS and Android embed themselves were not checked. Test them before release, and if one is refused, write the image without a profile or with a small profile the app ships. In PNG, write `gAMA` only near 1/2.2 and `cICP` only for sRGB.
- **Size**: at most 16384 pixels on a side, 2^26 pixels in all and 64 MiB of file; the post rules of posts section 10.5 apply on top. A still image, with no animation chunk: an APNG or animated WebP of one frame is refused too.

## Decisions

These are choices the owner may want different. Each names the alternative we rejected.

1. **Pure Rust decoders, none for AVIF, and HEIC refused.** Rejected: libvips with its C loaders. See decision record 0003.
2. **A structure walk of our own before each decoder.** It enforces limits, finds metadata and refuses trailing data the same way for every format. Rejected: trusting each decoder's own checks, which differ, and some of which accept a truncated file in their default mode.
3. **Trailing data, and image data the decoder skips, are refused.** The hub publishes exact bytes by content id, and should publish only what it decoded and scanned. Bytes after the end of an image can hide another file, such as the second JPEG of a multi-picture file or the video of a motion photo. Bytes after the end of an image are refused, and so are a second image chunk in a WebP, a second zlib stream in PNG image data and data after the last block of a JPEG scan. Accepted metadata blocks and JPEG coding tables can still carry bytes the hub never decodes, up to 64 KiB each in total, and the slack inside WebP image data up to the input limit; "What an accepted image can still carry" lists it all. Rejected: ignoring trailing bytes, as viewers do.
4. **Originals with location or identifying metadata are refused.** The original is public and content-addressed, so the hub cannot strip anything from it: whoever fetches it by its content id gets the GPS position of the creator's home. Refusing tells the app to fix it, and our composer writes none of it. XMP and IPTC are refused whole, because they are open-ended and routinely hold places and names. Free text (a JPEG comment, a PNG text chunk other than `Author`, the EXIF `ImageDescription` and `UserComment`, the ICC description and copyright) passes within the metadata limit, because the hub cannot judge it; JPEG and PNG text is reported. EXIF `Copyright` passes too: a creator may want it on the file. `XPComment` is refused although it is free text, because Windows writes it together with `XPAuthor`. Derived output carries no metadata from the input. Rejected: accepting such originals and stripping metadata only from what the hub derives, which leaves the location public; and refusing all metadata, which would refuse the orientation and the ICC profile that display needs.
5. **EXIF orientation is applied for JPEG and refused for PNG and WebP unless it is 1.** Browsers and phone image libraries apply it for JPEG, but do not agree for PNG and WebP, so the shown size, and the aspect check of posts section 10.5, would depend on the viewer. Rejected: applying it for all three.
6. **Animation is refused by default (`max_frames` 1).** Version 1 posts have still images, and motion belongs to the video block and its pipeline. At 1 the walk refuses every animation, a WebP with an `ANIM` chunk or a PNG with an `acTL` chunk, also one of a single frame, at that chunk, before a decoder reads a frame; an animation needs `max_frames` of at least 2. Raising the limit accepts APNGs and WebP animations of up to that many frames, but not every WebP animation: the walk refuses a frame that blends with alpha, which image-webp 0.2.5 cannot always composite (see "Limits"), and that refuses most animations with alpha that libwebp writes. Frames after the first are decoded but never reach the scan, so raising `max_frames` lets them through unscanned. Rejected: accepting animated images and hinting from the first frame; and counting an animation of one frame as a still image, which at the default handed it to image-webp's compositing and let one upload of a few hundred bytes panic a build with debug assertions.
7. **The display hints as described above**, computed from a 128-pixel image. Rejected: hints from the full image, which costs more and gives the same placeholders.
8. **The preview is a 128-pixel lossy WebP.** WebP decodes on every platform the app supports, and `image-webp` already decodes for us. Rejected: JPEG, which is larger at this size; PNG and lossless WebP, several times larger for photos; AVIF, whose pure Rust encoder is large and slow; and 64 pixels, too blurry to recognise a photo when a provider is offline.
9. **No colour management.** An ICC profile is reported, and pixels are read as sRGB. The hints and the preview are placeholders. A smaller version keeps the pixels' colour space and the profile. Rejected: converting with `moxcms`, a dependency that only a format without profiles would need.
10. **Own `ImageType`** rather than `ws_protocol::MediaType`, so this crate builds without the cryptography crates. The codes match storage section 7.1.
11. **Metadata is accepted from lists, everything else refused**: blocks in each format, tags in EXIF and in ICC profiles. A list of refused blocks missed every block it did not name, such as XMP under another identifier, IPTC under an older one, and C2PA manifests, which recent phones write and which name the signer; a list of refused EXIF tags let XMP, IPTC and names through inside EXIF. The lists also refuse harmless ancillary chunks such as PNG `tIME`, `sPLT` and the HDR chunks `mDCV` and `cLLI`; they can be added when an app needs them. Rejected: longer lists of refused blocks and tags.
12. **Thumbnails are refused.** An EXIF or JFIF thumbnail is a second image the hub never decodes or checks, and for a cropped photo it can show the uncropped original. Nearly every camera JPEG has one in IFD1; the composer's output has none. Rejected: accepting them, and stripping them, which the content-addressed original rules out.
13. **Lossless WebP is bounded by its size.** image-webp builds the Huffman tables of every group a lossless image names, up to 65536 groups of five tables, before it decodes a pixel: a 4.7 MB file of 1 by 1 pixels made it hold 689 MB. Without decoding the image's entropy image, the walk can only bound the tables by the bits that describe them, at most 36 bytes per bit. So the estimate adds 288 bytes per byte of lossless data, and at the default limit WebPs with more than about 1.8 MB of lossless data are refused. That refuses every lossless photo and many screenshots with photos in them. The composer writes JPEG, or lossy WebP below quality 100. Android writes lossless WebP at quality 100, which this bound refuses above about 1.8 MB. Rejected: decoding the lossless headers ourselves to count the groups, which means a second lossless decoder; and accepting the risk. The better fix is upstream: building tables only for the groups an image uses, as libwebp does.
14. **`max_frames` 0 refuses every image.** A still image is one frame. Rejected: reading 0 as 1.
15. **The EXIF tags under "EXIF" pass, every other tag is refused.** The list covers what phones and plain encoders write about the pixels and the exposure, the device and software names, the date and time with its offset, and three free-text tags. The date, the offset and the device names describe the creator's circumstances; the owner may want them refused too, which would refuse most phone photos that kept their EXIF unless the composer drops it. Rejected: refusing all EXIF but the orientation, which refuses ordinary camera files; and a list of refused tags, see decision 11.
16. **Accepted metadata is bounded at 64 KiB in total, and JPEG tables at 64 KiB.** The hub cannot decode free text, ICC tag data or the values of EXIF tags, so a bound is the only limit on what they carry. A phone photo's metadata takes a few KB without its thumbnail. Rejected: no bound, which lets a whole file ride in a comment; and refusing free text, see decision 4.
17. **Progressive JPEGs are refused.** The walk reads the one scan of a sequential JPEG code by code, which needs only the Huffman tables and refuses both slack after the last block and a scan cut short. A progressive scan that refines AC coefficients needs the state of every coefficient from earlier scans to know how many bits each block takes, and the decoder would need the coefficients of the whole image at once. The composer controls its encoder, and platform encoders write baseline. Files from the web that are progressive must be re-encoded before upload. Rejected: reading progressive scans code by code with the state of every coefficient, because that is a large part of a decoder over hostile input and each round of review found a defect in it.
18. **PNG image data is inflated a second time.** It is the one way to know where each zlib stream ends: the png crate does not say, and fdeflate, which it uses, reads up to 8 bytes ahead and counts them as read. miniz_oxide says exactly how many bytes the stream used, already in the tree through png, and forbids unsafe code. It makes inspecting a PNG about 2.3 times as slow, measured on a busy machine. Rejected: trusting the decoder, which lets a second image follow the first.
19. **Kinds of file the hub cannot show as viewers do are refused**, as listed under "Pixels as viewers show them": sequential JPEGs of more than one scan, samplings the decoder does not compute (ratios of 3 or 4, chroma finer than luma or at two different ratios), JPEG blocks outside the bounds, colour transforms readers read differently, four-component JPEGs, and APNGs whose image data is no frame. Phones and common encoders in their default settings write none of them, apart from CMYK, which print work uses; several sequential scans need a jpegtran scan script, and 4:1:1 an encoder option. Rejected: decoding such files otherwise than viewers and trusting the result, which let a picture look black to the hub and show content to viewers; and converting CMYK ourselves, which without the embedded profile would still not show what viewers show.
20. **Colour management is not applied; colour data that can remap the whole picture is refused, the rest is not.** An ICC profile, in any format, can remap every colour through a lookup table or swap primaries, and PNG `gAMA`, `cHRM` and `cICP` (including PQ and HLG transfer and narrow range) can change tones, so the hub can see a different picture from the one browsers show. The walk refuses ICC profiles other than display profiles and those with a lookup table, a `cICP` other than sRGB, and a `gAMA` outside 1/2.5 to 1/1.8 (see "Colour management"). It accepts a display profile's matrix and tone curves and PNG `cHRM` without checking them: a steep curve or swapped primaries there can still make levels the hub sees as near black show as a picture. Closing that needs colour management (decision 9) or a check that every curve and matrix stays near sRGB. Rejected: refusing every ICC profile, or every wide-gamut matrix profile, which would refuse the Display P3 photos of iPhones.
21. **Retired.** It accepted that the outermost row and column of a subsampled JPEG could differ from libjpeg-turbo by up to about 190 levels, because zune-jpeg blended the padding of the edge block into them. The crate's own decoder reads only real samples at the edge, as libjpeg-turbo does (decision 22), so those pixels are equal now and callers need not ignore them.
22. **JPEG is decoded by the crate's own baseline decoder.** It computes what libjpeg-turbo 2.1.5 computes in its default path, and the walk refuses every block outside the bounds where libjpeg-turbo's C and SIMD routines agree, so every accepted file decodes to libjpeg-turbo's pixels exactly ("Pixels as viewers show them"). It costs speed, about four times zune-jpeg's time (see "Time"), and about 700 lines of arithmetic that we own and must keep exact, which the reference test and the unit tests pin. It also brings IJG-licensed code into the crate: source distributions must carry `README.ijg` unaltered with the statement of changes, and the documentation accompanying a binary of the hub must say it is based in part on the work of the Independent JPEG Group. The IJG licence is permissive and GPL-compatible, but `cargo deny` does not see it. Rejected: zune-jpeg with one more refusal rule per finding, which four findings in a row showed would not end (decision record 0003 lists them); binding libjpeg-turbo itself, which is C code over hostile input inside the hub (decision 1); refusing JPEG, which every platform encoder writes, while lossy WebP encoders are missing on some platforms; and another Rust decoder, none of which claims libjpeg-turbo's exact output.
23. **4:4:0 is accepted though old libjpeg-turbo shows it otherwise.** Versions before 1.5.1 (2016) repeat each chroma row of a 4:4:0 image where later ones smooth them, and 2.0.3 changed that smoothing's rounding by up to 1 level. A release that repeats the rows differs from one that smooths them by a quarter of the step between neighbouring chroma rows: up to about 64 levels of Cb or Cr where the rows alternate between 0 and 255, about 113 levels in one RGB channel (blue takes 1.772 times Cb). A picture cannot be hidden that way: a flat smoothed result forces flat chroma rows, which repeat to the same flat result. Affected are viewers on libjpeg-turbo before 1.5.1 and on IJG libjpeg 6b. Current browsers bundle libjpeg-turbo 3.x, which this crate did not check release by release. The hub shows what 2.0.3 and later show. 4:4:0 comes from rotating a 4:2:2 JPEG losslessly. Rejected: refusing 4:4:0 and the samplings that upsample as it does.

24. **A state no input reaches is a defect of the crate, not a panic, not a default and not a verdict.** `Refusal::Defect`, code `defect`, stands for it: a JPEG the decoder cannot finish after its walk accepted it; a missing component, buffer or row in the decoder, or rows of another length than its plan; a decoded frame of another length than its size; a PNG chunk the walk accepted that does not fit the file; and `miniz_oxide` reading or writing past its buffers. The caller answers it as an internal error, logs the detail and keeps no verdict, as it would for a panic. In `derive`, scaling or hints that meet such a state give `DeriveError::Preview`, which plays the same part there. Before, debug builds panicked through `debug_assert!`, release builds passed the decoder's own reason on, skipped the missing row or read a short chunk as empty, and scaling and the hints indexed and called `expect`, which panic. The tests and the fuzz target check that no input gets `Defect`. Rejected: keeping the assertions behind an exception to the lints, which panics in the builds the tests run and checks nothing in release; silent defaults, which can show a wrong picture; and `malformed` with a reason of its own, which a caller stores as a verdict on an image the crate failed to judge.
25. **The decoder checks its arithmetic, and is at most about 5% slower than before the panic lints.** Against the code before them (a5e80c9), on the thirteen kinds of file under "Time", it is from 29.6% faster (8192 by 8192 at 4:4:4, DC terms only) to 5.4% slower (8192 by 8192 at 4:4:4, AC terms at 30%, 30.4 MB); the kinds with many AC terms are 3 to 5% slower, and the largest accepted JPEG, noise at 4:4:4, 1.1% slower. The checks cost nothing where the compiler sees the ranges of their operands: the 16-bit inputs of the inverse DCT, whose arithmetic is inlined into it; upsampler values of 16 bits in 32-bit sums; colour terms of 32 bits in 64-bit sums; a Huffman peek of 9 bits into a table of 512 entries; and a longer code, looked up in an array of exactly the seven lengths from 10 to 16 bits. The rewrite's first versions were slower: the compiler kept checks it could not see through, a block store divided once per row, the colour loop compiled worse inside the decoder's emit than in a function of its own, and the loop over the longer code lengths zipped three tables of 17 entries and skipped the first ten, which made a file of only long AC codes 27.3% slower. Each was removed without an exception to the lints. Rejected: `wrapping_*` or `Wrapping`, which libjpeg-turbo's C routine does not do and which would hide a broken bound; an exception per line, or the type in `arithmetic-side-effects-allowed` of `clippy.toml`, which turns the lint off for the code that most needs it.
26. **Smaller versions are AVIF, encoded elsewhere, or JPEG.** [Decision 0017](../../docs/decisions/0017-modern-photo-formats.md) has the numbers and what was rejected. This crate keeps the arithmetic, `crates/ws-avif` the file, and neither an encoder in C. `jpeg-encoder` writes the JPEG of a hub without the other one: it forbids unsafe code and has no dependency. Rejected: `avif-serialize` for the file, which cannot hold an ICC profile.
27. **The fingerprint is our own code, in every `derive`.** It takes small images this crate made and no bytes from strangers. Rejected: `pdqhash`, without a release since 2022 and with an old `image` crate behind it; `yume-pdq`, SIMD and graphics code by one author; `pdq-rs`, which binds the C++. Rejected too: a switch, or a method of its own that decodes the picture a second time.
28. **Edges are cut by one colour, in one step, and by what people see of it.** Rejected: comparing the stored levels, since a transparent edge may hold any colours and would hide its picture; 8 levels alone, which misses 59 of the 144, since a strip of 3 in 100 already spoils the hash; 32 levels alone, which eats dark photos inside black bars; and cutting on until nothing plain is left, which takes the sky with the bars.
29. **An AVIF is read only in the one form that `ws-avif` writes.** The reader finds the picture, its size and the profile, writes what stands before the picture again and compares. So nothing can hide between the boxes, there is no second picture, grid, animation, Exif or XMP, and no parser for what other programs write. The AV1 sequence header is read to its last bit, and a file whose header and container state two sizes is refused. So is a picture that names another size to show it in, or is stored narrower than it shows: `aomdec` gives its pixels without that, and a viewer might follow it. The app writes its file with the same crate, which is apart from this one so that a phone gets no decoder of the hub. Rejected: a general AVIF reader, which would accept files from elsewhere, for people who have none to send: the app encodes every photo again. What the crate cannot see: bytes after the last tile inside the coded picture, which only a decoder that reads to the end would find. A JPEG has such places too, see "What an accepted image can still carry".

## Testing

```sh
cargo test -p ws-imaging
```

- Unit tests for the EXIF reader, the ICC check, the zlib stream check, the JPEG code reader, the JPEG decoder (each constant against its fixed-point value, each bound just inside and outside, every value the inverse DCT bounds, the shortcuts, upsampler rows of another length and the threshold below which the walk skips the transform), the orientation maps, the scaling and the sRGB tables.
- `src/rendition.rs`: the scaling by hand, which versions are made, and that one shows the photo turned, with its profile.
- `src/reference.rs`: the pixels of 235 small images, against Pillow's, exactly (see "The comparison"): every kind the walk accepts, and files just inside each JPEG bound; the kinds it refuses, each refused before the decoder allocates; and the orientation maps against Pillow's.
- `tests/inspect.rs`: each type and colour model, every refusal, a decompression bomb and a truncated file for each format (every proper prefix of each sample), trailing data, frames and total pixels; JPEGs built marker by marker for sequential files of several scans, progressive files, samplings by the libjpeg routine they need and their boundaries (10 and 11 blocks per MCU, factors that do not divide luma's), narrow images, quantisation tables with entries of 0, 32767 and 32768 and undefined or out-of-range table ids, colour transforms, restart intervals and damaged scans (a scan cut short, restart markers stray, missing, extra or out of order, a restart interval twice or after the scan, data after the last block), fill bytes before markers in grey and colour files, segments out of place, and missing data; refused and unlisted EXIF tags in each directory and in big-endian blocks, repeated tags, next-directory pointers, counts, and bytes after a text or in an inline field; WebP bitstreams larger and smaller than their canvas or frame in every coding, and the bitstream, alpha and reserved header fields, the pad byte and the extended-header flags; APNG image data that is no frame; empty PNG image data chunks by the hundred thousand; files hidden in image data, ICC profiles, comments and EXIF; ICC profiles of each class, with lookup tables and with a tag twice, and the bounds of PNG `gAMA` and `cICP`; the metadata lists and limit of each format; and limits just below the measured memory of each WebP coding, with noise for lossy data.
- `tests/hints.rs`: known answers for the hints from an independent Python implementation, for RGB, RGBA, grey and 16-bit PNGs and a grey JPEG, previews without metadata, the worst-case preview size, and pinned fingerprints of the output for determinism.
- `tests/props.rs`: proptest feeds arbitrary bytes, bytes behind a valid signature and mutated valid images, among them an extended WebP with a raw alpha plane, an animation of a lossy frame with blending on and a lossless frame, animations of one and two white frames of alpha 1 with blending on, which image-webp 0.2.5 cannot blend, and the JPEG cases of the reference test, with small limits so each case bounds its work. No case may panic, pass a limit or take more than 10 seconds; every decoded frame must hold exactly its pixels (the crate returns `Refusal::Defect` for a frame that does not, which no case may get); the JPEG decoder must refuse nothing the walk accepted (that too is a `Defect`), which shows the walk refuses a JPEG before anything large is allocated for it; and under a limit no decode fits, a JPEG the walk refuses must be refused for that limit at its frame header or the same way before it.

`tests/fixtures/sweep.py` runs the comparison with Pillow and the differential fuzz behind "The comparison"; it needs Pillow and is not part of `cargo test`. `tests/fixtures/README.md` says how each fixture was made. The measured peaks above come from a counting allocator outside the repository; the tests check the estimate's terms, not the peaks.

## Fuzzing

The target `image` in [`fuzz/`](../../fuzz/README.md) runs the inspect and derive paths, and `avif` the reader of AVIF files and of what the AV1 encoder answers.

## Licence

The crate is under the AGPL-3.0, as is the repository.

This software is based in part on the work of the Independent JPEG Group. `jpeg-encoder` ports a part of that work and ships its own notice. `src/baseline.rs` computes what libjpeg-turbo computes, and its routines were written in Rust from libjpeg-turbo's source: the inverse DCT, the range limit, the upsamplers and the colour conversion. Those source files are the IJG's libjpeg with libjpeg-turbo's changes, all under the IJG licence, whose conditions also apply to software based on the IJG code. No libjpeg-turbo source is copied into the crate or built with it. [licenses/libjpeg-turbo/NOTICE.md](licenses/libjpeg-turbo/NOTICE.md) names the files followed with their copyright notices and says what changed, and [licenses/libjpeg-turbo/README.ijg](licenses/libjpeg-turbo/README.ijg) is the IJG README file with the licence, unaltered.

`src/pdq.rs` follows the steps and the constants of PDQ's C++ by Meta Platforms, under the BSD licence in [licenses/pdq/LICENSE](licenses/pdq/LICENSE). None of its source is copied or built.

## Not here yet

- **HEIC decoding.** No memory-safe HEVC decoder is mature enough for untrusted input, and HEVC carries patent licensing questions.
- **Process isolation of the decoders in Rust.** They run in the caller's process, so a decoder bug that escapes the limits takes the worker with it. A process as the one for AVIF would contain it.
- **Reading WebP bitstreams to their end.** Slack inside them passes. Closing it needs our own pass over the VP8 and VP8L bitstreams, or a decoder that reports how far it read.
- **Smaller versions of a PNG or WebP.** The app sends none.
- **Colour management**, see decisions 9 and 20.

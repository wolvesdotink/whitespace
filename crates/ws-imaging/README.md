# ws-imaging

Inspects untrusted image bytes for the hub and derives display hints and a small preview from them. The media module will call it in the publish gate (storage protocol section 8), and the posts module for the pixel size check and the display hints (posts protocol sections 10.4, 10.5 and 12.1). Neither calls it yet.

The crate has no I/O and no state. Every call is synchronous. A 12-megapixel photo takes a few hundred milliseconds of CPU time, an image at the largest allowed size over a second, and the decoder holds memory up to the `max_decoded_bytes` estimate (see "Limits" for what it covers), so callers on the async runtime run it on a blocking thread (`tokio::task::spawn_blocking`) and bound how many run at once.

## The trait

```rust
pub trait MediaProcessor: Send + Sync {
    fn inspect(&self, bytes: &[u8], declared: ImageType) -> Result<ImageInfo, Refusal>;
    fn derive(&self, bytes: &[u8], declared: ImageType) -> Result<Derived, DeriveError>;
}
```

- `inspect` checks that the bytes are a well-formed image of the declared type, within the limits, without metadata the hub refuses. It decodes every frame to do so. `ImageInfo` gives the stored size, the EXIF orientation and the shown size, alpha, the frame count, the colour model, bit depth and whether there is an ICC profile, and which accepted metadata is present.
- `derive` does the same and returns the display hints and the preview.

`RustProcessor` implements it on pure Rust decoders. [Decision record 0003](../../docs/decisions/0003-image-library.md) says why, and what would make us change. `ImageType` mirrors the image codes of storage section 7.1, so the crate does not depend on `ws-protocol`.

## What it accepts

| Type | Decoded | Notes |
|---|---|---|
| `image/jpeg` | yes | Baseline, extended and progressive Huffman coding, 8 bits, 1, 3 or 4 components. Arithmetic, lossless and hierarchical JPEGs are refused as malformed |
| `image/png` | yes | Every colour type and bit depth, interlaced or not, APNG |
| `image/webp` | yes | Lossy, lossless, with alpha, animated |
| `image/avif` | no | `unsupported_type`, see "Not here yet" |
| `image/heic` | no | `unsupported_type`, see "Not here yet" |

Before any decoder runs, a walk of our own reads the structure of the file in one pass: JPEG markers, PNG chunks or RIFF chunks. It enforces the limits it can read there, accepts only the metadata blocks listed under "Metadata", checks that the file ends where its format says, and for JPEG checks that the scans hold enough data for the frame. Only then does the decoder run.

## Refusals

`Refusal::code()` gives a stable code. The texts of `Display` may change.

| Code | When |
|---|---|
| `type_mismatch` | The bytes do not start like the declared type |
| `unsupported_type` | AVIF or HEIC |
| `over_limit` | Above one of the limits below. The variant names which |
| `truncated` | The bytes end before the image does, including a cut inside the signature, or a JPEG holds less entropy-coded data than one bit per block (see "Limits") |
| `trailing_data` | Bytes follow the end of the image |
| `malformed` | Anything else that does not parse or decode, including a broken EXIF block, an EXIF pointer that occurs twice and a reserved JPEG marker |
| `unsupported_orientation` | A PNG or WebP with an EXIF orientation other than 1 |
| `location_metadata` | EXIF GPS data beyond the GPS version |
| `personal_metadata` | A refused EXIF field, an EXIF or JFIF thumbnail, XMP, IPTC, a PNG `Author` text, or any metadata block outside the lists under "Metadata". The variant names which |

## Metadata

Each walk accepts a short list of blocks and refuses every other block as `personal_metadata` with the kind `unchecked`, because the hub cannot tell what an unknown block holds. Where the walk recognises a refused block, it gives its own kind instead.

| Type | Accepted | Refused with their own kind |
|---|---|---|
| JPEG | APP0 `JFIF\0` without a thumbnail, APP1 starting with exactly `Exif\0\0`, APP2 `ICC_PROFILE\0`, APP14 `Adobe`, comments | APP0 `JFXX\0` and a JFIF thumbnail (`thumbnail`), APP1 XMP and XMP extension (`xmp`), APP13 `Photoshop 3.0\0` and `Adobe_Photoshop2.5:` (`iptc`) |
| PNG | The critical chunks, `tRNS`, `iCCP`, `sRGB`, `gAMA`, `cHRM`, `cICP`, `pHYs`, `sBIT`, `bKGD`, `eXIf`, the text chunks, and `acTL`, `fcTL` and `fdAT` for APNG | Text with the keyword `Author` (`owner`), `XML:com.adobe.xmp` (`xmp`) or `Raw profile type` followed by `xmp`, `iptc` or `8bim`, in any case |
| WebP | `VP8 `, `VP8L`, `VP8X`, `ALPH`, `ANIM`, `ANMF`, `ICCP`, `EXIF`; inside a frame, only `VP8 `, `VP8L` and `ALPH` | `XMP ` (`xmp`) |

Our composer writes only accepted blocks. JPEG markers other than the frame headers, tables, restart interval, scans, application segments and comments are refused as malformed.

The EXIF reader reads the first directory, every directory on its next-directory chain, and the EXIF, GPS and interoperability directories wherever they are pointed to, at most 8 in all, none twice, and each pointer at most once. In every directory but the GPS one it refuses:

- `Artist`, `CameraOwnerName`, and `XPAuthor` and `XPComment`, which Windows Explorer writes from a file's Authors and Comments fields (`owner`);
- `BodySerialNumber`, `LensSerialNumber`, the DNG `CameraSerialNumber` and `ImageUniqueID` (`serial_number`);
- `MakerNote` (`maker_note`);
- `StripOffsets`, `TileOffsets` and `JPEGInterchangeFormat` with its length, which locate a thumbnail (`thumbnail`).

A GPS directory with any field beyond the version is `location_metadata`. Only the first directory's orientation counts.

## Limits

The walk checks width, height, the frames of an animation and the scans as it reads them; for WebP, whose width and height sit inside the image data, they are checked once image-webp has read its headers. Pixels, total pixels, decoded bytes and the single frame of a still image are checked after that, before any pixel is decoded.

| Limit | Default | Why |
|---|---|---|
| `max_input_bytes` | 64 MiB | A 50-megapixel phone JPEG at high quality is of the order of 20 MB, and the composer uploads a cropped, re-encoded image. The protocol allows originals up to 4 GiB for video, which this crate never sees |
| `max_width`, `max_height` | 16384 | The largest texture size of current phone GPUs, so a viewer could not show a wider image as one texture anyway. A still WebP cannot be larger |
| `max_pixels` | 2^26, about 67 million | Covers the 48 and 50 megapixel sensors of current phones with room to spare |
| `max_total_pixels` | 2^26 | The pixels of all frames together, so raising `max_frames` does not multiply the work. With `max_frames` at 1 it equals `max_pixels` |
| `max_decoded_bytes` | 512 MiB | 2^26 pixels at 4 bytes is 256 MiB. A progressive JPEG also keeps its coefficients, 16 bits per sample: a 50 megapixel progressive JPEG needs about 300 MB with 4:2:0 sampling and 450 MB without. The hub runs only a few decodes at once |
| `max_frames` | 1 | A still image is one frame, so 1 refuses every animation and 0 every image, see "Decisions" |
| `max_scans` | 64 | Each scan of a progressive JPEG touches the whole image again, so a crafted file with thousands of tiny scans costs thousands of passes. Common encoders write about 10 |

The decoded-bytes estimate counts the buffers of the pinned decoder versions that grow with the image, read from their source and checked against measured peaks. Per format it adds:

- JPEG: 3 bytes per pixel of RGB output; 128 bytes per column of the width padded to whole MCUs, per component, for the decoder's row buffers; and, for a progressive JPEG, a JPEG with more than one scan, or one whose first scan lacks a component, 128 bytes (64 coefficients of 16 bits) per stored 8 by 8 block of every component.
- PNG: the output, 1 to 4 bytes per pixel: grey or RGB at 8 bits, with alpha when the image has an alpha channel or a `tRNS` chunk; 32 raw rows; and 256 KiB.
- WebP: for a still lossless image, the output plus 1 byte per pixel, and 4 more when it has no alpha, since the decoder then decodes RGBA and converts; for a still lossy image, 448 bytes per macroblock of 16 by 16 pixels for its planes and state, the output, and 6 bytes per pixel when it has an alpha plane. For an animation, the output and a 4-byte canvas per pixel, and for its largest frame 5 bytes per pixel if lossless, or 448 bytes per macroblock plus 3 bytes per pixel if lossy, 5 with alpha. In every case, 288 bytes per byte of the largest chunk in the lossless format (a `VP8L` chunk or an `ALPH` chunk that uses it), for the Huffman tables: see decision 13.

Measured at 8192 by 8192 pixels (4096 by 4096 for animations), as the peak of live heap bytes, the estimate was at or above every peak: within 1% for JPEG and PNG, and within 2% to 28% for WebP. The Huffman term can be many times the real tables, which are small in ordinary files. It leaves out the input, buffers of fixed size and the 128-pixel image that derive scales to.

The output buffer is allocated with `try_reserve`, so failing to get it is a refusal and not an abort. The decoders allocate their own buffers without that check, which is why the estimate must cover them.

The JPEG walk also adds up the entropy-coded data of all scans, counting a stuffed 0xFF 0x00 as one byte and leaving out restart markers. It refuses as truncated a file with less than one bit per 8 by 8 block of every component of the frame. Every complete scan sequence codes the DC coefficient of every block with a Huffman code of at least one bit, while zune-jpeg pads missing data with zeros and decodes a 140-byte file as an 8192 by 8192 image. Encoders write more: flat images from Pillow with optimised Huffman tables took 2 bits per block at least, at sizes from 1 by 1 to 8192 by 8192, in every subsampling, baseline and progressive. The check catches a missing scan and a file cut early in its data. A file cut later, with a new end marker appended, passes it and decodes: zune-jpeg reads the missing part as zero bits, even in strict mode. Measured: a 256 by 256 JPEG of 43 KB cut by 20 KB still decodes. A cut file without an end marker is refused as truncated.

## Display hints

Posts section 10.4 says the hub supplies pixel width and height, a blurhash, a dominant colour and luminance, and does not fix their encoding. This crate chooses:

- **Width and height**: as shown, after the EXIF orientation.
- **Blurhash**: the reference algorithm, with 4 components along the longer side and 3 along the shorter, 4 by 4 for a square. It is computed from the image scaled to at most 128 pixels on its longer side, with transparent parts over the dominant colour.
- **Dominant colour**: the mean colour of the most common of 4096 colour cells (16 levels per channel), each pixel counted by its alpha, ties to the lowest cell. Three sRGB bytes; the text form is `#rrggbb`. Black for an image with no visible pixel.
- **Luminance**: the mean relative luminance as in WCAG 2, weighted by alpha, in thousandths: 0 is black, 1000 is white.

Scaling averages boxes of pixels with integer arithmetic. The sRGB curve comes from tables, and the cosine of the blurhash is computed from additions and multiplications only. IEEE 754 defines those exactly, while `cos` and `powf` differ between C libraries, so the hints are the same on every platform.

## Preview

A lossy WebP at quality 60, at most 128 pixels on its longer side, as shown, opaque over the dominant colour, with no metadata. The smooth test images give under 1 KB and random noise, the worst case, 9 KB, far below the 64 KiB that storage section 7.2 allows for role preview. The crate never returns a larger one.

## Decisions

These are choices the owner may want different. Each names the alternative we rejected.

1. **Pure Rust decoders; AVIF and HEIC refused for now.** Rejected: libvips with its C loaders. See decision record 0003.
2. **A structure walk of our own before each decoder.** It enforces limits, finds metadata and refuses trailing data the same way for every format. Rejected: trusting each decoder's own checks, which differ, and some of which accept a truncated file in their default mode.
3. **Trailing data is refused.** The hub publishes exact bytes by content id, and should publish only what it decoded and scanned. Bytes after the end of an image can hide another file, such as the second JPEG of a multi-picture file or the video of a motion photo. Rejected: ignoring them, as viewers do.
4. **Originals with location or identifying metadata are refused.** The original is public and content-addressed, so the hub cannot strip anything from it: whoever fetches it by its content id gets the GPS position of the creator's home. Refusing tells the app to fix it, and our composer writes none of it. XMP and IPTC are refused whole, because they are open-ended and routinely hold places and names. Free text (a JPEG comment, a PNG text chunk other than `Author`, the EXIF `ImageDescription` and `UserComment`) passes, because the hub cannot judge it; JPEG and PNG text is reported. EXIF `Copyright` passes too: a creator may want it on the file. `XPComment` is refused although it is free text, because Windows writes it together with `XPAuthor`. Derived output carries no metadata from the input. Rejected: accepting such originals and stripping metadata only from what the hub derives, which leaves the location public; and refusing all metadata, which would refuse the orientation and the ICC profile that display needs.
5. **EXIF orientation is applied for JPEG and refused for PNG and WebP unless it is 1.** Browsers and phone image libraries apply it for JPEG, but do not agree for PNG and WebP, so the shown size, and the aspect check of posts section 10.5, would depend on the viewer. Rejected: applying it for all three.
6. **Animation is refused by default (`max_frames` 1).** Version 1 posts have still images, and motion belongs to the video block and its pipeline. The crate supports animation fully; raising the limit is enough. Rejected: accepting animated images and hinting from the first frame.
7. **The display hints as described above**, computed from a 128-pixel image. Rejected: hints from the full image, which costs more and gives the same placeholders.
8. **The preview is a 128-pixel lossy WebP.** WebP decodes on every platform the app supports, and `image-webp` already decodes for us. Rejected: JPEG, whose pure Rust encoder carries the IJG licence that `deny.toml` does not allow; PNG and lossless WebP, several times larger for photos; AVIF, whose pure Rust encoder is large and slow; and 64 pixels, too blurry to recognise a photo when a provider is offline.
9. **No colour management.** An ICC profile is reported, and pixels are read as sRGB. The hints and the preview are placeholders. Rejected: converting with `moxcms` now, which adds a dependency before full-size renditions need it.
10. **Own `ImageType`** rather than `ws_protocol::MediaType`, so this crate builds without the cryptography crates. The codes match storage section 7.1.
11. **Metadata blocks are accepted from a list, everything else refused.** A list of refused blocks missed every block it did not name, such as XMP under another identifier, IPTC under an older one, and C2PA manifests, which recent phones write and which name the signer. The list also refuses harmless ancillary chunks such as PNG `tIME`, `sPLT` and the HDR chunks `mDCV` and `cLLI`; they can be added when an app needs them. Rejected: a longer list of refused blocks.
12. **Thumbnails are refused.** An EXIF or JFIF thumbnail is a second image the hub never decodes or checks, and for a cropped photo it can show the uncropped original. Nearly every camera JPEG has one in IFD1; the composer's output has none. Rejected: accepting them, and stripping them, which the content-addressed original rules out.
13. **Lossless WebP is bounded by its size.** image-webp builds the Huffman tables of every group a lossless image names, up to 65536 groups of five tables, before it decodes a pixel: a 4.7 MB file of 1 by 1 pixels made it hold 689 MB. Without decoding the image's entropy image, the walk can only bound the tables by the bits that describe them, at most 36 bytes per bit. So the estimate adds 288 bytes per byte of lossless data, and at the default limit WebPs with more than about 1.8 MB of lossless data are refused. Rejected: decoding the lossless headers ourselves to count the groups, which means a second lossless decoder; and accepting the risk. The better fix is upstream: building tables only for the groups an image uses, as libwebp does.
14. **`max_frames` 0 refuses every image.** A still image is one frame. Rejected: reading 0 as 1.

## Testing

```sh
cargo test -p ws-imaging
```

- Unit tests for the EXIF reader, the orientation maps, the scaling, the sRGB tables and the cosine.
- `tests/inspect.rs`: each type and colour model, every refusal, a decompression bomb and a truncated file for each format (every proper prefix of each sample), trailing data, frames, total pixels and scans; JPEGs built marker by marker for non-interleaved scans and missing data; refused EXIF fields in each directory and in big-endian blocks; the metadata lists of each format; and limits just below the measured memory of each WebP coding.
- `tests/hints.rs`: known answers for the hints from an independent Python implementation, for RGB, RGBA, grey and 16-bit PNGs and a grey JPEG, previews without metadata, the worst-case preview size, and pinned fingerprints of the output for determinism.
- `tests/props.rs`: proptest feeds arbitrary bytes, bytes behind a valid signature and mutated valid images, with small limits so each case bounds its work. No case may panic, pass a limit or take more than 10 seconds.

`tests/fixtures/README.md` says how each fixture was made.

## Fuzzing

`fuzz/` holds a cargo-fuzz target for the inspect and derive paths, in its own workspace, outside CI. Its `Cargo.lock` holds the workspace's version of every crate they share, so the fuzzer runs the decoders the hub ships; update it with the workspace's lock file. Run it with a nightly toolchain and cargo-fuzz installed, from this directory:

```sh
cargo +nightly fuzz run inspect
```

## Not here yet

- **AVIF and HEIC decoding.** No memory-safe AV1 or HEVC decoder is mature enough for untrusted input. HEVC also carries patent licensing questions.
- **Process isolation of the decoder.** The decoders run in the caller's process, so a decoder bug that escapes the limits takes the worker with it. A separate process with a seccomp sandbox and memory limits would contain it, and would also make a C decoder for AVIF and HEIC acceptable.
- **Renditions for full-size display.** The plan has AVIF and WebP renditions in derivations (storage section 9). They need an encoder choice of their own and colour management.
- **Video.** Inspection, poster frames and HLS for the video block.
- **Colour management**, see decision 9.

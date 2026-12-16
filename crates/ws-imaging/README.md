# ws-imaging

Inspects untrusted image bytes for the hub and derives display hints and a small preview from them. The media module will call it in the publish gate (storage protocol section 8), and the posts module for the pixel size check and the display hints (posts protocol sections 10.4, 10.5 and 12.1). Neither calls it yet.

The crate has no I/O and no state. Every call is synchronous. A 12-megapixel photo takes a few hundred milliseconds of CPU time, an image at the largest allowed size over a second, and a call can use up to `max_decoded_bytes` of memory, so callers on the async runtime run it on a blocking thread (`tokio::task::spawn_blocking`) and bound how many run at once.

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

Before any decoder runs, a walk of our own reads the structure of the file in one pass: JPEG markers, PNG chunks or RIFF chunks. It enforces the limits it can read there, finds the metadata, and checks that the file ends where its format says. Only then does the decoder run.

## Refusals

`Refusal::code()` gives a stable code. The texts of `Display` may change.

| Code | When |
|---|---|
| `type_mismatch` | The bytes do not start like the declared type |
| `unsupported_type` | AVIF or HEIC |
| `over_limit` | Above one of the limits below. The variant names which |
| `truncated` | The bytes end before the image does, including a cut inside the signature |
| `trailing_data` | Bytes follow the end of the image |
| `malformed` | Anything else that does not parse or decode, including a broken EXIF block |
| `unsupported_orientation` | A PNG or WebP with an EXIF orientation other than 1 |
| `location_metadata` | EXIF GPS data beyond the GPS version |
| `personal_metadata` | EXIF `Artist`, `CameraOwnerName`, body or lens serial number, a maker note, XMP, IPTC or another Photoshop block, a PNG `Author` text, or a metadata block in a form the hub does not read |

## Limits

Each limit is checked as soon as its value is read, and always before the decoded image is allocated.

| Limit | Default | Why |
|---|---|---|
| `max_input_bytes` | 64 MiB | A 50-megapixel phone JPEG at high quality is of the order of 20 MB, and the composer uploads a cropped, re-encoded image. The protocol allows originals up to 4 GiB for video, which this crate never sees |
| `max_width`, `max_height` | 16384 | The largest texture size of current phone GPUs, so a viewer could not show a wider image as one texture anyway. A still WebP cannot be larger |
| `max_pixels` | 2^26, about 67 million | Covers the 48 and 50 megapixel sensors of current phones with room to spare |
| `max_decoded_bytes` | 512 MiB | 2^26 pixels at 4 bytes is 256 MiB. A progressive JPEG also keeps its coefficients, 16 bits per sample, so a 50 megapixel progressive JPEG needs about 450 MB. The hub runs only a few decodes at once |
| `max_frames` | 1 | Refuses every animation, see "Decisions" |
| `max_scans` | 64 | Each scan of a progressive JPEG touches the whole image again, so a crafted file with thousands of tiny scans costs thousands of passes. Common encoders write about 10 |

The decoded-bytes estimate is the output buffer at the size the decoder writes (RGB for JPEG, up to 4 bytes a pixel for PNG and WebP), plus the coefficients of a progressive JPEG and the canvas of a WebP animation. Allocations use `try_reserve`, so a failed one is a refusal and not an abort.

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
4. **Originals with location or identifying metadata are refused.** The original is public and content-addressed, so the hub cannot strip anything from it: whoever fetches it by its content id gets the GPS position of the creator's home. Refusing tells the app to fix it, and our composer writes none of it. XMP and IPTC are refused whole, because they are open-ended and routinely hold places and names. Free text (a JPEG comment, a PNG text chunk other than `Author`) passes and is reported, because the hub cannot judge it. Derived output carries no metadata from the input. Rejected: accepting such originals and stripping metadata only from what the hub derives, which leaves the location public; and refusing all metadata, which would refuse the orientation and the ICC profile that display needs.
5. **EXIF orientation is applied for JPEG and refused for PNG and WebP unless it is 1.** Browsers and phone image libraries apply it for JPEG, but do not agree for PNG and WebP, so the shown size, and the aspect check of posts section 10.5, would depend on the viewer. Rejected: applying it for all three.
6. **Animation is refused by default (`max_frames` 1).** Version 1 posts have still images, and motion belongs to the video block and its pipeline. The crate supports animation fully; raising the limit is enough. Rejected: accepting animated images and hinting from the first frame.
7. **The display hints as described above**, computed from a 128-pixel image. Rejected: hints from the full image, which costs more and gives the same placeholders.
8. **The preview is a 128-pixel lossy WebP.** WebP decodes on every platform the app supports, and `image-webp` already decodes for us. Rejected: JPEG, whose pure Rust encoder carries the IJG licence that `deny.toml` does not allow; PNG and lossless WebP, several times larger for photos; AVIF, whose pure Rust encoder is large and slow; and 64 pixels, too blurry to recognise a photo when a provider is offline.
9. **No colour management.** An ICC profile is reported, and pixels are read as sRGB. The hints and the preview are placeholders. Rejected: converting with `moxcms` now, which adds a dependency before full-size renditions need it.
10. **Own `ImageType`** rather than `ws_protocol::MediaType`, so this crate builds without the cryptography crates. The codes match storage section 7.1.

## Testing

```sh
cargo test -p ws-imaging
```

- Unit tests for the EXIF reader, the orientation maps, the scaling, the sRGB tables and the cosine.
- `tests/inspect.rs`: each type and colour model, every refusal, a decompression bomb and a truncated file for each format (every proper prefix of each sample), trailing data, frames and scans.
- `tests/hints.rs`: known answers for the hints from an independent Python implementation, previews without metadata, the worst-case preview size, and pinned fingerprints of the output for determinism.
- `tests/props.rs`: proptest feeds arbitrary bytes, bytes behind a valid signature and mutated valid images, with small limits so each case bounds its work. No case may panic, pass a limit or take more than 10 seconds.

`tests/fixtures/README.md` says how each fixture was made.

## Fuzzing

`fuzz/` holds a cargo-fuzz target for the inspect and derive paths, in its own workspace, outside CI. Run it with a nightly toolchain and cargo-fuzz installed, from this directory:

```sh
cargo +nightly fuzz run inspect
```

## Not here yet

- **AVIF and HEIC decoding.** No memory-safe AV1 or HEVC decoder is mature enough for untrusted input. HEVC also carries patent licensing questions.
- **Process isolation of the decoder.** The decoders run in the caller's process, so a decoder bug that escapes the limits takes the worker with it. A separate process with a seccomp sandbox and memory limits would contain it, and would also make a C decoder for AVIF and HEIC acceptable.
- **Renditions for full-size display.** The plan has AVIF and WebP renditions in derivations (storage section 9). They need an encoder choice of their own and colour management.
- **Video.** Inspection, poster frames and HLS for the video block.
- **Colour management**, see decision 9.

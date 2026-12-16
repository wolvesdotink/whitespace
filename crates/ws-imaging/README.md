# ws-imaging

Inspects untrusted image bytes for the hub and derives display hints and a small preview from them. The media module will call it in the publish gate (storage protocol section 8), and the posts module for the pixel size check and the display hints (posts protocol sections 10.4, 10.5 and 12.1). Neither calls it yet.

The crate has no I/O and no state. Every call is synchronous. A 12-megapixel photo takes from about 0.1 to 0.3 seconds of CPU time, an image at the largest allowed size over a second, and the decoder holds memory up to the `max_decoded_bytes` estimate (see "Limits" for what it covers), so callers on the async runtime run it on a blocking thread (`tokio::task::spawn_blocking`) and bound how many run at once.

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
| `image/jpeg` | yes | Baseline, extended and progressive Huffman coding, 8 bits, 1, 3 or 4 components. Arithmetic, lossless and hierarchical JPEGs, and other precisions, are refused as malformed |
| `image/png` | yes | Every colour type and bit depth, interlaced or not, APNG |
| `image/webp` | yes | Lossy, lossless, with alpha, animated |
| `image/avif` | no | `unsupported_type`, see "Not here yet" |
| `image/heic` | no | `unsupported_type`, see "Not here yet" |

Before any decoder runs, a walk of our own reads the structure of the file in one pass: JPEG markers, PNG chunks or RIFF chunks. It enforces the limits it can read there, accepts only the metadata blocks listed under "Metadata" and parses them, checks that every segment or chunk it accepts is as long as its fields, and checks that the file ends where its format says. Per format it also checks that the image data holds one image and ends where that image ends:

- JPEG: it reads every Huffman code of every sequential scan, without decoding pixels, and refuses data after the last block of a scan or of a restart interval, a scan that ends before its last block, and a component that is in no sequential scan or in more than one. For a progressive JPEG it only checks that the scans hold enough data for the frame (see "Limits").
- PNG: after the limits are checked, it inflates each zlib stream of image data once more with `miniz_oxide`, into a ring buffer of 32 KiB, and refuses a stream that does not give exactly the rows of its frame, does not end with its last chunk, names a preset dictionary, or whose Adler-32 checksum is wrong. The png crate stops reading once it has the rows and ignores the rest, so without this a second image could follow the first in the image data. The png crate also ignores the checksum by default, so on that point the walk is stricter than the decoder.
- WebP: a still image holds exactly one `VP8 ` or `VP8L` chunk, after at most one `ALPH` chunk and only before a `VP8 `, and an `ALPH` chunk only when the extended header announces alpha; a simple WebP holds nothing else; an animation holds image chunks only inside its frames, one in each, and each frame lies inside the canvas. The walk reads the header of every bitstream: a `VP8 ` key frame with its start code and a first partition that fits in the chunk, or a `VP8L` signature with version 0. The size in that header must equal the canvas of an extended still image or the frame of an animation, since image-webp decodes a whole lossy frame before it compares the sizes; a simple WebP takes its size from it. A raw alpha plane must hold exactly one byte per pixel, and reserved bits in the extended, alpha and frame headers must be 0.

Only then does the decoder run. The two extra passes cost time. On a 12-megapixel photo, the JPEG pass added about 40 ms to a decode of about 70 ms, and the second inflate about 90 ms to a PNG decode of about 65 ms (measured on a busy machine, so roughly).

## Refusals

`Refusal::code()` gives a stable code. The texts of `Display` may change.

| Code | When |
|---|---|
| `type_mismatch` | The bytes do not start like the declared type |
| `unsupported_type` | AVIF or HEIC |
| `over_limit` | Above one of the limits below, including the bytes of accepted metadata. The variant names which |
| `truncated` | The bytes end before the image does, including a cut inside the signature; a sequential JPEG scan ends before its last block or the scans leave out a component; a progressive JPEG holds less entropy-coded data than one bit per block (see "Limits"); or a PNG stream gives fewer rows than its frame |
| `trailing_data` | Bytes follow the end of the image |
| `malformed` | Anything else that does not parse or decode, including a WebP bitstream whose size differs from its canvas or frame, a broken EXIF block or ICC profile, bytes in either that nothing refers to, an EXIF pointer that occurs twice or is not one offset, an EXIF tag that occurs twice in a directory, an accepted EXIF tag of the wrong type or count, bytes after the end of an EXIF text, data after the last block of a JPEG scan, a JPEG component in two sequential scans, a second image chunk or stream, a segment or chunk longer than its fields, and a reserved JPEG marker |
| `unsupported_orientation` | A PNG or WebP with an EXIF orientation other than 1 |
| `location_metadata` | EXIF GPS data beyond the GPS version |
| `personal_metadata` | An EXIF or ICC tag outside the accepted lists, a refused EXIF field, an EXIF or JFIF thumbnail, XMP, IPTC, a PNG `Author` text, or any metadata block outside the lists under "Metadata". The variant names which |

## Metadata

Each walk accepts a short list of blocks and refuses every other block as `personal_metadata` with the kind `unchecked`, because the hub cannot tell what an unknown block holds. Where the walk recognises a refused block, it gives its own kind instead.

| Type | Accepted | Refused with their own kind |
|---|---|---|
| JPEG | APP0 `JFIF\0` without a thumbnail, APP1 starting with exactly `Exif\0\0`, APP2 `ICC_PROFILE\0`, APP14 `Adobe`, comments | APP0 `JFXX\0` and a JFIF thumbnail (`thumbnail`), APP1 XMP and XMP extension (`xmp`), APP13 `Photoshop 3.0\0` and `Adobe_Photoshop2.5:` (`iptc`) |
| PNG | The critical chunks, `tRNS`, `iCCP`, `sRGB`, `gAMA`, `cHRM`, `cICP`, `pHYs`, `sBIT`, `bKGD`, `eXIf`, the text chunks, and `acTL`, `fcTL` and `fdAT` for APNG | Text with the keyword `Author` (`owner`), `XML:com.adobe.xmp` (`xmp`) or `Raw profile type` followed by `xmp`, `iptc` or `8bim`, in any case; `Raw profile type` with any other suffix (`unchecked`) |
| WebP | `VP8 `, `VP8L`, `VP8X`, `ALPH`, `ANIM`, `ANMF`, `ICCP`, `EXIF`; inside a frame, only `VP8 `, `VP8L` and `ALPH` | `XMP ` (`xmp`) |

JPEG markers other than the frame headers, tables, restart interval, scans, application segments and comments are refused as malformed. Our composer must write only accepted blocks: it drops gain maps before encoding (`Bitmap.setGainmap(null)` on Android) and writes JPEG, because iOS PNG output can hold `iDOT`, which is refused. "What the composer must do" lists every requirement.

Every accepted block counts towards `max_metadata_bytes`, 64 KiB by default, as stored in the file: the EXIF block, the ICC profile (compressed, in a PNG), JPEG comments and PNG text chunks. The hub does not decode these bytes, so the limit bounds what they can carry.

### EXIF

The EXIF reader reads the first directory, every directory on its next-directory chain, and the EXIF, GPS and interoperability directories wherever they are pointed to, at most 8 in all, none twice. Each of the three pointers may occur once in the block, as one offset. The EXIF, GPS and interoperability directories must have 0 in their next-directory field, since readers do not follow it there. The reader follows no other pointer: a SubIFD pointer, for one, is refused as `unchecked`.

Every tag in those directories must be on the list below, with one of the types the list gives, and at most once in its directory; any other tag is refused. A tag whose count the EXIF standard fixes, such as the orientation (1) or `ExifVersion` (4), must have exactly that count; any other tag at least 1 and at most the list's bound. A GPS directory with any tag beyond the version is `location_metadata`. Every byte of the block must belong to the header, a directory or the value of an accepted tag, apart from up to 3 bytes of padding after each, so the block cannot carry a file in bytes nothing refers to. Text ends at its first NUL, and only NULs may follow it up to the count. A value of up to 4 bytes sits in its entry, and the bytes it leaves there must be 0. Only the first directory's orientation counts.

The list is a decision for the owner (decision 15). The reasons:

| Tags | Passes because |
|---|---|
| `ImageWidth`, `ImageLength`, `Orientation`, `XResolution`, `YResolution`, `ResolutionUnit`, `YCbCrPositioning`, `ExifVersion`, `ComponentsConfiguration`, `FlashpixVersion`, `ColorSpace`, `PixelXDimension`, `PixelYDimension` | They describe the pixels and say nothing about a person. Phones and plain encoders write them |
| `Make`, `Model`, `Software`, `LensMake`, `LensModel`, at most 256 bytes each, once per directory | They name a kind of device or program, which many people share. The serial numbers that tell one device from another are refused. `Software` can hold any short text |
| `DateTime`, `DateTimeOriginal`, `DateTimeDigitized`, `OffsetTime`, `OffsetTimeOriginal`, `OffsetTimeDigitized`, `SubSecTime`, `SubSecTimeOriginal`, `SubSecTimeDigitized` | When the photo was taken. The offsets give the time zone, a coarse hint of where. A creator may want the date on the file, and the composer can leave it out; refusing it would refuse most phone photos that kept their EXIF |
| `ExposureTime`, `FNumber`, `ExposureProgram`, `PhotographicSensitivity`, `SensitivityType`, `ShutterSpeedValue`, `ApertureValue`, `BrightnessValue`, `ExposureBiasValue`, `MaxApertureValue`, `MeteringMode`, `LightSource`, `Flash`, `FocalLength`, `SubjectArea`, `SensingMethod`, `SceneType`, `CustomRendered`, `ExposureMode`, `WhiteBalance`, `DigitalZoomRatio`, `FocalLengthIn35mmFilm`, `SceneCaptureType`, `LensSpecification` | Camera settings, numbers only, each with a fixed count |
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

The walk assembles a JPEG profile from its APP2 pieces, numbered from 1 to their count, and inflates a PNG `iCCP` profile within the metadata limit. It then checks the header and the tag table, not the tags' data: the size field equals the profile's length, the reserved header bytes are zero, every tag lies inside the profile, tags overlap only by sharing the same data, and no byte lies outside the header, the table and the tags beyond 3 bytes of padding after each. Only the tags of the ICC specification pass (ICC.1:2022, and the version 2 tags of ICC.1:2001-04); the `meta` tag, a dictionary of free keys and values, and private tags such as Apple's `mmod` are `unchecked`. Each tag that holds text (`desc`, `cprt`, `dmnd`, `dmdd`, `vued`, `scrd`, `targ`, `pseq`, `psid`, `crdi`) may hold at most 4096 bytes.

Profiles checked against this walk: the 14 profiles that ship with Ghostscript and the sRGB profile of Little CMS pass. The 38 profiles that ship with colord are all refused: each holds a `meta` dictionary, and most hold copyright and device texts in many languages, 4.5 to 20 KB per tag. The profiles that phones and editors embed were not checked; see "What the composer must do".

The specification requires `desc` and `cprt`, so they cannot be refused: their text passes within that bound, and can name a person, as can `dmnd` and `dmdd`, the device maker and model.

### What an accepted image can still carry

The hub decodes every pixel and parses the structure above, but some bytes it accepts without decoding, and some accepted data can describe a person.

Bytes the hub does not decode:

- **Accepted metadata, up to `max_metadata_bytes` (64 KiB) together**: the values of accepted EXIF tags, the data of ICC tags, JPEG comments and PNG text chunks. Free text passes as it is; any bytes can sit in it.
- **JPEG coding tables, up to 64 KiB together**: a Huffman table's symbols and a quantisation table's values can be any bytes, also in tables no scan uses.
- **Slack inside the image data of a progressive JPEG**, up to the input limit: the walk does not read progressive scans code by code, so bytes after the last block of any scan pass (see "Not here yet").
- **Slack inside WebP image data**, up to the input limit: a `VP8 ` chunk's last partition, a `VP8L` chunk or a lossless `ALPH` chunk can hold bytes after the end of the data the decoder reads. The walk reads only the headers of these bitstreams.
- **Small fixed fields, order and padding**: up to 7 padding bits after each JPEG scan or restart interval, any number of 0xFF fill bytes before a JPEG marker, up to 3 bytes of padding in EXIF and ICC structures, NUL bytes after an EXIF text up to its count, the order of the entries in an EXIF directory (the reader does not require ascending tags, which some writers do not keep) and of the directories and values in the block, the numbers in accepted EXIF tags, fixed header fields such as the density of a JFIF header, the profile ID, date and creator of an ICC profile, the version, display and scaling bits of a `VP8 ` frame header, the alpha hint of a `VP8L` header, the preprocessing hint of an alpha header, the background colour and loop count of a WebP animation and the duration, blending and disposal bits of each frame, and palette entries no pixel uses.
- **The pixels themselves**: they are decoded, but their values can hide data that a decoder cannot see.

Data that can describe a person:

- the date, time and time zone of the photo, the make and model of the camera and lens, and the software, from EXIF;
- free text in EXIF (`ImageDescription`, `Copyright`, `UserComment`), JPEG comments, PNG text other than `Author`, and the ICC description, copyright and device texts;
- what the picture shows.

## Limits

The walk checks width, height, the frames of an animation, the scans and the metadata as it reads them; a WebP's width and height come from its extended header or, in a simple WebP, from its bitstream header. Pixels, total pixels, decoded bytes and the single frame of a still image are checked after that, before any pixel is decoded.

| Limit | Default | Why |
|---|---|---|
| `max_input_bytes` | 64 MiB | A 50-megapixel phone JPEG at high quality is of the order of 20 MB, and the composer uploads a cropped, re-encoded image. The protocol allows originals up to 4 GiB for video, which this crate never sees |
| `max_width`, `max_height` | 16384 | The largest texture size of current phone GPUs, so a viewer could not show a wider image as one texture anyway. A still WebP cannot be larger |
| `max_pixels` | 2^26, about 67 million | Covers the 48 and 50 megapixel sensors of current phones with room to spare |
| `max_total_pixels` | 2^26 | The pixels of all frames together, so raising `max_frames` does not multiply the work. With `max_frames` at 1 it equals `max_pixels` |
| `max_decoded_bytes` | 512 MiB | 2^26 pixels at 4 bytes is 256 MiB. A progressive JPEG also keeps its coefficients, 16 bits per sample: a 50 megapixel progressive JPEG needs about 300 MB with 4:2:0 sampling and 450 MB without. The hub runs only a few decodes at once |
| `max_frames` | 1 | A still image is one frame, so 1 refuses every animation and 0 every image, see "Decisions" |
| `max_scans` | 64 | Each scan of a progressive JPEG touches the whole image again, so a crafted file with thousands of tiny scans costs thousands of passes. Common encoders write about 10 |
| `max_metadata_bytes` | 64 KiB | Bounds what accepted metadata can carry, see "Metadata". A phone's EXIF block takes 1 to 3 KB without its thumbnail, an ICC profile 0.5 to 4 KB; a printer profile with lookup tables takes about 120 KB and is refused |

The decoded-bytes estimate counts the buffers of the pinned decoder versions that grow with the image, read from their source and checked against measured peaks. Per format it adds:

- JPEG: 3 bytes per pixel of RGB output; for the decoder's row buffers, 128 bytes times the largest vertical sampling factor per column of the width padded to whole MCUs, per component; and, for a progressive JPEG, a JPEG with more than one scan, or one whose first scan lacks a component, 128 bytes (64 coefficients of 16 bits) per stored 8 by 8 block of every component.
- PNG: the output, 1 to 4 bytes per pixel: grey or RGB at 8 bits, with alpha when the image has an alpha channel or a `tRNS` chunk; 32 raw rows; and 256 KiB.
- WebP: for a still lossless image, the output plus 1 byte per pixel, and 4 more when it has no alpha, since the decoder then decodes RGBA and converts; for a still lossy image, 448 bytes per macroblock of 16 by 16 pixels for its planes and state, the output, and 6 bytes per pixel when it has an alpha plane. For an animation, the output and a 4-byte canvas per pixel, and for its largest frame 5 bytes per pixel if lossless, or 448 bytes per macroblock plus 3 bytes per pixel if lossy, 5 with alpha. In every case, 288 bytes per byte of the largest chunk in the lossless format (a `VP8L` chunk or an `ALPH` chunk that uses it), for the Huffman tables, see decision 13; and 3 bytes per byte of the largest `VP8 ` chunk, which the decoder copies into its partitions and reads with `read_to_end` into a vector that can grow to twice the data.

It leaves out the input, buffers of fixed size, such as the ring buffer of the PNG stream check, the 128-pixel image that derive scales to, and image-webp's buffer for one lossy partition after the first, up to 16 MiB at the size the data declares, which it frees when the data is shorter. The walk checks that the first partition fits in its chunk, but the number of partitions is coded inside the first partition, which it does not decode.

### Measured peaks

The peak of live heap bytes during `inspect`, from a counting allocator, against the estimate, on 2026-12-16 with the pinned versions. Inputs are random noise unless named, so the compressed data is as large as it gets. The estimate was at or above every peak.

| Input | Peak | Estimate |
|---|---|---|
| JPEG baseline 4:2:0, 8192 by 8192, 60 MB | 202.7 MB | 207.6 MB (+2.4%) |
| JPEG baseline 4:4:4, 8192 by 8192, 125 MB | 201.7 MB | 204.5 MB (+1.4%) |
| JPEG baseline grey, 8192 by 8192 | 201.5 MB | 202.4 MB (+0.5%) |
| JPEG progressive 4:2:0, 8192 by 8192, 55 MB | 403.9 MB | 408.9 MB (+1.2%) |
| JPEG progressive 4:4:4, 8192 by 8192, 111 MB | 604.4 MB | 607.1 MB (+0.5%) |
| JPEG baseline, flat, 16384 by 4096, sampling 1x1, 1x4, 4x1 | 211.0 MB | 226.5 MB (+7.3%) |
| The same, sampling 1x1, 4x4, 4x4 | 210.0 MB | 226.5 MB (+7.8%) |
| The same, sampling 4x4, 1x1, 1x1 | 205.8 MB | 226.5 MB (+10.0%) |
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

zune-jpeg pads missing entropy-coded data with zeros, even in strict mode, and decodes a 140-byte file as an 8192 by 8192 image. For a sequential JPEG, the walk reads every code to the last block, so a scan cut short is refused as truncated, with or without an end marker appended. It also requires every component of the frame in exactly one scan: a file with one scan per component, cut after a scan and closed with an end marker, is truncated, and a component in two scans is malformed. For a progressive JPEG, the walk adds up the entropy-coded data of all scans, counting a stuffed 0xFF 0x00 as one byte and leaving out restart markers, and refuses as truncated a file with less than one bit per 8 by 8 block of every component of the frame: every complete scan sequence codes the DC coefficient of every block with a Huffman code of at least one bit. Encoders write more: flat images from Pillow with optimised Huffman tables took 2 bits per block at least, at sizes from 1 by 1 to 8192 by 8192, in every subsampling, baseline and progressive.

The check catches a progressive file whose scans are missing or nearly empty. A progressive file that keeps more data passes it and decodes as a degraded image, such as a progressive JPEG with only its first scan.

## Display hints

Posts section 10.4 says the hub supplies pixel width and height, a blurhash, a dominant colour and luminance, and does not fix their encoding. This crate chooses:

- **Width and height**: as shown, after the EXIF orientation.
- **Blurhash**: the reference algorithm, with 4 components along the longer side and 3 along the shorter, 4 by 4 for a square. It is computed from the image scaled to at most 128 pixels on its longer side, with transparent parts over the dominant colour.
- **Dominant colour**: the mean colour of the most common of 4096 colour cells (16 levels per channel), each pixel counted by its alpha, ties to the lowest cell. Three sRGB bytes; the text form is `#rrggbb`. Black for an image with no visible pixel.
- **Luminance**: the mean relative luminance as in WCAG 2, weighted by alpha, in thousandths: 0 is black, 1000 is white.

Scaling averages boxes of pixels with integer arithmetic. The sRGB curve comes from tables, and the cosine of the blurhash is computed from additions and multiplications only. IEEE 754 defines those exactly, while `cos` and `powf` differ between C libraries, so the hints are the same on every platform.

## Preview

A lossy WebP at quality 60, at most 128 pixels on its longer side, as shown, opaque over the dominant colour, with no metadata. The smooth test images give under 1 KB and random noise, the worst case, 9 KB, far below the 64 KiB that storage section 7.2 allows for role preview. The crate never returns a larger one.

## What the composer must do

The app's composer crops and re-encodes every photo before upload (posts section 10.5). For the hub to accept its output, it must:

- **Format**: write JPEG. Baseline is better than progressive: the hub reads a baseline JPEG to its last block, but not a progressive one (see "What an accepted image can still carry"). PNG is accepted, but iOS ImageIO PNG output commonly holds the Apple `iDOT` chunk, which is refused. Lossy WebP is accepted. Android writes lossless WebP at quality 100, which decision 13 refuses above about 1.8 MB of data, so write WebP below quality 100.
- **Gain maps and HDR**: drop gain maps before encoding (`Bitmap.setGainmap(null)` on Android). On Android 14 and later, `Bitmap.compress(JPEG)` on a bitmap that kept its gain map writes Ultra HDR: XMP, an MPF APP2 segment and a second JPEG after the end of the first, all refused. Write no HDR PNG chunks (`mDCV`, `cLLI`), which are refused.
- **Metadata**: write no XMP, IPTC, C2PA, MPF or thumbnails, and no EXIF tag outside the list under "EXIF". The simplest is no EXIF at all, or only the orientation. Leave out the date, the time zone and the device unless the creator chose to keep them. Keep accepted metadata under 64 KiB in total.
- **Orientation**: apply the orientation to the pixels and write orientation 1 or none. The hub accepts other orientations only for JPEG, and refuses them for PNG and WebP.
- **Colour**: write sRGB, or an ICC profile with only the tags of the ICC specification, no `meta` tag, and each text tag under 4096 bytes. Whether the profiles iOS and Android embed (Display P3, sRGB) pass has not been checked; test them before release, and if one is refused, write the image without a profile or with a small profile the app ships.
- **Size**: at most 16384 pixels on a side, 2^26 pixels in all and 64 MiB of file; the post rules of posts section 10.5 apply on top. A still image, one frame.

## Decisions

These are choices the owner may want different. Each names the alternative we rejected.

1. **Pure Rust decoders; AVIF and HEIC refused for now.** Rejected: libvips with its C loaders. See decision record 0003.
2. **A structure walk of our own before each decoder.** It enforces limits, finds metadata and refuses trailing data the same way for every format. Rejected: trusting each decoder's own checks, which differ, and some of which accept a truncated file in their default mode.
3. **Trailing data, and image data the decoder skips, are refused.** The hub publishes exact bytes by content id, and should publish only what it decoded and scanned. Bytes after the end of an image can hide another file, such as the second JPEG of a multi-picture file or the video of a motion photo. Bytes after the end of an image are refused, and so are a second image chunk in a WebP, a second zlib stream in PNG image data and data after the last block of a sequential JPEG scan. Accepted metadata blocks and JPEG coding tables can still carry bytes the hub never decodes, up to 64 KiB each in total, and the slack inside progressive JPEG scans and WebP image data up to the input limit; "What an accepted image can still carry" lists it all. Rejected: ignoring trailing bytes, as viewers do.
4. **Originals with location or identifying metadata are refused.** The original is public and content-addressed, so the hub cannot strip anything from it: whoever fetches it by its content id gets the GPS position of the creator's home. Refusing tells the app to fix it, and our composer writes none of it. XMP and IPTC are refused whole, because they are open-ended and routinely hold places and names. Free text (a JPEG comment, a PNG text chunk other than `Author`, the EXIF `ImageDescription` and `UserComment`, the ICC description and copyright) passes within the metadata limit, because the hub cannot judge it; JPEG and PNG text is reported. EXIF `Copyright` passes too: a creator may want it on the file. `XPComment` is refused although it is free text, because Windows writes it together with `XPAuthor`. Derived output carries no metadata from the input. Rejected: accepting such originals and stripping metadata only from what the hub derives, which leaves the location public; and refusing all metadata, which would refuse the orientation and the ICC profile that display needs.
5. **EXIF orientation is applied for JPEG and refused for PNG and WebP unless it is 1.** Browsers and phone image libraries apply it for JPEG, but do not agree for PNG and WebP, so the shown size, and the aspect check of posts section 10.5, would depend on the viewer. Rejected: applying it for all three.
6. **Animation is refused by default (`max_frames` 1).** Version 1 posts have still images, and motion belongs to the video block and its pipeline. The crate supports animation fully; raising the limit is enough. Rejected: accepting animated images and hinting from the first frame.
7. **The display hints as described above**, computed from a 128-pixel image. Rejected: hints from the full image, which costs more and gives the same placeholders.
8. **The preview is a 128-pixel lossy WebP.** WebP decodes on every platform the app supports, and `image-webp` already decodes for us. Rejected: JPEG, whose pure Rust encoder carries the IJG licence that `deny.toml` does not allow; PNG and lossless WebP, several times larger for photos; AVIF, whose pure Rust encoder is large and slow; and 64 pixels, too blurry to recognise a photo when a provider is offline.
9. **No colour management.** An ICC profile is reported, and pixels are read as sRGB. The hints and the preview are placeholders. Rejected: converting with `moxcms` now, which adds a dependency before full-size renditions need it.
10. **Own `ImageType`** rather than `ws_protocol::MediaType`, so this crate builds without the cryptography crates. The codes match storage section 7.1.
11. **Metadata is accepted from lists, everything else refused**: blocks in each format, tags in EXIF and in ICC profiles. A list of refused blocks missed every block it did not name, such as XMP under another identifier, IPTC under an older one, and C2PA manifests, which recent phones write and which name the signer; a list of refused EXIF tags let XMP, IPTC and names through inside EXIF. The lists also refuse harmless ancillary chunks such as PNG `tIME`, `sPLT` and the HDR chunks `mDCV` and `cLLI`; they can be added when an app needs them. Rejected: longer lists of refused blocks and tags.
12. **Thumbnails are refused.** An EXIF or JFIF thumbnail is a second image the hub never decodes or checks, and for a cropped photo it can show the uncropped original. Nearly every camera JPEG has one in IFD1; the composer's output has none. Rejected: accepting them, and stripping them, which the content-addressed original rules out.
13. **Lossless WebP is bounded by its size.** image-webp builds the Huffman tables of every group a lossless image names, up to 65536 groups of five tables, before it decodes a pixel: a 4.7 MB file of 1 by 1 pixels made it hold 689 MB. Without decoding the image's entropy image, the walk can only bound the tables by the bits that describe them, at most 36 bytes per bit. So the estimate adds 288 bytes per byte of lossless data, and at the default limit WebPs with more than about 1.8 MB of lossless data are refused. That refuses every lossless photo and many screenshots with photos in them. The composer writes JPEG, or lossy WebP below quality 100. Android writes lossless WebP at quality 100, which this bound refuses above about 1.8 MB. Rejected: decoding the lossless headers ourselves to count the groups, which means a second lossless decoder; and accepting the risk. The better fix is upstream: building tables only for the groups an image uses, as libwebp does.
14. **`max_frames` 0 refuses every image.** A still image is one frame. Rejected: reading 0 as 1.
15. **The EXIF tags under "EXIF" pass, every other tag is refused.** The list covers what phones and plain encoders write about the pixels and the exposure, the device and software names, the date and time with its offset, and three free-text tags. The date, the offset and the device names describe the creator's circumstances; the owner may want them refused too, which would refuse most phone photos that kept their EXIF unless the composer drops it. Rejected: refusing all EXIF but the orientation, which refuses ordinary camera files; and a list of refused tags, see decision 11.
16. **Accepted metadata is bounded at 64 KiB in total, and JPEG tables at 64 KiB.** The hub cannot decode free text, ICC tag data or the values of EXIF tags, so a bound is the only limit on what they carry. A phone photo's metadata takes a few KB without its thumbnail. Rejected: no bound, which lets a whole file ride in a comment; and refusing free text, see decision 4.
17. **Sequential JPEG scans are read code by code; progressive scans are not.** Reading a sequential scan to its last block needs only the Huffman tables, and refuses both slack after it and a cut scan. A progressive scan that refines AC coefficients needs the state of every coefficient from earlier scans to know how many bits each block takes, which is a large part of a decoder. So slack inside progressive scans passes. Rejected: refusing progressive JPEGs, which would close the gap at the cost of refusing many files from the web; the owner may prefer that, since the composer writes baseline.
18. **PNG image data is inflated a second time.** It is the one way to know where each zlib stream ends: the png crate does not say, and fdeflate, which it uses, reads up to 8 bytes ahead and counts them as read. miniz_oxide says exactly how many bytes the stream used, already in the tree through png, and forbids unsafe code. It makes inspecting a PNG about 2.3 times as slow, measured on a busy machine. Rejected: trusting the decoder, which lets a second image follow the first.

## Testing

```sh
cargo test -p ws-imaging
```

- Unit tests for the EXIF reader, the ICC check, the zlib stream check, the JPEG code reader, the orientation maps, the scaling, the sRGB tables and the cosine.
- `tests/inspect.rs`: each type and colour model, every refusal, a decompression bomb and a truncated file for each format (every proper prefix of each sample), trailing data, frames, total pixels and scans; JPEGs built marker by marker for non-interleaved scans, unusual sampling, restart intervals, fill bytes before markers, scans that leave out or repeat a component, and missing data; refused and unlisted EXIF tags in each directory and in big-endian blocks, repeated tags, next-directory pointers, counts, and bytes after a text or in an inline field; WebP bitstreams larger and smaller than their canvas or frame in every coding, and the bitstream, alpha and reserved header fields; files hidden in image data, ICC profiles, comments and EXIF; the metadata lists and limit of each format; and limits just below the measured memory of each WebP coding, with noise for lossy data.
- `tests/hints.rs`: known answers for the hints from an independent Python implementation, for RGB, RGBA, grey and 16-bit PNGs and a grey JPEG, previews without metadata, the worst-case preview size, and pinned fingerprints of the output for determinism.
- `tests/props.rs`: proptest feeds arbitrary bytes, bytes behind a valid signature and mutated valid images, among them an extended WebP with a raw alpha plane and an animation of a lossy and a lossless frame, with small limits so each case bounds its work. No case may panic, pass a limit or take more than 10 seconds.

`tests/fixtures/README.md` says how each fixture was made. The measured peaks above come from a counting allocator outside the repository; the tests check the estimate's terms, not the peaks.

## Fuzzing

`fuzz/` holds a cargo-fuzz target for the inspect and derive paths, in its own workspace, outside CI. Its `Cargo.lock` holds the workspace's version of every crate they share, so the fuzzer runs the decoders the hub ships; update it with the workspace's lock file. Run it with a nightly toolchain and cargo-fuzz installed, from this directory:

```sh
cargo +nightly fuzz run inspect
```

## Not here yet

- **AVIF and HEIC decoding.** No memory-safe AV1 or HEVC decoder is mature enough for untrusted input. HEVC also carries patent licensing questions.
- **Process isolation of the decoder.** The decoders run in the caller's process, so a decoder bug that escapes the limits takes the worker with it. A separate process with a seccomp sandbox and memory limits would contain it, and would also make a C decoder for AVIF and HEIC acceptable.
- **Reading progressive JPEG scans and WebP bitstreams to their end.** Slack inside them passes, see decision 17. Closing it needs our own pass over progressive scans with the state of every coefficient, and over the VP8 and VP8L bitstreams, or a decoder that reports how far it read.
- **Renditions for full-size display.** The plan has AVIF and WebP renditions in derivations (storage section 9). They need an encoder choice of their own and colour management.
- **Video.** Inspection, poster frames and HLS for the video block.
- **Colour management**, see decision 9.

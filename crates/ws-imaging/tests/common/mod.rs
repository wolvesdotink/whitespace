//! Builders for test images. Every image is drawn here from arithmetic or
//! read from `tests/fixtures`, whose README says how each file was made.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::path::Path;

pub fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// RGB pixels of a gradient: red grows to the right, green downwards.
pub fn gradient_rgb(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            out.push((x * 255 / (width - 1).max(1)) as u8);
            out.push((y * 255 / (height - 1).max(1)) as u8);
            out.push(128);
        }
    }
    out
}

pub fn solid(width: u32, height: u32, pixel: &[u8]) -> Vec<u8> {
    pixel.repeat((width * height) as usize)
}

pub fn png_encode(width: u32, height: u32, colour: png::ColorType, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(colour);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
    }
    out
}

/// A 16-bit RGB PNG of 8-bit samples: each sample's high byte is the
/// 8-bit value and its low byte 0x7F.
pub fn png_rgb16(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let wide: Vec<u8> = data.iter().flat_map(|&v| [v, 0x7F]).collect();
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&wide).unwrap();
    }
    out
}

/// Grey levels that grow to the right and downwards.
pub fn grey_gradient(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            out.push(((x * 255 / (width - 1) + y * 255 / (height - 1)) / 2) as u8);
        }
    }
    out
}

pub fn png_rgb(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    png_encode(width, height, png::ColorType::Rgb, data)
}

/// An APNG whose frames are the given RGB images, the first one also the
/// still image.
pub fn apng(width: u32, height: u32, frames: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(frames.len() as u32, 0).unwrap();
        let mut writer = encoder.write_header().unwrap();
        for frame in frames {
            writer.write_image_data(frame).unwrap();
        }
    }
    out
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

pub fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut checked = kind.to_vec();
    checked.extend_from_slice(data);
    out.extend_from_slice(&crc32(&checked).to_be_bytes());
    out
}

/// Inserts a chunk right after the image header.
pub fn png_insert(png: &[u8], kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    // Signature (8) and IHDR (8 + 13 + 4).
    let at = 8 + 25;
    let mut out = png[..at].to_vec();
    out.extend_from_slice(&png_chunk(kind, data));
    out.extend_from_slice(&png[at..]);
    out
}

/// Changes the data of every chunk of this kind and rewrites its checksum.
pub fn png_patch_chunks(png: &[u8], kind: &[u8; 4], mut change: impl FnMut(&mut [u8])) -> Vec<u8> {
    let mut out = png.to_vec();
    let mut i = 8;
    while i + 8 <= out.len() {
        let len = u32::from_be_bytes([out[i], out[i + 1], out[i + 2], out[i + 3]]) as usize;
        if &out[i + 4..i + 8] == kind {
            change(&mut out[i + 8..i + 8 + len]);
            let crc = crc32(&out[i + 4..i + 8 + len]);
            out[i + 8 + len..i + 12 + len].copy_from_slice(&crc.to_be_bytes());
        }
        i += 12 + len;
    }
    out
}

/// Rewrites the width and height in the image header, with a valid
/// checksum.
pub fn png_set_size(png: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = png.to_vec();
    out[16..20].copy_from_slice(&width.to_be_bytes());
    out[20..24].copy_from_slice(&height.to_be_bytes());
    let crc = crc32(&out[12..29]);
    out[29..33].copy_from_slice(&crc.to_be_bytes());
    out
}

pub fn webp_encode(width: u32, height: u32, data: &[u8], lossy: bool, alpha: bool) -> Vec<u8> {
    webp_with(width, height, data, lossy, alpha, |_| {})
}

pub fn webp_with(
    width: u32,
    height: u32,
    data: &[u8],
    lossy: bool,
    alpha: bool,
    setup: impl FnOnce(&mut image_webp::WebPEncoder<&mut Vec<u8>>),
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = image_webp::WebPEncoder::new(&mut out);
    let mut params = image_webp::EncoderParams::default();
    params.use_lossy = lossy;
    params.lossy_quality = 90;
    encoder.set_params(params);
    setup(&mut encoder);
    let colour = if alpha {
        image_webp::ColorType::Rgba8
    } else {
        image_webp::ColorType::Rgb8
    };
    encoder.encode(data, width, height, colour).unwrap();
    out
}

/// The chunks of a RIFF WebP after the header, as (kind, data).
pub fn webp_chunks(webp: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut out = Vec::new();
    let mut i = 12;
    while i + 8 <= webp.len() {
        let kind = [webp[i], webp[i + 1], webp[i + 2], webp[i + 3]];
        let size =
            u32::from_le_bytes([webp[i + 4], webp[i + 5], webp[i + 6], webp[i + 7]]) as usize;
        out.push((kind, webp[i + 8..i + 8 + size].to_vec()));
        i += 8 + size + (size & 1);
    }
    out
}

pub fn riff(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (kind, data) in chunks {
        body.extend_from_slice(*kind);
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn u24(v: u32) -> [u8; 3] {
    let b = v.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// The image chunk of a simple WebP of a gradient, as (kind, data).
pub fn webp_bitstream(width: u32, height: u32, lossy: bool) -> ([u8; 4], Vec<u8>) {
    let simple = webp_encode(width, height, &gradient_rgb(width, height), lossy, false);
    let chunk = webp_chunks(&simple).remove(0);
    assert_eq!(&chunk.0, if lossy { b"VP8 " } else { b"VP8L" });
    chunk
}

/// The data of a `VP8X` chunk: flags, then the canvas size.
pub fn vp8x(width: u32, height: u32, flags: u8) -> Vec<u8> {
    let mut out = vec![flags, 0, 0, 0];
    out.extend_from_slice(&u24(width - 1));
    out.extend_from_slice(&u24(height - 1));
    out
}

/// The data of an `ANMF` chunk: the frame's offset and size, 100 ms,
/// blending off and no disposal, as libwebp writes a key frame, then its
/// chunks.
pub fn anmf(x: u32, y: u32, width: u32, height: u32, chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u24(x / 2));
    out.extend_from_slice(&u24(y / 2));
    out.extend_from_slice(&u24(width - 1));
    out.extend_from_slice(&u24(height - 1));
    out.extend_from_slice(&u24(100));
    out.push(0x02);
    for (kind, data) in chunks {
        out.extend_from_slice(*kind);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    }
    out
}

/// The data of an `ANMF` chunk with blending on: the frame is blended
/// over the canvas instead of replacing it.
pub fn blended(mut anmf: Vec<u8>) -> Vec<u8> {
    anmf[15] &= !0x02;
    anmf
}

/// Sets the width and height in the frame header of `VP8 ` data, keeping
/// the scaling bits.
pub fn vp8_set_size(data: &mut [u8], width: u16, height: u16) {
    assert_eq!(&data[3..6], &[0x9d, 0x01, 0x2a]);
    for (at, value) in [(6, width), (8, height)] {
        let old = u16::from_le_bytes([data[at], data[at + 1]]);
        let new = (old & 0xC000) | value;
        data[at..at + 2].copy_from_slice(&new.to_le_bytes());
    }
}

/// An animated WebP whose frames are lossless RGB images of the full
/// canvas, each shown for 100 ms with blending off.
pub fn animated_webp(width: u32, height: u32, frames: &[Vec<u8>]) -> Vec<u8> {
    let mut vp8x = vec![0x02, 0, 0, 0];
    vp8x.extend_from_slice(&u24(width - 1));
    vp8x.extend_from_slice(&u24(height - 1));
    let mut chunks: Vec<(&[u8; 4], Vec<u8>)> = vec![(b"VP8X", vp8x), (b"ANIM", vec![0; 6])];
    for frame in frames {
        let still = webp_encode(width, height, frame, false, false);
        let (kind, data) = webp_chunks(&still).remove(0);
        assert_eq!(&kind, b"VP8L");
        let mut anmf = Vec::new();
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(width - 1));
        anmf.extend_from_slice(&u24(height - 1));
        anmf.extend_from_slice(&u24(100));
        anmf.push(0x02);
        anmf.extend_from_slice(b"VP8L");
        anmf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        anmf.extend_from_slice(&data);
        if data.len() % 2 == 1 {
            anmf.push(0);
        }
        chunks.push((b"ANMF", anmf));
    }
    riff(&chunks)
}

/// Rewrites the width and height in the header of a simple lossless WebP.
pub fn webp_lossless_set_size(webp: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = webp.to_vec();
    assert_eq!(&out[12..16], b"VP8L");
    // After the chunk header: the signature 0x2f, then 14 bits of width - 1,
    // 14 bits of height - 1, 1 bit of alpha and 3 bits of version.
    let old = u32::from_le_bytes([out[21], out[22], out[23], out[24]]);
    let rest = old & 0xF000_0000;
    let packed = (width - 1) | ((height - 1) << 14) | rest;
    out[21..25].copy_from_slice(&packed.to_le_bytes());
    out
}

/// Inserts a JPEG marker segment right after the start-of-image marker.
pub fn jpeg_insert(jpeg: &[u8], marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// The position of the first frame header (SOF0 to SOF2) of a JPEG.
pub fn jpeg_sof(jpeg: &[u8]) -> usize {
    let mut i = 2;
    loop {
        assert_eq!(jpeg[i], 0xFF);
        let marker = jpeg[i + 1];
        if matches!(marker, 0xC0..=0xC2) {
            return i;
        }
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        i += 2 + len;
    }
}

/// Rewrites the width and height in the frame header of a JPEG.
pub fn jpeg_set_size(jpeg: &[u8], width: u16, height: u16) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    let at = jpeg_sof(jpeg) + 5;
    out[at..at + 2].copy_from_slice(&height.to_be_bytes());
    out[at + 2..at + 4].copy_from_slice(&width.to_be_bytes());
    out
}

/// The value of an EXIF entry for [`tiff`].
#[derive(Clone)]
pub enum Value {
    Short(u16),
    Long(u32),
    /// The offset of another directory of the block, by its index.
    Dir(usize),
    /// A value of any TIFF type: the type, the count and the bytes, in the
    /// block's byte order. Bytes that do not fit in the entry go after the
    /// directories.
    Raw(u16, u32, Vec<u8>),
}

impl Value {
    /// An ASCII value with its closing NUL.
    pub fn ascii(text: &str) -> Value {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        Value::Raw(2, bytes.len() as u32, bytes)
    }

    /// Bytes of type UNDEFINED.
    pub fn undefined(bytes: &[u8]) -> Value {
        Value::Raw(7, bytes.len() as u32, bytes.to_vec())
    }
}

/// A directory for [`tiff`]: its entries, and the index of the next
/// directory on the chain.
pub struct Ifd {
    pub entries: Vec<(u16, Value)>,
    pub next: Option<usize>,
}

impl Ifd {
    pub fn new(entries: &[(u16, Value)]) -> Self {
        Ifd {
            entries: entries.to_vec(),
            next: None,
        }
    }
}

/// A TIFF structure as EXIF uses it. The first directory is IFD0; the
/// others follow in order, then the values too large for their entries,
/// each on an even offset.
pub fn tiff(big_endian: bool, dirs: &[Ifd]) -> Vec<u8> {
    let u16b = |v: u16| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let u32b = |v: u32| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut offsets = Vec::new();
    let mut at = 8;
    for dir in dirs {
        offsets.push(at as u32);
        at += 2 + dir.entries.len() * 12 + 4;
    }
    let mut values: Vec<u8> = Vec::new();
    let mut out = if big_endian {
        b"MM\x00\x2a".to_vec()
    } else {
        b"II\x2a\x00".to_vec()
    };
    out.extend_from_slice(&u32b(8));
    for dir in dirs {
        out.extend_from_slice(&u16b(dir.entries.len() as u16));
        for (tag, value) in &dir.entries {
            out.extend_from_slice(&u16b(*tag));
            let (kind, count, field) = match value {
                // A SHORT sits in the first two bytes of the field.
                Value::Short(v) => {
                    let mut f = u16b(*v).to_vec();
                    f.extend_from_slice(&[0, 0]);
                    (3, 1, f)
                }
                Value::Long(v) => (4, 1, u32b(*v).to_vec()),
                Value::Dir(i) => (4, 1, u32b(offsets[*i]).to_vec()),
                Value::Raw(kind, count, bytes) if bytes.len() <= 4 => {
                    let mut f = bytes.clone();
                    f.resize(4, 0);
                    (*kind, *count, f)
                }
                Value::Raw(kind, count, bytes) => {
                    let offset = (at + values.len()) as u32;
                    values.extend_from_slice(bytes);
                    if values.len() % 2 == 1 {
                        values.push(0);
                    }
                    (*kind, *count, u32b(offset).to_vec())
                }
            };
            out.extend_from_slice(&u16b(kind));
            out.extend_from_slice(&u32b(count));
            out.extend_from_slice(&field);
        }
        out.extend_from_slice(&u32b(dir.next.map_or(0, |i| offsets[i])));
    }
    out.extend_from_slice(&values);
    out
}

/// A little-endian EXIF block. `first` holds SHORT entries of the first
/// directory; `exif_tags` and `gps_tags` become entries of the EXIF and GPS
/// directories, each with a SHORT value of 1, except the GPS version, which
/// is 2.3.0.0 as the standard writes it.
pub fn exif(first: &[(u16, u16)], exif_tags: &[u16], gps_tags: &[u16]) -> Vec<u8> {
    let mut ifd0: Vec<(u16, Value)> = first.iter().map(|&(t, v)| (t, Value::Short(v))).collect();
    let mut dirs = vec![];
    for (pointer, tags) in [(0x8769, exif_tags), (0x8825, gps_tags)] {
        if !tags.is_empty() {
            ifd0.push((pointer, Value::Dir(dirs.len() + 1)));
            let entries: Vec<_> = tags
                .iter()
                .map(|&t| match (pointer, t) {
                    (0x8825, 0) => (t, gps_version()),
                    _ => (t, Value::Short(1)),
                })
                .collect();
            dirs.push(Ifd::new(&entries));
        }
    }
    dirs.insert(0, Ifd::new(&ifd0));
    tiff(false, &dirs)
}

/// The value of a GPS version entry: four bytes, 2.3.0.0.
pub fn gps_version() -> Value {
    Value::Raw(1, 4, vec![2, 3, 0, 0])
}

pub fn exif_orientation(value: u16) -> Vec<u8> {
    exif(&[(0x0112, value)], &[], &[])
}

/// GPS latitude reference and latitude.
pub fn exif_gps() -> Vec<u8> {
    exif(&[], &[], &[1, 2])
}

pub fn jpeg_with_exif(jpeg: &[u8], block: &[u8]) -> Vec<u8> {
    let mut body = b"Exif\0\0".to_vec();
    body.extend_from_slice(block);
    jpeg_insert(jpeg, 0xE1, &body)
}

/// An ICC tag of type `mluc` holding one English text.
pub fn icc_text(text: &str) -> Vec<u8> {
    let mut out = b"mluc\0\0\0\0".to_vec();
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(b"enUS");
    let utf16: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
    out.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
    out.extend_from_slice(&28u32.to_be_bytes());
    out.extend_from_slice(&utf16);
    out
}

/// An ICC profile with these tags, as a display profile of version 4.4
/// would hold them. Tags with the same data share it, and each tag starts on
/// a 4-byte boundary.
pub fn icc_with(tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0u8; 128];
    out[8..12].copy_from_slice(&0x0440_0000u32.to_be_bytes());
    out[12..16].copy_from_slice(b"mntr");
    out[16..20].copy_from_slice(b"RGB ");
    out[20..24].copy_from_slice(b"XYZ ");
    out[36..40].copy_from_slice(b"acsp");
    for (i, v) in [0x0000_F6D6u32, 0x0001_0000, 0x0000_D32D]
        .iter()
        .enumerate()
    {
        out[68 + 4 * i..72 + 4 * i].copy_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    let base = 132 + tags.len() * 12;
    let mut data: Vec<u8> = Vec::new();
    let mut placed: Vec<(&[u8], usize)> = Vec::new();
    for (signature, bytes) in tags {
        let offset = match placed.iter().find(|(b, _)| b == &&bytes[..]) {
            Some(&(_, offset)) => offset,
            None => {
                while !data.len().is_multiple_of(4) {
                    data.push(0);
                }
                let offset = base + data.len();
                data.extend_from_slice(bytes);
                placed.push((bytes, offset));
                offset
            }
        };
        out.extend_from_slice(*signature);
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    }
    out.extend_from_slice(&data);
    let len = out.len() as u32;
    out[0..4].copy_from_slice(&len.to_be_bytes());
    out
}

/// A small sRGB-like display profile: a description, a copyright, the
/// white point, the three primaries and one tone curve for all three.
pub fn icc_profile() -> Vec<u8> {
    let xyz = |x: u32, y: u32, z: u32| {
        let mut out = b"XYZ \0\0\0\0".to_vec();
        for v in [x, y, z] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        out
    };
    let curve = b"curv\0\0\0\0\0\0\0\0".to_vec();
    icc_with(&[
        (b"desc", icc_text("Test RGB")),
        (b"cprt", icc_text("CC0")),
        (b"wtpt", xyz(0xF6D6, 0x1_0000, 0xD32D)),
        (b"rXYZ", xyz(0x6FA2, 0x38F5, 0x0390)),
        (b"gXYZ", xyz(0x6299, 0xB785, 0x18DA)),
        (b"bXYZ", xyz(0x24A0, 0x0F84, 0xB6CF)),
        (b"rTRC", curve.clone()),
        (b"gTRC", curve.clone()),
        (b"bTRC", curve),
    ])
}

/// Inserts an ICC profile as APP2 segments of at most 65519 bytes each.
pub fn jpeg_with_icc(jpeg: &[u8], profile: &[u8]) -> Vec<u8> {
    let pieces: Vec<&[u8]> = profile.chunks(65519).collect();
    let mut out = jpeg.to_vec();
    for (i, piece) in pieces.iter().enumerate().rev() {
        let mut body = b"ICC_PROFILE\0".to_vec();
        body.push(i as u8 + 1);
        body.push(pieces.len() as u8);
        body.extend_from_slice(piece);
        out = jpeg_insert(&out, 0xE2, &body);
    }
    out
}

/// A zlib stream of stored blocks, which every inflater reads. The tests
/// use it where they need exact control over the compressed bytes.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = if data.is_empty() {
        vec![&[]]
    } else {
        data.chunks(65535).collect()
    };
    for (i, block) in blocks.iter().enumerate() {
        out.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// A PNG `iCCP` chunk's data for this profile.
pub fn iccp(profile: &[u8]) -> Vec<u8> {
    let mut out = b"icc\0\0".to_vec();
    out.extend_from_slice(&zlib_stored(profile));
    out
}

/// FNV-1a, 64 bits: a short stable fingerprint of output bytes.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

/// A JPEG scan for [`crafted_jpeg`]: the indices of its components in the
/// frame, the spectral range, and the bytes of entropy-coded data.
pub struct Scan {
    pub components: Vec<u8>,
    pub spectral: (u8, u8),
    pub data: usize,
}

/// A JPEG built marker by marker, for inputs no encoder writes. `sof` is
/// the frame marker, such as 0xC0 (baseline) or 0xC2 (progressive, which
/// the walk refuses), `sampling` the sampling factors of each component.
/// Every Huffman table holds one code of one bit for the symbol 0: a DC
/// difference of 0, and an end of block. So a block costs two bits in a
/// baseline scan, and data of zero bytes decodes to a flat grey image.
pub fn crafted_jpeg(
    sof: u8,
    width: u16,
    height: u16,
    sampling: &[(u8, u8)],
    scans: &[Scan],
) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    let segment = |out: &mut Vec<u8>, marker: u8, body: &[u8]| {
        out.extend_from_slice(&[0xFF, marker]);
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
    };
    let mut dqt = vec![0];
    dqt.extend_from_slice(&[1; 64]);
    segment(&mut out, 0xDB, &dqt);
    let mut frame = vec![8];
    frame.extend_from_slice(&height.to_be_bytes());
    frame.extend_from_slice(&width.to_be_bytes());
    frame.push(sampling.len() as u8);
    for (i, &(h, v)) in sampling.iter().enumerate() {
        frame.extend_from_slice(&[i as u8 + 1, (h << 4) | v, 0]);
    }
    segment(&mut out, sof, &frame);
    for class in [0x00, 0x10] {
        let mut dht = vec![class, 1];
        dht.extend_from_slice(&[0; 15]);
        dht.push(0);
        segment(&mut out, 0xC4, &dht);
    }
    for scan in scans {
        let mut sos = vec![scan.components.len() as u8];
        for &c in &scan.components {
            sos.extend_from_slice(&[c + 1, 0x00]);
        }
        sos.extend_from_slice(&[scan.spectral.0, scan.spectral.1, 0]);
        segment(&mut out, 0xDA, &sos);
        out.extend(std::iter::repeat_n(0u8, scan.data));
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// A baseline JPEG of grey pixels whose components each have a scan of
/// their own, with exactly the data each needs.
pub fn non_interleaved_jpeg(width: u16, height: u16, components: u8) -> Vec<u8> {
    let blocks = usize::from(width).div_ceil(8) * usize::from(height).div_ceil(8);
    let scans: Vec<Scan> = (0..components)
        .map(|c| Scan {
            components: vec![c],
            spectral: (0, 63),
            data: (blocks * 2).div_ceil(8),
        })
        .collect();
    crafted_jpeg(
        0xC0,
        width,
        height,
        &vec![(1, 1); components.into()],
        &scans,
    )
}

/// Bits written the way the lossless WebP format reads them: values from
/// their lowest bit, Huffman codes from their first bit.
struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u32, bits: u32) {
        self.acc |= u64::from(value) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    fn code(&mut self, code: u32, len: u32) {
        for i in (0..len).rev() {
            self.put((code >> i) & 1, 1);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// A lossless WebP of 1 by 1 pixels whose entropy image names group
/// `groups - 1`, so the decoder reads `groups` groups of five Huffman
/// codes before the pixel, each code with a table of 1024 entries. A valid
/// file: the pixel decodes as transparent black.
pub fn webp_huffman_groups(groups: u32) -> Vec<u8> {
    let mut b = Bits {
        out: Vec::new(),
        acc: 0,
        n: 0,
    };
    // Signature, width and height minus 1, no alpha, version 0.
    b.put(0x2f, 8);
    b.put(0, 14);
    b.put(0, 14);
    b.put(0, 1);
    b.put(0, 3);
    // No transform, no colour cache, an entropy image of 4 by 4 blocks.
    b.put(0, 1);
    b.put(0, 1);
    b.put(1, 1);
    b.put(0, 3);
    // The entropy image: no colour cache and five codes of one symbol each,
    // so its pixels take no bits. Red and green name the group.
    b.put(0, 1);
    let top = groups - 1;
    for symbol in [top & 0xFF, top >> 8, 0, 0, 0] {
        b.put(1, 1);
        b.put(0, 1);
        b.put(1, 1);
        b.put(symbol, 8);
    }
    // Each code: a code-length code that gives symbols 0 to 15 four bits
    // each, then 11 code lengths, 1 to 10 and 10 again.
    let order = [
        17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
    ];
    for _ in 0..groups * 5 {
        b.put(0, 1);
        b.put(15, 4);
        for s in order {
            b.put(if s < 16 { 4 } else { 0 }, 3);
        }
        b.put(1, 1);
        b.put(1, 3);
        b.put(9, 4);
        for len in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 10] {
            b.code(len, 4);
        }
    }
    // The pixel: the one-bit code 0 of each code, symbol 0.
    b.put(0, 8);
    riff(&[(b"VP8L", b.finish())])
}

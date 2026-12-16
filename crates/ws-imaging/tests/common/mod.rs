//! Builders for test images. Every image is drawn here from arithmetic or
//! read from `tests/fixtures`, whose README says how each file was made.

#![allow(dead_code)]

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

/// An animated WebP whose frames are lossless RGB images of the full
/// canvas, each shown for 100 ms.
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
        anmf.push(0);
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
/// 0xC0 (baseline) or 0xC2 (progressive), `sampling` the sampling factors of
/// each component. Every Huffman table holds one code of one bit for the
/// symbol 0: a DC difference of 0, and an end of block. So a block costs
/// two bits in a baseline scan and one in a progressive DC scan, and data
/// of zero bytes decodes to a flat grey image.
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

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

fn riff(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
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

/// A little-endian EXIF block. `first` holds SHORT entries of the first
/// directory; `exif_tags` and `gps_tags` become entries of the EXIF and GPS
/// directories, each with a LONG value of 0.
pub fn exif(first: &[(u16, u16)], exif_tags: &[u16], gps_tags: &[u16]) -> Vec<u8> {
    let n_first =
        first.len() + usize::from(!exif_tags.is_empty()) + usize::from(!gps_tags.is_empty());
    let exif_at = 8 + 2 + n_first * 12 + 4;
    let exif_len = if exif_tags.is_empty() {
        0
    } else {
        2 + exif_tags.len() * 12 + 4
    };
    let gps_at = exif_at + exif_len;
    let mut entries: Vec<(u16, u16, u32)> =
        first.iter().map(|&(t, v)| (t, 3, u32::from(v))).collect();
    if !exif_tags.is_empty() {
        entries.push((0x8769, 4, exif_at as u32));
    }
    if !gps_tags.is_empty() {
        entries.push((0x8825, 4, gps_at as u32));
    }
    let mut out = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    let directory = |out: &mut Vec<u8>, entries: &[(u16, u16, u32)]| {
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for &(tag, kind, value) in entries {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
    };
    directory(&mut out, &entries);
    for tags in [exif_tags, gps_tags] {
        if !tags.is_empty() {
            let entries: Vec<_> = tags.iter().map(|&t| (t, 4, 0)).collect();
            directory(&mut out, &entries);
        }
    }
    out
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

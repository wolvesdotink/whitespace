//! Test images for the scan, drawn here from arithmetic or taken from the
//! fixtures of `ws-imaging`, whose README says how each was made.

/// A baseline JPEG of `crates/ws-imaging/tests/fixtures`.
const BASELINE_JPEG: &[u8] = include_bytes!("../../../../ws-imaging/tests/fixtures/baseline.jpg");

/// A progressive JPEG of the same fixtures, which the hub refuses.
pub const PROGRESSIVE_JPEG: &[u8] =
    include_bytes!("../../../../ws-imaging/tests/fixtures/progressive.jpg");

/// RGB pixels in a pattern that `seed` changes.
fn pixels(width: u32, height: u32, seed: u8) -> Vec<u8> {
    (0..width.saturating_mul(height).saturating_mul(3))
        .map(|i| u8::try_from(i % 251).unwrap_or(0).wrapping_add(seed))
        .collect()
}

/// An RGB PNG with the text chunks `texts`; with `animation`, an APNG of
/// that many frames.
fn png_with(
    width: u32,
    height: u32,
    seed: u8,
    texts: &[(&str, &str)],
    animation: Option<u32>,
) -> Vec<u8> {
    let data = pixels(width, height, seed);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        for (keyword, text) in texts {
            encoder
                .add_text_chunk((*keyword).to_owned(), (*text).to_owned())
                .unwrap_or_else(|err| panic!("{err}"));
        }
        if let Some(frames) = animation {
            encoder
                .set_animated(frames, 0)
                .unwrap_or_else(|err| panic!("{err}"));
        }
        let mut writer = encoder.write_header().unwrap_or_else(|err| panic!("{err}"));
        for _ in 0..animation.unwrap_or(1) {
            writer
                .write_image_data(&data)
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }
    out
}

/// A PNG with an EXIF block that holds the orientation `orientation`.
pub fn png_with_orientation(orientation: u8) -> Vec<u8> {
    // Little-endian TIFF: one directory at 8 with one entry, the
    // orientation (0x0112) as one SHORT.
    let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    tiff.extend_from_slice(&[1, 0]);
    tiff.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0]);
    tiff.extend_from_slice(&[0, 0, 0, 0]);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, 8, 6);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap_or_else(|err| panic!("{err}"));
        writer
            .write_chunk(png::chunk::eXIf, &tiff)
            .unwrap_or_else(|err| panic!("{err}"));
        writer
            .write_image_data(&pixels(8, 6, 0))
            .unwrap_or_else(|err| panic!("{err}"));
    }
    out
}

/// A small RGB PNG that the scan accepts. Each `seed` gives other bytes.
pub fn png(seed: u8) -> Vec<u8> {
    png_with(8, 6, seed, &[], None)
}

/// A PNG one pixel wider than the scanner allows.
pub fn png_too_wide() -> Vec<u8> {
    png_with(16_385, 1, 0, &[], None)
}

/// An animated PNG of two frames. The scanner allows still images only.
pub fn apng() -> Vec<u8> {
    png_with(8, 6, 0, &[], Some(2))
}

/// An animated PNG of one frame, which the scanner refuses as it refuses
/// every animation.
pub fn apng_of_one_frame() -> Vec<u8> {
    png_with(8, 6, 0, &[], Some(1))
}

/// A PNG that names its author, which is personal metadata.
pub fn png_with_author() -> Vec<u8> {
    png_with(8, 6, 0, &[("Author", "someone")], None)
}

/// A baseline JPEG that the scan accepts, with a comment that `seed`
/// changes, so each seed gives other bytes.
pub fn jpeg(seed: u8) -> Vec<u8> {
    jpeg_insert(0xFE, &[b'c', seed])
}

/// The baseline JPEG with an EXIF block that holds a GPS latitude.
pub fn jpeg_with_location() -> Vec<u8> {
    // Little-endian TIFF: the first directory at 8 holds only the GPS
    // pointer, to the GPS directory at 26, which holds the GPS version
    // 2.3.0.0, a latitude reference and a latitude, each in its entry.
    let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    tiff.extend_from_slice(&[1, 0]);
    tiff.extend_from_slice(&[0x25, 0x88, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0]);
    tiff.extend_from_slice(&[0, 0, 0, 0]);
    tiff.extend_from_slice(&[3, 0]);
    tiff.extend_from_slice(&[0, 0, 1, 0, 4, 0, 0, 0, 2, 3, 0, 0]);
    tiff.extend_from_slice(&[1, 0, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    tiff.extend_from_slice(&[2, 0, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    tiff.extend_from_slice(&[0, 0, 0, 0]);
    let mut body = b"Exif\0\0".to_vec();
    body.extend_from_slice(&tiff);
    jpeg_insert(0xE1, &body)
}

/// The baseline JPEG, 16 by 12 pixels, with an EXIF block that holds the
/// orientation `orientation`. With 6 a viewer shows it as 12 by 16.
pub fn jpeg_with_orientation(orientation: u8) -> Vec<u8> {
    // Little-endian TIFF: one directory at 8 with one entry, the
    // orientation (0x0112) as one SHORT.
    let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    tiff.extend_from_slice(&[1, 0]);
    tiff.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0]);
    tiff.extend_from_slice(&[0, 0, 0, 0]);
    let mut body = b"Exif\0\0".to_vec();
    body.extend_from_slice(&tiff);
    jpeg_insert(0xE1, &body)
}

/// The baseline JPEG with a marker segment right after its start.
fn jpeg_insert(marker: u8, body: &[u8]) -> Vec<u8> {
    let (start, rest) = BASELINE_JPEG.split_at(2);
    let mut out = start.to_vec();
    out.extend_from_slice(&[0xFF, marker]);
    let len = u16::try_from(body.len() + 2).unwrap_or_else(|err| panic!("{err}"));
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(rest);
    out
}

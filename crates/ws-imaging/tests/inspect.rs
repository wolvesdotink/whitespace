//! Inspection: what the crate accepts, and every refusal it gives.

mod common;

use common::*;
use ws_imaging::{
    ColourModel, ImageType, Limit, Limits, MediaProcessor, Orientation, PersonalMetadata, Refusal,
    RustProcessor,
};

fn inspect(bytes: &[u8], kind: ImageType) -> Result<ws_imaging::ImageInfo, Refusal> {
    RustProcessor::default().inspect(bytes, kind)
}

fn with_limits(
    limits: Limits,
    bytes: &[u8],
    kind: ImageType,
) -> Result<ws_imaging::ImageInfo, Refusal> {
    RustProcessor::new(limits).inspect(bytes, kind)
}

/// One valid image of each decodable type.
fn samples() -> Vec<(ImageType, Vec<u8>)> {
    vec![
        (ImageType::Jpeg, fixture("baseline.jpg")),
        (ImageType::Jpeg, fixture("grey.jpg")),
        (ImageType::Png, png_rgb(16, 12, &gradient_rgb(16, 12))),
        (
            ImageType::Webp,
            webp_encode(16, 12, &gradient_rgb(16, 12), true, false),
        ),
        (
            ImageType::Webp,
            webp_encode(16, 12, &gradient_rgb(16, 12), false, false),
        ),
    ]
}

#[test]
fn accepts_each_type() {
    for name in ["baseline.jpg", "grey.jpg"] {
        let info = inspect(&fixture(name), ImageType::Jpeg).unwrap();
        assert_eq!((info.width, info.height), (16, 12), "{name}");
        assert_eq!(info.orientation, Orientation::Normal);
        assert_eq!(info.frames, 1);
        assert!(!info.has_alpha);
        assert_eq!(info.colour.bit_depth, 8);
        let model = match name {
            "grey.jpg" => ColourModel::Grey,
            _ => ColourModel::Rgb,
        };
        assert_eq!(info.colour.model, model, "{name}");
    }

    let info = inspect(&png_rgb(16, 12, &gradient_rgb(16, 12)), ImageType::Png).unwrap();
    assert_eq!((info.width, info.height, info.has_alpha), (16, 12, false));
    let rgba = png_encode(3, 2, png::ColorType::Rgba, &solid(3, 2, &[1, 2, 3, 4]));
    let info = inspect(&rgba, ImageType::Png).unwrap();
    assert_eq!((info.width, info.height, info.has_alpha), (3, 2, true));

    for lossy in [true, false] {
        let webp = webp_encode(16, 12, &gradient_rgb(16, 12), lossy, false);
        let info = inspect(&webp, ImageType::Webp).unwrap();
        assert_eq!((info.width, info.height, info.has_alpha), (16, 12, false));
    }
    let webp = webp_encode(3, 2, &solid(3, 2, &[1, 2, 3, 4]), false, true);
    assert!(inspect(&webp, ImageType::Webp).unwrap().has_alpha);
}

#[test]
fn type_mismatch() {
    let jpeg = fixture("baseline.jpg");
    assert_eq!(
        inspect(&jpeg, ImageType::Png),
        Err(Refusal::TypeMismatch {
            declared: ImageType::Png,
            found: Some(ImageType::Jpeg)
        })
    );
    let png = png_rgb(2, 2, &solid(2, 2, &[0, 0, 0]));
    assert_eq!(
        inspect(&png, ImageType::Webp),
        Err(Refusal::TypeMismatch {
            declared: ImageType::Webp,
            found: Some(ImageType::Png)
        })
    );
    assert_eq!(
        inspect(
            b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            ImageType::Jpeg
        ),
        Err(Refusal::TypeMismatch {
            declared: ImageType::Jpeg,
            found: None
        })
    );
    assert_eq!(
        inspect(&jpeg, ImageType::Avif).unwrap_err().code(),
        "type_mismatch"
    );
}

#[test]
fn avif_and_heic_are_not_decoded_yet() {
    let avif = b"\0\0\0\x18ftypavif\0\0\0\0mif1avif\0\0\0\x08mdat";
    assert_eq!(
        inspect(avif, ImageType::Avif),
        Err(Refusal::UnsupportedType(ImageType::Avif))
    );
    let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic\0\0\0\x08mdat";
    assert_eq!(
        inspect(heic, ImageType::Heic),
        Err(Refusal::UnsupportedType(ImageType::Heic))
    );
    assert_eq!(
        inspect(heic, ImageType::Avif),
        Err(Refusal::TypeMismatch {
            declared: ImageType::Avif,
            found: Some(ImageType::Heic)
        })
    );
}

#[test]
fn every_proper_prefix_is_truncated() {
    for (kind, bytes) in samples() {
        for len in 0..bytes.len() {
            assert_eq!(
                inspect(&bytes[..len], kind),
                Err(Refusal::Truncated),
                "{kind} cut to {len} of {} bytes",
                bytes.len()
            );
        }
    }
}

#[test]
fn trailing_bytes_are_refused() {
    for (kind, mut bytes) in samples() {
        bytes.extend_from_slice(b"\0\0hidden");
        assert_eq!(inspect(&bytes, kind), Err(Refusal::TrailingData), "{kind}");
    }
    // A second JPEG after the first, as in multi-picture files.
    let mut jpeg = fixture("baseline.jpg");
    jpeg.extend_from_slice(&fixture("grey.jpg"));
    assert_eq!(inspect(&jpeg, ImageType::Jpeg), Err(Refusal::TrailingData));
}

#[test]
fn corrupt_data_is_malformed() {
    // A PNG whose image data checksum is wrong.
    let mut png = png_rgb(4, 4, &gradient_rgb(4, 4));
    let len = png.len();
    png[len - 20] ^= 0xFF;
    assert_eq!(
        inspect(&png, ImageType::Png).unwrap_err().code(),
        "malformed"
    );

    // A lossy WebP whose frame header gives width 0. The VP8 data starts at
    // byte 20 with a 3-byte frame tag and the start code 9d 01 2a, then the
    // width and the height, 14 bits each.
    let mut webp = webp_encode(4, 4, &gradient_rgb(4, 4), true, false);
    assert_eq!(&webp[12..16], b"VP8 ");
    assert_eq!(&webp[23..26], &[0x9d, 0x01, 0x2a]);
    webp[26] = 0;
    webp[27] = 0;
    assert_eq!(
        inspect(&webp, ImageType::Webp).unwrap_err().code(),
        "malformed"
    );

    // A JPEG frame header with 2 components.
    let mut jpeg = fixture("grey.jpg");
    let at = jpeg_sof(&jpeg) + 9;
    jpeg[at] = 2;
    assert_eq!(
        inspect(&jpeg, ImageType::Jpeg).unwrap_err().code(),
        "malformed"
    );
}

#[test]
fn input_bytes_limit() {
    let jpeg = fixture("baseline.jpg");
    let limits = Limits {
        max_input_bytes: jpeg.len() - 1,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(limits, &jpeg, ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::InputBytes))
    );
    let limits = Limits {
        max_input_bytes: jpeg.len(),
        ..Limits::DEFAULT
    };
    assert!(with_limits(limits, &jpeg, ImageType::Jpeg).is_ok());
}

#[test]
fn jpeg_bombs() {
    let jpeg = fixture("baseline.jpg");
    // Sizes the frame header claims, far beyond the 16 by 12 pixels of data.
    assert_eq!(
        inspect(&jpeg_set_size(&jpeg, 65000, 12), ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::Width))
    );
    assert_eq!(
        inspect(&jpeg_set_size(&jpeg, 16, 65000), ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::Height))
    );
    // Within the width and height limits, the data is far too short for the
    // size. The walk checks the pixels at the frame header, before it reads
    // the scan, so the file is refused for its size, not as cut.
    assert_eq!(
        inspect(&jpeg_set_size(&jpeg, 16000, 16000), ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::Pixels))
    );
    // So is a file with enough data for the size.
    assert_eq!(
        inspect(&non_interleaved_jpeg(16000, 16000, 1), ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::Pixels))
    );
    // Within the pixel limit, the cut file is refused as cut.
    assert_eq!(
        inspect(&jpeg_set_size(&jpeg, 8192, 8192), ImageType::Jpeg),
        Err(Refusal::Truncated)
    );
    // Within the defaults, but with small test limits.
    let small = Limits {
        max_pixels: 100,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(small, &jpeg, ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::Pixels))
    );
    // The fixtures are 16 by 12 with 4:2:0 sampling.
    let baseline_bytes = jpeg_decoded_bytes(16, 12, &[(2, 2), (1, 1), (1, 1)]);
    let small = Limits {
        max_decoded_bytes: baseline_bytes - 1,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(small, &jpeg, ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::DecodedBytes))
    );
    let enough = Limits {
        max_decoded_bytes: baseline_bytes,
        ..Limits::DEFAULT
    };
    assert!(with_limits(enough, &jpeg, ImageType::Jpeg).is_ok());
}

/// Every limit the frame header settles is checked there, before the walk
/// reads the scan: a scan of the largest size takes seconds to read, and
/// was read in full before a file over the pixel limit was refused. A file
/// whose scan is cut right after its header is refused for its size, not
/// as cut, for each such limit.
#[test]
fn jpeg_size_limits_come_before_the_scan() {
    // The largest grey frame: 16384 by 16384 pixels, four times the pixel
    // limit, with no scan data at all.
    let cut = crafted_jpeg(
        0xC0,
        16384,
        16384,
        &[(1, 1)],
        &[Scan {
            components: vec![0],
            spectral: (0, 63),
            data: 0,
        }],
    );
    assert!(cut.len() < 200);
    let check = |limits: Limits| with_limits(limits, &cut, ImageType::Jpeg);
    assert_eq!(
        check(Limits::DEFAULT),
        Err(Refusal::OverLimit(Limit::Pixels))
    );
    let pixels = 16384 * 16384;
    let estimate = jpeg_decoded_bytes(16384, 16384, &[(1, 1)]);
    let tight = Limits {
        max_pixels: pixels,
        max_total_pixels: pixels,
        max_decoded_bytes: estimate - 1,
        ..Limits::DEFAULT
    };
    assert_eq!(check(tight), Err(Refusal::OverLimit(Limit::DecodedBytes)));
    let roomy = Limits {
        max_decoded_bytes: estimate,
        ..tight
    };
    assert_eq!(check(roomy), Err(Refusal::Truncated));
    let fewer_total = Limits {
        max_total_pixels: pixels - 1,
        ..roomy
    };
    assert_eq!(
        check(fewer_total),
        Err(Refusal::OverLimit(Limit::TotalPixels))
    );
}

#[test]
fn a_jpeg_side_above_65500_is_refused_whatever_the_limits() {
    // libjpeg-turbo refuses a frame wider or taller than 65,500 pixels, so
    // limits a caller raised must not let one through. The scans are cut:
    // a frame header that passes is refused as truncated.
    let roomy = Limits {
        max_width: 70_000,
        max_height: 70_000,
        ..Limits::DEFAULT
    };
    let frame = |width: u16, height: u16| {
        let cut = crafted_jpeg(
            0xC0,
            width,
            height,
            &[(1, 1)],
            &[Scan {
                components: vec![0],
                spectral: (0, 63),
                data: 0,
            }],
        );
        with_limits(roomy, &cut, ImageType::Jpeg)
    };
    let too_long = Err(Refusal::Malformed(
        "a JPEG side above 65,500, which libjpeg-turbo refuses",
    ));
    assert_eq!(frame(65_500, 1), Err(Refusal::Truncated));
    assert_eq!(frame(1, 65_500), Err(Refusal::Truncated));
    assert_eq!(frame(65_501, 1), too_long);
    assert_eq!(frame(1, 65_501), too_long);
}

/// The JPEG estimate for an image of `width` by `height` with this
/// sampling, as the crate README states it: the output; for each component
/// three rows of MCUs of its samples, across the blocks the scan codes; one
/// row of the image for each component after the first; and
/// [`JPEG_FIXED_BYTES`].
fn jpeg_decoded_bytes(width: u64, height: u64, sampling: &[(u64, u64)]) -> u64 {
    let h_max = sampling.iter().map(|s| s.0).max().unwrap();
    let mcus_x = width.div_ceil(8 * h_max);
    let components = sampling.len() as u64;
    let rows: u64 = if components == 1 {
        3 * 8 * width.div_ceil(8) * 8
    } else {
        sampling
            .iter()
            .map(|&(h, v)| 3 * 8 * v * mcus_x * 8 * h)
            .sum()
    };
    let channels = if components == 1 { 1 } else { 3 };
    width * height * channels + rows + (components - 1) * width + JPEG_FIXED_BYTES
}

/// The fixed term of the JPEG estimate, as the crate README derives it:
/// nine Huffman tables of 1,024 bytes of lookup and 256 symbols, a list
/// of 256 ICC pieces of 24 bytes, and 2,048 bytes of short lists.
const JPEG_FIXED_BYTES: u64 = 9 * (1024 + 256) + 256 * 24 + 2048;

/// A 1 by 1 grey baseline JPEG whose one DHT segment defines all eight
/// Huffman tables, each with 255 codes of 9 bits and one of 10: 256
/// symbols, the most a table may hold, all 0. The block is the first 9-bit
/// code of the DC table and of the AC table, 18 zero bits.
fn jpeg_of_full_huffman_tables() -> Vec<u8> {
    let mut dht = Vec::new();
    for class_and_id in [0x00, 0x01, 0x02, 0x03, 0x10, 0x11, 0x12, 0x13] {
        dht.push(class_and_id);
        dht.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 255, 1, 0, 0, 0, 0, 0, 0]);
        dht.extend_from_slice(&[0; 256]);
    }
    [
        &[0xFF, 0xD8][..],
        &segment(0xDB, &[[0].as_slice(), &[1; 64]].concat()),
        &segment(0xC0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]),
        &segment(0xC4, &dht),
        &segment(0xDA, &[1, 1, 0x00, 0, 63, 0]),
        &[0x00, 0x00, 0x3F, 0xFF, 0xD9],
    ]
    .concat()
}

/// Large Huffman tables are covered by the fixed term. The walk once held
/// a copy of all eight tables at the scan; it keeps only the two the scan
/// selects. A counting allocator measured a peak of 10,416 bytes for this
/// file; the estimate covers the eight tables and the rest of the fixed
/// term, and refuses the file below it.
#[test]
fn the_jpeg_estimate_covers_its_huffman_tables() {
    let jpeg = jpeg_of_full_huffman_tables();
    assert_eq!(jpeg.len(), 2_287);
    let estimate = jpeg_decoded_bytes(1, 1, &[(1, 1)]);
    // The output, three rows of one block, and the fixed term.
    assert_eq!(estimate, 1 + 3 * 8 * 8 + JPEG_FIXED_BYTES);
    // It covers the eight tables the walk holds besides the output and the
    // rows.
    let tables = 1 + 3 * 8 * 8 + 8 * (1024 + 256);
    assert!(estimate >= tables);
    let limits = |max| Limits {
        max_decoded_bytes: max,
        ..Limits::DEFAULT
    };
    let info = with_limits(limits(estimate), &jpeg, ImageType::Jpeg).unwrap();
    assert_eq!((info.width, info.height), (1, 1));
    for below in [estimate - 1, tables] {
        assert_eq!(
            with_limits(limits(below), &jpeg, ImageType::Jpeg),
            Err(Refusal::OverLimit(Limit::DecodedBytes)),
            "{below}"
        );
    }
}

/// A JPEG profile has at most 255 pieces, so the walk refuses the 256th at
/// once and holds no longer list, however many segments fit in the
/// metadata limit.
#[test]
fn an_icc_profile_has_at_most_255_pieces() {
    let base = fixture("grey.jpg");
    let piece = |number: u8| {
        let mut body = b"ICC_PROFILE\0".to_vec();
        body.extend_from_slice(&[number, 255]);
        segment(0xE2, &body)
    };
    let with_rest = |pieces: usize, rest: &[u8]| {
        let mut out = base[..2].to_vec();
        for k in 0..pieces {
            out.extend(piece((k % 255 + 1) as u8));
        }
        out.extend_from_slice(rest);
        out
    };
    let with = |pieces: usize| with_rest(pieces, &base[2..]);
    let unfit = Err(Refusal::Malformed(
        "the pieces of an ICC profile do not fit",
    ));
    // 255 empty pieces assemble to no profile, which is refused at the end
    // of the walk; 256 are refused at the 256th, and so are 10,000.
    assert_eq!(
        inspect(&with(255), ImageType::Jpeg),
        Err(Refusal::Malformed("the ICC profile does not parse"))
    );
    for pieces in [256, 10_000] {
        assert_eq!(inspect(&with(pieces), ImageType::Jpeg), unfit, "{pieces}");
    }
    // The 256th piece is refused where it is, before a scan that is cut
    // short after it.
    let mut cut = base[2..base.len() - 10].to_vec();
    cut.extend_from_slice(&[0xFF, 0xD9]);
    assert_eq!(
        inspect(&with_rest(255, &cut), ImageType::Jpeg),
        Err(Refusal::Truncated)
    );
    assert_eq!(inspect(&with_rest(256, &cut), ImageType::Jpeg), unfit);
}

/// A sequential JPEG has one scan with every component, so the decoder
/// needs no room for the coefficients of the whole image, only for three
/// rows of MCUs.
#[test]
fn a_sequential_jpeg_needs_no_room_for_coefficients() {
    let interleaved = crafted_jpeg(
        0xC0,
        64,
        48,
        &[(1, 1); 3],
        &[Scan {
            components: vec![0, 1, 2],
            spectral: (0, 63),
            data: 64 * 48 / 64 * 3 * 2 / 8,
        }],
    );
    // The output, three rows of 8 samples of 64 for each component, two
    // upsampled rows, and the fixed part.
    let bytes = 64 * 48 * 3 + 3 * 3 * 8 * 64 + 2 * 64 + JPEG_FIXED_BYTES;
    assert_eq!(bytes, jpeg_decoded_bytes(64, 48, &[(1, 1); 3]));
    let output_only = Limits {
        max_decoded_bytes: bytes,
        ..Limits::DEFAULT
    };
    assert!(with_limits(output_only, &interleaved, ImageType::Jpeg).is_ok());
    let less = Limits {
        max_decoded_bytes: bytes - 1,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(less, &interleaved, ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::DecodedBytes))
    );
}

/// The decoder pads missing entropy-coded data with zeros, so the walk
/// refuses a scan too short for the frame: under one bit per block.
#[test]
fn missing_entropy_data_is_truncated() {
    // The frame header claims 8192 by 8192 pixels and the scan holds no
    // data at all.
    let empty = crafted_jpeg(
        0xC0,
        8192,
        8192,
        &[(1, 1)],
        &[Scan {
            components: vec![0],
            spectral: (0, 63),
            data: 0,
        }],
    );
    assert!(empty.len() < 200);
    assert_eq!(inspect(&empty, ImageType::Jpeg), Err(Refusal::Truncated));

    // 256 by 256 grey pixels are 1024 blocks of two bits each: 256 bytes.
    let scan = |data| {
        crafted_jpeg(
            0xC0,
            256,
            256,
            &[(1, 1)],
            &[Scan {
                components: vec![0],
                spectral: (0, 63),
                data,
            }],
        )
    };
    assert_eq!(
        inspect(&scan(255), ImageType::Jpeg),
        Err(Refusal::Truncated)
    );
    assert!(inspect(&scan(256), ImageType::Jpeg).is_ok());

    // A file cut halfway through its data, with an end marker appended.
    let jpeg = non_interleaved_jpeg(512, 512, 1);
    let mut cut = jpeg[..jpeg.len() / 2].to_vec();
    cut.extend_from_slice(&[0xFF, 0xD9]);
    assert_eq!(inspect(&cut, ImageType::Jpeg), Err(Refusal::Truncated));
}

/// The buffers of each component grow with its sampling factors.
#[test]
fn jpeg_row_buffers_follow_the_sampling() {
    for sampling in [
        [(1, 4), (1, 2), (1, 2)],
        [(2, 2), (1, 1), (1, 1)],
        [(4, 1), (2, 1), (2, 1)],
        [(3, 1), (3, 1), (3, 1)],
        [(2, 2), (1, 2), (1, 2)],
    ] {
        let h_max = sampling.iter().map(|s| s.0).max().unwrap();
        let v_max = sampling.iter().map(|s| s.1).max().unwrap();
        let (width, height) = (64u16, 32u16);
        // Every component codes every block of its MCUs: two bits each.
        let mcus = u64::from(width).div_ceil(8 * h_max) * u64::from(height).div_ceil(8 * v_max);
        let blocks: u64 = sampling.iter().map(|&(h, v)| mcus * h * v).sum();
        let jpeg = crafted_jpeg(
            0xC0,
            width,
            height,
            &sampling.map(|(h, v)| (h as u8, v as u8)),
            &[Scan {
                components: vec![0, 1, 2],
                spectral: (0, 63),
                data: (blocks * 2).div_ceil(8) as usize,
            }],
        );
        let bytes = jpeg_decoded_bytes(width.into(), height.into(), &sampling);
        let limits = |max| Limits {
            max_decoded_bytes: max,
            ..Limits::DEFAULT
        };
        assert_eq!(
            with_limits(limits(bytes - 1), &jpeg, ImageType::Jpeg),
            Err(Refusal::OverLimit(Limit::DecodedBytes)),
            "{sampling:?}"
        );
        assert!(
            with_limits(limits(bytes), &jpeg, ImageType::Jpeg).is_ok(),
            "{sampling:?}"
        );
    }
}

/// An APNG frame must lie inside the image, so frame sizes cannot add up
/// past any bound.
#[test]
fn png_frames_lie_inside_the_image() {
    let frames = vec![solid(4, 4, &[1, 2, 3]); 2];
    let apng = apng(4, 4, &frames);
    let two = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    assert!(with_limits(two, &apng, ImageType::Png).is_ok());
    let patched = |field: usize, value: u32| {
        png_patch_chunks(&apng, b"fcTL", |data| {
            data[field..field + 4].copy_from_slice(&value.to_be_bytes())
        })
    };
    // Both frames as wide and high as a u32 allows.
    let huge = png_patch_chunks(&apng, b"fcTL", |data| {
        data[4..12].copy_from_slice(&[0xFF; 8]);
    });
    let outside = Err(Refusal::Malformed("a PNG frame outside the image"));
    assert_eq!(with_limits(two, &huge, ImageType::Png), outside);
    assert_eq!(with_limits(two, &patched(4, 5), ImageType::Png), outside);
    // An offset that moves the frame past the edge.
    assert_eq!(with_limits(two, &patched(16, 1), ImageType::Png), outside);
    assert_eq!(with_limits(two, &patched(8, 0), ImageType::Png), outside);
}

/// The walk refuses every progressive JPEG: the decoder reads one
/// sequential scan only. Pillow's progressive output, a crafted file with complete scans,
/// and the same file cut after a scan all give the same reason.
#[test]
fn progressive_jpegs_are_refused() {
    let progressive = Err(Refusal::Malformed(
        "a progressive JPEG, which the hub does not accept",
    ));
    assert_eq!(
        inspect(&fixture("progressive.jpg"), ImageType::Jpeg),
        progressive
    );
    // A DC scan of every component, then each component's AC coefficients.
    let scans = |count: usize| -> Vec<Scan> {
        let mut scans = vec![Scan {
            components: vec![0, 1, 2],
            spectral: (0, 0),
            data: 2,
        }];
        scans.extend((0..3).map(|c| Scan {
            components: vec![c],
            spectral: (1, 63),
            data: 1,
        }));
        scans.truncate(count);
        scans
    };
    for count in 1..=4 {
        let jpeg = crafted_jpeg(0xC2, 16, 16, &[(1, 1); 3], &scans(count));
        assert_eq!(inspect(&jpeg, ImageType::Jpeg), progressive, "{count}");
    }
    // Under a baseline frame header, the first of these scans codes part
    // of each block, which a sequential scan may not.
    let jpeg = crafted_jpeg(0xC0, 16, 16, &[(1, 1); 3], &scans(4));
    assert_eq!(
        inspect(&jpeg, ImageType::Jpeg),
        Err(Refusal::Malformed(
            "a sequential JPEG scan of part of the blocks"
        ))
    );
}

#[test]
fn png_bombs() {
    // A real image of 4000 by 4000 black pixels compresses to about 16 KB.
    let big = png_encode(4000, 4000, png::ColorType::Grayscale, &vec![0; 4000 * 4000]);
    assert!(big.len() < 64 * 1024, "{}", big.len());
    let small = Limits {
        max_pixels: 1 << 20,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(small, &big, ImageType::Png),
        Err(Refusal::OverLimit(Limit::Pixels))
    );

    // A header that claims more than the data holds.
    let png = png_rgb(4, 4, &gradient_rgb(4, 4));
    assert_eq!(
        inspect(&png_set_size(&png, 1 << 20, 4), ImageType::Png),
        Err(Refusal::OverLimit(Limit::Width))
    );
    assert_eq!(
        inspect(&png_set_size(&png, 4, 1 << 20), ImageType::Png),
        Err(Refusal::OverLimit(Limit::Height))
    );
    assert_eq!(
        inspect(&png_set_size(&png, 16384, 16384), ImageType::Png),
        Err(Refusal::OverLimit(Limit::Pixels))
    );
    // The RGB output, 32 raw rows of 4 by 3 bytes and a filter byte, and
    // 256 KiB for the decoder's buffers.
    let small = Limits {
        max_decoded_bytes: 4 * 4 * 3 + 32 * 13 + (256 << 10) - 1,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(small, &png, ImageType::Png),
        Err(Refusal::OverLimit(Limit::DecodedBytes))
    );
    let enough = Limits {
        max_decoded_bytes: small.max_decoded_bytes + 1,
        ..Limits::DEFAULT
    };
    assert!(with_limits(enough, &png, ImageType::Png).is_ok());
}

#[test]
fn webp_bombs() {
    let webp = webp_encode(4, 4, &gradient_rgb(4, 4), false, false);
    assert_eq!(
        inspect(
            &webp_lossless_set_size(&webp, 16384, 16384),
            ImageType::Webp
        ),
        Err(Refusal::OverLimit(Limit::Pixels))
    );
    let small = Limits {
        max_width: 1000,
        max_height: 1000,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(
            small,
            &webp_lossless_set_size(&webp, 1001, 4),
            ImageType::Webp
        ),
        Err(Refusal::OverLimit(Limit::Width))
    );
    assert_eq!(
        with_limits(
            small,
            &webp_lossless_set_size(&webp, 4, 1001),
            ImageType::Webp
        ),
        Err(Refusal::OverLimit(Limit::Height))
    );
    let small = Limits {
        max_decoded_bytes: 4 * 4 * 4 - 1,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(small, &webp, ImageType::Webp),
        Err(Refusal::OverLimit(Limit::DecodedBytes))
    );
    // A lossy image of 1100 by 1100 grey pixels.
    let big = webp_encode(1100, 1100, &vec![128; 1100 * 1100 * 3], true, false);
    let small = Limits {
        max_pixels: 1 << 20,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(small, &big, ImageType::Webp),
        Err(Refusal::OverLimit(Limit::Pixels))
    );
}

/// Limits just below what image-webp holds, as measured, refuse: the
/// estimate is never below the real use.
#[test]
fn webp_estimate_covers_the_decoder() {
    let below = |bytes: u64| Limits {
        max_decoded_bytes: bytes - 1,
        max_frames: 2,
        ..Limits::DEFAULT
    };
    let refused = Err(Refusal::OverLimit(Limit::DecodedBytes));
    let px = 64 * 64;

    // An opaque lossless image decodes as RGBA, then converts to RGB.
    let lossless = webp_encode(64, 64, &solid(64, 64, &[9, 9, 9]), false, false);
    assert_eq!(
        with_limits(below(px * 7), &lossless, ImageType::Webp),
        refused
    );
    // A lossy image with an alpha plane in the lossless format: the planes,
    // the RGBA output, and an RGBA buffer and a plane for the alpha.
    let alpha = webp_encode(64, 64, &solid(64, 64, &[9, 9, 9, 99]), true, true);
    assert_eq!(
        with_limits(below(px * 21 / 2), &alpha, ImageType::Webp),
        refused
    );
    // An animation keeps a canvas and a frame next to the output.
    let frames = vec![solid(64, 64, &[1, 2, 3]); 2];
    let animated = animated_webp(64, 64, &frames);
    assert_eq!(
        with_limits(below(px * 11), &animated, ImageType::Webp),
        refused
    );
    for bytes in [&lossless, &alpha, &animated] {
        assert!(with_limits(below(u64::MAX), bytes, ImageType::Webp).is_ok());
    }

    // A lossy image of noise: the decoder holds up to three copies of the
    // VP8 data next to its planes and the output, and noise makes that data
    // large. Measured at 8192 by 8192 pixels and quality 100: a peak of
    // 767 MB from 197 MB of data, 2.3 bytes per byte above the planes and
    // the output.
    let mut state = 1u64;
    let noise: Vec<u8> = (0..256 * 256 * 3)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 56) as u8
        })
        .collect();
    let lossy = webp_with(256, 256, &noise, true, false, |e| {
        let mut params = image_webp::EncoderParams::default();
        params.use_lossy = true;
        params.lossy_quality = 100;
        e.set_params(params);
    });
    let data = webp_chunks(&lossy)[0].1.len() as u64;
    assert!(data > 256 * 256, "{data}");
    let planes = 16 * 16 * 448;
    let exact = planes + 256 * 256 * 3 + 3 * data;
    assert_eq!(with_limits(below(exact), &lossy, ImageType::Webp), refused);
    assert!(with_limits(below(exact + 1), &lossy, ImageType::Webp).is_ok());

    // A 1 by 1 image that names 64 groups of Huffman codes makes the
    // decoder build 320 tables of 2048 bytes.
    let groups = webp_huffman_groups(64);
    assert!(groups.len() < 6000, "{}", groups.len());
    assert_eq!(
        with_limits(below(320 * 2048), &groups, ImageType::Webp),
        refused
    );
    let info = with_limits(below(u64::MAX), &groups, ImageType::Webp).unwrap();
    assert_eq!((info.width, info.height), (1, 1));
    // At the largest count, 65536 groups, the tables take about 690 MB
    // from 4.7 MB of input, which the default limit refuses.
    assert_eq!(
        inspect(&webp_huffman_groups(65536), ImageType::Webp),
        refused
    );
}

/// Animations of one and two frames with alpha that image-webp 0.2.5
/// cannot blend: lossy white pixels with an alpha plane of 1, blended over
/// a canvas of alpha 0, fail the debug assertion at `alpha_blending.rs:23`
/// in a build with debug assertions. The default limits refuse them at the
/// `ANIM` chunk, before image-webp decodes a frame. Under a raised
/// `max_frames` the walk refuses every frame that blends with alpha, a
/// `VP8L` frame or one with an `ALPH` chunk, and passes the same frames
/// with blending off.
#[test]
fn an_animation_image_webp_cannot_blend_is_refused_by_default() {
    let frame = |width: u32, height: u32| {
        let white = vec![255; (width * height * 3) as usize];
        let (_, vp8) = webp_chunks(&webp_encode(width, height, &white, true, false)).remove(0);
        let mut alpha = vec![0u8];
        alpha.extend(std::iter::repeat_n(1, (width * height) as usize));
        anmf(0, 0, width, height, &[(b"ALPH", alpha), (b"VP8 ", vp8)])
    };
    let lossless = |width: u32, height: u32| {
        let (kind, data) = webp_bitstream(width, height, false);
        anmf(0, 0, width, height, &[(&kind, data)])
    };
    let animation = |frames: Vec<Vec<u8>>| {
        let mut chunks: Vec<(&[u8; 4], Vec<u8>)> =
            vec![(b"VP8X", vp8x(5, 15, 0x12)), (b"ANIM", vec![0; 6])];
        chunks.extend(frames.into_iter().map(|f| (b"ANMF", f)));
        riff(&chunks)
    };
    let one = animation(vec![blended(frame(5, 9))]);
    let two = animation(vec![blended(frame(5, 9)), blended(frame(1, 15))]);
    for bytes in [&one, &two] {
        assert_eq!(
            inspect(bytes, ImageType::Webp),
            Err(Refusal::OverLimit(Limit::Frames))
        );
    }
    let raised = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    let blends = Err(Refusal::Malformed(
        "a WebP animation frame that blends with alpha, which image-webp 0.2.5 does not composite",
    ));
    for bytes in [
        &one,
        &two,
        &animation(vec![frame(5, 9), blended(frame(1, 15))]),
        &animation(vec![blended(lossless(5, 9))]),
    ] {
        assert_eq!(with_limits(raised, bytes, ImageType::Webp), blends);
    }
    for (bytes, frames) in [
        (animation(vec![frame(5, 9)]), 1),
        (animation(vec![frame(5, 9), frame(1, 15)]), 2),
        (animation(vec![lossless(5, 9), lossless(1, 15)]), 2),
    ] {
        let info = with_limits(raised, &bytes, ImageType::Webp).unwrap();
        assert_eq!((info.frames, info.width, info.height), (frames, 5, 15));
    }
    // A lossy frame without alpha does not blend, so blending on passes.
    let (kind, vp8) = webp_bitstream(5, 9, true);
    let opaque = animation(vec![blended(anmf(0, 0, 5, 9, &[(&kind, vp8)]))]);
    assert_eq!(
        with_limits(raised, &opaque, ImageType::Webp)
            .unwrap()
            .frames,
        1
    );
}

/// An animation needs `max_frames` of at least 2, also with one frame: the
/// default of 1 refuses every animation, a WebP with an `ANIM` chunk and an
/// APNG, at that chunk.
#[test]
fn an_animation_of_one_frame_is_refused_by_default() {
    let frame = vec![solid(4, 4, &[200, 30, 30])];
    let still = Limits {
        max_frames: 1,
        ..Limits::DEFAULT
    };
    assert_eq!(still, Limits::DEFAULT);
    let raised = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    for (kind, bytes) in [
        (ImageType::Png, apng(4, 4, &frame)),
        (ImageType::Webp, animated_webp(4, 4, &frame)),
    ] {
        assert_eq!(
            inspect(&bytes, kind),
            Err(Refusal::OverLimit(Limit::Frames)),
            "{kind}"
        );
        let info = with_limits(raised, &bytes, kind).unwrap();
        assert_eq!((info.frames, info.width, info.height), (1, 4, 4), "{kind}");
    }
}

#[test]
fn animation_frames() {
    let frames: Vec<Vec<u8>> = (0..3).map(|i| solid(4, 4, &[i * 80, 0, 0])).collect();
    let apng = apng(4, 4, &frames);
    let webp = animated_webp(4, 4, &frames);
    for (kind, bytes) in [(ImageType::Png, &apng), (ImageType::Webp, &webp)] {
        // The default refuses every animation.
        assert_eq!(
            inspect(bytes, kind),
            Err(Refusal::OverLimit(Limit::Frames)),
            "{kind}"
        );
        let two = Limits {
            max_frames: 2,
            ..Limits::DEFAULT
        };
        assert_eq!(
            with_limits(two, bytes, kind),
            Err(Refusal::OverLimit(Limit::Frames)),
            "{kind}"
        );
        let three = Limits {
            max_frames: 3,
            ..Limits::DEFAULT
        };
        let info = with_limits(three, bytes, kind).unwrap();
        assert_eq!((info.frames, info.width, info.height), (3, 4, 4), "{kind}");
        assert!(info.is_animated());
    }
    // The pixels of all frames together: 3 frames of 16 pixels.
    for (kind, bytes) in [(ImageType::Png, &apng), (ImageType::Webp, &webp)] {
        let total = |pixels| Limits {
            max_frames: 3,
            max_total_pixels: pixels,
            ..Limits::DEFAULT
        };
        assert_eq!(
            with_limits(total(47), bytes, kind),
            Err(Refusal::OverLimit(Limit::TotalPixels)),
            "{kind}"
        );
        assert!(with_limits(total(48), bytes, kind).is_ok(), "{kind}");
    }
    // A still image is one frame, so no frame at all refuses every image.
    let none = Limits {
        max_frames: 0,
        ..Limits::DEFAULT
    };
    for (kind, bytes) in samples() {
        assert_eq!(
            with_limits(none, &bytes, kind),
            Err(Refusal::OverLimit(Limit::Frames)),
            "{kind}"
        );
    }
    // A corrupt later frame is found, because every frame is decoded.
    let three = Limits {
        max_frames: 3,
        ..Limits::DEFAULT
    };
    let mut broken = webp.clone();
    let len = broken.len();
    for b in &mut broken[len - 6..] {
        *b = 0xFF;
    }
    assert_eq!(
        with_limits(three, &broken, ImageType::Webp)
            .unwrap_err()
            .code(),
        "malformed"
    );
}

#[test]
fn jpeg_orientation_is_applied() {
    let jpeg = jpeg_with_exif(&fixture("baseline.jpg"), &exif_orientation(6));
    let info = inspect(&jpeg, ImageType::Jpeg).unwrap();
    assert_eq!(info.orientation, Orientation::Rotate90);
    assert_eq!((info.width, info.height), (16, 12));
    assert_eq!(info.display_size(), (12, 16));
    assert!(info.metadata.exif);
    for value in 1..=8 {
        let jpeg = jpeg_with_exif(&fixture("baseline.jpg"), &exif_orientation(value));
        let info = inspect(&jpeg, ImageType::Jpeg).unwrap();
        assert_eq!(info.orientation.exif_value(), value);
    }
    let jpeg = jpeg_with_exif(&fixture("baseline.jpg"), &exif_orientation(0));
    assert_eq!(
        inspect(&jpeg, ImageType::Jpeg).unwrap_err().code(),
        "malformed"
    );
}

#[test]
fn png_and_webp_accept_only_the_normal_orientation() {
    let png = png_rgb(4, 2, &gradient_rgb(4, 2));
    let normal = png_insert(&png, b"eXIf", &exif_orientation(1));
    assert!(inspect(&normal, ImageType::Png).unwrap().metadata.exif);
    let turned = png_insert(&png, b"eXIf", &exif_orientation(6));
    assert_eq!(
        inspect(&turned, ImageType::Png),
        Err(Refusal::UnsupportedOrientation)
    );

    let data = gradient_rgb(4, 2);
    let normal = webp_with(4, 2, &data, false, false, |e| {
        e.set_exif_metadata(exif_orientation(1))
    });
    assert!(inspect(&normal, ImageType::Webp).unwrap().metadata.exif);
    let turned = webp_with(4, 2, &data, false, false, |e| {
        e.set_exif_metadata(exif_orientation(8))
    });
    assert_eq!(
        inspect(&turned, ImageType::Webp),
        Err(Refusal::UnsupportedOrientation)
    );
}

#[test]
fn location_is_refused() {
    let jpeg = jpeg_with_exif(&fixture("baseline.jpg"), &exif_gps());
    assert_eq!(
        inspect(&jpeg, ImageType::Jpeg),
        Err(Refusal::LocationMetadata)
    );
    let png = png_insert(
        &png_rgb(2, 2, &solid(2, 2, &[9, 9, 9])),
        b"eXIf",
        &exif_gps(),
    );
    assert_eq!(
        inspect(&png, ImageType::Png),
        Err(Refusal::LocationMetadata)
    );
    let webp = webp_with(2, 2, &solid(2, 2, &[9, 9, 9]), true, false, |e| {
        e.set_exif_metadata(exif_gps())
    });
    assert_eq!(
        inspect(&webp, ImageType::Webp),
        Err(Refusal::LocationMetadata)
    );
    // A GPS directory that holds only its version is no location.
    let jpeg = jpeg_with_exif(&fixture("baseline.jpg"), &exif(&[], &[], &[0]));
    assert!(inspect(&jpeg, ImageType::Jpeg).is_ok());
}

#[test]
fn personal_metadata_is_refused() {
    use PersonalMetadata::*;
    let base = fixture("baseline.jpg");
    let refused = |bytes: &[u8], kind| inspect(bytes, kind).unwrap_err();
    let personal = Refusal::PersonalMetadata;

    // EXIF fields that name a person or a device.
    assert_eq!(
        refused(
            &jpeg_with_exif(&base, &exif(&[(0x013B, 0)], &[], &[])),
            ImageType::Jpeg
        ),
        personal(Owner)
    );
    assert_eq!(
        refused(
            &jpeg_with_exif(&base, &exif(&[], &[0xA430], &[])),
            ImageType::Jpeg
        ),
        personal(Owner)
    );
    assert_eq!(
        refused(
            &jpeg_with_exif(&base, &exif(&[], &[0xA431], &[])),
            ImageType::Jpeg
        ),
        personal(SerialNumber)
    );
    assert_eq!(
        refused(
            &jpeg_with_exif(&base, &exif(&[], &[0xA435], &[])),
            ImageType::Jpeg
        ),
        personal(SerialNumber)
    );
    assert_eq!(
        refused(
            &jpeg_with_exif(&base, &exif(&[], &[0x927C], &[])),
            ImageType::Jpeg
        ),
        personal(MakerNote)
    );
    // Accepted EXIF fields pass, such as the time the photo was taken.
    let taken = tiff(
        false,
        &[
            Ifd::new(&[(0x8769, Value::Dir(1))]),
            Ifd::new(&[(0x9003, Value::ascii("2026:12:16 10:00:00"))]),
        ],
    );
    assert!(inspect(&jpeg_with_exif(&base, &taken), ImageType::Jpeg).is_ok());

    // XMP and IPTC.
    let xmp = jpeg_insert(&base, 0xE1, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta/>");
    assert_eq!(refused(&xmp, ImageType::Jpeg), personal(Xmp));
    let iptc = jpeg_insert(&base, 0xED, b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\0");
    assert_eq!(refused(&iptc, ImageType::Jpeg), personal(Iptc));
    let png = png_rgb(2, 2, &solid(2, 2, &[9, 9, 9]));
    let xmp = png_insert(&png, b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0<x:xmpmeta/>");
    assert_eq!(refused(&xmp, ImageType::Png), personal(Xmp));
    let author = png_insert(&png, b"tEXt", b"Author\0someone");
    assert_eq!(refused(&author, ImageType::Png), personal(Owner));
    let raw = png_insert(
        &png,
        b"tEXt",
        b"Raw profile type exif\0\nexif\n  4\n00000000\n",
    );
    assert_eq!(refused(&raw, ImageType::Png), personal(Unchecked));
    let webp = webp_with(2, 2, &solid(2, 2, &[9, 9, 9]), true, false, |e| {
        e.set_xmp_metadata(b"<x:xmpmeta/>".to_vec())
    });
    assert_eq!(refused(&webp, ImageType::Webp), personal(Xmp));

    // Free text passes and is reported.
    let comment = png_insert(&png, b"tEXt", b"Comment\0hello");
    assert!(inspect(&comment, ImageType::Png).unwrap().metadata.text);
    let comment = jpeg_insert(&base, 0xFE, b"hello");
    assert!(inspect(&comment, ImageType::Jpeg).unwrap().metadata.text);

    // Two EXIF blocks are ambiguous.
    let twice = jpeg_with_exif(
        &jpeg_with_exif(&base, &exif_orientation(1)),
        &exif_orientation(6),
    );
    assert_eq!(refused(&twice, ImageType::Jpeg).code(), "malformed");
}

/// Every directory of an EXIF block is checked: the first, every directory
/// on its next-directory chain, and the EXIF and GPS directories wherever
/// their pointers sit.
#[test]
fn exif_placements_are_all_checked() {
    use PersonalMetadata::*;
    use Value::*;
    let base = fixture("baseline.jpg");
    let check = |dirs: &[Ifd]| inspect(&jpeg_with_exif(&base, &tiff(false, dirs)), ImageType::Jpeg);
    let personal = |kind| Err(Refusal::PersonalMetadata(kind));
    let gps_position = || Ifd::new(&[(0, gps_version()), (1, Long(0)), (2, Long(0))]);
    let gps_version = || Ifd::new(&[(0, common::gps_version())]);
    let ifd0_then = |entries: &[(u16, Value)]| {
        let mut ifd0 = Ifd::new(&[]);
        ifd0.next = Some(1);
        vec![ifd0, Ifd::new(entries)]
    };

    // Two GPS pointers in IFD0, the first to a position, the last to a
    // directory with only the version.
    assert_eq!(
        check(&[
            Ifd::new(&[(0x8825, Dir(1)), (0x8825, Dir(2))]),
            gps_position(),
            gps_version(),
        ])
        .unwrap_err()
        .code(),
        "malformed"
    );
    // A GPS pointer in IFD1.
    let mut dirs = ifd0_then(&[(0x8825, Dir(2))]);
    dirs.push(gps_position());
    assert_eq!(check(&dirs), Err(Refusal::LocationMetadata));
    let mut dirs = ifd0_then(&[(0x8825, Dir(2))]);
    dirs.push(gps_version());
    assert!(check(&dirs).is_ok());
    // A GPS pointer in the EXIF directory.
    assert_eq!(
        check(&[
            Ifd::new(&[(0x8769, Dir(1))]),
            Ifd::new(&[(0x8825, Dir(2))]),
            gps_position(),
        ]),
        Err(Refusal::LocationMetadata)
    );
    // An EXIF pointer in IFD1 to a directory with a body serial number.
    let mut dirs = ifd0_then(&[(0x8769, Dir(2))]);
    dirs.push(Ifd::new(&[(0xA431, Long(0))]));
    assert_eq!(check(&dirs), personal(SerialNumber));
    // An EXIF pointer in both IFD0 and IFD1.
    let mut dirs = ifd0_then(&[(0x8769, Dir(2))]);
    dirs[0].entries.push((0x8769, Dir(2)));
    dirs.push(Ifd::new(&[]));
    assert_eq!(check(&dirs).unwrap_err().code(), "malformed");

    // Refused tags in IFD0, in the EXIF directory and in IFD1.
    let tags = [
        (0x013B, Owner),
        (0xA430, Owner),
        (0x9C9D, Owner),
        (0x9C9C, Owner),
        (0xA431, SerialNumber),
        (0xA435, SerialNumber),
        (0xC62F, SerialNumber),
        (0xA420, SerialNumber),
        (0x927C, MakerNote),
    ];
    for (tag, kind) in tags {
        assert_eq!(
            check(&[Ifd::new(&[(tag, Long(0))])]),
            personal(kind),
            "{tag:#x} in IFD0"
        );
        assert_eq!(
            check(&[Ifd::new(&[(0x8769, Dir(1))]), Ifd::new(&[(tag, Long(0))])]),
            personal(kind),
            "{tag:#x} in the EXIF directory"
        );
        assert_eq!(
            check(&ifd0_then(&[(tag, Long(0))])),
            personal(kind),
            "{tag:#x} in IFD1"
        );
    }

    // The IFD1 thumbnail, as a JPEG or as strips.
    let thumbnail = ifd0_then(&[(0x0103, Short(6)), (0x0201, Long(0)), (0x0202, Long(0))]);
    assert_eq!(check(&thumbnail), personal(Thumbnail));
    assert_eq!(check(&ifd0_then(&[(0x0111, Long(0))])), personal(Thumbnail));
    // IFD1 without image data passes.
    let dpi = Raw(5, 1, [72u32.to_le_bytes(), 1u32.to_le_bytes()].concat());
    assert!(check(&ifd0_then(&[(0x011A, dpi)])).is_ok());

    // Copyright is the owner's choice, and passes.
    assert!(check(&[Ifd::new(&[(0x8298, Value::ascii("someone"))])]).is_ok());
}

/// The EXIF reader accepts tags from a list and refuses every other one,
/// so XMP, IPTC and names inside EXIF do not pass.
#[test]
fn exif_accepts_only_listed_tags() {
    use PersonalMetadata::*;
    let base = fixture("baseline.jpg");
    let check = |dirs: &[Ifd]| inspect(&jpeg_with_exif(&base, &tiff(false, dirs)), ImageType::Jpeg);
    let personal = |kind| Err(Refusal::PersonalMetadata(kind));
    let xmp = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:exif="http://ns.adobe.com/exif/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" exif:GPSLatitude="52,31.0N"><dc:creator><rdf:Seq><rdf:li>A. Person</rdf:li></rdf:Seq></dc:creator></rdf:Description></rdf:RDF></x:xmpmeta>"#;
    let cases = [
        // XMLPacket: XMP with a position and a creator.
        (0x02BC, Value::Raw(1, xmp.len() as u32, xmp.to_vec()), Xmp),
        // IPTC-NAA: a by-line record.
        (
            0x83BB,
            Value::undefined(b"\x1c\x02\x50\x00\x08A.Person"),
            Iptc,
        ),
        // Photoshop image resources holding IPTC.
        (
            0x8649,
            Value::undefined(
                b"8BIM\x04\x04\x00\x00\x00\x00\x00\x0d\x1c\x02\x50\x00\x08A.Person\x00",
            ),
            Iptc,
        ),
        (0xA437, Value::ascii("A. Person"), Owner), // Photographer
        (0xA438, Value::ascii("A. Person"), Owner), // ImageEditor
        // XPSubject, UCS-2 text.
        (0x9C9F, Value::Raw(1, 6, b"A\0P\0\0\0".to_vec()), Unchecked),
        (0x013C, Value::ascii("a-persons-laptop"), Unchecked), // HostComputer
        // A private tag holding a name.
        (0xFDE8, Value::ascii("A. Person"), Unchecked),
        // A tag outside the list: CompositeImage.
        (0xA460, Value::Short(2), Unchecked),
    ];
    for (tag, value, kind) in cases {
        assert_eq!(
            check(&[Ifd::new(&[(tag, value.clone())])]),
            personal(kind),
            "{tag:#x} in IFD0"
        );
        assert_eq!(
            check(&[
                Ifd::new(&[(0x8769, Value::Dir(1))]),
                Ifd::new(&[(tag, value)])
            ]),
            personal(kind),
            "{tag:#x} in the EXIF directory"
        );
    }
    // A SubIFD pointer, which the reader does not follow, to a directory
    // that names the artist.
    assert_eq!(
        check(&[
            Ifd::new(&[(0x014A, Value::Dir(1))]),
            Ifd::new(&[(0x013B, Value::ascii("A. Person"))]),
        ]),
        personal(Unchecked)
    );

    // What a phone camera writes passes.
    let phone = tiff(
        false,
        &[
            Ifd::new(&[
                (0x010F, Value::ascii("Maker")),
                (0x0110, Value::ascii("Phone 1")),
                (0x0112, Value::Short(1)),
                (0x0131, Value::ascii("1.0")),
                (0x0132, Value::ascii("2026:12:16 10:00:00")),
                (0x8769, Value::Dir(1)),
            ]),
            Ifd::new(&[
                (
                    0x829A,
                    Value::Raw(5, 1, [1u32.to_le_bytes(), 120u32.to_le_bytes()].concat()),
                ),
                (0x8827, Value::Short(100)),
                (0x9000, Value::undefined(b"0232")),
                (0x9010, Value::ascii("+01:00")),
                (0x9209, Value::Short(16)),
                (0xA001, Value::Short(1)),
                (0xA005, Value::Dir(2)),
                (0xA434, Value::ascii("Phone 1 back camera")),
            ]),
            Ifd::new(&[
                (0x0001, Value::ascii("R98")),
                (0x0002, Value::undefined(b"0100")),
            ]),
        ],
    );
    assert!(inspect(&jpeg_with_exif(&base, &phone), ImageType::Jpeg).is_ok());
    // An accepted tag with too many values.
    assert_eq!(
        check(&[Ifd::new(&[(
            0x0132,
            Value::ascii("2026:12:16 10:00:00 and more")
        )])])
        .unwrap_err()
        .code(),
        "malformed"
    );
    // Bytes after the values that nothing refers to, such as a hidden file.
    let mut padded = tiff(false, &[Ifd::new(&[(0x0112, Value::Short(1))])]);
    padded.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        inspect(&jpeg_with_exif(&base, &padded), ImageType::Jpeg)
            .unwrap_err()
            .code(),
        "malformed"
    );
}

/// A big-endian block, as some cameras write, reads the same.
#[test]
fn big_endian_exif() {
    let base = fixture("baseline.jpg");
    let check = |dirs: &[Ifd]| inspect(&jpeg_with_exif(&base, &tiff(true, dirs)), ImageType::Jpeg);
    let info = check(&[Ifd::new(&[(0x0112, Value::Short(6))])]).unwrap();
    assert_eq!(info.orientation, Orientation::Rotate90);
    assert_eq!(
        check(&[
            Ifd::new(&[(0x8825, Value::Dir(1))]),
            Ifd::new(&[(0, gps_version()), (2, Value::Long(0))]),
        ]),
        Err(Refusal::LocationMetadata)
    );
    assert_eq!(
        check(&[
            Ifd::new(&[(0x8769, Value::Dir(1))]),
            Ifd::new(&[(0x013B, Value::Long(0))]),
        ]),
        Err(Refusal::PersonalMetadata(PersonalMetadata::Owner))
    );
    let png = png_insert(
        &png_rgb(2, 2, &solid(2, 2, &[9, 9, 9])),
        b"eXIf",
        &tiff(true, &[Ifd::new(&[(0x0112, Value::Short(1))])]),
    );
    assert!(inspect(&png, ImageType::Png).unwrap().metadata.exif);
}

/// Each walk accepts a short list of metadata blocks and refuses every
/// other one. Recognised blocks keep their own reason.
#[test]
fn only_listed_metadata_blocks_pass() {
    use PersonalMetadata::*;
    let base = fixture("baseline.jpg");
    let jpeg = |marker, body: &[u8]| inspect(&jpeg_insert(&base, marker, body), ImageType::Jpeg);
    let personal = |kind| Err(Refusal::PersonalMetadata(kind));

    // EXIF only behind exactly `Exif\0\0`. Some readers take any byte after
    // `Exif\0`, so a GPS directory behind another one must not pass.
    let gps = exif_gps();
    for id in [&b"Exif\0\xff"[..], b"Exif\0", b"exif\0\0", b"EXIF\0\0"] {
        let mut body = id.to_vec();
        body.extend_from_slice(&gps);
        assert_eq!(jpeg(0xE1, &body), personal(Unchecked), "{id:?}");
    }
    let mut body = b"Exif\0\0".to_vec();
    body.extend_from_slice(&gps);
    assert_eq!(jpeg(0xE1, &body), Err(Refusal::LocationMetadata));
    // Behind `Exif\0\0` the TIFF header must follow at once.
    let mut body = b"Exif\0\0\0".to_vec();
    body.extend_from_slice(&gps);
    assert_eq!(jpeg(0xE1, &body).unwrap_err().code(), "malformed");

    // XMP, its extension segments, and other APP1 blocks.
    assert_eq!(
        jpeg(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta/>"),
        personal(Xmp)
    );
    assert_eq!(
        jpeg(
            0xE1,
            b"http://ns.adobe.com/xmp/extension/\x000123456789ABCDEF0123456789ABCDEF\0\0\0\x10\0\0\0\0<rdf:RDF/>"
        ),
        personal(Xmp)
    );
    assert_eq!(jpeg(0xE1, b"XMP\0<x:xmpmeta/>"), personal(Unchecked));
    // IPTC under both Photoshop identifiers, and other APP13 blocks.
    assert_eq!(
        jpeg(0xED, b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\0"),
        personal(Iptc)
    );
    assert_eq!(
        jpeg(0xED, b"Adobe_Photoshop2.5:\x1c\x02\x50\0\x04name"),
        personal(Iptc)
    );
    assert_eq!(jpeg(0xED, b"something else"), personal(Unchecked));
    // A C2PA manifest in JUMBF boxes, and multi-picture data.
    assert_eq!(
        jpeg(0xEB, b"JP\0\0\0\0\0\x01\0\0\0\x20jumbc2pa"),
        personal(Unchecked)
    );
    assert_eq!(jpeg(0xE2, b"MPF\0II*\0"), personal(Unchecked));
    // Thumbnails in JFIF headers and the JFIF extension.
    assert_eq!(
        jpeg(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\x01\x01\0\0\0"),
        personal(Thumbnail)
    );
    assert_eq!(
        jpeg(0xE0, b"JFXX\0\x10\xff\xd8\xff\xd9"),
        personal(Thumbnail)
    );
    assert_eq!(jpeg(0xE0, b"AVI1\0\0\0\0"), personal(Unchecked));
    // Accepted: a JFIF header without thumbnail, an ICC profile, the Adobe
    // segment and a comment.
    assert!(jpeg(0xE0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0").is_ok());
    assert!(inspect(&jpeg_with_icc(&base, &icc_profile()), ImageType::Jpeg).is_ok());
    assert!(jpeg(0xEE, b"Adobe\0\x64\0\0\0\0\x01").is_ok());
    assert!(jpeg(0xFE, b"a comment").is_ok());
    // A reserved marker with a length.
    assert_eq!(jpeg(0xF0, b"data").unwrap_err().code(), "malformed");

    // PNG: chunks outside the list, and text keywords in any case.
    let png = png_rgb(2, 2, &solid(2, 2, &[9, 9, 9]));
    let chunk = |kind, data: &[u8]| inspect(&png_insert(&png, kind, data), ImageType::Png);
    assert_eq!(chunk(b"caBX", b"jumbc2pa"), personal(Unchecked));
    assert_eq!(
        chunk(b"tIME", b"\x07\xea\x0c\x10\0\0\0"),
        personal(Unchecked)
    );
    assert_eq!(chunk(b"tEXt", b"author\0someone"), personal(Owner));
    assert_eq!(chunk(b"iTXt", b"AUTHOR\0\0\0\0\0someone"), personal(Owner));
    assert_eq!(
        chunk(b"zTXt", b"XML:com.adobe.xmp\0\0x\x9c\x03\0\0\0\0\x01"),
        personal(Xmp)
    );
    assert_eq!(
        chunk(b"tEXt", b"raw profile type IPTC\0\niptc\n  4\n00000000\n"),
        personal(Iptc)
    );
    for (kind, data) in [
        (b"sRGB", &b"\0"[..]),
        (b"gAMA", b"\0\0\xb1\x8f"),
        (b"pHYs", b"\0\0\x0b\x13\0\0\x0b\x13\x01"),
        (b"bKGD", b"\0\0\0\0\0\0"),
    ] {
        assert!(chunk(kind, data).is_ok(), "{kind:?}");
    }

    // WebP: chunks outside the list, at the top and inside a frame.
    let webp = webp_with(2, 2, &solid(2, 2, &[9, 9, 9]), true, false, |e| {
        e.set_icc_profile(icc_profile())
    });
    assert_eq!(&webp_chunks(&webp)[0].0, b"VP8X");
    let mut chunks = webp_chunks(&webp);
    chunks.push((*b"C2PA", b"jumbc2pa".to_vec()));
    let with_c2pa: Vec<(&[u8; 4], Vec<u8>)> = chunks.iter().map(|(k, d)| (k, d.clone())).collect();
    assert_eq!(
        inspect(&riff(&with_c2pa), ImageType::Webp),
        personal(Unchecked)
    );
    let animation = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    let animated = animated_webp(2, 2, &[solid(2, 2, &[9, 9, 9])]);
    assert!(with_limits(animation, &animated, ImageType::Webp).is_ok());
    let mut chunks = webp_chunks(&animated);
    let anmf = chunks.iter_mut().find(|(k, _)| k == b"ANMF").unwrap();
    anmf.1.extend_from_slice(b"XYZW\x02\0\0\0hi");
    let hidden: Vec<(&[u8; 4], Vec<u8>)> = chunks.iter().map(|(k, d)| (k, d.clone())).collect();
    assert_eq!(
        with_limits(animation, &riff(&hidden), ImageType::Webp),
        personal(Unchecked)
    );
}

/// Inserts a chunk before the closing `IEND`.
fn png_before_end(png: &[u8], kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let at = png.len() - 12;
    let mut out = png[..at].to_vec();
    out.extend_from_slice(&png_chunk(kind, data));
    out.extend_from_slice(&png[at..]);
    out
}

fn riff_of(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let refs: Vec<(&[u8; 4], Vec<u8>)> = chunks.iter().map(|(k, d)| (k, d.clone())).collect();
    riff(&refs)
}

/// Every image chunk of a WebP is one the decoder decodes.
#[test]
fn webp_holds_one_image_per_frame() {
    let malformed = |bytes: &[u8]| {
        let refusal = with_limits(
            Limits {
                max_frames: 4,
                ..Limits::DEFAULT
            },
            bytes,
            ImageType::Webp,
        );
        assert_eq!(refusal.unwrap_err().code(), "malformed");
    };
    let pixels = solid(2, 2, &[9, 9, 9]);
    let simple = webp_encode(2, 2, &pixels, true, false);
    let (vp8_kind, vp8) = webp_chunks(&simple).remove(0);
    assert_eq!(&vp8_kind, b"VP8 ");
    let other = webp_chunks(&webp_encode(2, 2, &solid(2, 2, &[200, 0, 0]), true, false)).remove(0);

    // A second image after the first, in the simple format.
    malformed(&riff_of(&[(*b"VP8 ", vp8.clone()), other.clone()]));
    // The same in the extended format.
    let extended = webp_with(2, 2, &pixels, true, false, |e| {
        e.set_icc_profile(icc_profile())
    });
    assert!(inspect(&extended, ImageType::Webp).is_ok());
    let mut chunks = webp_chunks(&extended);
    chunks.push(other.clone());
    malformed(&riff_of(&chunks));
    // A frame without an animation, after the still image.
    let animated = animated_webp(2, 2, std::slice::from_ref(&pixels));
    let anmf = webp_chunks(&animated)
        .into_iter()
        .find(|(k, _)| k == b"ANMF")
        .unwrap();
    let mut chunks = webp_chunks(&extended);
    chunks.push(anmf.clone());
    malformed(&riff_of(&chunks));
    // An image chunk outside the frames of an animation.
    let mut chunks = webp_chunks(&animated);
    chunks.push(other.clone());
    malformed(&riff_of(&chunks));
    // A frame with two image chunks, or two alpha chunks.
    for extra in [other.clone(), (*b"ALPH", vec![0; 5])] {
        let mut chunks = webp_chunks(&animated);
        let frame = chunks.iter_mut().find(|(k, _)| k == b"ANMF").unwrap();
        if &extra.0 == b"ALPH" {
            // ALPH, ALPH, then the image.
            let image = frame.1.split_off(16);
            for _ in 0..2 {
                frame.1.extend_from_slice(b"ALPH\x05\0\0\0\0\0\0\0\0\0");
            }
            frame.1.extend_from_slice(&image);
        } else {
            frame.1.extend_from_slice(&extra.0);
            frame
                .1
                .extend_from_slice(&(extra.1.len() as u32).to_le_bytes());
            frame.1.extend_from_slice(&extra.1);
            if extra.1.len() % 2 == 1 {
                frame.1.push(0);
            }
        }
        malformed(&riff_of(&chunks));
    }
    // An alpha chunk before a lossless image, which ignores it.
    let lossless = webp_chunks(&webp_with(2, 2, &pixels, false, false, |e| {
        e.set_icc_profile(icc_profile())
    }));
    let mut chunks = lossless.clone();
    chunks.insert(chunks.len() - 1, (*b"ALPH", vec![0; 5]));
    malformed(&riff_of(&chunks));
}

/// PNG image data must end where its stream ends, and the chunks the walk
/// accepts without reading must be as long as their fields.
#[test]
fn png_image_data_ends_with_its_stream() {
    let png = png_rgb(4, 4, &gradient_rgb(4, 4));
    assert!(inspect(&png, ImageType::Png).is_ok());
    let malformed = |bytes: &[u8]| inspect(bytes, ImageType::Png).unwrap_err().code();

    // A second complete stream in an IDAT after the first stream, holding
    // the rows of another image.
    let rows: Vec<u8> = (0..4).flat_map(|_| [0u8; 13]).collect();
    let hidden = png_before_end(&png, b"IDAT", &zlib_stored(&rows));
    assert_eq!(
        inspect(&hidden, ImageType::Png),
        Err(Refusal::Malformed(
            "PNG image data after the end of its stream"
        ))
    );
    // The same stream alone holds the image.
    let mut alone = png_rgb(4, 4, &gradient_rgb(4, 4));
    let start = 8 + 25;
    alone.truncate(start);
    alone.extend_from_slice(&png_chunk(b"IDAT", &zlib_stored(&rows)));
    alone.extend_from_slice(&png_chunk(b"IEND", b""));
    assert!(inspect(&alone, ImageType::Png).is_ok());
    // A stream with more rows than the image.
    let mut long = alone[..start].to_vec();
    long.extend_from_slice(&png_chunk(b"IDAT", &zlib_stored(&[0; 13 * 5])));
    long.extend_from_slice(&png_chunk(b"IEND", b""));
    assert_eq!(
        inspect(&long, ImageType::Png),
        Err(Refusal::Malformed("PNG image data beyond the image"))
    );
    // And fewer.
    let mut short = alone[..start].to_vec();
    short.extend_from_slice(&png_chunk(b"IDAT", &zlib_stored(&[0; 13 * 3])));
    short.extend_from_slice(&png_chunk(b"IEND", b""));
    assert_eq!(inspect(&short, ImageType::Png), Err(Refusal::Truncated));

    // A frame of an animation with a second stream after its own.
    let frames = vec![solid(4, 4, &[1, 2, 3]); 2];
    let apng = apng(4, 4, &frames);
    let mut fdat = 99u32.to_be_bytes().to_vec();
    fdat.extend_from_slice(&zlib_stored(&rows));
    let two = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(two, &png_before_end(&apng, b"fdAT", &fdat), ImageType::Png),
        Err(Refusal::Malformed(
            "PNG image data after the end of its stream"
        ))
    );

    // Chunks longer than their fields, twice where once is allowed, and an
    // end chunk with data.
    assert_eq!(malformed(&png_insert(&png, b"gAMA", &[0; 8])), "malformed");
    let gamma = 45_455u32.to_be_bytes();
    assert!(inspect(&png_insert(&png, b"gAMA", &gamma), ImageType::Png).is_ok());
    let twice = png_insert(&png_insert(&png, b"gAMA", &gamma), b"gAMA", &gamma);
    assert_eq!(malformed(&twice), "malformed");
    let mut end = png[..png.len() - 12].to_vec();
    end.extend_from_slice(&png_chunk(b"IEND", b"hidden"));
    assert_eq!(malformed(&end), "malformed");
}

/// Empty image data chunks add nothing to the stream, and the walk keeps
/// only where each stream starts, so a file of many of them costs no
/// memory per chunk. Measured with a counting allocator on a 2 by 2 PNG
/// followed by 5.2 million empty `IDAT` chunks (62 MB): a peak of 134 MB
/// when the walk kept a slice per chunk, under 0.05 MB now.
#[test]
fn empty_image_data_chunks_cost_nothing() {
    let png = png_rgb(2, 2, &gradient_rgb(2, 2));
    let info = inspect(&png, ImageType::Png).unwrap();
    let end = png.len() - 12;
    let mut empties = png[..end].to_vec();
    for _ in 0..200_000 {
        empties.extend_from_slice(&png_chunk(b"IDAT", b""));
    }
    empties.extend_from_slice(&png[end..]);
    assert_eq!(inspect(&empties, ImageType::Png), Ok(info.clone()));

    // The stream in one-byte chunks with empty ones between.
    let rows: Vec<u8> = (0..2).flat_map(|_| [0u8; 7]).collect();
    let stream = zlib_stored(&rows);
    let mut split = png[..8 + 25].to_vec();
    for byte in &stream {
        split.extend_from_slice(&png_chunk(b"IDAT", &[*byte]));
        split.extend_from_slice(&png_chunk(b"IDAT", b""));
    }
    split.extend_from_slice(&png_chunk(b"IEND", b""));
    assert!(inspect(&split, ImageType::Png).is_ok());

    // Empty frame data chunks, holding only their sequence number, which
    // goes on from the last frame's data (2).
    let frames = vec![solid(4, 4, &[1, 2, 3]); 2];
    let apng = apng(4, 4, &frames);
    let two = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    let info = with_limits(two, &apng, ImageType::Png).unwrap();
    let mut padded = apng[..apng.len() - 12].to_vec();
    for sequence in 0..1000u32 {
        padded.extend_from_slice(&png_chunk(b"fdAT", &(3 + sequence).to_be_bytes()));
    }
    padded.extend_from_slice(&apng[apng.len() - 12..]);
    assert_eq!(with_limits(two, &padded, ImageType::Png), Ok(info));
}

/// JPEG data after the last block of a sequential scan is refused.
#[test]
fn jpeg_data_ends_with_the_last_block() {
    let base = fixture("baseline.jpg");
    let eoi = base.len() - 2;
    // 20 KB of bytes that are not markers, before the end marker.
    let mut slack = base[..eoi].to_vec();
    slack.extend((0..20_000u32).map(|i| (i * 37 % 255) as u8));
    slack.extend_from_slice(&[0xFF, 0xD9]);
    assert_eq!(
        inspect(&slack, ImageType::Jpeg),
        Err(Refusal::Malformed(
            "data after the last block of a JPEG scan or restart interval"
        ))
    );

    // A crafted file of 64 blocks in two restart intervals of 32: 8 bytes
    // of data each.
    let crafted = crafted_jpeg(
        0xC0,
        64,
        64,
        &[(1, 1)],
        &[Scan {
            components: vec![0],
            spectral: (0, 63),
            data: 0,
        }],
    );
    let with_restarts = |first: &[u8], second: &[u8]| {
        let mut out = jpeg_insert(&crafted[..crafted.len() - 2], 0xDD, &[0, 32]);
        out.extend_from_slice(first);
        out.extend_from_slice(&[0xFF, 0xD0]);
        out.extend_from_slice(second);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    };
    assert!(inspect(&with_restarts(&[0; 8], &[0; 8]), ImageType::Jpeg).is_ok());
    for (first, second) in [(&[0u8; 9][..], &[0u8; 8][..]), (&[0; 8], &[0; 9])] {
        assert_eq!(
            inspect(&with_restarts(first, second), ImageType::Jpeg)
                .unwrap_err()
                .code(),
            "malformed"
        );
    }
    // A restart interval cut short.
    assert_eq!(
        inspect(&with_restarts(&[0; 7], &[0; 8]), ImageType::Jpeg),
        Err(Refusal::Truncated)
    );

    // A baseline file cut to a tenth of its data, with an end marker.
    let jpeg = non_interleaved_jpeg(512, 512, 1);
    let mut cut = jpeg[..jpeg.len() / 10].to_vec();
    cut.extend_from_slice(&[0xFF, 0xD9]);
    assert_eq!(inspect(&cut, ImageType::Jpeg), Err(Refusal::Truncated));
}

/// Damage that decoders show differently in progressive files, tried on a
/// sequential one, where the walk reads every code: each is refused. A grey file of 64 blocks in the crafted tables takes 2 bits
/// a block, so 16 bytes in all.
#[test]
fn damaged_sequential_scans_are_refused() {
    let crafted = crafted_jpeg(
        0xC0,
        64,
        64,
        &[(1, 1)],
        &[Scan {
            components: vec![0],
            spectral: (0, 63),
            data: 0,
        }],
    );
    // The file up to the end of the scan header, with a restart interval.
    let head = |interval: Option<u16>| {
        let head = crafted[..crafted.len() - 2].to_vec();
        match interval {
            Some(n) => jpeg_insert(&head, 0xDD, &n.to_be_bytes()),
            None => head,
        }
    };
    // Scan data in pieces with a restart marker between each two.
    let file = |interval: Option<u16>, pieces: &[(&[u8], Option<u8>)]| {
        let mut out = head(interval);
        for (data, marker) in pieces {
            out.extend_from_slice(data);
            if let Some(m) = marker {
                out.extend_from_slice(&[0xFF, *m]);
            }
        }
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    };
    let after = Err(Refusal::Malformed(
        "data after the last block of a JPEG scan or restart interval",
    ));
    let out_of_place = Err(Refusal::Malformed("a JPEG restart marker out of place"));
    let check = |jpeg: Vec<u8>| inspect(&jpeg, ImageType::Jpeg).map(|_| ());

    assert_eq!(check(file(None, &[(&[0; 16], None)])), Ok(()));
    assert_eq!(check(file(Some(0), &[(&[0; 16], None)])), Ok(()));
    // An interval longer than the scan needs no marker.
    assert_eq!(check(file(Some(1000), &[(&[0; 16], None)])), Ok(()));
    assert_eq!(
        check(file(Some(32), &[(&[0; 8], Some(0xD0)), (&[0; 8], None)])),
        Ok(())
    );
    // A scan cut to half its data, the rest of the file intact.
    assert_eq!(
        check(file(None, &[(&[0; 8], None)])),
        Err(Refusal::Truncated)
    );
    // A stray restart marker without an interval ends the scan there.
    assert_eq!(
        check(file(None, &[(&[0; 8], Some(0xD0)), (&[0; 8], None)])),
        Err(Refusal::Truncated)
    );
    // An interval with no markers in the data.
    assert_eq!(check(file(Some(32), &[(&[0; 16], None)])), after);
    // Markers out of order, one too many, and one too few.
    assert_eq!(
        check(file(Some(32), &[(&[0; 8], Some(0xD1)), (&[0; 8], None)])),
        out_of_place
    );
    let quarter: &[u8] = &[0; 4];
    assert_eq!(
        check(file(
            Some(16),
            &[
                (quarter, Some(0xD0)),
                (quarter, Some(0xD1)),
                (quarter, Some(0xD2)),
                (quarter, Some(0xD3)),
            ]
        )),
        out_of_place
    );
    assert_eq!(
        check(file(
            Some(16),
            &[
                (quarter, Some(0xD0)),
                (quarter, Some(0xD1)),
                (&[0; 8], None)
            ]
        )),
        after
    );
    // Intervals of 2 blocks, 4 bits padded to a byte: 32 intervals, whose
    // 31 markers run from RST0 to RST7 and wrap to RST0 after each RST7.
    // Numbered on past RST7, the ninth marker is 0xFFD8, start of image,
    // which the walk refuses as a restart marker out of place; so is the
    // ninth marker alone made 0xFFD8.
    let numbered = |number: &dyn Fn(u8) -> u8| {
        let pieces: Vec<(&[u8], Option<u8>)> = (0..32u8)
            .map(|k| (&[0x0F][..], (k < 31).then(|| 0xD0 + number(k))))
            .collect();
        file(Some(2), &pieces)
    };
    assert_eq!(check(numbered(&|k| k % 8)), Ok(()));
    assert_eq!(check(numbered(&|k| k % 16)), out_of_place);
    assert_eq!(
        check(numbered(&|k| if k == 8 { 8 } else { k % 8 })),
        out_of_place
    );
    // Data after the last block, and after the last block of an interval.
    assert_eq!(check(file(None, &[(&[0; 17], None)])), after);
    assert_eq!(
        check(file(Some(32), &[(&[0; 9], Some(0xD0)), (&[0; 8], None)])),
        after
    );
    // A restart interval twice, or after the scan, where no decoder uses
    // it.
    let twice = Err(Refusal::Malformed(
        "a JPEG restart interval twice or after the scan",
    ));
    let mut doubled = jpeg_insert(&head(Some(32)), 0xDD, &[0, 32]);
    doubled.extend_from_slice(&[0; 8]);
    doubled.extend_from_slice(&[0xFF, 0xD0]);
    doubled.extend_from_slice(&[0; 8]);
    doubled.extend_from_slice(&[0xFF, 0xD9]);
    assert_eq!(check(doubled), twice);
    let mut late = head(None);
    late.extend_from_slice(&[0; 16]);
    late.extend_from_slice(&[0xFF, 0xDD, 0, 4, 0, 32, 0xFF, 0xD9]);
    assert_eq!(check(late), twice);
}

/// Segments the walk accepts must be as long as their fields.
/// A JPEG segment: the marker, the length and the body.
fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// A change to the body of a JPEG frame header.
type FrameChange = fn(&mut Vec<u8>);

/// Each check of the JPEG walk refuses its own case with its own reason,
/// so a check that is removed fails here even where the decoder would
/// refuse the file too. The parts make an 8 by 8 grey baseline JPEG whose
/// one block costs two bits.
#[test]
fn each_jpeg_header_check_gives_its_reason() {
    let soi = vec![0xFF, 0xD8];
    let dqt = segment(0xDB, &[[0].as_slice(), &[1; 64]].concat());
    let mut dht = Vec::new();
    for class in [0x00, 0x10] {
        let mut body = vec![class, 1];
        body.extend_from_slice(&[0; 15]);
        body.push(0);
        dht.extend(segment(0xC4, &body));
    }
    let frame_body = [8, 0, 8, 0, 8, 1, 1, 0x11, 0];
    let sof = segment(0xC0, &frame_body);
    let sos = segment(0xDA, &[1, 1, 0x00, 0, 63, 0]);
    let data = vec![0x3F];
    let eoi = vec![0xFF, 0xD9];
    let build = |parts: &[&[u8]]| parts.concat();
    let check = |parts: &[&[u8]]| inspect(&build(parts), ImageType::Jpeg).map(|_| ());
    let malformed = |reason| Err(Refusal::Malformed(reason));

    assert_eq!(check(&[&soi, &dqt, &dht, &sof, &sos, &data, &eoi]), Ok(()));

    // Segments that are too short or hold other values than they may.
    assert_eq!(
        check(&[
            &soi,
            &segment(0xE0, b"JFIF\0\x01\x02"),
            &dqt,
            &dht,
            &sof,
            &sos,
            &data,
            &eoi
        ]),
        malformed("a JFIF header of the wrong length")
    );
    assert_eq!(
        check(&[
            &soi,
            &dqt,
            &segment(0xC4, &[0x00, 1, 0, 0]),
            &dht,
            &sof,
            &sos,
            &data,
            &eoi
        ]),
        malformed("a bad JPEG Huffman table segment")
    );
    let mut dqt_12_bit = vec![0x20];
    dqt_12_bit.extend_from_slice(&[0; 192]);
    let mut dqt_id_4 = vec![0x04];
    dqt_id_4.extend_from_slice(&[0; 64]);
    for body in [dqt_12_bit, dqt_id_4] {
        assert_eq!(
            check(&[&soi, &segment(0xDB, &body), &dht, &sof, &sos, &data, &eoi]),
            malformed("a bad JPEG quantisation table segment")
        );
    }
    assert_eq!(
        check(&[
            &soi,
            &dqt,
            &dht,
            &segment(0xDD, &[0]),
            &sof,
            &sos,
            &data,
            &eoi
        ]),
        malformed("a bad JPEG restart interval")
    );

    // Bytes and markers out of place.
    assert_eq!(
        check(&[&soi, &dqt, &[0x00], &dht, &sof, &sos, &data, &eoi]),
        malformed("expected a JPEG marker")
    );
    for marker in [0x00, 0xD8, 0xD0, 0xD7] {
        assert_eq!(
            check(&[
                &soi,
                &dqt,
                &[0xFF, marker, 0, 2],
                &dht,
                &sof,
                &sos,
                &data,
                &eoi
            ]),
            malformed("a JPEG marker in the wrong place"),
            "marker {marker:#04x}"
        );
    }
    // TEM, which has no length.
    assert_eq!(
        check(&[&soi, &dqt, &[0xFF, 0x01], &dht, &sof, &sos, &data, &eoi]),
        malformed("a JPEG marker the hub does not read")
    );
    for length in [0u8, 1] {
        assert_eq!(
            check(&[
                &soi,
                &dqt,
                &[0xFF, 0xFE, 0, length],
                &dht,
                &sof,
                &sos,
                &data,
                &eoi
            ]),
            malformed("a JPEG segment length below 2")
        );
    }
    for marker in [0xDC, 0xDE, 0xDF, 0xF0, 0xCC] {
        assert_eq!(
            check(&[
                &soi,
                &dqt,
                &segment(marker, &[0, 0]),
                &dht,
                &sof,
                &sos,
                &data,
                &eoi
            ]),
            malformed("a JPEG marker the hub does not read"),
            "marker {marker:#04x}"
        );
    }

    // Frame headers.
    assert_eq!(
        check(&[&soi, &dqt, &dht, &sof, &sof, &sos, &data, &eoi]),
        malformed("more than one JPEG frame header")
    );
    for marker in [0xC3, 0xC5, 0xC9, 0xCB, 0xCF] {
        assert_eq!(
            check(&[
                &soi,
                &dqt,
                &dht,
                &segment(marker, &frame_body),
                &sos,
                &data,
                &eoi
            ]),
            malformed("an arithmetic-coded, lossless or hierarchical JPEG"),
            "marker {marker:#04x}"
        );
    }
    let frame = |change: FrameChange| {
        let mut body = frame_body.to_vec();
        change(&mut body);
        build(&[&soi, &dqt, &dht, &segment(0xC0, &body), &sos, &data, &eoi])
    };
    let frame_cases: [(FrameChange, &str); 11] = [
        (|b| b.truncate(5), "a short JPEG frame header"),
        (|b| b.push(0), "a JPEG frame header of the wrong length"),
        (|b| b.truncate(8), "a JPEG frame header of the wrong length"),
        (|b| b[7] = 0x01, "a JPEG sampling factor outside 1 to 4"),
        (|b| b[7] = 0x15, "a JPEG sampling factor outside 1 to 4"),
        (|b| b[0] = 12, "a JPEG of other than 8 bits"),
        (
            |b| b[1..3].copy_from_slice(&[0, 0]),
            "a JPEG with width or height 0",
        ),
        (
            |b| b[3..5].copy_from_slice(&[0, 0]),
            "a JPEG with width or height 0",
        ),
        (
            |b| {
                b[5] = 2;
                b.extend_from_slice(&[2, 0x11, 0]);
            },
            "a JPEG with other than 1 or 3 components",
        ),
        (
            |b| {
                b[5] = 3;
                b.extend_from_slice(&[2, 0x11, 0, 1, 0x11, 0]);
            },
            "two JPEG components with one identifier",
        ),
        (
            |b| {
                b[5] = 3;
                b.extend_from_slice(&[2, 0x11, 0, 2, 0x11, 0]);
            },
            "two JPEG components with one identifier",
        ),
    ];
    for (k, (change, reason)) in frame_cases.iter().enumerate() {
        assert_eq!(
            inspect(&frame(*change), ImageType::Jpeg).map(|_| ()),
            malformed(reason),
            "frame case {k}"
        );
    }

    // Scans.
    assert_eq!(
        check(&[&soi, &dqt, &dht, &sos, &data, &sof, &eoi]),
        malformed("a JPEG scan before the frame header")
    );
    for body in [
        &[0, 0, 63, 0][..],
        &[1, 1, 0x00, 0, 63],
        &[1, 1, 0x00, 0, 63, 0, 0],
    ] {
        assert_eq!(
            check(&[&soi, &dqt, &dht, &sof, &segment(0xDA, body), &data, &eoi]),
            malformed("a bad JPEG scan header")
        );
    }
    assert_eq!(
        check(&[
            &soi,
            &dqt,
            &dht,
            &sof,
            &segment(0xDA, &[1, 9, 0x00, 0, 63, 0]),
            &data,
            &eoi
        ]),
        malformed("a JPEG scan of an unknown component")
    );
    // Two complete scans of every component.
    assert_eq!(
        check(&[&soi, &dqt, &dht, &sof, &sos, &data, &sos, &data, &eoi]),
        malformed("a sequential JPEG of more than one scan")
    );
    for tables in [0x10, 0x01, 0x40, 0x04] {
        assert_eq!(
            check(&[
                &soi,
                &dqt,
                &dht,
                &sof,
                &segment(0xDA, &[1, 1, tables, 0, 63, 0]),
                &data,
                &eoi
            ]),
            malformed("a JPEG scan without its Huffman table"),
            "tables {tables:#04x}"
        );
    }

    // Files without a frame or a scan.
    assert_eq!(
        check(&[&soi, &dqt, &dht, &eoi]),
        malformed("a JPEG without a frame header")
    );
    assert_eq!(
        check(&[&soi, &dqt, &dht, &sof, &eoi]),
        malformed("a JPEG without a scan")
    );

    // Quantisation tables: an entry of 0 or above 32767, a component that
    // names a table other than 0 to 3, and a scan whose component's table
    // is not defined.
    for (precision, entry) in [(0u8, 0u16), (1, 0), (1, 32768), (1, 65535)] {
        let mut body = vec![precision << 4];
        for k in 0..64 {
            let value = if k == 63 { entry } else { 1 };
            if precision == 1 {
                body.extend_from_slice(&value.to_be_bytes());
            } else {
                body.push(value as u8);
            }
        }
        assert_eq!(
            check(&[&soi, &segment(0xDB, &body), &dht, &sof, &sos, &data, &eoi]),
            malformed("a JPEG quantisation table entry outside 1 to 32767"),
            "{precision} {entry}"
        );
    }
    let mut body = vec![0x10];
    for _ in 0..64 {
        body.extend_from_slice(&32767u16.to_be_bytes());
    }
    assert_eq!(
        check(&[&soi, &segment(0xDB, &body), &dht, &sof, &sos, &data, &eoi]),
        Ok(())
    );
    let mut table_4 = frame_body;
    table_4[8] = 4;
    assert_eq!(
        check(&[
            &soi,
            &dqt,
            &dht,
            &segment(0xC0, &table_4),
            &sos,
            &data,
            &eoi
        ]),
        malformed("a JPEG component with a quantisation table other than 0 to 3")
    );
    let mut table_1 = frame_body;
    table_1[8] = 1;
    assert_eq!(
        check(&[
            &soi,
            &dqt,
            &dht,
            &segment(0xC0, &table_1),
            &sos,
            &data,
            &eoi
        ]),
        malformed("a JPEG scan without its quantisation table")
    );
}

/// Samplings by the libjpeg routine they need: a luma factor of 3 across
/// over chroma of 1, which its generic upsampler repeats, is refused; so are
/// chroma factors that do not divide luma's, such as Y 3x1 or 1x3 over
/// chroma of 2, which libjpeg refuses as well (`jinit_upsampler`); Y 1x4
/// with chroma 1x2 is 4:4:0 with taller MCUs, which it upsamples as 4:4:0,
/// and passes.
#[test]
fn samplings_by_libjpeg_routine() {
    let one_scan = |blocks: usize| {
        vec![Scan {
            components: vec![0, 1, 2],
            spectral: (0, 63),
            data: (2 * blocks).div_ceil(8),
        }]
    };
    // 24 by 8 is one MCU of 3 + 1 + 1 blocks.
    assert_eq!(
        inspect(
            &crafted_jpeg(0xC0, 24, 8, &[(3, 1), (1, 1), (1, 1)], &one_scan(5)),
            ImageType::Jpeg
        )
        .map(|_| ()),
        Err(Refusal::Malformed(
            "a JPEG chroma sampling other than 4:4:4, 4:2:2, 4:2:0 and 4:4:0"
        ))
    );
    // One MCU of 3 + 2 + 2 blocks, across and down.
    for (width, height, sampling) in [
        (24, 8, [(3, 1), (2, 1), (2, 1)]),
        (8, 24, [(1, 3), (1, 2), (1, 2)]),
    ] {
        assert_eq!(
            inspect(
                &crafted_jpeg(0xC0, width, height, &sampling, &one_scan(7)),
                ImageType::Jpeg
            )
            .map(|_| ()),
            Err(Refusal::Malformed(
                "a JPEG chroma sampling other than 4:4:4, 4:2:2, 4:2:0 and 4:4:0"
            )),
            "{sampling:?}"
        );
    }
    // 8 by 32 is one MCU of 4 + 2 + 2 blocks.
    assert_eq!(
        inspect(
            &crafted_jpeg(0xC0, 8, 32, &[(1, 4), (1, 2), (1, 2)], &one_scan(8)),
            ImageType::Jpeg
        )
        .map(|_| ()),
        Ok(())
    );
}

#[test]
fn jpeg_segments_carry_only_their_fields() {
    let base = fixture("baseline.jpg");
    let malformed = |marker, body: &[u8]| {
        inspect(&jpeg_insert(&base, marker, body), ImageType::Jpeg)
            .unwrap_err()
            .code()
    };
    assert_eq!(
        malformed(0xE0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0hidden"),
        "malformed"
    );
    assert_eq!(
        malformed(0xEE, b"Adobe\0\x64\0\0\0\0\x01hidden"),
        "malformed"
    );
    // A Huffman table segment with bytes after its table.
    let mut dht = vec![0x00, 1];
    dht.extend_from_slice(&[0; 15]);
    dht.push(0);
    dht.extend_from_slice(b"hidden");
    assert_eq!(malformed(0xC4, &dht), "malformed");
    assert_eq!(malformed(0xDB, &[0; 66]), "malformed");
    // Tables can carry any bytes, so their total is bounded: 64 KiB of
    // valid quantisation tables pass, and more do not.
    let tables = |bytes: usize| {
        let mut out = base.clone();
        let mut left = bytes;
        while left > 0 {
            let n = left.min(65 * 1000);
            let table = [[3].as_slice(), &[1; 64]].concat();
            out = jpeg_insert(&out, 0xDB, &table.repeat(n / 65));
            left -= n;
        }
        out
    };
    assert!(inspect(&tables(65 * 900), ImageType::Jpeg).is_ok());
    assert_eq!(
        inspect(&tables(65 * 1010), ImageType::Jpeg),
        Err(Refusal::Malformed(
            "more JPEG table data than encoders write"
        ))
    );
    assert_eq!(malformed(0xDD, &[0, 1, 2]), "malformed");
}

/// Accepted metadata blocks are parsed where the hub can parse them, and
/// bounded in total where it cannot.
#[test]
fn metadata_cannot_hide_a_file() {
    let base = fixture("baseline.jpg");
    let hidden = png_rgb(64, 64, &gradient_rgb(64, 64));
    let code = |r: Result<ws_imaging::ImageInfo, Refusal>| r.unwrap_err().code();

    // An ICC profile that is a PNG, in each format.
    let mut app2 = b"ICC_PROFILE\0\x01\x01".to_vec();
    app2.extend_from_slice(&hidden);
    assert_eq!(
        code(inspect(&jpeg_insert(&base, 0xE2, &app2), ImageType::Jpeg)),
        "malformed"
    );
    let png = png_rgb(2, 2, &solid(2, 2, &[9, 9, 9]));
    assert!(
        inspect(
            &png_insert(&png, b"iCCP", &iccp(&icc_profile())),
            ImageType::Png
        )
        .is_ok()
    );
    assert_eq!(
        code(inspect(
            &png_insert(&png, b"iCCP", &iccp(&hidden)),
            ImageType::Png
        )),
        "malformed"
    );
    let pixels = solid(2, 2, &[9, 9, 9]);
    let webp = webp_with(2, 2, &pixels, true, false, |e| {
        e.set_icc_profile(icc_profile())
    });
    assert!(inspect(&webp, ImageType::Webp).unwrap().colour.icc_profile);
    for flag in [true, false] {
        let mut chunks = webp_chunks(&webp);
        for (kind, data) in &mut chunks {
            match &*kind {
                b"ICCP" => *data = hidden.clone(),
                b"VP8X" if !flag => data[0] &= !0x20,
                _ => {}
            }
        }
        assert_eq!(
            code(inspect(&riff_of(&chunks), ImageType::Webp)),
            "malformed",
            "{flag}"
        );
    }
    // A profile with bytes after its tags, or with a dictionary of free
    // text.
    let mut padded = icc_profile();
    padded.extend_from_slice(&hidden);
    let len = padded.len() as u32;
    padded[0..4].copy_from_slice(&len.to_be_bytes());
    assert_eq!(
        code(inspect(&jpeg_with_icc(&base, &padded), ImageType::Jpeg)),
        "malformed"
    );
    let meta = icc_with(&[
        (b"desc", icc_text("x")),
        (b"meta", b"dict\0\0\0\0".to_vec()),
    ]);
    assert_eq!(
        inspect(&jpeg_with_icc(&base, &meta), ImageType::Jpeg),
        Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked))
    );
    // A profile split over three segments reads as one.
    let mut tags = vec![(b"desc", icc_text("Test RGB")), (b"cprt", icc_text("CC0"))];
    let mut curve = b"curv\0\0\0\0".to_vec();
    curve.extend_from_slice(&70_000u32.to_be_bytes());
    curve.resize(12 + 140_000, 0);
    tags.push((b"rTRC", curve));
    let big = icc_with(&tags);
    let three = jpeg_with_icc(&base, &big);
    let lots = Limits {
        max_metadata_bytes: 1 << 20,
        ..Limits::DEFAULT
    };
    assert!(
        with_limits(lots, &three, ImageType::Jpeg)
            .unwrap()
            .colour
            .icc_profile
    );
    // At the default limit, it is too much.
    assert_eq!(
        inspect(&three, ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::MetadataBytes))
    );

    // Free text passes up to the limit, in comments and in PNG text.
    let limit = Limits::DEFAULT.max_metadata_bytes as usize;
    let comments = |total: usize| {
        let mut out = base.clone();
        let mut left = total;
        while left > 0 {
            let n = left.min(65533);
            out = jpeg_insert(&out, 0xFE, &vec![b'x'; n]);
            left -= n;
        }
        out
    };
    assert!(inspect(&comments(limit), ImageType::Jpeg).is_ok());
    assert_eq!(
        inspect(&comments(limit + 1), ImageType::Jpeg),
        Err(Refusal::OverLimit(Limit::MetadataBytes))
    );
    let mut text = b"Comment\0".to_vec();
    text.resize(limit + 1, b'x');
    assert_eq!(
        inspect(&png_insert(&png, b"tEXt", &text), ImageType::Png),
        Err(Refusal::OverLimit(Limit::MetadataBytes))
    );
}

#[test]
fn icc_profiles_are_reported() {
    let jpeg = jpeg_with_icc(&fixture("baseline.jpg"), &icc_profile());
    assert!(inspect(&jpeg, ImageType::Jpeg).unwrap().colour.icc_profile);
    assert!(
        !inspect(&fixture("baseline.jpg"), ImageType::Jpeg)
            .unwrap()
            .colour
            .icc_profile
    );
    let webp = webp_with(2, 2, &solid(2, 2, &[9, 9, 9]), true, false, |e| {
        e.set_icc_profile(icc_profile())
    });
    assert!(inspect(&webp, ImageType::Webp).unwrap().colour.icc_profile);
}

#[test]
fn refusal_codes_are_stable() {
    let codes = [
        (
            Refusal::TypeMismatch {
                declared: ImageType::Png,
                found: None,
            },
            "type_mismatch",
        ),
        (
            Refusal::UnsupportedType(ImageType::Heic),
            "unsupported_type",
        ),
        (Refusal::OverLimit(Limit::Frames), "over_limit"),
        (Refusal::Truncated, "truncated"),
        (Refusal::TrailingData, "trailing_data"),
        (Refusal::Malformed("x"), "malformed"),
        (Refusal::UnsupportedOrientation, "unsupported_orientation"),
        (Refusal::LocationMetadata, "location_metadata"),
        (
            Refusal::PersonalMetadata(PersonalMetadata::Xmp),
            "personal_metadata",
        ),
    ];
    for (refusal, code) in codes {
        assert_eq!(refusal.code(), code);
    }
}

/// The size in the header of each `VP8 ` or `VP8L` bitstream must be the
/// size of the image it belongs to: the canvas of a still extended WebP,
/// or the frame of an animation. image-webp decodes a whole lossy frame
/// before it compares the sizes, so the walk compares them first.
#[test]
fn webp_bitstream_size_matches_its_image() {
    let limits = Limits {
        max_frames: 4,
        ..Limits::DEFAULT
    };
    let run = |bytes: &[u8]| with_limits(limits, bytes, ImageType::Webp);
    let mismatch = Err(Refusal::Malformed(
        "a WebP bitstream whose size differs from its image",
    ));
    for lossy in [true, false] {
        let still = |canvas: u32, image: u32| {
            let (kind, data) = webp_bitstream(image, image, lossy);
            riff(&[(b"VP8X", vp8x(canvas, canvas, 0)), (&kind, data)])
        };
        let info = run(&still(8, 8)).unwrap();
        assert_eq!((info.width, info.height), (8, 8));
        assert_eq!(run(&still(8, 16)), mismatch, "lossy {lossy}");
        assert_eq!(run(&still(16, 8)), mismatch, "lossy {lossy}");

        // A frame of 8 by 8 on a canvas of 16 by 16.
        let animated = |image: u32| {
            let (kind, data) = webp_bitstream(image, image, lossy);
            riff(&[
                (b"VP8X", vp8x(16, 16, 0x02)),
                (b"ANIM", vec![0; 6]),
                (b"ANMF", anmf(0, 0, 8, 8, &[(&kind, data)])),
            ])
        };
        let info = run(&animated(8)).unwrap();
        assert_eq!((info.width, info.height, info.frames), (16, 16, 1));
        assert_eq!(run(&animated(16)), mismatch, "lossy {lossy}");
        assert_eq!(run(&animated(4)), mismatch, "lossy {lossy}");
    }
}

/// A 72-byte WebP with a 16 by 16 canvas and a `VP8 ` header that says
/// 16383 by 16383 made image-webp allocate 403 MB before it compared the
/// sizes. The walk refuses it with its own reason, so the decoder never
/// runs.
#[test]
fn a_lossy_bitstream_larger_than_its_canvas_is_refused_by_the_walk() {
    let mut vp8 = vec![0u8; 34];
    // A key frame shown, with a first partition of 24 bytes.
    let tag: u32 = (24 << 5) | 0x10;
    vp8[..3].copy_from_slice(&tag.to_le_bytes()[..3]);
    vp8[3..6].copy_from_slice(&[0x9d, 0x01, 0x2a]);
    vp8[6..10].copy_from_slice(&[0xFF, 0x3F, 0xFF, 0x3F]);
    let bytes = riff(&[(b"VP8X", vp8x(16, 16, 0)), (b"VP8 ", vp8)]);
    assert_eq!(bytes.len(), 72);
    assert_eq!(
        inspect(&bytes, ImageType::Webp),
        Err(Refusal::Malformed(
            "a WebP bitstream whose size differs from its image"
        ))
    );
}

/// A simple WebP has no canvas: the walk takes the size from the
/// bitstream header, and checks the limits against it.
#[test]
fn a_simple_webp_takes_its_size_from_the_bitstream() {
    // Lossy: 32 by 32 pixels coded as 2 by 2 macroblocks, with the header
    // set to a smaller size in the same macroblocks, and to a larger one.
    let (_, mut data) = webp_bitstream(32, 32, true);
    vp8_set_size(&mut data, 20, 24);
    let info = inspect(&riff(&[(b"VP8 ", data.clone())]), ImageType::Webp).unwrap();
    assert_eq!((info.width, info.height), (20, 24));
    let narrow = Limits {
        max_width: 24,
        ..Limits::DEFAULT
    };
    vp8_set_size(&mut data, 40, 24);
    assert_eq!(
        with_limits(narrow, &riff(&[(b"VP8 ", data.clone())]), ImageType::Webp),
        Err(Refusal::OverLimit(Limit::Width))
    );
    vp8_set_size(&mut data, 16383, 16383);
    assert_eq!(
        inspect(&riff(&[(b"VP8 ", data)]), ImageType::Webp),
        Err(Refusal::OverLimit(Limit::Pixels))
    );

    // Lossless: the data of 4 by 4 pixels does not decode at the size of
    // 3 by 2, and the limits apply to the size in the header.
    let lossless = webp_encode(4, 4, &solid(4, 4, &[9, 9, 9]), false, false);
    assert_eq!(
        inspect(&webp_lossless_set_size(&lossless, 3, 2), ImageType::Webp),
        Err(Refusal::Malformed("the WebP data does not decode"))
    );
    let narrow = Limits {
        max_height: 3,
        ..Limits::DEFAULT
    };
    assert_eq!(
        with_limits(
            narrow,
            &webp_lossless_set_size(&lossless, 4, 5),
            ImageType::Webp
        ),
        Err(Refusal::OverLimit(Limit::Height))
    );
}

/// The header fields of a bitstream that the decoder checks, the walk
/// checks first; and image-webp's buffer for the first lossy partition is
/// bounded by the chunk.
#[test]
fn webp_bitstream_headers_are_checked() {
    let bad = Err(Refusal::Malformed("a bad WebP bitstream header"));
    let (_, vp8) = webp_bitstream(8, 8, true);
    let (_, vp8l) = webp_bitstream(8, 8, false);
    let simple =
        |kind: &[u8; 4], data: &[u8]| inspect(&riff(&[(kind, data.to_vec())]), ImageType::Webp);
    assert!(simple(b"VP8 ", &vp8).is_ok());
    assert!(simple(b"VP8L", &vp8l).is_ok());

    // An inter frame, a wrong start code, a short header.
    let mut inter = vp8.clone();
    inter[0] |= 1;
    assert_eq!(simple(b"VP8 ", &inter), bad);
    let mut code = vp8.clone();
    code[5] = 0x2b;
    assert_eq!(simple(b"VP8 ", &code), bad);
    assert_eq!(simple(b"VP8 ", &vp8[..9]), bad);
    // A first partition that reaches past the chunk: image-webp would
    // allocate it at its declared size.
    let mut long = vp8.clone();
    let tag = u32::from_le_bytes([long[0], long[1], long[2], 0]);
    let room = (vp8.len() - 10) as u32;
    let patched = (tag & 0x1F) | ((room + 1) << 5);
    long[..3].copy_from_slice(&patched.to_le_bytes()[..3]);
    assert_eq!(
        simple(b"VP8 ", &long),
        Err(Refusal::Malformed(
            "a WebP lossy partition runs past its chunk"
        ))
    );

    // A wrong signature, a version other than 0, a short header.
    let mut signature = vp8l.clone();
    signature[0] = 0x2e;
    assert_eq!(simple(b"VP8L", &signature), bad);
    let mut version = vp8l.clone();
    version[4] |= 0x20;
    assert_eq!(simple(b"VP8L", &version), bad);
    assert_eq!(simple(b"VP8L", &vp8l[..4]), bad);
}

/// Reserved bits are 0, an alpha chunk is one the decoder reads, and a raw
/// alpha plane holds one byte per pixel.
#[test]
fn webp_alpha_and_reserved_bits() {
    let (_, vp8) = webp_bitstream(4, 2, true);
    let raw_alpha = |extra: usize| {
        let mut alph = vec![0u8];
        alph.extend(std::iter::repeat_n(200, 8 + extra));
        alph
    };
    let still = |flags: u8, alph: Vec<u8>| {
        riff(&[
            (b"VP8X", vp8x(4, 2, flags)),
            (b"ALPH", alph),
            (b"VP8 ", vp8.clone()),
        ])
    };
    let info = inspect(&still(0x10, raw_alpha(0)), ImageType::Webp).unwrap();
    assert!(info.has_alpha);
    // Without the alpha flag, image-webp never reads the alpha chunk.
    assert_eq!(
        inspect(&still(0, raw_alpha(0)), ImageType::Webp),
        Err(Refusal::Malformed(
            "a WebP alpha chunk that the header does not announce"
        ))
    );
    // A raw plane with a byte too many, or too few.
    let size = Err(Refusal::Malformed(
        "a raw WebP alpha plane whose size differs from its image",
    ));
    assert_eq!(inspect(&still(0x10, raw_alpha(1)), ImageType::Webp), size);
    let mut short = raw_alpha(0);
    short.pop();
    assert_eq!(inspect(&still(0x10, short), ImageType::Webp), size);
    // Reserved bits in the alpha header, the extended header and a frame.
    let mut reserved = raw_alpha(0);
    reserved[0] = 0x40;
    assert_eq!(
        inspect(&still(0x10, reserved), ImageType::Webp),
        Err(Refusal::Malformed("a bad WebP alpha header"))
    );
    let extended = Err(Refusal::Malformed("a bad WebP extended header"));
    for flags in [0x11, 0x50, 0x90] {
        assert_eq!(
            inspect(&still(flags, raw_alpha(0)), ImageType::Webp),
            extended
        );
    }
    let mut header = vp8x(4, 2, 0x10);
    header[2] = 1;
    let bytes = riff(&[
        (b"VP8X", header),
        (b"ALPH", raw_alpha(0)),
        (b"VP8 ", vp8.clone()),
    ]);
    assert_eq!(inspect(&bytes, ImageType::Webp), extended);
    let animated = |last: u8| {
        let mut frame = anmf(0, 0, 4, 2, &[(b"VP8 ", vp8.clone())]);
        frame[15] = last;
        riff(&[
            (b"VP8X", vp8x(4, 2, 0x02)),
            (b"ANIM", vec![0; 6]),
            (b"ANMF", frame),
        ])
    };
    let two = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    assert!(with_limits(two, &animated(0x03), ImageType::Webp).is_ok());
    assert_eq!(
        with_limits(two, &animated(0x04), ImageType::Webp),
        Err(Refusal::Malformed("a bad WebP frame header"))
    );
}

/// A baseline JPEG of 16 by 8 pixels with a restart interval of one MCU,
/// two MCUs of one block per component, grey or with three components. In
/// the first MCU the first component's DC difference is -8 and the others'
/// 0; the restart resets the prediction, so the second MCU is mid grey.
/// `fill` 0xFF bytes go before each restart marker and before the end
/// marker.
fn jpeg_with_restart(components: u8, fill: usize) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    let segment = |out: &mut Vec<u8>, marker: u8, body: &[u8]| {
        out.extend_from_slice(&[0xFF, marker]);
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
    };
    let mut dqt = vec![0];
    dqt.extend_from_slice(&[1; 64]);
    segment(&mut out, 0xDB, &dqt);
    let mut frame = vec![8, 0, 8, 0, 16, components];
    for c in 1..=components {
        frame.extend_from_slice(&[c, 0x11, 0]);
    }
    segment(&mut out, 0xC0, &frame);
    // DC: the codes 0 and 10 for the sizes 0 and 4. AC: the code 0 for
    // the end of block.
    let mut dht = vec![0x00, 1, 1];
    dht.extend_from_slice(&[0; 14]);
    dht.extend_from_slice(&[0, 4]);
    dht.extend_from_slice(&[0x10, 1]);
    dht.extend_from_slice(&[0; 15]);
    dht.push(0);
    segment(&mut out, 0xC4, &dht);
    segment(&mut out, 0xDD, &[0, 1]);
    let scan = |out: &mut Vec<u8>, ids: &[u8], spectral: (u8, u8), first: &[u8], second: &[u8]| {
        let mut sos = vec![ids.len() as u8];
        for &id in ids {
            sos.extend_from_slice(&[id, 0x00]);
        }
        sos.extend_from_slice(&[spectral.0, spectral.1, 0]);
        segment(out, 0xDA, &sos);
        out.extend_from_slice(first);
        out.extend(std::iter::repeat_n(0xFF, fill));
        out.extend_from_slice(&[0xFF, 0xD0]);
        out.extend_from_slice(second);
    };
    let ids: Vec<u8> = (1..=components).collect();
    // The bits of each MCU, each padded with ones to a byte.
    if components == 1 {
        // 10 0111 then the end of block; 0 then the end of block.
        scan(&mut out, &ids, (0, 63), &[0x9D], &[0x3F]);
    } else {
        // The same, then 0 0 for each other component.
        scan(&mut out, &ids, (0, 63), &[0x9C, 0x1F], &[0x03]);
    }
    out.extend(std::iter::repeat_n(0xFF, fill));
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// The JPEG standard allows 0xFF fill bytes before any marker (B.1.1.2),
/// and libjpeg skips them, also before a restart marker inside a scan.
/// The walk accepts them, and the decoder reads the file as without them:
/// the hints and the preview come out the same.
#[test]
fn fill_bytes_before_a_restart_marker_pass() {
    let decode = |bytes: &[u8]| {
        RustProcessor::default()
            .derive(bytes, ImageType::Jpeg)
            .unwrap()
    };
    for components in [1, 3] {
        let case = format!("{components} components");
        let plain = jpeg_with_restart(components, 0);
        let pixels = decode(&plain);
        for fill in [1, 3] {
            let filled = jpeg_with_restart(components, fill);
            assert_eq!(decode(&filled), pixels, "{case}, fill {fill}");
            let info = inspect(&filled, ImageType::Jpeg).expect(&case);
            assert_eq!((info.width, info.height), (16, 8));
        }
        assert!(inspect(&plain, ImageType::Jpeg).is_ok(), "{case}");
        // Fill bytes before a table, the frame header and the scan header.
        let mut headers = plain.clone();
        for marker in [0xDA, 0xC4, 0xC0, 0xDB] {
            let at = headers
                .windows(2)
                .position(|w| w == [0xFF, marker])
                .unwrap();
            headers.splice(at..at, [0xFF, 0xFF]);
        }
        assert!(inspect(&headers, ImageType::Jpeg).is_ok(), "{case}");
        assert_eq!(decode(&headers), pixels, "{case}");
        // Fill bytes before 0x00 are not a stuffed byte to the walk.
        let mut stuffed = plain.clone();
        let rst = stuffed.windows(2).position(|w| w == [0xFF, 0xD0]).unwrap();
        stuffed.splice(rst..rst, [0xFF, 0xFF, 0x00]);
        assert_eq!(
            inspect(&stuffed, ImageType::Jpeg).unwrap_err().code(),
            "malformed",
            "{case}"
        );
    }
}

/// Slack in EXIF structures that each fit the metadata limit: a tag
/// repeated in one directory, a next-directory pointer where no reader
/// follows it, bytes after the end of a text, unused bytes of an inline
/// value, and counts other than the standard's.
#[test]
fn exif_structures_hold_no_slack() {
    let base = fixture("baseline.jpg");
    let check = |big_endian: bool, dirs: &[Ifd]| {
        inspect(
            &jpeg_with_exif(&base, &tiff(big_endian, dirs)),
            ImageType::Jpeg,
        )
    };
    let malformed = |reason| Err(Refusal::Malformed(reason));
    let make = |text: &[u8]| (0x010F, Value::Raw(2, text.len() as u32, text.to_vec()));

    // 50 Make entries of 200 bytes each, each within the bound of 256.
    let long = [b'A'; 199]
        .iter()
        .chain(b"\0")
        .copied()
        .collect::<Vec<u8>>();
    assert!(check(false, &[Ifd::new(&[make(&long)])]).is_ok());
    let many: Vec<_> = (0..50).map(|_| make(&long)).collect();
    assert_eq!(
        check(false, &[Ifd::new(&many)]),
        malformed("an EXIF tag occurs twice in a directory")
    );

    // A make that hides a zip header after its NUL. NULs alone may fill
    // the count.
    assert_eq!(
        check(false, &[Ifd::new(&[make(b"Apple\0PK\x03\x04\0")])]),
        malformed("bytes after the end of an EXIF text")
    );
    assert!(check(false, &[Ifd::new(&[make(b"Apple\0\0\0\0")])]).is_ok());
    assert!(check(false, &[Ifd::new(&[make(b"Apple")])]).is_ok());

    // A next-directory pointer in the EXIF directory, which readers do not
    // follow, or in the GPS or interoperability directory.
    let interoperability = |next: &[u8; 4]| {
        // IFD0 at 8 points to the EXIF directory at 26, which points to
        // the interoperability directory at 44; its next field follows its
        // one entry.
        let mut block = tiff(
            false,
            &[
                Ifd::new(&[(0x8769, Value::Dir(1))]),
                Ifd::new(&[(0xA005, Value::Dir(2))]),
                Ifd::new(&[(0x0001, Value::ascii("R98"))]),
            ],
        );
        let at = 44 + 2 + 12;
        assert_eq!(&block[at..at + 4], &[0; 4]);
        block[at..at + 4].copy_from_slice(next);
        inspect(&jpeg_with_exif(&base, &block), ImageType::Jpeg)
    };
    assert!(interoperability(&[0; 4]).is_ok());
    assert_eq!(
        interoperability(b"AAAA"),
        malformed("an EXIF, GPS or interoperability directory with a next directory")
    );
    for pointer in [0x8769, 0x8825] {
        let entries = if pointer == 0x8825 {
            vec![(0x0000, gps_version())]
        } else {
            vec![(0x829A, Value::Raw(5, 1, vec![1, 0, 0, 0, 100, 0, 0, 0]))]
        };
        let target = Ifd::new(&entries);
        assert!(check(false, &[Ifd::new(&[(pointer, Value::Dir(1))]), target]).is_ok());
        let mut block = tiff(
            false,
            &[Ifd::new(&[(pointer, Value::Dir(1))]), Ifd::new(&entries)],
        );
        // The second directory's next field, right after its one entry.
        let next = 8 + 2 + 12 + 4 + 2 + 12;
        assert_eq!(&block[next..next + 4], &[0; 4]);
        block[next..next + 4].copy_from_slice(b"AAAA");
        assert_eq!(
            inspect(&jpeg_with_exif(&base, &block), ImageType::Jpeg),
            malformed("an EXIF, GPS or interoperability directory with a next directory"),
            "{pointer:#x}"
        );
    }

    // Unused bytes of an inline SHORT, in either byte order.
    for big_endian in [false, true] {
        let mut block = tiff(big_endian, &[Ifd::new(&[(0x0128, Value::Short(2))])]);
        assert!(inspect(&jpeg_with_exif(&base, &block), ImageType::Jpeg).is_ok());
        // The field is the last 4 bytes of the entry.
        let field = 8 + 2 + 8;
        block[field + 2] = 0x41;
        assert_eq!(
            inspect(&jpeg_with_exif(&base, &block), ImageType::Jpeg),
            malformed("unused bytes of an EXIF field are not 0"),
            "big endian {big_endian}"
        );
    }

    // Counts: an orientation of no value, which other readers may ignore
    // while the hub applied it; a version of 3 bytes; a make of none.
    let count = malformed("an EXIF field of the wrong type or count");
    assert_eq!(
        check(
            false,
            &[Ifd::new(&[(0x0112, Value::Raw(3, 0, vec![6, 0]))])]
        ),
        count
    );
    assert_eq!(
        check(false, &[Ifd::new(&[(0x9000, Value::undefined(b"023"))])]),
        count
    );
    assert_eq!(check(false, &[Ifd::new(&[make(b"")])]), count);
}

/// The decoder reads one scan with every component, MCU row by MCU row.
/// So a sequential JPEG must have one scan with every component, in the
/// frame's order.
#[test]
fn a_sequential_jpeg_has_one_scan_of_every_component() {
    let more_than_one = Err(Refusal::Malformed(
        "a sequential JPEG of more than one scan",
    ));
    // One scan per component, of 1 by 1 sampling, as the suite built them.
    assert_eq!(
        inspect(&non_interleaved_jpeg(64, 48, 3), ImageType::Jpeg),
        more_than_one
    );
    // At 4:2:0, 32 by 32: four luma blocks per MCU, so the luma scan codes
    // 16 blocks, each chroma scan 4.
    let scan = |components: Vec<u8>, blocks: usize| Scan {
        components,
        spectral: (0, 63),
        data: (blocks * 2).div_ceil(8),
    };
    let sampling = [(2, 2), (1, 1), (1, 1)];
    for scans in [
        vec![scan(vec![0], 16), scan(vec![1], 4), scan(vec![2], 4)],
        vec![scan(vec![0], 16), scan(vec![1, 2], 8)],
        vec![scan(vec![0, 1], 20), scan(vec![2], 4)],
        // Cut after the first scan.
        vec![scan(vec![0], 16)],
        // Every component, then one again.
        vec![scan(vec![0, 1, 2], 24), scan(vec![0], 16)],
    ] {
        let jpeg = crafted_jpeg(0xC0, 32, 32, &sampling, &scans);
        assert_eq!(inspect(&jpeg, ImageType::Jpeg), more_than_one);
    }
    let one = crafted_jpeg(0xC0, 32, 32, &sampling, &[scan(vec![0, 1, 2], 24)]);
    assert!(inspect(&one, ImageType::Jpeg).is_ok());
    // The components out of the frame's order, or one twice.
    let order = Err(Refusal::Malformed(
        "a JPEG scan whose components are out of frame order",
    ));
    for components in [vec![1, 0, 2], vec![0, 0, 1]] {
        let jpeg = crafted_jpeg(0xC0, 32, 32, &sampling, &[scan(components, 24)]);
        assert_eq!(inspect(&jpeg, ImageType::Jpeg), order);
    }
}

/// A JPEG of 64 by 64 pixels with this sampling, every block flat grey.
fn sampled_jpeg(sampling: &[(u8, u8)], width: u16, height: u16) -> Vec<u8> {
    let h_max = usize::from(sampling.iter().map(|s| s.0).max().unwrap());
    let v_max = usize::from(sampling.iter().map(|s| s.1).max().unwrap());
    let mcus = usize::from(width).div_ceil(8 * h_max) * usize::from(height).div_ceil(8 * v_max);
    let blocks: usize = if sampling.len() == 1 {
        usize::from(width).div_ceil(8) * usize::from(height).div_ceil(8)
    } else {
        sampling
            .iter()
            .map(|&(h, v)| mcus * usize::from(h) * usize::from(v))
            .sum()
    };
    crafted_jpeg(
        0xC0,
        width,
        height,
        sampling,
        &[Scan {
            components: (0..sampling.len() as u8).collect(),
            spectral: (0, 63),
            data: (blocks * 2).div_ceil(8),
        }],
    )
}

/// The decoder computes grey at any sampling factors, and three components
/// whose chroma is upsampled by 1 or 2 each way, the same for both, with
/// luma sampled most finely: 4:4:4, 4:2:2, 4:2:0 and 4:4:0, also with
/// larger MCUs. Everything else is refused, and an MCU may hold at most 10
/// blocks.
#[test]
fn jpeg_samplings_the_decoder_computes_pass() {
    let jpeg = |sampling: &[(u8, u8)]| sampled_jpeg(sampling, 64, 64);
    for sampling in [
        [(1, 1), (1, 1), (1, 1)],
        [(2, 1), (1, 1), (1, 1)],
        [(2, 2), (1, 1), (1, 1)],
        [(1, 2), (1, 1), (1, 1)],
        [(4, 1), (2, 1), (2, 1)],
        [(1, 4), (1, 2), (1, 2)],
        [(2, 2), (1, 2), (1, 2)],
        [(2, 1), (2, 1), (2, 1)],
        [(3, 1), (3, 1), (3, 1)],
        [(1, 3), (1, 3), (1, 3)],
    ] {
        assert!(
            inspect(&jpeg(&sampling), ImageType::Jpeg).is_ok(),
            "{sampling:?}"
        );
    }
    let other = Err(Refusal::Malformed(
        "a JPEG chroma sampling other than 4:4:4, 4:2:2, 4:2:0 and 4:4:0",
    ));
    for sampling in [
        // Ratios of 3 or 4.
        [(4, 1), (1, 1), (1, 1)],
        [(4, 2), (1, 1), (1, 1)],
        [(3, 1), (1, 1), (1, 1)],
        [(1, 3), (1, 1), (1, 3)],
        // Two different ratios.
        [(2, 2), (1, 2), (2, 1)],
        [(2, 2), (2, 2), (1, 1)],
        [(2, 1), (1, 1), (2, 1)],
        // Chroma sampled more finely than luma, or not dividing it.
        [(1, 1), (2, 1), (2, 1)],
        [(1, 1), (2, 2), (2, 2)],
        [(1, 2), (2, 1), (1, 1)],
        [(4, 1), (2, 2), (1, 1)],
        [(3, 1), (2, 1), (1, 1)],
        [(2, 3), (1, 2), (1, 1)],
    ] {
        assert_eq!(
            inspect(&jpeg(&sampling), ImageType::Jpeg),
            other,
            "{sampling:?}"
        );
    }
    // At 10 blocks an MCU reaches the sampling check, at 11 it does not.
    assert_eq!(
        inspect(&jpeg(&[(4, 2), (1, 1), (1, 1)]), ImageType::Jpeg),
        other
    );
    for sampling in [
        [(4, 2), (2, 1), (1, 1)],
        [(4, 4), (1, 1), (1, 1)],
        [(2, 2), (2, 2), (2, 2)],
    ] {
        assert_eq!(
            inspect(&jpeg(&sampling), ImageType::Jpeg),
            Err(Refusal::Malformed("a JPEG MCU of more than 10 blocks")),
            "{sampling:?}"
        );
    }
    // A grey JPEG decodes as one block per MCU whatever its factors.
    for sampling in [(2, 2), (1, 3), (4, 4)] {
        assert!(inspect(&jpeg(&[sampling]), ImageType::Jpeg).is_ok());
    }
}

/// libjpeg-turbo upsamples chroma at half luma's horizontal rate smoothly
/// only when it is more than 2 samples wide, and repeats each sample
/// otherwise. The decoder does the same, so narrow images pass at every
/// width; `src/reference.rs` checks their pixels.
#[test]
fn narrow_images_pass() {
    for sampling in [
        [(2, 1), (1, 1), (1, 1)],
        [(2, 2), (1, 1), (1, 1)],
        [(2, 2), (1, 2), (1, 2)],
        [(4, 1), (2, 1), (2, 1)],
        [(1, 2), (1, 1), (1, 1)],
    ] {
        for height in [1, 8, 9, 17] {
            for width in [1, 2, 3, 4, 5] {
                assert!(
                    inspect(&sampled_jpeg(&sampling, width, height), ImageType::Jpeg).is_ok(),
                    "{sampling:?} {width}x{height}"
                );
            }
        }
    }
}

/// Rewrites the identifiers of the three components in the frame header
/// and the scan headers of a crafted JPEG.
fn with_ids(jpeg: &[u8], ids: [u8; 3]) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    let mut i = 2;
    while out[i + 1] != 0xD9 {
        let marker = out[i + 1];
        let len = u16::from_be_bytes([out[i + 2], out[i + 3]]) as usize;
        match marker {
            0xC0 | 0xC2 => {
                for c in 0..3 {
                    let at = i + 10 + 3 * c;
                    out[at] = ids[usize::from(out[at] - 1)];
                }
            }
            0xDA => {
                for c in 0..usize::from(out[i + 4]) {
                    let at = i + 5 + 2 * c;
                    out[at] = ids[usize::from(out[at] - 1)];
                }
            }
            _ => {}
        }
        i += 2 + len;
        if marker == 0xDA {
            while !(out[i] == 0xFF && out[i + 1] != 0) {
                i += 1;
            }
        }
    }
    out
}

/// A three-component JPEG passes only when libjpeg and readers that ignore
/// the JFIF and Adobe segments read its colours alike: YCbCr without an Adobe transform other than 1, or RGB
/// with the identifiers `R`, `G`, `B`, no JFIF header and no Adobe
/// transform other than 0. A four-component JPEG never passes.
#[test]
fn jpeg_colour_transforms_must_read_alike() {
    let base = crafted_jpeg(
        0xC0,
        16,
        16,
        &[(1, 1); 3],
        &[Scan {
            components: vec![0, 1, 2],
            spectral: (0, 63),
            data: 4 * 3 * 2 / 8,
        }],
    );
    let jfif = |jpeg: &[u8]| jpeg_insert(jpeg, 0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    let adobe = |jpeg: &[u8], transform: u8| {
        jpeg_insert(
            jpeg,
            0xEE,
            &[b"Adobe".as_slice(), &[0, 100, 0, 0, 0, 0, transform]].concat(),
        )
    };
    let rgb = with_ids(&base, *b"RGB");
    for ok in [
        base.clone(),
        jfif(&base),
        adobe(&base, 1),
        jfif(&adobe(&base, 1)),
        rgb.clone(),
        adobe(&rgb, 0),
    ] {
        assert!(inspect(&ok, ImageType::Jpeg).is_ok());
    }
    let disagree = Err(Refusal::Malformed(
        "a JPEG whose colour transform readers disagree on",
    ));
    for refused in [
        adobe(&base, 0),
        adobe(&base, 2),
        jfif(&adobe(&base, 0)),
        jfif(&rgb),
        adobe(&rgb, 1),
        jfif(&adobe(&rgb, 0)),
    ] {
        assert_eq!(inspect(&refused, ImageType::Jpeg), disagree);
    }
    // Grey decodes as grey whatever the transform says.
    let grey = crafted_jpeg(
        0xC0,
        16,
        16,
        &[(1, 1)],
        &[Scan {
            components: vec![0],
            spectral: (0, 63),
            data: 1,
        }],
    );
    assert!(inspect(&adobe(&grey, 0), ImageType::Jpeg).is_ok());
    // CMYK, with an Adobe segment, as Pillow writes it.
    assert_eq!(
        inspect(&fixture("cmyk.jpg"), ImageType::Jpeg),
        Err(Refusal::Malformed("a JPEG of four components"))
    );
    // A second Adobe segment.
    assert_eq!(
        inspect(&adobe(&adobe(&base, 1), 1), ImageType::Jpeg),
        Err(Refusal::Malformed("more than one Adobe segment"))
    );
}

/// Segments that decoders read at different times: an application segment
/// after the frame header, and a quantisation table after the first scan.
#[test]
fn jpeg_segments_out_of_place_are_refused() {
    let base = fixture("baseline.jpg");
    let sof = jpeg_sof(&base);
    let sof_end = sof + 2 + u16::from_be_bytes([base[sof + 2], base[sof + 3]]) as usize;
    let mut body = b"Exif\0\0".to_vec();
    body.extend_from_slice(&exif_orientation(6));
    let mut late = base[..sof_end].to_vec();
    late.extend_from_slice(&[0xFF, 0xE1]);
    late.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    late.extend_from_slice(&body);
    late.extend_from_slice(&base[sof_end..]);
    assert_eq!(
        inspect(&late, ImageType::Jpeg),
        Err(Refusal::Malformed(
            "a JPEG application segment after the frame header"
        ))
    );
    // Before the frame header the same segment passes.
    assert!(inspect(&jpeg_insert(&base, 0xE1, &body), ImageType::Jpeg).is_ok());

    // A table after the scan, before the end marker.
    let mut dqt = base[..base.len() - 2].to_vec();
    dqt.extend_from_slice(&[0xFF, 0xDB, 0, 67, 0]);
    dqt.extend_from_slice(&[40; 64]);
    dqt.extend_from_slice(&[0xFF, 0xD9]);
    assert_eq!(
        inspect(&dqt, ImageType::Jpeg),
        Err(Refusal::Malformed(
            "a JPEG quantisation table after the first scan"
        ))
    );
}

/// Colour data that browsers apply and the hub does not: an ICC profile
/// with a lookup table or of another class than a display, a PNG gamma far
/// from sRGB's, and a `cICP` chunk other than sRGB. Each could show viewers
/// another picture than the hub's sRGB reading. Matrix profiles such as
/// sRGB in version 2 and 4 and Display P3, as phones write them, pass.
#[test]
fn colour_data_that_remaps_the_picture_is_refused() {
    let xyz = |x: u32, y: u32, z: u32| {
        let mut out = b"XYZ \0\0\0\0".to_vec();
        for v in [x, y, z] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        out
    };
    // An sRGB profile as version 2 writers lay it out: a sampled curve and
    // a black point.
    let mut curve = b"curv\0\0\0\0".to_vec();
    curve.extend_from_slice(&1024u32.to_be_bytes());
    curve.extend((0..1024u32).flat_map(|i| ((i * 65535 / 1023) as u16).to_be_bytes()));
    let mut v2 = icc_with(&[
        (b"desc", icc_text("sRGB")),
        (b"cprt", icc_text("CC0")),
        (b"wtpt", xyz(0xF6D6, 0x1_0000, 0xD32D)),
        (b"bkpt", xyz(0, 0, 0)),
        (b"rXYZ", xyz(0x6FA2, 0x38F5, 0x0390)),
        (b"gXYZ", xyz(0x6299, 0xB785, 0x18DA)),
        (b"bXYZ", xyz(0x24A0, 0x0F84, 0xB6CF)),
        (b"rTRC", curve.clone()),
        (b"gTRC", curve.clone()),
        (b"bTRC", curve),
    ]);
    v2[8..12].copy_from_slice(&0x0210_0000u32.to_be_bytes());
    // Display P3 as phones write it: version 4, a parametric curve shared
    // by the three channels and a chromatic adaptation.
    let mut para = b"para\0\0\0\0\0\x03\0\0".to_vec();
    for v in [0x0002_6666u32, 0xF2A7, 0x0D59, 0x13D0, 0x0A5B] {
        para.extend_from_slice(&v.to_be_bytes());
    }
    let mut chad = b"sf32\0\0\0\0".to_vec();
    for v in [
        0x0001_0C42u32,
        0x05DE,
        0xFFFF_F325,
        0x0793,
        0xFD90,
        0xFFFF_FBA1,
        0xFFFF_FDA2,
        0x03DC,
        0xC06E,
    ] {
        chad.extend_from_slice(&v.to_be_bytes());
    }
    let p3 = icc_with(&[
        (b"desc", icc_text("Display P3")),
        (b"cprt", icc_text("CC0")),
        (b"wtpt", xyz(0xF6D5, 0x1_0000, 0xD32C)),
        (b"rXYZ", xyz(0x83DF, 0x3DBF, 0x0000)),
        (b"gXYZ", xyz(0x4ABF, 0xB134, 0x0A9F)),
        (b"bXYZ", xyz(0x2838, 0x110B, 0xC88B)),
        (b"rTRC", para.clone()),
        (b"chad", chad),
        (b"bTRC", para.clone()),
        (b"gTRC", para.clone()),
    ]);
    let mut grey = icc_with(&[
        (b"desc", icc_text("Grey")),
        (b"cprt", icc_text("CC0")),
        (b"wtpt", xyz(0xF6D6, 0x1_0000, 0xD32D)),
        (b"kTRC", para.clone()),
    ]);
    grey[16..20].copy_from_slice(b"GRAY");
    let mut lut = b"mAB \0\0\0\0\x03\x03\0\0".to_vec();
    lut.resize(64, 0);
    let a2b0 = icc_with(&[
        (b"desc", icc_text("Remap")),
        (b"cprt", icc_text("CC0")),
        (b"wtpt", xyz(0xF6D6, 0x1_0000, 0xD32D)),
        (b"A2B0", lut.clone()),
    ]);
    let b2a0 = icc_with(&[
        (b"desc", icc_text("Remap")),
        (b"cprt", icc_text("CC0")),
        (b"B2A0", lut),
    ]);
    let mut printer = icc_profile();
    printer[12..16].copy_from_slice(b"prtr");
    let lookup = Err(Refusal::Malformed("an ICC profile with a lookup table"));
    let class = Err(Refusal::Malformed(
        "an ICC profile other than a display profile",
    ));

    let jpeg = fixture("baseline.jpg");
    let png = png_rgb(4, 4, &gradient_rgb(4, 4));
    let webp = |profile: Vec<u8>| {
        webp_with(2, 2, &solid(2, 2, &[9, 9, 9]), true, false, move |e| {
            e.set_icc_profile(profile)
        })
    };
    for (profile, expected) in [
        (v2, Ok(())),
        (p3, Ok(())),
        (grey, Ok(())),
        (a2b0, lookup.clone()),
        (b2a0, lookup),
        (printer, class),
    ] {
        let as_jpeg = inspect(&jpeg_with_icc(&jpeg, &profile), ImageType::Jpeg);
        let as_png = inspect(&png_insert(&png, b"iCCP", &iccp(&profile)), ImageType::Png);
        let as_webp = inspect(&webp(profile), ImageType::Webp);
        for result in [as_jpeg, as_png, as_webp] {
            assert_eq!(result.map(|_| ()), expected);
        }
    }

    // PNG gamma: sRGB's 1/2.2, and from 1/2.5 to 1/1.8 (older Macs).
    let far = Err(Refusal::Malformed("a PNG gamma far from sRGB's"));
    for (gamma, ok) in [
        (45_455u32, true),
        (40_000, true),
        (55_556, true),
        (39_999, false),
        (55_557, false),
        (100_000, false),
        (0, false),
    ] {
        let result = inspect(
            &png_insert(&png, b"gAMA", &gamma.to_be_bytes()),
            ImageType::Png,
        );
        if ok {
            assert!(result.is_ok(), "{gamma}");
        } else {
            assert_eq!(result.map(|_| ()), far, "{gamma}");
        }
    }

    // PNG cICP: sRGB, or unspecified, full range.
    let not_srgb = Err(Refusal::Malformed("a PNG cICP chunk other than sRGB"));
    for (cicp, ok) in [
        ([1u8, 13, 0, 1], true),
        ([2, 2, 0, 1], true),
        ([1, 2, 0, 1], true),
        // BT.2020 with PQ, HLG, Display P3, BT.709 transfer, narrow range,
        // and a YCbCr matrix.
        ([9, 16, 0, 1], false),
        ([1, 18, 0, 1], false),
        ([12, 13, 0, 1], false),
        ([1, 1, 0, 1], false),
        ([1, 13, 0, 0], false),
        ([1, 13, 1, 1], false),
    ] {
        let result = inspect(&png_insert(&png, b"cICP", &cicp), ImageType::Png);
        if ok {
            assert!(result.is_ok(), "{cicp:?}");
        } else {
            assert_eq!(result.map(|_| ()), not_srgb, "{cicp:?}");
        }
    }
}

/// libwebp writes a zero after an odd-sized chunk and sets the flags of the
/// extended header exactly when the chunks they name are present. Anything
/// else is slack the decoder ignores, or a header readers act on.
#[test]
fn webp_padding_and_flags_match_the_chunks() {
    let (kind, data) = webp_bitstream(16, 12, true);
    let block = exif(&[(0x0128, 2)], &[], &[]);
    let profile = icc_profile();
    let file = |flags: u8, chunks: Vec<(&[u8; 4], Vec<u8>)>| {
        let mut all: Vec<(&[u8; 4], Vec<u8>)> = vec![(b"VP8X", vp8x(16, 12, flags))];
        all.extend(chunks);
        riff(&all)
    };
    let image = || (&kind, data.clone());
    assert!(inspect(&file(0, vec![image()]), ImageType::Webp).is_ok());
    let both = file(
        0x28,
        vec![
            (b"ICCP", profile.clone()),
            image(),
            (b"EXIF", block.clone()),
        ],
    );
    assert!(inspect(&both, ImageType::Webp).is_ok());
    let flags = Err(Refusal::Malformed(
        "a WebP extended header whose flags differ from its chunks",
    ));
    for (bits, chunks) in [
        (0x20, vec![image()]),
        (0x00, vec![(b"ICCP", profile.clone()), image()]),
        (0x08, vec![image()]),
        (0x00, vec![image(), (b"EXIF", block.clone())]),
        (0x04, vec![image()]),
        (0x02, vec![image()]),
    ] {
        assert_eq!(
            inspect(&file(bits, chunks), ImageType::Webp),
            flags,
            "{bits:#x}"
        );
    }

    // A raw alpha plane of 241 bytes, then a pad byte that is not 0.
    let (lossy, lossy_data) = webp_bitstream(16, 15, true);
    let mut alpha = vec![0u8];
    alpha.extend_from_slice(&[0xFF; 16 * 15]);
    assert_eq!(alpha.len(), 241);
    let padded = riff(&[
        (b"VP8X", vp8x(16, 15, 0x10)),
        (b"ALPH", alpha),
        (&lossy, lossy_data),
    ]);
    assert!(inspect(&padded, ImageType::Webp).is_ok());
    let pad = 12 + 18 + 8 + 241;
    assert_eq!(padded[pad], 0);
    let mut slack = padded.clone();
    slack[pad] = 0x5A;
    assert_eq!(
        inspect(&slack, ImageType::Webp),
        Err(Refusal::Malformed(
            "a WebP chunk padding byte that is not 0"
        ))
    );
}

/// An APNG whose image data is not the first frame of its animation: APNG
/// viewers show the frames and skip the image data, while the decoder gives
/// the image data first. And the first frame must cover the whole image.
#[test]
fn apng_image_data_is_its_first_frame() {
    let frames = vec![solid(4, 4, &[200, 30, 30]), solid(4, 4, &[30, 30, 200])];
    let two = apng(4, 4, &frames);
    let limits = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    assert!(with_limits(limits, &two, ImageType::Png).is_ok());
    // Drop the first frame control, so the image data is no frame, and
    // say the animation has one frame: the second.
    let mut hidden = two[..8].to_vec();
    let mut i = 8;
    let mut first = true;
    while i < two.len() {
        let len = u32::from_be_bytes([two[i], two[i + 1], two[i + 2], two[i + 3]]) as usize;
        let kind = &two[i + 4..i + 8];
        if kind == b"fcTL" && first {
            first = false;
        } else if kind == b"acTL" {
            hidden.extend_from_slice(&png_chunk(b"acTL", &[0, 0, 0, 1, 0, 0, 0, 0]));
        } else {
            hidden.extend_from_slice(&two[i..i + 12 + len]);
        }
        i += 12 + len;
    }
    assert_eq!(
        with_limits(limits, &hidden, ImageType::Png),
        Err(Refusal::Malformed(
            "a PNG animation whose image data is not its first frame"
        ))
    );
    // The first frame narrower than the image.
    let mut seen = false;
    let narrow = png_patch_chunks(&two, b"fcTL", |data| {
        if !seen {
            data[4..8].copy_from_slice(&3u32.to_be_bytes());
            seen = true;
        }
    });
    assert_eq!(
        with_limits(limits, &narrow, ImageType::Png),
        Err(Refusal::Malformed(
            "a PNG animation whose first frame is not the whole image"
        ))
    );
}

//! Images the hub's scan accepts, built byte by byte, of an exact size.
//! The tests that register manifests need objects the scan accepts, and
//! the metering tests need exact sizes to compare charges.

use sqlx::PgPool;
use ws_protocol::ContentId;

/// A PNG of exactly `len` bytes that the scan accepts, whose pixels
/// `seed` changes: RGB rows 64 pixels wide in an uncompressed zlib stream,
/// and a `tEXt` comment that pads the file to `len`. `len` must be at
/// least 300 and the padding stays below 300 bytes, far inside the 64 KiB
/// of metadata the scan allows.
pub fn png(len: usize, seed: u8) -> Vec<u8> {
    const WIDTH: usize = 64;
    const ROW: usize = 1 + 3 * WIDTH;
    // The signature, the header chunk, the frame of the data chunk, the
    // zlib header and checksum, the comment chunk with its keyword, and
    // the end chunk.
    const FIXED: usize = 8 + 25 + 12 + 6 + (12 + 8) + 12;
    let size = |rows: usize| {
        let raw = rows * ROW;
        FIXED + raw + 5 * raw.div_ceil(65_535)
    };
    let mut rows = 1;
    while size(rows + 1) <= len {
        rows += 1;
    }
    assert!(size(rows) <= len, "a PNG cannot be as small as {len} bytes");
    let padding = len - size(rows);

    let mut raw = Vec::with_capacity(rows * ROW);
    for row in 0..rows {
        raw.push(0);
        for column in 0..3 * WIDTH {
            let value = (row * 7 + column * 13) % 251;
            raw.push(u8::try_from(value).unwrap_or(0).wrapping_add(seed));
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (at, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(at + 1 == blocks.len()));
        let len = u16::try_from(block.len()).unwrap_or(u16::MAX);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut header = u32::try_from(WIDTH).unwrap_or(0).to_be_bytes().to_vec();
    header.extend_from_slice(&u32::try_from(rows).unwrap_or(0).to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut comment = b"Comment\0".to_vec();
    comment.resize(8 + padding, b'x');

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend_from_slice(&chunk(b"IHDR", &header));
    out.extend_from_slice(&chunk(b"tEXt", &comment));
    out.extend_from_slice(&chunk(b"IDAT", &zlib));
    out.extend_from_slice(&chunk(b"IEND", &[]));
    assert_eq!(out.len(), len);
    out
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(data.len())
        .unwrap_or(0)
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut covered = kind.to_vec();
    covered.extend_from_slice(data);
    out.extend_from_slice(&crc32(&covered).to_be_bytes());
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1_u32, 0_u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// A grey baseline JPEG that the scan accepts. `seed`, 0 to 254, changes the
/// bytes and not a pixel: it is in a quantisation table that no coefficient
/// uses.
pub fn jpeg(width: u16, height: u16, seed: u8) -> Vec<u8> {
    let segment = |marker: u8, data: &[u8]| {
        let len = u16::try_from(data.len() + 2).unwrap_or(u16::MAX);
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(data);
        out
    };
    let mut steps = vec![0];
    steps.resize(65, seed + 1);
    let mut frame = vec![8];
    frame.extend_from_slice(&height.to_be_bytes());
    frame.extend_from_slice(&width.to_be_bytes());
    frame.extend_from_slice(&[1, 1, 0x11, 0]);
    // Each table has one code, the bit 0, for its symbol 0: no change of the
    // mean, and the end of the block.
    let codes = |class: u8| {
        let mut table = vec![class, 1];
        table.resize(18, 0);
        table
    };
    let blocks = usize::from(width.div_ceil(8)) * usize::from(height.div_ceil(8));
    let bits = 2 * blocks;
    let mut out = vec![0xFF, 0xD8];
    out.extend(segment(0xDB, &steps));
    out.extend(segment(0xC0, &frame));
    out.extend(segment(0xC4, &codes(0)));
    out.extend(segment(0xC4, &codes(0x10)));
    out.extend(segment(0xDA, &[1, 1, 0, 0, 63, 0]));
    out.resize(out.len() + bits / 8, 0);
    if bits % 8 != 0 {
        // The last byte is filled up with ones.
        out.push(0xFF >> (bits % 8));
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// A list of known pictures knows `photo` from now on.
pub async fn know(pool: &PgPool, photo: &[u8]) {
    sqlx::query(
        "INSERT INTO media.known_images (content_id, state, list, category, exact)
         VALUES ($1, 'match', 'test list', 'test', true)",
    )
    .bind(ContentId::of(photo).to_bytes().to_vec())
    .execute(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
}

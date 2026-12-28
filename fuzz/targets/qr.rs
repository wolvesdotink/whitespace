//! The reader of the QR code between two devices, in pictures of black and
//! white modules. The first byte is the width in modules, the second the
//! pixels to a module, and each bit after them is a module.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ws_qr::{draw, read};

fuzz_target!(|data: &[u8]| {
    let Some((&[width, scale], bits)) = data.split_first_chunk() else {
        return;
    };
    let (width, scale) = (usize::from(width).max(1), usize::from(scale % 4) + 1);
    let modules: Vec<u8> = bits
        .iter()
        .flat_map(|byte| (0..8).map(move |bit| if byte >> bit & 1 == 1 { 30 } else { 220 }))
        .collect();
    let mut luma = Vec::new();
    for row in modules.chunks_exact(width) {
        for _ in 0..scale {
            luma.extend(row.iter().flat_map(|module| [*module].repeat(scale)));
        }
    }
    let side = width * scale;
    if let Some(text) = read(&luma, side, luma.len() / side) {
        assert!(
            draw(&text).is_some(),
            "a text that no code of this shape holds"
        );
    }
});

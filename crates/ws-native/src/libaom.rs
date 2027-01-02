//! The call into libaom, through the one C function of `libaom/encode.c`.
//! Clippy links nothing, so it reads the call in every checkout.

#![cfg_attr(
    any(ws_libaom, clippy),
    expect(unsafe_code, reason = "libaom is C, and this is the one call into it")
)]

/// The AV1 stream of the picture `planes`, as `ws_avif::planes` makes it. `None`
/// if the encoder fails, or if this library was built without it.
#[cfg(any(ws_libaom, clippy))]
pub(crate) fn encode(planes: &[u8], width: u32, height: u32, threads: usize) -> Option<Vec<u8>> {
    use core::ffi::{c_int, c_uint};

    unsafe extern "C" {
        /// Reads `width * height` bytes of brightness from `planes` and then
        /// twice a colour for each four of them, rounded up on both sides.
        /// Writes at most `room` bytes to `out`, and answers how many, or 0 if
        /// it failed.
        fn ws_photo_encode(
            planes: *const u8,
            width: c_uint,
            height: c_uint,
            threads: c_int,
            out: *mut u8,
            room: usize,
        ) -> usize;
    }

    let side = |side: u32| usize::try_from(side).ok().filter(|&side| side > 0);
    let (across, down) = (side(width)?, side(height)?);
    let colour = across.div_ceil(2).checked_mul(down.div_ceil(2))?;
    let whole = across
        .checked_mul(down)?
        .checked_add(colour.checked_mul(2)?)?;
    if planes.len() != whole {
        return None;
    }
    // More than the picture itself takes is worth nothing to anybody. The rest
    // is for the headers of a very small one.
    let mut out = vec![0; whole.checked_add(4096)?];
    // SAFETY: the picture has as many bytes as the function reads, as checked
    // above, and `out` has the room that it is told. It keeps neither pointer,
    // and ends its threads before it returns.
    let written = unsafe {
        ws_photo_encode(
            planes.as_ptr(),
            width,
            height,
            c_int::try_from(threads).ok()?,
            out.as_mut_ptr(),
            out.len(),
        )
    };
    out.truncate(written);
    (written > 0).then_some(out)
}

/// A library without the encoder, whose `PhotoEncoding` never comes here.
#[cfg(not(any(ws_libaom, clippy)))]
pub(crate) fn encode(_: &[u8], _: u32, _: u32, _: usize) -> Option<Vec<u8>> {
    None
}

//! The crate's own baseline JPEG decoder. It computes exactly what
//! libjpeg-turbo 2.1.5 computes in its default decompression path, as
//! Pillow runs it: the accurate integer inverse DCT, smooth upsampling and
//! no scaling. Firefox, Android without subsampled decoding, and Chrome
//! when it decodes to RGB use this path, so they show these pixels.
//!
//! The walk in `jpeg.rs` reads the file and accepts only what this module
//! decodes: sequential Huffman coding, 8-bit samples, one interleaved scan,
//! grey or three components, and the samplings of [`Ratio`]. The entropy
//! reader in `entropy.rs` gives the coefficients of each block. Each step
//! after that follows one libjpeg-turbo routine, with its constants and its
//! rounding:
//!
//! - [`transform`]: dequantisation and the accurate integer inverse DCT,
//!   `jpeg_idct_islow` in `jidctint.c`, with the range limit of
//!   `prepare_range_limit_table` in `jdmaster.c`.
//! - [`h2v1_fancy`], [`h2v2_fancy`] and [`h1v2_fancy`]: the smooth chroma
//!   upsamplers of `jdsample.c` (`h2v1_fancy_upsample`,
//!   `h2v2_fancy_upsample`, `h1v2_fancy_upsample`), and [`h2_box`] for its
//!   plain ones (`h2v1_upsample`, `h2v2_upsample`), which `jinit_upsampler`
//!   picks for chroma at most 2 samples wide. The rows above the first and
//!   below the last are the first and last real rows, as `jdmainct.c` sets
//!   them (`make_funny_pointers`, `set_bottom_pointers`), and no upsampler
//!   reads a sample past the component's own width or height.
//! - [`Colours`]: the YCbCr to RGB conversion of `jdcolor.c`
//!   (`build_ycc_rgb_table`, `ycc_rgb_convert`).
//!
//! libjpeg-turbo's SIMD routines hold values in 16-bit lanes: their
//! multiplications and sums wrap there, and their narrowing steps
//! saturate, where the C routine keeps 32 bits and masks only its output
//! into the range-limit table. They agree only while every 16-bit lane
//! holds its value and the output stays inside the table's clamping span,
//! so [`transform`] refuses a block that leaves either: then every decoder
//! that computes the same transform agrees with them. The output bound
//! implies the 16-bit ones (the crate README gives the proof); those checks
//! stay as a second line.
//!
//! This software is based in part on the work of the Independent JPEG
//! Group. The routines follow libjpeg-turbo's source, under the IJG
//! licence; `licenses/libjpeg-turbo` in this crate holds the notices.

use std::num::NonZeroU32;

use crate::Refusal;
use crate::entropy::{Blocks, Coefficients, TABLE_BYTES};

/// A quantisation table in natural order.
pub(crate) type Quantisation = [u16; 64];

/// What the decoder returns on a state the walk rules out: a file it
/// accepted that the decoder could not decode, or a size or position the
/// plan cannot hold. No file reaches it; the crate's tests check that none
/// of theirs does.
pub(crate) const UNREACHED: Refusal =
    Refusal::Malformed("a JPEG that the decoder and its walk disagree on, a bug in the crate");

// The fixed-point constants of `jidctint.c` for 8-bit samples:
// `CONST_BITS` 13 and `PASS1_BITS` 2, and each multiplier rounded to 13
// fractional bits as its `FIX_` macro gives it.
const CONST_BITS: u32 = 13;
const PASS1_BITS: u32 = 2;
const FIX_0_298631336: i64 = 2446;
const FIX_0_390180644: i64 = 3196;
const FIX_0_541196100: i64 = 4433;
const FIX_0_765366865: i64 = 6270;
const FIX_0_899976223: i64 = 7373;
const FIX_1_175875602: i64 = 9633;
const FIX_1_501321110: i64 = 12299;
const FIX_1_847759065: i64 = 15137;
const FIX_1_961570560: i64 = 16069;
const FIX_2_053119869: i64 = 16819;
const FIX_2_562915447: i64 = 20995;
const FIX_3_072711026: i64 = 25172;

/// The values a 16-bit lane of libjpeg-turbo's SIMD inverse DCT holds:
/// the dequantised coefficients (`pmullw`), the sums it forms in 16 bits
/// (`paddw`, `psubw`: in0 + in4, in0 - in4, in7 + in3 and in5 + in1, in
/// both passes) and the output of the first pass, which it packs with
/// saturation (`packssdw`) where the C routine keeps an `int`. The range of
/// an `i16`, which the transform narrows each of them to; the tests compare
/// against it.
#[cfg(test)]
const LANE: std::ops::RangeInclusive<i64> = -32768..=32767;

/// The outputs of the second pass, before the level shift, that
/// libjpeg-turbo's range-limit table clamps. `jpeg_idct_islow` looks the
/// output up as `range_limit[x & RANGE_MASK]`, with `RANGE_MASK` 1023, in
/// the table `prepare_range_limit_table` builds: indices 0 to 127 give x +
/// 128, 128 to 511 give 255, 512 to 895 give 0 and 896 to 1023 give x +
/// 1152, which is x + 128 for x from -128 to -1. So x from -512 to 511 is
/// clamped to 0 to 255, and anything further wraps: 512 shows as black.
/// The SIMD routines saturate instead (`packsswb`), so the two agree on
/// this span and nowhere outside it.
pub(crate) const CLAMPED: std::ops::RangeInclusive<i64> = -512..=511;

const WIDE: Refusal = Refusal::Malformed("a JPEG block whose inverse DCT leaves 16 bits");
const WRAPS: Refusal =
    Refusal::Malformed("a JPEG block whose samples leave the range where libjpeg clamps them");
const DEQUANTISED: Refusal =
    Refusal::Malformed("a JPEG coefficient that leaves 16 bits when dequantised");

/// What the transform does with the values its bounds apply to: [`Refuse`]
/// refuses a value outside its bound; a test watcher records the largest.
/// Each method returns the value narrowed to what the next step takes, so
/// the arithmetic after it works on 16-bit inputs.
pub(crate) trait Watch {
    /// A dequantised coefficient.
    fn dequantised(&mut self, value: i64) -> Result<i16, Refusal>;
    /// A 16-bit sum of either pass, or an output of the first pass.
    fn lane(&mut self, value: i64) -> Result<i16, Refusal>;
    /// An output of the second pass, before the range limit, as the sample
    /// it gives.
    fn output(&mut self, value: i64) -> Result<u8, Refusal>;
}

/// Refuses a value outside its bound.
pub(crate) struct Refuse;

impl Watch for Refuse {
    fn dequantised(&mut self, value: i64) -> Result<i16, Refusal> {
        i16::try_from(value).map_err(|_| DEQUANTISED)
    }

    fn lane(&mut self, value: i64) -> Result<i16, Refusal> {
        i16::try_from(value).map_err(|_| WIDE)
    }

    fn output(&mut self, value: i64) -> Result<u8, Refusal> {
        if CLAMPED.contains(&value) {
            sample(value)
        } else {
            Err(WRAPS)
        }
    }
}

// The arithmetic of the inverse DCT. Its inputs are 16-bit values and its
// constants below 2^15, so no sum or product of `pass` leaves 2^40; the
// checks cannot fail, and the compiler drops them where it sees the
// ranges. `jidctint.c` computes the same in `JLONG`, 64 bits wide.

fn add(a: i64, b: i64) -> Result<i64, Refusal> {
    a.checked_add(b).ok_or(WIDE)
}

fn sub(a: i64, b: i64) -> Result<i64, Refusal> {
    a.checked_sub(b).ok_or(WIDE)
}

fn mul(a: i64, b: i64) -> Result<i64, Refusal> {
    a.checked_mul(b).ok_or(WIDE)
}

/// `DESCALE` of `jdct.h`: a right shift by `SHIFT` that rounds half up.
fn descale<const SHIFT: u32>(value: i64) -> Result<i64, Refusal> {
    Ok(add(value, const { 1 << (SHIFT - 1) })? >> SHIFT)
}

/// The one-dimensional transform both passes of `jpeg_idct_islow` apply to
/// a column or a row, without the final descaling: the eight sums before
/// `DESCALE`, in output order. `input` is in coefficient order.
fn pass(input: [i16; 8], watch: &mut impl Watch) -> Result<[i64; 8], Refusal> {
    let [i0, i1, i2, i3, i4, i5, i6, i7] = input.map(i64::from);
    // Even part: the rotator is sqrt(2) * c(-6).
    let z1 = mul(add(i2, i6)?, FIX_0_541196100)?;
    let tmp2 = sub(z1, mul(i6, FIX_1_847759065)?)?;
    let tmp3 = add(z1, mul(i2, FIX_0_765366865)?)?;
    let sum04 = i64::from(watch.lane(add(i0, i4)?)?);
    let difference04 = i64::from(watch.lane(sub(i0, i4)?)?);
    let tmp0 = sum04 << CONST_BITS;
    let tmp1 = difference04 << CONST_BITS;
    let tmp10 = add(tmp0, tmp3)?;
    let tmp13 = sub(tmp0, tmp3)?;
    let tmp11 = add(tmp1, tmp2)?;
    let tmp12 = sub(tmp1, tmp2)?;

    // Odd part: i7, i5, i3 and i1 are `jidctint.c`'s tmp0 to tmp3.
    let z1 = add(i7, i1)?;
    let z2 = add(i5, i3)?;
    let z3 = i64::from(watch.lane(add(i7, i3)?)?);
    let z4 = i64::from(watch.lane(add(i5, i1)?)?);
    let z5 = mul(add(z3, z4)?, FIX_1_175875602)?;
    // -a * b, as `jidctint.c` writes these, is -(a * b).
    let z1 = sub(0, mul(z1, FIX_0_899976223)?)?;
    let z2 = sub(0, mul(z2, FIX_2_562915447)?)?;
    let z3 = sub(z5, mul(z3, FIX_1_961570560)?)?;
    let z4 = sub(z5, mul(z4, FIX_0_390180644)?)?;
    let odd0 = add(add(mul(i7, FIX_0_298631336)?, z1)?, z3)?;
    let odd1 = add(add(mul(i5, FIX_2_053119869)?, z2)?, z4)?;
    let odd2 = add(add(mul(i3, FIX_3_072711026)?, z2)?, z3)?;
    let odd3 = add(add(mul(i1, FIX_1_501321110)?, z1)?, z4)?;

    Ok([
        add(tmp10, odd3)?,
        add(tmp11, odd2)?,
        add(tmp12, odd1)?,
        add(tmp13, odd0)?,
        sub(tmp13, odd0)?,
        sub(tmp12, odd1)?,
        sub(tmp11, odd2)?,
        sub(tmp10, odd3)?,
    ])
}

/// Dequantises a block and transforms it as `jpeg_idct_islow` does, into
/// 64 samples in natural order. Refuses a block on which libjpeg-turbo's C
/// and SIMD routines could differ: a dequantised coefficient or another
/// 16-bit lane outside the range of an `i16`, or an output outside the span
/// its range-limit table clamps ([`CLAMPED`]).
pub(crate) fn transform(
    coefficients: &Coefficients,
    quantisation: &Quantisation,
    out: &mut [u8; 64],
) -> Result<(), Refusal> {
    islow(coefficients, quantisation, out, &mut Refuse)
}

/// [`transform`] with each bounded value given to `watch`.
///
/// Like `jidctint.c`, it skips the arithmetic for a column whose AC
/// coefficients are all zero and for such a row of the first pass's output.
/// Both shortcuts give the values of the full computation: with only the
/// DC term, a column gives `DESCALE(dc << 13, 11)`, which is `dc << 2`, and
/// a row gives `DESCALE(w0 << 13, 18)`, which is `DESCALE(w0, 5)`. The
/// 16-bit sums of such a column or row are its DC term, already bounded.
pub(crate) fn islow(
    coefficients: &Coefficients,
    quantisation: &Quantisation,
    out: &mut [u8; 64],
    watch: &mut impl Watch,
) -> Result<(), Refusal> {
    // `DEQUANTIZE`: the coefficient times the table entry. The walk refuses
    // entries above 32767, which libjpeg-turbo's SIMD build reads as
    // negative 16-bit numbers. A 16-bit number times another fits an i64.
    let mut dequantised = [0i16; 64];
    for ((d, &c), &q) in dequantised.iter_mut().zip(coefficients).zip(quantisation) {
        *d = watch.dequantised(mul(i64::from(c), i64::from(q))?)?;
    }
    // Pass 1: columns, scaled up by sqrt(8) and by 2^PASS1_BITS. Column
    // `c` holds the entries `c`, `c + 8` and so on of the row-major block.
    let mut workspace = [0i16; 64];
    for column in 0..8 {
        let mut input = [0i16; 8];
        for (i, &d) in input
            .iter_mut()
            .zip(dequantised.iter().skip(column).step_by(8))
        {
            *i = d;
        }
        let into = workspace.iter_mut().skip(column).step_by(8);
        if input[1..].iter().all(|&v| v == 0) {
            let value = watch.lane(i64::from(input[0]) << PASS1_BITS)?;
            for w in into {
                *w = value;
            }
            continue;
        }
        for (w, sum) in into.zip(pass(input, watch)?) {
            *w = watch.lane(descale::<{ CONST_BITS - PASS1_BITS }>(sum)?)?;
        }
    }
    // Pass 2: rows, descaled by 8 and by 2^PASS1_BITS, then range-limited
    // and shifted back to 0 to 255.
    for (input, output) in workspace
        .as_chunks::<8>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<8>().0)
    {
        if input[1..].iter().all(|&v| v == 0) {
            let value = descale::<{ PASS1_BITS + 3 }>(i64::from(input[0]))?;
            output.fill(watch.output(value)?);
            continue;
        }
        for (s, sum) in output.iter_mut().zip(pass(*input, watch)?) {
            *s = watch.output(descale::<{ CONST_BITS + PASS1_BITS + 3 }>(sum)?)?;
        }
    }
    Ok(())
}

/// An output of the second pass shifted back to 0 to 255. Within the span
/// libjpeg-turbo's range-limit table clamps, which the watcher of
/// [`transform`] enforces, clamping is what the table does.
fn sample(value: i64) -> Result<u8, Refusal> {
    // Flipping the top bit of a byte from -128 to 127 adds 128.
    let clamped = i8::try_from(value.clamp(-128, 127)).map_err(|_| WRAPS)?;
    Ok(clamped.cast_unsigned() ^ 0x80)
}

/// The sum of the magnitudes of the dequantised coefficients up to which a
/// block cannot leave any bound of [`transform`]. Each bounded value is a
/// linear function of the coefficients plus a few units of rounding, so its
/// largest magnitude over blocks of this sum is at a block of a single
/// coefficient: there the output reaches 369 of 511 and a 16-bit lane 8,522
/// of 32,767, as a test measures. Below it the walk skips the transform.
const SMALL: i64 = 1536;

/// Checks a block against the bounds of [`transform`] without keeping its
/// samples: by the sum of its magnitudes where that settles it, and by the
/// transform where it does not.
pub(crate) fn check(
    coefficients: &Coefficients,
    quantisation: &Quantisation,
) -> Result<(), Refusal> {
    // A product of two 16-bit numbers fits an i64, and 64 of them a u64:
    // nothing saturates.
    let sum = coefficients
        .iter()
        .zip(quantisation)
        .map(|(&c, &q)| i64::from(c).saturating_mul(i64::from(q)).unsigned_abs())
        .fold(0u64, u64::saturating_add);
    if sum <= SMALL.unsigned_abs() {
        return Ok(());
    }
    transform(coefficients, quantisation, &mut [0; 64])
}

/// How far a component is upsampled: luma's sampling factor divided by the
/// component's, across and down. The decoder takes 1 and 2 each way, which
/// `jinit_upsampler` maps to its own routines: none (`fullsize_upsample`),
/// `h2v1`, `h1v2` and `h2v2`. Ratios of 3 or 4, and a component sampled
/// more finely than luma, go to other routines, which the walk refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ratio {
    pub(crate) h: u8,
    pub(crate) v: u8,
}

/// `h2v1_fancy_upsample`: each output is 3/4 of the nearer input sample
/// and 1/4 of the further, rounded with the biases 1 and 2 by turns. At
/// the first and last column the further sample is the edge sample itself,
/// which gives the edge sample, as the routine's special cases do.
pub(crate) fn h2v1_fancy(input: &[u8], out: &mut [u8]) -> Result<(), Refusal> {
    fancy::<2>(input.iter().map(|&s| u32::from(s)), out, [1, 2])
}

/// The horizontal step shared by `h2v1_fancy_upsample` and
/// `h2v2_fancy_upsample`: from each input value `this`, with `last` and
/// `next` its neighbours (itself at either end), two outputs:
/// `(3 this + last + bias) >> SHIFT` and `(3 this + next + bias) >> SHIFT`.
/// The values are at most 1,020 and the biases at most 8, so the sums stay
/// below 2^12 and the outputs below 2^(12 - SHIFT): a byte for the shifts
/// of the two callers.
fn fancy<const SHIFT: u32>(
    values: impl Iterator<Item = u32>,
    out: &mut [u8],
    biases: [u32; 2],
) -> Result<(), Refusal> {
    let [even_bias, odd_bias] = biases;
    let output = |this: u32, other: u32, bias: u32| {
        this.checked_mul(3)
            .and_then(|v| v.checked_add(other))
            .and_then(|v| v.checked_add(bias))
            .and_then(|v| u8::try_from(v >> SHIFT).ok())
            .ok_or(UNREACHED)
    };
    let mut values = values.peekable();
    let Some(&first) = values.peek() else {
        return Ok(());
    };
    let mut last = first;
    let (pairs, odd) = out.as_chunks_mut::<2>();
    for pair in pairs {
        let Some(this) = values.next() else {
            return Ok(());
        };
        let next = values.peek().copied().unwrap_or(this);
        *pair = [
            output(this, last, even_bias)?,
            output(this, next, odd_bias)?,
        ];
        last = this;
    }
    // An odd output width ends after the first output of the last value.
    if let ([even], Some(this)) = (odd, values.next()) {
        *even = output(this, last, even_bias)?;
    }
    Ok(())
}

/// `h2v2_fancy_upsample` for one output row: each column sum is 3 times
/// the nearer row's sample plus the further row's, and each output is 3/4
/// of the nearer column sum and 1/4 of the further, over 16, with the
/// biases 8 and 7 by turns. `near` is the input row the output row lies
/// in, `far` the row above it for an even output row and below it for an
/// odd one.
pub(crate) fn h2v2_fancy(near: &[u8], far: &[u8], out: &mut [u8]) -> Result<(), Refusal> {
    // At most 3 * 255 + 255, so the sum does not saturate.
    let sums = near
        .iter()
        .zip(far)
        .map(|(&n, &f)| u32::from(n).saturating_mul(3).saturating_add(u32::from(f)));
    fancy::<4>(sums, out, [8, 7])
}

/// `h1v2_fancy_upsample` for one output row: 3/4 of the nearer row and 1/4
/// of the further, with the bias 1 when the further row is above (an even
/// output row) and 2 when it is below. libjpeg-turbo 2.0.3 introduced
/// these biases; earlier versions used 1 for both rows.
pub(crate) fn h1v2_fancy(
    near: &[u8],
    far: &[u8],
    below: bool,
    out: &mut [u8],
) -> Result<(), Refusal> {
    let bias = if below { 2 } else { 1 };
    for ((o, &n), &f) in out.iter_mut().zip(near).zip(far) {
        // At most 3 * 255 + 255 + 2, below 2^10, so a byte after the shift.
        *o = u32::from(n)
            .checked_mul(3)
            .and_then(|v| v.checked_add(u32::from(f)))
            .and_then(|v| v.checked_add(bias))
            .and_then(|v| u8::try_from(v >> 2).ok())
            .ok_or(UNREACHED)?;
    }
    Ok(())
}

/// `h2v1_upsample`, and `h2v2_upsample` for one output row: each input
/// sample twice across.
pub(crate) fn h2_box(input: &[u8], out: &mut [u8]) {
    let (pairs, odd) = out.as_chunks_mut::<2>();
    let mut input = input.iter();
    for (pair, &sample) in pairs.iter_mut().zip(&mut input) {
        *pair = [sample; 2];
    }
    if let ([last], Some(&sample)) = (odd, input.next()) {
        *last = sample;
    }
}

// The fixed-point constants of `jdcolor.c`: `SCALEBITS` 16, and each factor
// rounded as its `FIX` macro gives it.
const SCALEBITS: u32 = 16;
const ONE_HALF: i32 = 1 << (SCALEBITS - 1);
/// FIX(1.40200)
const FIX_1_40200: i32 = 91881;
/// FIX(1.77200)
const FIX_1_77200: i32 = 116130;
/// FIX(0.71414)
const FIX_0_71414: i32 = 46802;
/// FIX(0.34414)
const FIX_0_34414: i32 = 22554;

/// The tables of `build_ycc_rgb_table`, indexed by the Cb or Cr sample.
/// The red and blue terms lie within -227 to 226, so they fit 16 bits; the
/// green terms reach 46,802 * 128 plus a half, so they take 32.
pub(crate) struct Colours {
    cr_r: [i16; 256],
    cb_b: [i16; 256],
    cr_g: [i32; 256],
    cb_g: [i32; 256],
}

/// The tables, computed once by the compiler, which fails the build if any
/// step overflows.
pub(crate) static COLOURS: Colours = {
    let mut tables = Colours {
        cr_r: [0; 256],
        cb_b: [0; 256],
        cr_g: [0; 256],
        cb_g: [0; 256],
    };
    let mut rest: (&mut [i16], &mut [i16], &mut [i32], &mut [i32]) = (
        &mut tables.cr_r,
        &mut tables.cb_b,
        &mut tables.cr_g,
        &mut tables.cb_g,
    );
    // The Cb or Cr sample minus 128, from -128 to 127.
    let mut x = -128;
    while let (
        [cr_r, cr_r_rest @ ..],
        [cb_b, cb_b_rest @ ..],
        [cr_g, cr_g_rest @ ..],
        [cb_g, cb_g_rest @ ..],
    ) = rest
    {
        *cr_r = ((FIX_1_40200 * x + ONE_HALF) >> SCALEBITS) as i16;
        *cb_b = ((FIX_1_77200 * x + ONE_HALF) >> SCALEBITS) as i16;
        *cr_g = -FIX_0_71414 * x;
        // The rounding half is added here, not in the loop.
        *cb_g = -FIX_0_34414 * x + ONE_HALF;
        rest = (cr_r_rest, cb_b_rest, cr_g_rest, cb_g_rest);
        x += 1;
    }
    tables
};

impl Colours {
    /// `ycc_rgb_convert` for one pixel. `range_limit` there is the plain
    /// table of `prepare_range_limit_table`, which clamps to 0 to 255.
    pub(crate) fn rgb(&self, y: u8, cb: u8, cr: u8) -> Result<[u8; 3], Refusal> {
        use crate::table::by_byte;
        let y = i32::from(y);
        let limit = |v: Option<i32>| {
            v.and_then(|v| u8::try_from(v.clamp(0, 255)).ok())
                .ok_or(UNREACHED)
        };
        // Each green term is below 2^23, so their sum fits.
        let green = by_byte(&self.cb_g, cb)
            .checked_add(by_byte(&self.cr_g, cr))
            .map(|g| g >> SCALEBITS);
        Ok([
            limit(y.checked_add(i32::from(by_byte(&self.cr_r, cr))))?,
            limit(green.and_then(|g| y.checked_add(g)))?,
            limit(y.checked_add(i32::from(by_byte(&self.cb_b, cb))))?,
        ])
    }
}

/// How the components of the file become output pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Coding {
    /// One component, given as grey.
    Grey,
    /// Three components of YCbCr, converted to RGB.
    YCbCr,
    /// Three components of RGB, copied (`rgb_rgb_convert` in `jdcolor.c`).
    Rgb,
}

/// A component as the decoder lays it out.
pub(crate) struct Component {
    /// Its upsampling ratio.
    pub(crate) ratio: Ratio,
    /// Its real samples across and down: the image's size divided by the
    /// ratio, rounded up (`downsampled_width` and `downsampled_height`).
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Sample rows in one row of MCUs.
    pub(crate) rows: NonZeroU32,
    /// Samples across its buffer: the blocks the scan codes in a row of
    /// MCUs, times 8.
    pub(crate) stride: u32,
}

impl Component {
    /// The blocks that hold real samples, across and down. libjpeg
    /// transforms only these; the scan also codes blocks past them to fill
    /// its last MCUs.
    fn blocks(&self) -> (u32, u32) {
        (self.width.div_ceil(8), self.height.div_ceil(8))
    }

    /// The sample rows of its buffer: three rows of MCUs, the one being
    /// decoded and the two before it, which the vertical upsamplers read
    /// across.
    fn ring(&self) -> Result<NonZeroU32, Refusal> {
        self.rows
            .checked_mul(NonZeroU32::new(3).ok_or(UNREACHED)?)
            .ok_or(UNREACHED)
    }

    /// The bytes of its buffer, [`Self::ring`] rows of `stride`. It
    /// saturates, which no limit allows, rather than wraps.
    fn buffer_bytes(&self) -> u64 {
        u64::from(self.rows.get())
            .saturating_mul(3)
            .saturating_mul(u64::from(self.stride))
    }

    /// The bytes of row `r` of its buffer, clamped into its real rows as
    /// the pointer lists of `jdmainct.c` clamp it, and cut to its real
    /// samples. The caller asks only for rows of the MCU row it emits and
    /// of the rows of MCUs on either side, which the buffer holds.
    fn row<'b>(&self, buffer: &'b [u8], r: u32) -> Result<&'b [u8], Refusal> {
        let r = r.min(self.height.saturating_sub(1));
        let start = usize::try_from(r % self.ring()?)
            .ok()
            .and_then(|ring_row| ring_row.checked_mul(self.stride as usize));
        start
            .and_then(|start| Some(start..start.checked_add(self.width as usize)?))
            .and_then(|range| buffer.get(range))
            .ok_or(UNREACHED)
    }
}

/// The layout of a decode, which the frame header settles.
pub(crate) struct Plan {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Rows of the image in one row of MCUs.
    pub(crate) rows: NonZeroU32,
    /// The components, luma first.
    pub(crate) components: Vec<Component>,
}

impl Plan {
    /// Grey for one component, RGB for three.
    fn channels(&self) -> u64 {
        if self.components.len() == 1 { 1 } else { 3 }
    }

    /// The bytes of the output. It saturates, which no limit allows,
    /// rather than wraps.
    fn output_bytes(&self) -> u64 {
        crate::limits::pixels(self.width, self.height).saturating_mul(self.channels())
    }

    /// The bytes the walk and the decoder hold at their peak: the output,
    /// the buffer of each component, one upsampled row for each component
    /// after the first, and [`FIXED_BYTES`] for the rest. The sum
    /// saturates, which no limit allows, rather than wraps.
    pub(crate) fn decoded_bytes(&self) -> u64 {
        let others = self.components.len().saturating_sub(1) as u64;
        self.output_bytes()
            .saturating_add(
                self.components
                    .iter()
                    .map(Component::buffer_bytes)
                    .fold(0, u64::saturating_add),
            )
            .saturating_add(others.saturating_mul(u64::from(self.width)))
            .saturating_add(FIXED_BYTES)
    }
}

/// What the walk and the decoder hold on the heap that does not grow with
/// the image, at most, from the sizes of the structures:
///
/// - Huffman tables: the walk holds at most the eight a file can define
///   (four DC, four AC), and builds a ninth while a definition replaces
///   one; at the scan it keeps those its components select and drops the
///   rest, and checks a later definition without keeping it. Each takes
///   [`TABLE_BYTES`], 1,280 bytes, at most.
/// - The pieces of an ICC profile: at most [`MAX_PIECES`](crate::icc::MAX_PIECES), in a list that
///   grows by doubling to 256 entries of 24 bytes (a byte, a byte and a
///   slice, on a 64-bit target).
/// - The short lists, each of at most four entries: the frame header, the
///   plan, the scan's components, selectors and quantisation tables, the
///   entropy reader's MCU layout and predictions, and the decoder's lists
///   of buffers. [`LISTS`] bounds them together, as a test sums them.
///
/// That is 19,712 bytes. The quantisation tables are arrays, not heap.
/// The estimate leaves out the metadata the walk parses before the decoder
/// allocates: the assembled ICC profile and its tag list, and the EXIF
/// directories, which `max_metadata_bytes` bounds.
pub(crate) const FIXED_BYTES: u64 = 9 * TABLE_BYTES + 256 * 24 + LISTS;

/// The short lists of [`FIXED_BYTES`] together, at most.
pub(crate) const LISTS: u64 = 2048;

/// The decoder: transforms the blocks the entropy reader gives into the
/// buffer of their component, and turns each row of MCUs into output rows
/// once the row after it is in, which the vertical upsamplers need.
pub(crate) struct Decoder<'p> {
    plan: &'p Plan,
    coding: Coding,
    /// The quantisation table of each component.
    quantisation: &'p [Quantisation],
    /// The buffer of each component, in the order of the plan.
    buffers: Vec<Vec<u8>>,
    /// An upsampled row of each component after the first.
    upsampled: Vec<Vec<u8>>,
    pixels: Vec<u8>,
}

impl<'p> Decoder<'p> {
    /// A decoder for `plan`, with its buffers, that gives the pixels in
    /// `coding`. The caller has checked [`Plan::decoded_bytes`] against the
    /// limit.
    pub(crate) fn new(
        plan: &'p Plan,
        coding: Coding,
        quantisation: &'p [Quantisation],
    ) -> Result<Self, Refusal> {
        let size = |bytes: u64| {
            usize::try_from(bytes).map_err(|_| Refusal::OverLimit(crate::Limit::DecodedBytes))
        };
        let mut buffers = Vec::with_capacity(plan.components.len());
        for component in &plan.components {
            buffers.push(crate::allocate(size(component.buffer_bytes())?)?);
        }
        let mut upsampled = Vec::with_capacity(plan.components.len());
        for _ in plan.components.iter().skip(1) {
            upsampled.push(crate::allocate(size(u64::from(plan.width))?)?);
        }
        let pixels = crate::allocate(size(plan.output_bytes())?)?;
        Ok(Decoder {
            plan,
            coding,
            quantisation,
            buffers,
            upsampled,
            pixels,
        })
    }

    /// Turns the last row of MCUs into output rows and returns the pixels.
    pub(crate) fn finish(mut self) -> Result<Vec<u8>, Refusal> {
        let rows = self.plan.height.div_ceil(self.plan.rows.get());
        if let Some(last) = rows.checked_sub(1) {
            self.emit(last)?;
        }
        Ok(self.pixels)
    }

    /// Writes the output rows of MCU row `mcu_row`.
    fn emit(&mut self, mcu_row: u32) -> Result<(), Refusal> {
        let plan = self.plan;
        let (Some(luma), Some(luma_buffer)) = (plan.components.first(), self.buffers.first())
        else {
            return Err(UNREACHED);
        };
        let row_bytes = usize::try_from(u64::from(plan.width).saturating_mul(plan.channels()))
            .map_err(|_| UNREACHED)?;
        let first = mcu_row.saturating_mul(plan.rows.get());
        let end = first.saturating_add(plan.rows.get()).min(plan.height);
        for y in first..end {
            // Upsample each component after the first into its row. The
            // decoder made one buffer for each component and one row for
            // each after the first, so the lists pair up.
            for ((out, component), buffer) in self
                .upsampled
                .iter_mut()
                .zip(plan.components.iter().skip(1))
                .zip(self.buffers.iter().skip(1))
            {
                let row = |r: u32| component.row(buffer, r);
                let narrow = component.width <= 2;
                match (component.ratio.h, component.ratio.v) {
                    (1, 1) => {
                        for (o, &s) in out.iter_mut().zip(row(y)?) {
                            *o = s;
                        }
                    }
                    (2, 1) if narrow => h2_box(row(y)?, out),
                    (2, 1) => h2v1_fancy(row(y)?, out)?,
                    (2, 2) if narrow => h2_box(row(y / 2)?, out),
                    (h, 2) => {
                        let near = y / 2;
                        let below = y % 2 == 1;
                        // The row above the first is the first, and the
                        // row below the last the last, which `row` clamps.
                        let far = if below {
                            near.saturating_add(1)
                        } else {
                            near.saturating_sub(1)
                        };
                        if h == 2 {
                            h2v2_fancy(row(near)?, row(far)?, out)?;
                        } else {
                            h1v2_fancy(row(near)?, row(far)?, below, out)?;
                        }
                    }
                    // The walk accepts no other ratio.
                    _ => return Err(UNREACHED),
                }
            }
            let luma = luma.row(luma_buffer, y)?;
            let out = (y as usize)
                .checked_mul(row_bytes)
                .and_then(|start| Some(start..start.checked_add(row_bytes)?))
                .and_then(|range| self.pixels.get_mut(range))
                .ok_or(UNREACHED)?;
            match (self.coding, &self.upsampled[..]) {
                (Coding::Grey, _) => {
                    for (o, &s) in out.iter_mut().zip(luma) {
                        *o = s;
                    }
                }
                (Coding::Rgb, [g, b]) => {
                    for (((pixel, &r), &g), &b) in out
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(luma)
                        .zip(g)
                        .zip(b)
                    {
                        *pixel = [r, g, b];
                    }
                }
                (Coding::YCbCr, [cb, cr]) => {
                    for (((pixel, &y), &cb), &cr) in out
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(luma)
                        .zip(cb)
                        .zip(cr)
                    {
                        *pixel = COLOURS.rgb(y, cb, cr)?;
                    }
                }
                // The plan has one component for grey and three otherwise.
                (Coding::Rgb | Coding::YCbCr, _) => return Err(UNREACHED),
            }
        }
        Ok(())
    }
}

impl Blocks for Decoder<'_> {
    fn block(
        &mut self,
        component: usize,
        x: u32,
        y: u32,
        coefficients: &Coefficients,
    ) -> Result<(), Refusal> {
        let (Some(plan), Some(quantisation), Some(buffer)) = (
            self.plan.components.get(component),
            self.quantisation.get(component),
            self.buffers.get_mut(component),
        ) else {
            return Err(UNREACHED);
        };
        let (across, down) = plan.blocks();
        if x >= across || y >= down {
            return Ok(());
        }
        let mut samples = [0u8; 64];
        transform(coefficients, quantisation, &mut samples)?;
        let ring = plan.ring()?;
        let stride = plan.stride as usize;
        let (Some(top), Some(left)) = (y.checked_mul(8), (x as usize).checked_mul(8)) else {
            return Err(UNREACHED);
        };
        for (line, r) in samples.as_chunks::<8>().0.iter().zip(top..) {
            let out = usize::try_from(r % ring)
                .ok()
                .and_then(|ring_row| ring_row.checked_mul(stride)?.checked_add(left))
                .and_then(|start| buffer.get_mut(start..))
                .and_then(<[u8]>::first_chunk_mut::<8>)
                .ok_or(UNREACHED)?;
            *out = *line;
        }
        Ok(())
    }

    fn row_done(&mut self, row: u32) -> Result<(), Refusal> {
        if let Some(previous) = row.checked_sub(1) {
            self.emit(previous)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every value the transform bounds, in order. It narrows a
    /// 16-bit value as [`Refuse`] does, since the arithmetic after it takes
    /// 16 bits, and refuses no output.
    #[derive(Default)]
    struct Record {
        dequantised: Vec<i64>,
        lanes: Vec<i64>,
        outputs: Vec<i64>,
    }

    impl Watch for Record {
        fn dequantised(&mut self, value: i64) -> Result<i16, Refusal> {
            self.dequantised.push(value);
            Refuse.dequantised(value)
        }

        fn lane(&mut self, value: i64) -> Result<i16, Refusal> {
            self.lanes.push(value);
            Refuse.lane(value)
        }

        fn output(&mut self, value: i64) -> Result<u8, Refusal> {
            self.outputs.push(value);
            sample(value)
        }
    }

    /// The `FIX` macros of `jidctint.c` and `jdcolor.c`: the value times
    /// 2^bits, rounded.
    fn fix(value: f64, bits: u32) -> i64 {
        (value * f64::from(1u32 << bits) + 0.5) as i64
    }

    #[test]
    fn constants_are_their_names_in_fixed_point() {
        assert_eq!((CONST_BITS, PASS1_BITS), (13, 2));
        for (constant, value) in [
            (FIX_0_298631336, 0.298631336),
            (FIX_0_390180644, 0.390180644),
            (FIX_0_541196100, 0.541196100),
            (FIX_0_765366865, 0.765366865),
            (FIX_0_899976223, 0.899976223),
            (FIX_1_175875602, 1.175875602),
            (FIX_1_501321110, 1.501321110),
            (FIX_1_847759065, 1.847759065),
            (FIX_1_961570560, 1.961570560),
            (FIX_2_053119869, 2.053119869),
            (FIX_2_562915447, 2.562915447),
            (FIX_3_072711026, 3.072711026),
        ] {
            assert_eq!(constant, fix(value, CONST_BITS), "{value}");
        }
        assert_eq!((SCALEBITS, ONE_HALF), (16, 32768));
        for (constant, value) in [
            (FIX_1_40200, 1.40200),
            (FIX_1_77200, 1.77200),
            (FIX_0_71414, 0.71414),
            (FIX_0_34414, 0.34414),
        ] {
            assert_eq!(i64::from(constant), fix(value, SCALEBITS), "{value}");
        }
    }

    /// `DESCALE` rounds half up, also for negative values.
    #[test]
    fn descale_rounds_half_up() {
        assert_eq!(descale::<5>(15), Ok(0));
        assert_eq!(descale::<5>(16), Ok(1));
        assert_eq!(descale::<5>(-16), Ok(0));
        assert_eq!(descale::<5>(-17), Ok(-1));
    }

    /// The table `prepare_range_limit_table` builds, as `jpeg_idct_islow`
    /// indexes it: entry `x & RANGE_MASK` for a second-pass output `x`.
    fn range_limit_table() -> [u8; 1024] {
        let mut table = [0u8; 1024];
        for (i, entry) in table.iter_mut().enumerate() {
            *entry = match i {
                0..128 => (i + 128) as u8,
                128..512 => 255,
                512..896 => 0,
                _ => (i - 896) as u8,
            };
        }
        table
    }

    /// [`CLAMPED`] is the span around 0 on which the table clamps, and
    /// [`sample`] gives the table's value there.
    #[test]
    fn the_output_bound_is_where_the_table_clamps() {
        let table = range_limit_table();
        let shown = |x: i64| table[(x & 1023) as usize];
        for x in CLAMPED {
            assert_eq!(Ok(shown(x)), sample(x), "{x}");
        }
        assert_ne!(Ok(shown(CLAMPED.end() + 1)), sample(CLAMPED.end() + 1));
        assert_ne!(Ok(shown(CLAMPED.start() - 1)), sample(CLAMPED.start() - 1));
    }

    #[test]
    fn each_bound_refuses_just_outside() {
        let mut refuse = Refuse;
        for (value, ok) in [
            (32767, true),
            (32768, false),
            (-32768, true),
            (-32769, false),
        ] {
            let lane = if ok { Ok(value as i16) } else { Err(WIDE) };
            assert_eq!(refuse.lane(value), lane, "{value}");
            let dequantised = if ok {
                Ok(value as i16)
            } else {
                Err(DEQUANTISED)
            };
            assert_eq!(refuse.dequantised(value), dequantised, "{value}");
            assert_eq!(LANE.contains(&value), ok, "{value}");
        }
        for (value, ok) in [(511, true), (512, false), (-512, true), (-513, false)] {
            let output = if ok { sample(value) } else { Err(WRAPS) };
            assert_eq!(refuse.output(value), output, "{value}");
        }
    }

    /// The transform hands every 16-bit value of libjpeg-turbo's SIMD
    /// routine to the watcher: the four sums of each column and row, and
    /// each output of the first pass; and every output of the second.
    #[test]
    fn the_transform_watches_every_bounded_value() {
        let mut coefficients = [0i16; 64];
        for (k, c) in coefficients.iter_mut().enumerate() {
            *c = (k as i16 % 7) - 3;
        }
        let quantisation = [5u16; 64];
        let mut record = Record::default();
        islow(&coefficients, &quantisation, &mut [0; 64], &mut record).unwrap();
        let expected: Vec<i64> = coefficients.iter().map(|&c| i64::from(c) * 5).collect();
        assert_eq!(record.dequantised, expected);
        // Per column: in0 + in4, in0 - in4, in7 + in3, in5 + in1, then
        // eight outputs; per row the four sums.
        assert_eq!(record.lanes.len(), 8 * (4 + 8) + 8 * 4);
        let column = |k: usize| expected[k];
        assert_eq!(
            record.lanes[..4],
            [
                column(0) + column(32),
                column(0) - column(32),
                column(56) + column(24),
                column(40) + column(8),
            ]
        );
        assert_eq!(record.outputs.len(), 64);

        // A block with only a DC term takes both shortcuts: each column
        // gives one value, each row one output.
        let mut dc = [0i16; 64];
        dc[0] = 100;
        let mut record = Record::default();
        let mut out = [0; 64];
        islow(&dc, &quantisation, &mut out, &mut record).unwrap();
        assert_eq!(record.lanes, [2000, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(record.outputs, [63; 8]);
        assert_eq!(out, [191; 64]);
    }

    /// Each shortcut gives what the full computation gives.
    #[test]
    fn the_shortcuts_change_nothing() {
        let full = |coefficients: &Coefficients| {
            let mut dequantised = [0i16; 8];
            dequantised[0] = coefficients[0];
            let column = pass(dequantised, &mut Refuse).unwrap();
            let w0 = descale::<{ CONST_BITS - PASS1_BITS }>(column[0]).unwrap();
            let w0 = i16::try_from(w0).unwrap();
            let row = pass([w0, 0, 0, 0, 0, 0, 0, 0], &mut Refuse).unwrap();
            descale::<{ CONST_BITS + PASS1_BITS + 3 }>(row[0]).unwrap()
        };
        for value in [
            -1024i16, -1023, -513, -100, -9, -1, 0, 1, 4, 7, 100, 511, 1023,
        ] {
            let mut block = [0i16; 64];
            block[0] = value;
            let mut record = Record::default();
            islow(&block, &[1; 64], &mut [0; 64], &mut record).unwrap();
            assert_eq!(record.outputs[0], full(&block), "{value}");
        }
    }

    /// A block whose dequantised magnitudes sum to at most [`SMALL`] stays
    /// inside every bound with the margins the constant's doc states. Each
    /// bounded value is a linear function of the coefficients, so its
    /// largest magnitude over such blocks is at a block of one coefficient.
    #[test]
    fn small_blocks_stay_inside_every_bound() {
        let (mut output, mut lane) = (0i64, 0i64);
        for k in 0..64 {
            for value in [SMALL, -SMALL] {
                let mut block = [0i16; 64];
                block[k] = value as i16;
                let mut record = Record::default();
                islow(&block, &[1; 64], &mut [0; 64], &mut record).unwrap();
                output = output.max(record.outputs.iter().map(|v| v.abs()).max().unwrap());
                lane = lane.max(record.lanes.iter().map(|v| v.abs()).max().unwrap());
            }
        }
        assert_eq!((output, lane), (369, 8522));
        assert!(output < *CLAMPED.end() && lane < *LANE.end());
        // And on random blocks at the threshold.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..2000 {
            let mut block = [0i16; 64];
            let mut left = SMALL;
            while left > 0 {
                let k = (next() % 64) as usize;
                let step = (next() % 200) as i64 % left + 1;
                let sign = if next() % 2 == 0 { 1 } else { -1 };
                let value = i64::from(block[k]) + sign * step;
                block[k] = value as i16;
                left -= step;
            }
            assert_eq!(transform(&block, &[1; 64], &mut [0; 64]), Ok(()));
        }
    }

    /// Above [`SMALL`], [`check`] runs the transform.
    #[test]
    fn check_refuses_what_the_transform_refuses() {
        let mut block = [0i16; 64];
        block[0] = 512;
        assert_eq!(check(&block, &[8; 64]), Err(WRAPS));
        block[0] = 511;
        assert_eq!(check(&block, &[8; 64]), Ok(()));
    }

    #[test]
    fn upsamplers_round_as_libjpeg_does() {
        let near = [26, 80, 57, 190, 240];
        let far = [48, 187, 29, 109, 19];
        let mut out = [0; 10];
        h2v1_fancy(&near, &mut out).unwrap();
        assert_eq!(out, [26, 40, 66, 74, 63, 90, 157, 203, 227, 240]);
        // An odd output width ends after the first output of the last
        // sample.
        let mut odd = [0; 9];
        h2v1_fancy(&near, &mut odd).unwrap();
        assert_eq!(odd, out[..9]);
        h2v2_fancy(&near, &far, &mut out).unwrap();
        assert_eq!(out, [32, 50, 88, 93, 64, 80, 140, 173, 181, 185]);
        // One sample gives itself.
        let mut one = [0; 2];
        h2v1_fancy(&[42], &mut one).unwrap();
        assert_eq!(one, [42, 42]);
        h2v2_fancy(&[42], &[42], &mut one).unwrap();
        assert_eq!(one, [42, 42]);
        // h1v2: bias 1 towards the row above, 2 towards the row below.
        let mut column = [0; 3];
        h1v2_fancy(&[0, 1, 255], &[2, 0, 254], false, &mut column).unwrap();
        assert_eq!(column, [0, 1, 255]);
        h1v2_fancy(&[0, 1, 255], &[2, 0, 254], true, &mut column).unwrap();
        assert_eq!(column, [1, 1, 255]);
        let mut boxed = [0; 3];
        h2_box(&[7, 9], &mut boxed);
        assert_eq!(boxed, [7, 7, 9]);
    }

    /// Values from `ycc_rgb_convert`'s formula, computed outside the crate.
    #[test]
    fn colours_convert_as_libjpeg_does() {
        let colours = &COLOURS;
        for ((y, cb, cr), rgb) in [
            ((0, 0, 0), [0, 135, 0]),
            ((255, 255, 255), [255, 121, 255]),
            ((128, 128, 128), [128, 128, 128]),
            ((16, 128, 240), [173, 0, 16]),
            ((235, 240, 16), [78, 255, 255]),
            ((81, 90, 240), [238, 14, 14]),
            ((145, 54, 34), [13, 238, 14]),
            ((41, 240, 110), [16, 15, 239]),
            ((100, 1, 254), [255, 54, 0]),
            ((200, 200, 57), [100, 226, 255]),
        ] {
            assert_eq!(colours.rgb(y, cb, cr), Ok(rgb), "{y} {cb} {cr}");
        }
    }
}

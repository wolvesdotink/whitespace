//! The crate's own baseline JPEG decoder. It computes exactly what
//! libjpeg-turbo 2.1.5 computes in its default decompression path, which is
//! what Chrome, Firefox and Android use, so that the hub sees the pixels
//! those viewers show.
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
//! libjpeg-turbo's SIMD routines for x86 compute the inverse DCT in 16-bit
//! lanes and clamp its output by saturation, where its C routine keeps 32
//! bits and masks the output into a table. The two agree only while every
//! 16-bit lane holds its value and the output stays inside the table's
//! clamping span, so [`transform`] refuses a block that leaves either: then
//! every decoder that computes the same transform agrees with both.
//!
//! This software is based in part on the work of the Independent JPEG
//! Group. The routines follow libjpeg-turbo's source, under the IJG licence
//! and the 3-clause BSD licence; the crate README gives the notices.

use crate::Refusal;
use crate::entropy::{Blocks, Coefficients};

/// A quantisation table in natural order.
pub(crate) type Quantisation = [u16; 64];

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
/// saturation (`packssdw`) where the C routine keeps an `int`.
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
pub(crate) trait Watch {
    /// A dequantised coefficient.
    fn dequantised(&mut self, value: i64) -> Result<(), Refusal>;
    /// A 16-bit sum of either pass, or an output of the first pass.
    fn lane(&mut self, value: i64) -> Result<(), Refusal>;
    /// An output of the second pass, before the range limit.
    fn output(&mut self, value: i64) -> Result<(), Refusal>;
}

/// Refuses a value outside its bound.
pub(crate) struct Refuse;

impl Watch for Refuse {
    fn dequantised(&mut self, value: i64) -> Result<(), Refusal> {
        if LANE.contains(&value) {
            Ok(())
        } else {
            Err(DEQUANTISED)
        }
    }

    fn lane(&mut self, value: i64) -> Result<(), Refusal> {
        if LANE.contains(&value) {
            Ok(())
        } else {
            Err(WIDE)
        }
    }

    fn output(&mut self, value: i64) -> Result<(), Refusal> {
        if CLAMPED.contains(&value) {
            Ok(())
        } else {
            Err(WRAPS)
        }
    }
}

/// `DESCALE` of `jdct.h`: a right shift that rounds half up.
const fn descale(value: i64, shift: u32) -> i64 {
    (value + (1 << (shift - 1))) >> shift
}

/// The one-dimensional transform both passes of `jpeg_idct_islow` apply to
/// a column or a row, without the final descaling: the eight sums before
/// `DESCALE`, in output order. `input` is in coefficient order.
fn pass(input: [i64; 8], watch: &mut impl Watch) -> Result<[i64; 8], Refusal> {
    let [i0, i1, i2, i3, i4, i5, i6, i7] = input;
    // Even part: the rotator is sqrt(2) * c(-6).
    let z1 = (i2 + i6) * FIX_0_541196100;
    let tmp2 = z1 - i6 * FIX_1_847759065;
    let tmp3 = z1 + i2 * FIX_0_765366865;
    let (sum04, difference04) = (i0 + i4, i0 - i4);
    watch.lane(sum04)?;
    watch.lane(difference04)?;
    let tmp0 = sum04 << CONST_BITS;
    let tmp1 = difference04 << CONST_BITS;
    let tmp10 = tmp0 + tmp3;
    let tmp13 = tmp0 - tmp3;
    let tmp11 = tmp1 + tmp2;
    let tmp12 = tmp1 - tmp2;

    // Odd part: i7, i5, i3 and i1 are `jidctint.c`'s tmp0 to tmp3.
    let z1 = i7 + i1;
    let z2 = i5 + i3;
    let z3 = i7 + i3;
    let z4 = i5 + i1;
    watch.lane(z3)?;
    watch.lane(z4)?;
    let z5 = (z3 + z4) * FIX_1_175875602;
    let z1 = -z1 * FIX_0_899976223;
    let z2 = -z2 * FIX_2_562915447;
    let z3 = -z3 * FIX_1_961570560 + z5;
    let z4 = -z4 * FIX_0_390180644 + z5;
    let odd0 = i7 * FIX_0_298631336 + z1 + z3;
    let odd1 = i5 * FIX_2_053119869 + z2 + z4;
    let odd2 = i3 * FIX_3_072711026 + z2 + z3;
    let odd3 = i1 * FIX_1_501321110 + z1 + z4;

    Ok([
        tmp10 + odd3,
        tmp11 + odd2,
        tmp12 + odd1,
        tmp13 + odd0,
        tmp13 - odd0,
        tmp12 - odd1,
        tmp11 - odd2,
        tmp10 - odd3,
    ])
}

/// Dequantises a block and transforms it as `jpeg_idct_islow` does, into
/// 64 samples in natural order. Refuses a block on which libjpeg-turbo's C
/// and SIMD routines could differ: a dequantised coefficient or another
/// 16-bit lane outside 16 bits ([`LANE`]), or an output outside the span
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
    // negative 16-bit numbers.
    let mut dequantised = [0i64; 64];
    for ((d, &c), &q) in dequantised.iter_mut().zip(coefficients).zip(quantisation) {
        *d = i64::from(c) * i64::from(q);
        watch.dequantised(*d)?;
    }
    // Pass 1: columns, scaled up by sqrt(8) and by 2^PASS1_BITS.
    let mut workspace = [0i64; 64];
    for column in 0..8 {
        let input: [i64; 8] = std::array::from_fn(|row| dequantised[row * 8 + column]);
        if input[1..].iter().all(|&v| v == 0) {
            let value = input[0] << PASS1_BITS;
            watch.lane(value)?;
            for row in 0..8 {
                workspace[row * 8 + column] = value;
            }
            continue;
        }
        for (row, sum) in pass(input, watch)?.into_iter().enumerate() {
            let value = descale(sum, CONST_BITS - PASS1_BITS);
            watch.lane(value)?;
            workspace[row * 8 + column] = value;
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
            let value = descale(input[0], PASS1_BITS + 3);
            watch.output(value)?;
            output.fill(sample(value));
            continue;
        }
        for (s, sum) in output.iter_mut().zip(pass(*input, watch)?) {
            let value = descale(sum, CONST_BITS + PASS1_BITS + 3);
            watch.output(value)?;
            *s = sample(value);
        }
    }
    Ok(())
}

/// An output of the second pass shifted back to 0 to 255. Within the span
/// libjpeg-turbo's range-limit table clamps, which the watcher of
/// [`transform`] enforces, clamping is what the table does.
fn sample(value: i64) -> u8 {
    (value + 128).clamp(0, 255) as u8
}

/// The sum of the magnitudes of the dequantised coefficients below which a
/// block cannot leave any bound of [`transform`]. The transform's gain from
/// that sum is at most 1/4 for the output, 4 sqrt(2) for the first pass and
/// 8 sqrt(2) for a sum of two of its outputs; the integer arithmetic adds
/// a few units of rounding. So a sum of 1536 keeps the output within about
/// 384 + 4, the first pass within 8,700 and its sums within 17,400, far
/// inside the bounds. A test checks it on random blocks at the threshold.
const SMALL: i64 = 1536;

/// Checks a block against the bounds of [`transform`] without keeping its
/// samples: by the sum of its magnitudes where that settles it, and by the
/// transform where it does not.
pub(crate) fn check(
    coefficients: &Coefficients,
    quantisation: &Quantisation,
) -> Result<(), Refusal> {
    let sum: i64 = coefficients
        .iter()
        .zip(quantisation)
        .map(|(&c, &q)| (i64::from(c) * i64::from(q)).abs())
        .sum();
    if sum <= SMALL {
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
pub(crate) fn h2v1_fancy(input: &[u8], out: &mut [u8]) {
    fancy(input.iter().map(|&s| u32::from(s)), out, 2, [1, 2]);
}

/// The horizontal step shared by `h2v1_fancy_upsample` and
/// `h2v2_fancy_upsample`: from each input value `this`, with `last` and
/// `next` its neighbours (itself at either end), two outputs:
/// `(3 this + last + bias) >> shift` and `(3 this + next + bias) >> shift`.
fn fancy(values: impl Iterator<Item = u32> + Clone, out: &mut [u8], shift: u32, biases: [u32; 2]) {
    let mut values = values.peekable();
    let Some(&first) = values.peek() else {
        return;
    };
    let mut last = first;
    for pair in out.chunks_mut(2) {
        let Some(this) = values.next() else {
            return;
        };
        let next = values.peek().copied().unwrap_or(this);
        if let Some(even) = pair.first_mut() {
            *even = ((3 * this + last + biases[0]) >> shift) as u8;
        }
        if let Some(odd) = pair.get_mut(1) {
            *odd = ((3 * this + next + biases[1]) >> shift) as u8;
        }
        last = this;
    }
}

/// `h2v2_fancy_upsample` for one output row: each column sum is 3 times
/// the nearer row's sample plus the further row's, and each output is 3/4
/// of the nearer column sum and 1/4 of the further, over 16, with the
/// biases 8 and 7 by turns. `near` is the input row the output row lies
/// in, `far` the row above it for an even output row and below it for an
/// odd one.
pub(crate) fn h2v2_fancy(near: &[u8], far: &[u8], out: &mut [u8]) {
    let sums = near
        .iter()
        .zip(far)
        .map(|(&n, &f)| 3 * u32::from(n) + u32::from(f));
    fancy(sums, out, 4, [8, 7]);
}

/// `h1v2_fancy_upsample` for one output row: 3/4 of the nearer row and 1/4
/// of the further, with the bias 1 when the further row is above (an even
/// output row) and 2 when it is below. libjpeg-turbo 2.0.3 introduced
/// these biases; earlier versions used 1 for both rows.
pub(crate) fn h1v2_fancy(near: &[u8], far: &[u8], below: bool, out: &mut [u8]) {
    let bias = if below { 2 } else { 1 };
    for ((o, &n), &f) in out.iter_mut().zip(near).zip(far) {
        *o = ((3 * u32::from(n) + u32::from(f) + bias) >> 2) as u8;
    }
}

/// `h2v1_upsample`, and `h2v2_upsample` for one output row: each input
/// sample twice across.
pub(crate) fn h2_box(input: &[u8], out: &mut [u8]) {
    for (pair, &sample) in out.chunks_mut(2).zip(input) {
        pair.fill(sample);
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
pub(crate) struct Colours {
    cr_r: [i32; 256],
    cb_b: [i32; 256],
    cr_g: [i32; 256],
    cb_g: [i32; 256],
}

impl Colours {
    pub(crate) fn new() -> Self {
        let mut tables = Colours {
            cr_r: [0; 256],
            cb_b: [0; 256],
            cr_g: [0; 256],
            cb_g: [0; 256],
        };
        for (i, x) in (-128i32..128).enumerate() {
            if let (Some(cr_r), Some(cb_b), Some(cr_g), Some(cb_g)) = (
                tables.cr_r.get_mut(i),
                tables.cb_b.get_mut(i),
                tables.cr_g.get_mut(i),
                tables.cb_g.get_mut(i),
            ) {
                *cr_r = (FIX_1_40200 * x + ONE_HALF) >> SCALEBITS;
                *cb_b = (FIX_1_77200 * x + ONE_HALF) >> SCALEBITS;
                *cr_g = -FIX_0_71414 * x;
                // The rounding half is added here, not in the loop.
                *cb_g = -FIX_0_34414 * x + ONE_HALF;
            }
        }
        tables
    }

    /// `ycc_rgb_convert` for one pixel. `range_limit` there is the plain
    /// table of `prepare_range_limit_table`, which clamps to 0 to 255.
    pub(crate) fn rgb(&self, y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let (cb, cr) = (usize::from(cb), usize::from(cr));
        let y = i32::from(y);
        let limit = |v: i32| v.clamp(0, 255) as u8;
        // The tables have 256 entries, so a u8 indexes them.
        [
            limit(y + self.cr_r[cr]),
            limit(y + ((self.cb_g[cb] + self.cr_g[cr]) >> SCALEBITS)),
            limit(y + self.cb_b[cb]),
        ]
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
    pub(crate) rows: u32,
    /// Samples across its buffer: the blocks the scan codes in a row of
    /// MCUs, times 8.
    pub(crate) stride: u32,
    pub(crate) quantisation: Quantisation,
}

impl Component {
    /// The blocks that hold real samples, across and down. libjpeg
    /// transforms only these; the scan also codes blocks past them to fill
    /// its last MCUs.
    fn blocks(&self) -> (u32, u32) {
        (self.width.div_ceil(8), self.height.div_ceil(8))
    }

    /// The bytes of its buffer: three rows of MCUs, the one being decoded
    /// and the two before it, which the vertical upsamplers read across.
    fn buffer_bytes(&self) -> u64 {
        3 * u64::from(self.rows) * u64::from(self.stride)
    }
}

/// The layout of a decode.
pub(crate) struct Plan {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) coding: Coding,
    /// Rows of the image in one row of MCUs.
    pub(crate) rows: u32,
    /// The components, luma first.
    pub(crate) components: Vec<Component>,
}

impl Plan {
    fn channels(&self) -> u64 {
        match self.coding {
            Coding::Grey => 1,
            Coding::YCbCr | Coding::Rgb => 3,
        }
    }

    /// The bytes the decoder allocates that grow with the image: the
    /// output, the buffer of each component, and one upsampled row for each
    /// component after the first.
    pub(crate) fn decoded_bytes(&self) -> u64 {
        let width = u64::from(self.width);
        let others = self.components.len().saturating_sub(1) as u64;
        width * u64::from(self.height) * self.channels()
            + self
                .components
                .iter()
                .map(Component::buffer_bytes)
                .sum::<u64>()
            + others * width
    }
}

/// The decoder: transforms the blocks the entropy reader gives into the
/// buffer of their component, and turns each row of MCUs into output rows
/// once the row after it is in, which the vertical upsamplers need.
pub(crate) struct Decoder<'p> {
    plan: &'p Plan,
    buffers: Vec<Vec<u8>>,
    upsampled: Vec<Vec<u8>>,
    colours: Colours,
    pixels: Vec<u8>,
}

impl<'p> Decoder<'p> {
    /// A decoder for `plan`, with its buffers. The caller has checked
    /// [`Plan::decoded_bytes`] against the limit.
    pub(crate) fn new(plan: &'p Plan) -> Result<Self, Refusal> {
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
        let pixels = crate::allocate(size(
            u64::from(plan.width) * u64::from(plan.height) * plan.channels(),
        )?)?;
        Ok(Decoder {
            plan,
            buffers,
            upsampled,
            colours: Colours::new(),
            pixels,
        })
    }

    /// Turns the last row of MCUs into output rows and returns the pixels.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        let rows = self.plan.height.div_ceil(self.plan.rows);
        if let Some(last) = rows.checked_sub(1) {
            self.emit(last);
        }
        self.pixels
    }

    /// Writes the output rows of MCU row `mcu_row`.
    fn emit(&mut self, mcu_row: u32) {
        let plan = self.plan;
        let channels = plan.channels() as usize;
        let width = plan.width as usize;
        let first = mcu_row.saturating_mul(plan.rows);
        let end = first.saturating_add(plan.rows).min(plan.height);
        for y in first..end {
            // Upsample each component after the first into its row.
            for (index, out) in self.upsampled.iter_mut().enumerate() {
                let index = index + 1;
                let Some(component) = plan.components.get(index) else {
                    continue;
                };
                let row = |r: i64| row(plan, &self.buffers, index, r);
                let y = i64::from(y);
                let narrow = component.width <= 2;
                match (component.ratio.h, component.ratio.v) {
                    (1, 1) => {
                        for (o, &s) in out.iter_mut().zip(row(y)) {
                            *o = s;
                        }
                    }
                    (2, 1) if narrow => h2_box(row(y), out),
                    (2, 1) => h2v1_fancy(row(y), out),
                    (2, 2) if narrow => h2_box(row(y / 2), out),
                    (h, 2) => {
                        let near = y / 2;
                        let below = y % 2 == 1;
                        let far = if below { near + 1 } else { near - 1 };
                        if h == 2 {
                            h2v2_fancy(row(near), row(far), out);
                        } else {
                            h1v2_fancy(row(near), row(far), below, out);
                        }
                    }
                    // The walk accepts no other ratio.
                    _ => {}
                }
            }
            let luma = row(plan, &self.buffers, 0, i64::from(y));
            let start = y as usize * width * channels;
            let Some(out) = self.pixels.get_mut(start..start + width * channels) else {
                continue;
            };
            match (plan.coding, &self.upsampled[..]) {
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
                        *pixel = self.colours.rgb(y, cb, cr);
                    }
                }
                // The plan has one component for grey and three otherwise.
                _ => {}
            }
        }
    }
}

/// Row `r` of component `index`, clamped into its real rows as the pointer
/// lists of `jdmainct.c` clamp it, and cut to its real samples. The caller
/// asks only for rows of the MCU row it emits and of the rows of MCUs on
/// either side, which the buffer holds.
fn row<'b>(plan: &Plan, buffers: &'b [Vec<u8>], index: usize, r: i64) -> &'b [u8] {
    let (Some(component), Some(buffer)) = (plan.components.get(index), buffers.get(index)) else {
        return &[];
    };
    let r = r.clamp(0, i64::from(component.height) - 1) as u64;
    let ring = r % (3 * u64::from(component.rows));
    let start = (ring * u64::from(component.stride)) as usize;
    buffer
        .get(start..start + component.width as usize)
        .unwrap_or(&[])
}

impl Blocks for Decoder<'_> {
    fn block(
        &mut self,
        component: usize,
        x: u32,
        y: u32,
        coefficients: &Coefficients,
    ) -> Result<(), Refusal> {
        let Some(plan) = self.plan.components.get(component) else {
            return Ok(());
        };
        let (across, down) = plan.blocks();
        if x >= across || y >= down {
            return Ok(());
        }
        let mut samples = [0u8; 64];
        transform(coefficients, &plan.quantisation, &mut samples)?;
        let Some(buffer) = self.buffers.get_mut(component) else {
            return Ok(());
        };
        let stride = u64::from(plan.stride);
        let ring = 3 * u64::from(plan.rows);
        for (k, line) in samples.as_chunks::<8>().0.iter().enumerate() {
            let row = (u64::from(y) * 8 + k as u64) % ring;
            let start = (row * stride + u64::from(x) * 8) as usize;
            if let Some(out) = buffer.get_mut(start..start + 8) {
                out.copy_from_slice(line);
            }
        }
        Ok(())
    }

    fn row_done(&mut self, row: u32) -> Result<(), Refusal> {
        if let Some(previous) = row.checked_sub(1) {
            self.emit(previous);
        }
        Ok(())
    }
}

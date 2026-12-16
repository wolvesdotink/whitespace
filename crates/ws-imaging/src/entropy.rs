//! The reader of the entropy-coded data of a sequential JPEG scan: every
//! Huffman code and every extra bit, into the coefficients of each block.
//!
//! It is the one reader of a scan. The walk runs it to check the scan and
//! the bounds of each block without keeping any, and the decoder runs it
//! again to transform the blocks. After the last block of each restart
//! interval, and of the scan, only the padding bits of the current byte may
//! follow before the marker, so bytes between the last block and the
//! marker are refused, and so is a scan cut short. It holds a few tables
//! and no buffer that grows with the image.

use std::num::NonZeroU8;

use crate::Refusal;
use crate::baseline::UNREACHED;

/// A Huffman table as a JPEG DHT segment defines it. On the heap it holds
/// [`TABLE_BYTES`] at most: `fast`, and the symbols.
pub(crate) struct Table {
    /// For each code of up to [`FAST_BITS`] bits, indexed by the next 9
    /// bits of the data: the code's length and symbol. Length 0 for a
    /// longer or missing code.
    fast: Box<[(u8, u8); 1 << FAST_BITS]>,
    /// The codes of each length that `fast` does not hold, from
    /// [`FIRST_SLOW`] to 16 bits, in that order.
    slow: [Slow; SLOW_LENGTHS],
    symbols: Vec<u8>,
}

/// The codes of one length longer than [`FAST_BITS`].
#[derive(Clone, Copy)]
struct Slow {
    /// The length in bits, from [`FIRST_SLOW`] to 16.
    length: u32,
    /// 16 less the length: the shift that turns a peek of 16 bits into a
    /// code of this length.
    shift: u32,
    /// The largest code, or -1 for none.
    max: i32,
    /// The index of the first code's symbol less the first code.
    offset: i32,
}

/// The longest code that `fast` holds.
const FAST_BITS: u32 = FIRST_SLOW as u32 - 1;

/// The shortest code length that `fast` does not hold.
const FIRST_SLOW: u8 = 10;

/// The number of code lengths from [`FIRST_SLOW`] to 16.
const SLOW_LENGTHS: usize = 17 - FIRST_SLOW as usize;

/// The most symbols a table can hold. libjpeg-turbo refuses a DHT segment
/// whose table has more (`get_dht` in `jdmarker.c`), so the walk does too.
pub(crate) const MAX_SYMBOLS: u64 = 256;

/// The heap bytes of one [`Table`] at most: `fast`, 2^[`FAST_BITS`] pairs
/// of bytes, and the symbols.
pub(crate) const TABLE_BYTES: u64 = (1 << FAST_BITS) * 2 + MAX_SYMBOLS;

impl Table {
    /// Builds a table from the 16 code counts and the symbols of a DHT
    /// segment. Refuses counts that need more codes than a length has.
    pub(crate) fn new(counts: &[u8; 16], symbols: &[u8]) -> Result<Self, Refusal> {
        let bad = Refusal::Malformed("a JPEG Huffman table with too many codes");
        let mut slow = [Slow {
            length: 0,
            shift: 0,
            max: -1,
            offset: 0,
        }; SLOW_LENGTHS];
        let mut fast = Box::new([(0u8, 0u8); 1 << FAST_BITS]);
        // The first code of the length, below 2^16 since the all-ones code
        // of each length stays unused, and the index of its symbol.
        let mut code = 0u32;
        let mut index = 0usize;
        for (&count, length) in counts.iter().zip(1u8..) {
            // The all-ones code of a length is reserved. Check before the
            // codes are written: a count past the length's codes would
            // index outside `fast`.
            let end = code.checked_add(u32::from(count)).ok_or(bad.clone())?;
            let next = index.checked_add(usize::from(count)).ok_or(bad.clone())?;
            let codes = symbols.get(index..next);
            let (true, Some(codes)) = (end < 1 << length, codes) else {
                return Err(bad);
            };
            // Lengths of up to FAST_BITS bits have no entry in `slow`.
            let entry = length
                .checked_sub(FIRST_SLOW)
                .and_then(|i| slow.get_mut(usize::from(i)));
            if let Some(entry) = entry {
                entry.length = u32::from(length);
                entry.shift = 16u32.saturating_sub(u32::from(length));
                let first = i32::try_from(index).map_err(|_| bad.clone())?;
                let min = i32::try_from(code).map_err(|_| bad.clone())?;
                entry.offset = first.checked_sub(min).ok_or(bad.clone())?;
                if count > 0 {
                    let last = end.checked_sub(1).ok_or(bad.clone())?;
                    entry.max = i32::try_from(last).map_err(|_| bad.clone())?;
                }
            }
            if let Some(shift) = FAST_BITS.checked_sub(u32::from(length)) {
                for (c, &symbol) in (code..end).zip(codes) {
                    // Below 2^9 after the shift, so within `fast`.
                    let start = usize::try_from(c << shift).map_err(|_| bad.clone())?;
                    let stop = start.checked_add(1 << shift).ok_or(bad.clone())?;
                    fast.get_mut(start..stop)
                        .ok_or(bad.clone())?
                        .fill((length, symbol));
                }
            }
            code = end << 1;
            index = next;
        }
        #[cfg(test)]
        live::built();
        Ok(Table {
            fast,
            slow,
            symbols: symbols.to_vec(),
        })
    }

    /// The symbols, in the order of their codes.
    pub(crate) fn symbols(&self) -> &[u8] {
        &self.symbols
    }

    /// The bytes the table holds on the heap.
    #[cfg(test)]
    pub(crate) fn heap_bytes(&self) -> usize {
        size_of_val(&*self.fast) + self.symbols.capacity()
    }
}

#[cfg(test)]
impl Drop for Table {
    fn drop(&mut self) {
        live::dropped();
    }
}

/// A count of the tables alive on this thread and the most alive at once,
/// for the test that the walk holds no more than `baseline::FIXED_BYTES`
/// covers. Per thread, so that tests running in parallel do not mix.
#[cfg(test)]
pub(crate) mod live {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    pub(super) fn built() {
        COUNT.with(|c| {
            let (now, most) = c.get();
            c.set((now + 1, most.max(now + 1)));
        });
    }

    pub(super) fn dropped() {
        COUNT.with(|c| {
            let (now, most) = c.get();
            c.set((now.saturating_sub(1), most));
        });
    }

    /// Starts counting the most alive at once from the number alive now.
    pub(crate) fn reset() {
        COUNT.with(|c| c.set((c.get().0, c.get().0)));
    }

    /// The tables alive now and the most alive at once since [`reset`].
    pub(crate) fn get() -> (usize, usize) {
        COUNT.with(Cell::get)
    }
}

/// Reads entropy-coded data bit by bit, removing stuffed zero bytes, and
/// stops at the first marker.
struct Bits<'a> {
    bytes: &'a [u8],
    /// The next byte to read, at most the length of `bytes`.
    at: usize,
    acc: u64,
    /// Bits of real data in `acc`, at most 56.
    n: u32,
    /// Whether `at` is at a marker.
    marker: bool,
}

const SHORT: Refusal = Refusal::Truncated;

impl<'a> Bits<'a> {
    /// A reader of the data that starts at `at`.
    fn new(bytes: &'a [u8], at: usize) -> Self {
        Bits {
            bytes,
            at,
            acc: 0,
            n: 0,
            marker: false,
        }
    }

    fn fill(&mut self) {
        // Each step adds 8 bits to at most 48 and 1 or 2 to a position
        // inside `bytes`, so nothing saturates.
        while self.n <= 48 && !self.marker {
            match self.bytes.get(self.at..) {
                Some([0xFF, 0x00, ..]) => {
                    self.acc = (self.acc << 8) | 0xFF;
                    self.n = self.n.saturating_add(8);
                    self.at = self.at.saturating_add(2);
                }
                Some([0xFF, ..]) => self.marker = true,
                Some([b, ..]) => {
                    self.acc = (self.acc << 8) | u64::from(*b);
                    self.n = self.n.saturating_add(8);
                    self.at = self.at.saturating_add(1);
                }
                // The walk found the marker that ends the scan, so this
                // does not happen; treat the end like a marker.
                Some([]) | None => self.marker = true,
            }
        }
    }

    /// The next `k` bits, at most 16, padded with ones past the data.
    fn peek(&mut self, k: u32) -> u16 {
        self.fill();
        let bits = match self.n.checked_sub(k) {
            Some(above) => self.acc >> above,
            None => {
                let missing = k.saturating_sub(self.n);
                (self.acc << missing) | !(u64::MAX << missing)
            }
        };
        // At most 16 bits, so the low two bytes hold all of them.
        let [low, high, ..] = (bits & !(u64::MAX << k.min(16))).to_le_bytes();
        u16::from_le_bytes([low, high])
    }

    fn consume(&mut self, k: u32) -> Result<(), Refusal> {
        self.n = self.n.checked_sub(k).ok_or(SHORT)?;
        self.acc &= !(u64::MAX << self.n);
        Ok(())
    }

    fn symbol(&mut self, table: &Table) -> Result<u8, Refusal> {
        // A peek of FAST_BITS bits is below the length of `fast`, which
        // the compiler sees from the mask in `peek`, so it drops the check.
        let &(length, symbol) = table
            .fast
            .get(usize::from(self.peek(FAST_BITS)))
            .ok_or(UNREACHED)?;
        if length > 0 {
            self.consume(u32::from(length))?;
            return Ok(symbol);
        }
        let bits = i32::from(self.peek(16));
        for slow in &table.slow {
            let code = bits >> slow.shift;
            if code <= slow.max {
                self.consume(slow.length)?;
                // A code of this length that no shorter code prefixes is
                // at least the first one, so the index is that of one of
                // the length's symbols.
                let index = code
                    .checked_add(slow.offset)
                    .and_then(|i| usize::try_from(i).ok());
                return index
                    .and_then(|i| table.symbols.get(i))
                    .copied()
                    .ok_or(UNREACHED);
            }
        }
        if self.marker && self.n < 16 {
            return Err(SHORT);
        }
        Err(Refusal::Malformed(
            "a JPEG Huffman code that no table holds",
        ))
    }

    /// Skips to the end of the current byte, then checks that a marker
    /// follows at once, and returns its position.
    fn end(&mut self) -> Result<usize, Refusal> {
        let pad = self.n % 8;
        self.consume(pad)?;
        self.fill();
        if self.n > 0 || !self.marker {
            return Err(Refusal::Malformed(
                "data after the last block of a JPEG scan or restart interval",
            ));
        }
        Ok(self.at)
    }
}

/// The position of the marker code after the 0xFF at `at`, past any
/// further 0xFF fill bytes, which the JPEG standard allows before every
/// marker (B.1.1.2) and libjpeg skips, also before a restart marker
/// inside a scan (`jdhuff.c`, `jpeg_fill_bit_buffer`).
fn marker_code(bytes: &[u8], at: usize) -> usize {
    let code = at.saturating_add(1);
    let fill = bytes
        .get(code..)
        .map_or(0, |rest| rest.iter().take_while(|&&b| b == 0xFF).count());
    // Both are positions inside `bytes`.
    code.saturating_add(fill)
}

/// A component of a scan: its sampling factors, and its DC and AC tables.
pub(crate) struct ScanComponent<'t> {
    pub(crate) h: NonZeroU8,
    pub(crate) v: NonZeroU8,
    pub(crate) dc: &'t Table,
    pub(crate) ac: &'t Table,
}

/// The geometry of a scan.
pub(crate) struct Scan<'t> {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) h_max: NonZeroU8,
    pub(crate) v_max: NonZeroU8,
    pub(crate) components: Vec<ScanComponent<'t>>,
    /// MCUs per restart interval, 0 for none.
    pub(crate) restart_interval: u16,
}

/// The coefficients of one 8 by 8 block in natural (row-major) order, as
/// coded: not yet multiplied by the quantisation table.
pub(crate) type Coefficients = [i16; 64];

/// What receives the blocks of a scan, in the order the scan codes them.
pub(crate) trait Blocks {
    /// One block of the scan's component `component`, at block column `x`
    /// and block row `y` of that component, counting the blocks an
    /// interleaved scan codes past the component's edge to fill its last
    /// MCUs.
    fn block(
        &mut self,
        component: usize,
        x: u32,
        y: u32,
        coefficients: &Coefficients,
    ) -> Result<(), Refusal>;

    /// Called after the last block of each row of MCUs, numbered from 0.
    fn row_done(&mut self, _row: u32) -> Result<(), Refusal> {
        Ok(())
    }
}

/// The natural-order position of the k-th coefficient of the zigzag
/// sequence (T.81 figure A.6; libjpeg's `jpeg_natural_order`).
pub(crate) const NATURAL_ORDER: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The range of a DC coefficient, after its prediction, in an 8-bit
/// sequential JPEG: the 11-bit signed range. The forward DCT of T.81
/// (A.3.3) gives a DC coefficient of one eighth of the sum of the 64
/// level-shifted samples, each in -128 to 127, so -1024 to 1016; a
/// quantisation step of 1 or more keeps it there, and T.81 sizes the DC
/// differences for 8-bit samples (table F.1, categories up to 11) for
/// coefficients of 11 bits. libjpeg-turbo keeps the prediction in an `int`
/// and stores the coefficient as a 16-bit `JCOEF` (`jdhuff.c`,
/// `decode_mcu`), so a prediction that drifts further would wrap there and
/// not in a decoder that keeps it wider.
pub(crate) const DC_RANGE: std::ops::RangeInclusive<i32> = -1024..=1023;

/// `samples` times `factor` over `max`, rounded up: the samples of a
/// component across or down, from the image's.
fn scaled(samples: u32, factor: NonZeroU8, max: NonZeroU8) -> u64 {
    // A u32 times a u8 fits a u64.
    u64::from(samples)
        .saturating_mul(u64::from(factor.get()))
        .div_ceil(u64::from(max.get()))
}

/// Reads the sequential scan whose data starts at `start`, gives each block
/// to `blocks`, and returns the position of the marker that ends the scan.
pub(crate) fn sequential(
    bytes: &[u8],
    start: usize,
    scan: &Scan<'_>,
    blocks: &mut dyn Blocks,
) -> Result<usize, Refusal> {
    let mut bits = Bits::new(bytes, start);
    // MCUs across and down, and the blocks of each component in one MCU.
    let (mcus_x, mcus_y, units): (u64, u64, Vec<(u32, u32)>) = if let [only] = &scan.components[..]
    {
        // A scan of one component codes the blocks that cover it, one per
        // MCU.
        let w = scaled(scan.width, only.h, scan.h_max);
        let h = scaled(scan.height, only.v, scan.v_max);
        (w.div_ceil(8), h.div_ceil(8), vec![(1, 1)])
    } else {
        // ceil(ceil(a / 8) / b) is ceil(a / 8b).
        let x = u64::from(scan.width)
            .div_ceil(8)
            .div_ceil(u64::from(scan.h_max.get()));
        let y = u64::from(scan.height)
            .div_ceil(8)
            .div_ceil(u64::from(scan.v_max.get()));
        let units = scan
            .components
            .iter()
            .map(|c| (u32::from(c.h.get()), u32::from(c.v.get())))
            .collect();
        (x, y, units)
    };
    // The MCU counts come from 16-bit sizes, so block coordinates fit a
    // u32.
    let (Ok(mcus_x), Ok(mcus_y)) = (u32::try_from(mcus_x), u32::try_from(mcus_y)) else {
        return Err(UNREACHED);
    };
    let interval = u64::from(scan.restart_interval);
    let mut restarts = (0xD0..=0xD7u8).cycle();
    let mut predictions = vec![0i32; scan.components.len()];
    let mut coefficients: Coefficients = [0; 64];
    // The MCUs read so far, at most 2^26.
    let mut mcu = 0u64;
    for my in 0..mcus_y {
        for mx in 0..mcus_x {
            if interval > 0 && mcu > 0 && mcu.is_multiple_of(interval) {
                let code = marker_code(bytes, bits.end()?);
                if bytes.get(code) != restarts.next().as_ref() {
                    return Err(Refusal::Malformed("a JPEG restart marker out of place"));
                }
                bits = Bits::new(bytes, code.saturating_add(1));
                // Each restart interval predicts its DC values from 0
                // (T.81 F.2.1.3.1).
                predictions.fill(0);
            }
            mcu = mcu.saturating_add(1);
            for (index, ((component, &(h, v)), prediction)) in scan
                .components
                .iter()
                .zip(&units)
                .zip(&mut predictions)
                .enumerate()
            {
                let (Some(x0), Some(y0)) = (mx.checked_mul(h), my.checked_mul(v)) else {
                    return Err(UNREACHED);
                };
                for y in (y0..).take(v as usize) {
                    for x in (x0..).take(h as usize) {
                        block(&mut bits, component, prediction, &mut coefficients)?;
                        blocks.block(index, x, y, &coefficients)?;
                    }
                }
            }
        }
        blocks.row_done(my)?;
    }
    let at = bits.end()?;
    if matches!(bytes.get(marker_code(bytes, at)), Some(0xD0..=0xD7)) {
        return Err(Refusal::Malformed("a JPEG restart marker out of place"));
    }
    Ok(at)
}

/// A block whose codes no baseline encoder writes.
const BAD_BLOCK: Refusal = Refusal::Malformed("a JPEG block does not decode");

/// Reads the codes and extra bits of one 8 by 8 block into `coefficients`,
/// in natural order, and updates the DC prediction (T.81 F.2.2).
fn block(
    bits: &mut Bits<'_>,
    component: &ScanComponent<'_>,
    prediction: &mut i32,
    coefficients: &mut Coefficients,
) -> Result<(), Refusal> {
    *coefficients = [0; 64];
    // The DC difference: its size in bits, then the bits.
    let size = u32::from(bits.symbol(component.dc)?);
    if size > 11 {
        return Err(BAD_BLOCK);
    }
    // The prediction is in DC_RANGE and the difference below 2^11.
    let dc = prediction
        .checked_add(extend(take(bits, size)?, size).ok_or(BAD_BLOCK)?)
        .filter(|dc| DC_RANGE.contains(dc))
        .and_then(|dc| i16::try_from(dc).ok())
        .ok_or(Refusal::Malformed(
            "a JPEG DC coefficient outside the range of 8-bit samples",
        ))?;
    *prediction = i32::from(dc);
    coefficients[0] = dc;
    // The zigzag position, below 64 wherever a coefficient is written.
    let mut k = 1usize;
    while k < 64 {
        let rs = bits.symbol(component.ac)?;
        let (run, size) = (usize::from(rs >> 4), u32::from(rs & 0x0F));
        if size == 0 {
            if run == 15 {
                // Sixteen zeros.
                k = k.saturating_add(16);
                continue;
            }
            // End of block.
            break;
        }
        k = k.saturating_add(run);
        if k > 63 || size > 10 {
            return Err(BAD_BLOCK);
        }
        // At most 10 bits: within -1023 to 1023.
        let value = extend(take(bits, size)?, size)
            .and_then(|v| i16::try_from(v).ok())
            .ok_or(BAD_BLOCK)?;
        let slot = NATURAL_ORDER
            .get(k)
            .and_then(|&n| coefficients.get_mut(usize::from(n)))
            .ok_or(BAD_BLOCK)?;
        *slot = value;
        k = k.saturating_add(1);
    }
    Ok(())
}

/// The next `n` bits, at most 16, as a number.
fn take(bits: &mut Bits<'_>, n: u32) -> Result<u16, Refusal> {
    if n == 0 {
        return Ok(0);
    }
    let value = bits.peek(n);
    bits.consume(n)?;
    Ok(value)
}

/// The signed value of `size` extra bits `raw`, `size` at most 16 (T.81
/// F.2.2.1, `EXTEND`): a leading 0 bit means `raw - (2^size - 1)`. Both
/// terms are below 2^16, so the difference does not leave an i32.
fn extend(raw: u16, size: u32) -> Option<i32> {
    if size == 0 {
        return Some(0);
    }
    let raw = i32::from(raw);
    let all_ones = !(-1i32 << size.min(16));
    if raw <= all_ones >> 1 {
        raw.checked_sub(all_ones)
    } else {
        Some(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_refuse_too_many_codes() {
        let mut counts = [0u8; 16];
        counts[0] = 2;
        assert!(Table::new(&counts, &[0, 1]).is_err());
        counts[0] = 1;
        counts[1] = 1;
        assert!(Table::new(&counts, &[0, 1]).is_ok());
        counts[1] = 2;
        assert!(Table::new(&counts, &[0, 1, 2]).is_err());
    }

    /// A count far past the codes a length has is refused before any code
    /// is written. Before the check moved, this indexed outside the table.
    #[test]
    fn tables_refuse_counts_far_past_a_length() {
        for length in 1..=16usize {
            let mut counts = [0u8; 16];
            counts[length - 1] = 255;
            // 255 codes fit a length of 8 bits or more.
            assert_eq!(Table::new(&counts, &[0u8; 255]).is_err(), length < 8);
        }
        let mut counts = [0u8; 16];
        counts[0] = 3;
        assert!(Table::new(&counts, &[0, 1, 2]).is_err());
        counts = [255u8; 16];
        assert!(Table::new(&counts, &[0u8; 4080]).is_err());
    }

    /// Fewer symbols than the counts name is refused, not a panic.
    #[test]
    fn tables_refuse_missing_symbols() {
        let mut counts = [0u8; 16];
        counts[3] = 4;
        assert!(Table::new(&counts, &[0, 1]).is_err());
    }

    #[test]
    fn long_codes_decode() {
        // One code of each length from 1 to 15: 0, 10, 110, and so on.
        let mut counts = [1u8; 16];
        counts[15] = 0;
        let symbols: Vec<u8> = (0..15).collect();
        let table = Table::new(&counts, &symbols).unwrap();
        // The 12-bit code 111111111110, then the 1-bit code 0, then padding.
        let data = [0xFF, 0x00, 0xE0, 0x7F, 0xFF, 0xD9];
        let mut bits = Bits::new(&data, 0);
        assert_eq!(bits.symbol(&table), Ok(11));
        assert_eq!(bits.symbol(&table), Ok(0));
        assert_eq!(bits.symbol(&table), Ok(0));
        // The rest of the byte is padding, then a whole byte of data.
        assert!(bits.end().is_err());
    }

    fn bits(data: &[u8]) -> Bits<'_> {
        Bits::new(data, 0)
    }

    /// A table of one 1-bit code, `0`, for the symbol.
    fn one_code(symbol: u8) -> Table {
        let mut counts = [0u8; 16];
        counts[0] = 1;
        Table::new(&counts, &[symbol]).unwrap()
    }

    /// Bits that match no code are refused as malformed while data
    /// remains, not as truncated.
    #[test]
    fn a_code_no_table_holds_is_malformed() {
        let data = [0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0xD9];
        assert_eq!(
            bits(&data).symbol(&one_code(0)),
            Err(Refusal::Malformed(
                "a JPEG Huffman code that no table holds"
            ))
        );
    }

    /// A DC coefficient from -1024 to 1023 passes, and one past either
    /// end is refused for its range.
    #[test]
    fn the_dc_range_is_refused_just_outside() {
        let outside = Err(Refusal::Malformed(
            "a JPEG DC coefficient outside the range of 8-bit samples",
        ));
        // The DC size code `0` for 11 bits, then 11 one bits, 2047, then
        // the end-of-block code `0`.
        let ones = [0x7F, 0xF0, 0x00, 0x00, 0xFF, 0xD9];
        // The DC size code `0`, then 11 zero bits, -2047, then the end of
        // the block.
        let zeros = [0x00, 0x00, 0x00, 0x00, 0xFF, 0xD9];
        let (dc, ac) = (one_code(11), one_code(0));
        let component = ScanComponent {
            h: NonZeroU8::MIN,
            v: NonZeroU8::MIN,
            dc: &dc,
            ac: &ac,
        };
        for (data, prediction, result) in [
            (&ones, -1024, Ok(1023)),
            (&ones, -1023, outside.clone()),
            (&zeros, 1023, Ok(-1024)),
            (&zeros, 1022, outside.clone()),
        ] {
            let mut predicted = prediction;
            let mut coefficients = [0; 64];
            let got = block(
                &mut bits(data),
                &component,
                &mut predicted,
                &mut coefficients,
            );
            assert_eq!(got.map(|()| coefficients[0]), result, "{prediction}");
        }
    }

    /// Symbols that no baseline encoder writes: a DC difference of more
    /// than 11 bits, an AC value of more than 10 bits, and a run past the
    /// last coefficient. Each code is one bit, so zeros read as the symbol.
    #[test]
    fn blocks_refuse_symbols_past_the_baseline_ranges() {
        let data = [[0u8; 256].as_slice(), &[0xFF, 0xD9]].concat();
        let bad = Err(Refusal::Malformed("a JPEG block does not decode"));
        let check = |dc: u8, ac: u8| {
            let (dc, ac) = (one_code(dc), one_code(ac));
            let component = ScanComponent {
                h: NonZeroU8::MIN,
                v: NonZeroU8::MIN,
                dc: &dc,
                ac: &ac,
            };
            // Zero bits give the most negative difference of each size:
            // -2047 for 11 bits, which a prediction of 1023 keeps at -1024,
            // the least DC value.
            block(&mut bits(&data), &component, &mut 1023, &mut [0; 64])
        };
        assert_eq!(check(0, 0), Ok(()));
        assert_eq!(check(11, 0), Ok(()));
        assert_eq!(check(12, 0), bad);
        // Run 0, size 10 and 11.
        assert_eq!(check(0, 0x0A), Ok(()));
        assert_eq!(check(0, 0x0B), bad);
        // Run 15, size 1: coefficients 16, 32, 48, then 64, past the last.
        assert_eq!(check(0, 0xF1), bad);
        // Run 14, size 1: coefficients 15, 30, 45 and 60, then 75.
        assert_eq!(check(0, 0xE1), bad);
    }
}

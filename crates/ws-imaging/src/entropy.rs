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

use crate::Refusal;

/// A Huffman table as a JPEG DHT segment defines it. On the heap it holds
/// [`TABLE_BYTES`] at most: `fast`, and the symbols.
pub(crate) struct Table {
    /// For each code of up to [`FAST_BITS`] bits, indexed by the next bits
    /// of the data: the code's length and symbol. Length 0 for a longer or
    /// missing code.
    fast: Vec<(u8, u8)>,
    /// For each length from 1 to 16: the largest code of that length, or -1
    /// for none, the first code and the index of its symbol.
    max_code: [i32; 17],
    min_code: [i32; 17],
    first_index: [usize; 17],
    symbols: Vec<u8>,
}

const FAST_BITS: u32 = 9;

/// The most symbols a table can hold: [`Table::new`] refuses counts that
/// need more codes of a length than it has, and with at most 255 codes per
/// length that leaves 2,041 (a test finds it by search).
pub(crate) const MAX_SYMBOLS: u64 = 2041;

/// The heap bytes of one [`Table`] at most: `fast`, 2^[`FAST_BITS`] pairs
/// of bytes, and the symbols.
pub(crate) const TABLE_BYTES: u64 = (1 << FAST_BITS) * 2 + MAX_SYMBOLS;

impl Table {
    /// Builds a table from the 16 code counts and the symbols of a DHT
    /// segment. Refuses counts that need more codes than a length has.
    pub(crate) fn new(counts: &[u8; 16], symbols: &[u8]) -> Result<Self, Refusal> {
        let bad = Refusal::Malformed("a JPEG Huffman table with too many codes");
        let mut max_code = [-1i32; 17];
        let mut min_code = [0i32; 17];
        let mut first_index = [0usize; 17];
        let mut fast = vec![(0u8, 0u8); 1 << FAST_BITS];
        let mut code = 0i32;
        let mut index = 0usize;
        for length in 1..=16usize {
            let n = i32::from(counts[length - 1]);
            // The all-ones code of a length is reserved. Check before the
            // codes are written: a count past the length's codes would
            // index outside `fast`.
            if code + n >= 1 << length || index + n as usize > symbols.len() {
                return Err(bad);
            }
            first_index[length] = index;
            min_code[length] = code;
            for k in 0..n {
                let c = code + k;
                if length <= FAST_BITS as usize {
                    let shift = FAST_BITS as usize - length;
                    let start = (c as usize) << shift;
                    for entry in &mut fast[start..start + (1 << shift)] {
                        *entry = (length as u8, symbols[index + k as usize]);
                    }
                }
            }
            code += n;
            index += n as usize;
            if n > 0 {
                max_code[length] = code - 1;
            }
            code <<= 1;
        }
        Ok(Table {
            fast,
            max_code,
            min_code,
            first_index,
            symbols: symbols.to_vec(),
        })
    }
}

/// Reads entropy-coded data bit by bit, removing stuffed zero bytes, and
/// stops at the first marker.
struct Bits<'a> {
    bytes: &'a [u8],
    /// The next byte to read.
    at: usize,
    acc: u64,
    /// Bits of real data in `acc`.
    n: u32,
    /// Whether `at` is at a marker.
    marker: bool,
}

const SHORT: Refusal = Refusal::Truncated;

impl Bits<'_> {
    fn fill(&mut self) {
        while self.n <= 48 && !self.marker {
            match self.bytes.get(self.at) {
                Some(0xFF) => {
                    if self.bytes.get(self.at + 1) == Some(&0x00) {
                        self.acc = (self.acc << 8) | 0xFF;
                        self.n += 8;
                        self.at += 2;
                    } else {
                        self.marker = true;
                    }
                }
                Some(&b) => {
                    self.acc = (self.acc << 8) | u64::from(b);
                    self.n += 8;
                    self.at += 1;
                }
                // The walk found the marker that ends the scan, so this
                // does not happen; treat the end like a marker.
                None => self.marker = true,
            }
        }
    }

    /// The next `k` bits, at most 16, padded with ones past the data.
    fn peek(&mut self, k: u32) -> u32 {
        self.fill();
        let mask = (1u64 << k) - 1;
        let bits = if self.n >= k {
            self.acc >> (self.n - k)
        } else {
            (self.acc << (k - self.n)) | ((1 << (k - self.n)) - 1)
        };
        (bits & mask) as u32
    }

    fn consume(&mut self, k: u32) -> Result<(), Refusal> {
        if k > self.n {
            return Err(SHORT);
        }
        self.n -= k;
        self.acc &= (1u64 << self.n) - 1;
        Ok(())
    }

    fn symbol(&mut self, table: &Table) -> Result<u8, Refusal> {
        let (length, symbol) = table.fast[self.peek(FAST_BITS) as usize];
        if length > 0 {
            self.consume(u32::from(length))?;
            return Ok(symbol);
        }
        let bits = self.peek(16) as i32;
        for length in FAST_BITS as usize + 1..=16 {
            let code = bits >> (16 - length);
            if code <= table.max_code[length] {
                self.consume(length as u32)?;
                let index = table.first_index[length] + (code - table.min_code[length]) as usize;
                return Ok(table.symbols[index]);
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
    let mut code = at.saturating_add(1);
    while bytes.get(code) == Some(&0xFF) {
        code += 1;
    }
    code
}

/// A component of a scan: its sampling factors, and its DC and AC tables.
pub(crate) struct ScanComponent<'t> {
    pub(crate) h: u8,
    pub(crate) v: u8,
    pub(crate) dc: &'t Table,
    pub(crate) ac: &'t Table,
}

/// The geometry of a scan.
pub(crate) struct Scan<'t> {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) h_max: u8,
    pub(crate) v_max: u8,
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
const NATURAL_ORDER: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The natural-order position of the k-th coefficient in zigzag order.
pub(crate) fn natural(k: usize) -> usize {
    NATURAL_ORDER.get(k).map_or(63, |&n| usize::from(n))
}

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

/// Reads the sequential scan whose data starts at `start`, gives each block
/// to `blocks`, and returns the position of the marker that ends the scan.
pub(crate) fn sequential(
    bytes: &[u8],
    start: usize,
    scan: &Scan<'_>,
    blocks: &mut dyn Blocks,
) -> Result<usize, Refusal> {
    let mut bits = Bits {
        bytes,
        at: start,
        acc: 0,
        n: 0,
        marker: false,
    };
    // MCUs across and down, and the blocks of each component in one MCU.
    let (mcus_x, mcus_y, units): (u64, u64, Vec<(u32, u32)>) = if let [only] = &scan.components[..]
    {
        // A scan of one component codes the blocks that cover it, one per
        // MCU.
        let w = (u64::from(scan.width) * u64::from(only.h)).div_ceil(u64::from(scan.h_max));
        let h = (u64::from(scan.height) * u64::from(only.v)).div_ceil(u64::from(scan.v_max));
        (w.div_ceil(8), h.div_ceil(8), vec![(1, 1)])
    } else {
        let x = u64::from(scan.width).div_ceil(8 * u64::from(scan.h_max));
        let y = u64::from(scan.height).div_ceil(8 * u64::from(scan.v_max));
        let units = scan
            .components
            .iter()
            .map(|c| (u32::from(c.h), u32::from(c.v)))
            .collect();
        (x, y, units)
    };
    let interval = u64::from(scan.restart_interval);
    let mut next_restart = 0u8;
    let mut predictions = vec![0i32; scan.components.len()];
    let mut coefficients: Coefficients = [0; 64];
    let mut mcu = 0u64;
    for my in 0..mcus_y {
        for mx in 0..mcus_x {
            if interval > 0 && mcu > 0 && mcu.is_multiple_of(interval) {
                let code = marker_code(bytes, bits.end()?);
                if bytes.get(code) != Some(&(0xD0 + next_restart)) {
                    return Err(Refusal::Malformed("a JPEG restart marker out of place"));
                }
                next_restart = (next_restart + 1) % 8;
                bits = Bits {
                    bytes,
                    at: code + 1,
                    acc: 0,
                    n: 0,
                    marker: false,
                };
                // Each restart interval predicts its DC values from 0
                // (T.81 F.2.1.3.1).
                predictions.fill(0);
            }
            mcu += 1;
            for (index, ((component, &(h, v)), prediction)) in scan
                .components
                .iter()
                .zip(&units)
                .zip(&mut predictions)
                .enumerate()
            {
                for by in 0..v {
                    for bx in 0..h {
                        block(&mut bits, component, prediction, &mut coefficients)?;
                        // Block coordinates fit in u32: the MCU counts come
                        // from 16-bit sizes.
                        let x = mx as u32 * h + bx;
                        let y = my as u32 * v + by;
                        blocks.block(index, x, y, &coefficients)?;
                    }
                }
            }
        }
        blocks.row_done(my as u32)?;
    }
    let at = bits.end()?;
    if matches!(bytes.get(marker_code(bytes, at)), Some(0xD0..=0xD7)) {
        return Err(Refusal::Malformed("a JPEG restart marker out of place"));
    }
    Ok(at)
}

/// Reads the codes and extra bits of one 8 by 8 block into `coefficients`,
/// in natural order, and updates the DC prediction (T.81 F.2.2).
fn block(
    bits: &mut Bits<'_>,
    component: &ScanComponent<'_>,
    prediction: &mut i32,
    coefficients: &mut Coefficients,
) -> Result<(), Refusal> {
    let bad = Refusal::Malformed("a JPEG block does not decode");
    *coefficients = [0; 64];
    // The DC difference: its size in bits, then the bits.
    let size = bits.symbol(component.dc)?;
    if size > 11 {
        return Err(bad);
    }
    let dc = *prediction + extend(take(bits, u32::from(size))?, u32::from(size));
    if !DC_RANGE.contains(&dc) {
        return Err(Refusal::Malformed(
            "a JPEG DC coefficient outside the range of 8-bit samples",
        ));
    }
    *prediction = dc;
    // In the range, so it fits.
    coefficients[0] = dc as i16;
    let mut k = 1u32;
    while k < 64 {
        let rs = bits.symbol(component.ac)?;
        let (run, size) = (u32::from(rs >> 4), u32::from(rs & 0x0F));
        if size == 0 {
            if run == 15 {
                // Sixteen zeros.
                k += 16;
                continue;
            }
            // End of block.
            break;
        }
        k += run;
        if k > 63 || size > 10 {
            return Err(bad);
        }
        // At most 10 bits: within -1023 to 1023.
        let value = extend(take(bits, size)?, size);
        if let Some(slot) = coefficients.get_mut(natural(k as usize)) {
            *slot = value as i16;
        }
        k += 1;
    }
    Ok(())
}

/// The next `n` bits, at most 16, as a number.
fn take(bits: &mut Bits<'_>, n: u32) -> Result<u32, Refusal> {
    if n == 0 {
        return Ok(0);
    }
    let value = bits.peek(n);
    bits.consume(n)?;
    Ok(value)
}

/// The signed value of `size` extra bits `raw` (T.81 F.2.2.1, `EXTEND`): a
/// leading 0 bit means a negative value.
fn extend(raw: u32, size: u32) -> i32 {
    if size == 0 {
        return 0;
    }
    // `raw` has `size` bits, at most 16, so these fit.
    let raw = raw as i32;
    if raw < 1 << (size - 1) {
        raw - (1 << size) + 1
    } else {
        raw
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

    /// [`MAX_SYMBOLS`] is the most a table can hold: a search over the code
    /// counts that [`Table::new`] accepts, keeping for each length the
    /// least next code for each total, finds it, and a table of that many
    /// symbols is built. [`TABLE_BYTES`] covers its heap.
    #[test]
    fn a_table_holds_at_most_max_symbols() {
        // Next code before a length -> most symbols so far, and the counts.
        let mut states: Vec<(i32, u64, Vec<u8>)> = vec![(0, 0, Vec::new())];
        for length in 1..=16 {
            let mut next: Vec<(i32, u64, Vec<u8>)> = Vec::new();
            for (code, total, counts) in &states {
                for n in 0..=255i32 {
                    if code + n >= 1 << length {
                        break;
                    }
                    let mut counts = counts.clone();
                    counts.push(n as u8);
                    next.push(((code + n) << 1, total + n as u64, counts));
                }
            }
            // Keep a state only if no state with a smaller next code holds
            // as many symbols.
            next.sort_by_key(|s| (s.0, std::cmp::Reverse(s.1)));
            let mut best = None;
            states = next
                .into_iter()
                .filter(|s| {
                    let keep = best.is_none_or(|b| s.1 > b);
                    if keep {
                        best = Some(s.1);
                    }
                    keep
                })
                .collect();
        }
        let (_, most, counts) = states.iter().max_by_key(|s| s.1).unwrap();
        assert_eq!(*most, MAX_SYMBOLS);
        let counts: [u8; 16] = counts.as_slice().try_into().unwrap();
        let table = Table::new(&counts, &[0; MAX_SYMBOLS as usize]).unwrap();
        let heap = table.fast.capacity() * size_of::<(u8, u8)>() + table.symbols.capacity();
        assert_eq!(heap as u64, TABLE_BYTES);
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
        let mut bits = Bits {
            bytes: &data,
            at: 0,
            acc: 0,
            n: 0,
            marker: false,
        };
        assert_eq!(bits.symbol(&table), Ok(11));
        assert_eq!(bits.symbol(&table), Ok(0));
        assert_eq!(bits.symbol(&table), Ok(0));
        // The rest of the byte is padding, then a whole byte of data.
        assert!(bits.end().is_err());
    }

    fn bits(data: &[u8]) -> Bits<'_> {
        Bits {
            bytes: data,
            at: 0,
            acc: 0,
            n: 0,
            marker: false,
        }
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
                h: 1,
                v: 1,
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

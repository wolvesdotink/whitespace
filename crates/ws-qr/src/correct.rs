//! Corrects a block of codewords with its Reed-Solomon code: 16 codewords, so
//! up to 8 wrong ones. The field is GF(256) with the polynomial 0x11d, and the
//! roots of the code are the powers 0 to 15 of 2.

const CHECKS: usize = 16;

fn times(a: u8, b: u8) -> u8 {
    (0..8u32).rev().fold(0u8, |product, bit| {
        let doubled = product << 1 ^ if product & 0x80 == 0 { 0 } else { 0x1d };
        doubled ^ if b >> bit & 1 == 1 { a } else { 0 }
    })
}

fn power(a: u8, exponent: usize) -> u8 {
    (0..exponent).fold(1, |power, _| times(power, a))
}

/// 1 / `a`, and 0 for 0.
fn inverse(a: u8) -> u8 {
    power(a, 254)
}

/// The value at `x` of the polynomial whose coefficients are `from_highest`.
fn value(from_highest: impl Iterator<Item = u8>, x: u8) -> u8 {
    from_highest.fold(0, |value, next| times(value, x) ^ next)
}

fn syndromes(block: &[u8]) -> Vec<u8> {
    (0..CHECKS)
        .map(|root| value(block.iter().copied(), power(2, root)))
        .collect()
}

/// The block without its errors, or `None` if it has too many.
pub(crate) fn correct(mut block: Vec<u8>) -> Option<Vec<u8>> {
    let syndromes = syndromes(&block);
    if syndromes.iter().all(|s| *s == 0) {
        return Some(block);
    }
    let locator = locator(&syndromes)?;
    // The product of both polynomials without its terms from CHECKS on, from
    // the lowest.
    let evaluator: Vec<u8> = (1..=CHECKS)
        .map(|len| convolve(&locator, syndromes.iter().take(len)))
        .collect();
    let mut found = 0usize;
    for (place, byte) in block.iter_mut().rev().enumerate() {
        let x = power(2, place);
        let back = inverse(x);
        if value(locator.iter().rev().copied(), back) != 0 {
            continue;
        }
        found = found.checked_add(1)?;
        // The derivative keeps the odd terms, each one power lower.
        let odd = locator.iter().skip(1).step_by(2).rev().copied();
        let slope = value(odd, times(back, back));
        let size = times(value(evaluator.iter().rev().copied(), back), inverse(slope));
        *byte ^= times(x, size);
    }
    let all_found = locator.len().checked_sub(1) == Some(found);
    let right = self::syndromes(&block).iter().all(|s| *s == 0);
    (all_found && right).then_some(block)
}

/// The sum of the products of `a` from its start and `b` from its end.
fn convolve<'a>(a: &[u8], b: impl DoubleEndedIterator<Item = &'a u8>) -> u8 {
    a.iter()
        .zip(b.rev())
        .fold(0, |sum, (a, b)| sum ^ times(*a, *b))
}

/// The polynomial whose roots are the places of the errors, from its lowest
/// coefficient (Berlekamp and Massey). `None` for more than 8.
fn locator(syndromes: &[u8]) -> Option<Vec<u8>> {
    let (mut locator, mut before) = (vec![1u8], vec![1u8]);
    let (mut degree, mut last) = (0usize, 1u8);
    for seen in 1..=CHECKS {
        before = core::iter::once(0).chain(before).collect();
        let wrong = convolve(&locator, syndromes.iter().take(seen));
        if wrong == 0 {
            continue;
        }
        let factor = times(wrong, inverse(last));
        let len = locator.len().max(before.len());
        let padded = |of: &[u8]| {
            let of = of.to_vec();
            of.into_iter().chain(core::iter::repeat(0)).take(len)
        };
        let next: Vec<u8> = padded(&locator)
            .zip(padded(&before))
            .map(|(a, b)| a ^ times(factor, b))
            .collect();
        if degree.checked_mul(2)? < seen {
            degree = seen.checked_sub(degree)?;
            before = locator;
            last = wrong;
        }
        locator = next;
    }
    while locator.last() == Some(&0) {
        locator.pop();
    }
    (degree <= CHECKS / 2 && locator.len().checked_sub(1) == Some(degree)).then_some(locator)
}

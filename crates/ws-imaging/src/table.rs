//! Lookups in tables of 256 entries by a byte.

/// The entry of `table` for `index`. A byte is below 256, so every byte
/// names an entry; the compiler drops the bounds check.
pub(crate) fn by_byte<T: Copy>(table: &[T; 256], index: u8) -> T {
    #[cfg_attr(
        not(test),
        expect(
            clippy::indexing_slicing,
            reason = "a byte is below 256, the length of the table"
        )
    )]
    let entry = table[usize::from(index)];
    entry
}

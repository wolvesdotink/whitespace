//! Type tags for the wire format.
//!
//! Each encoded public key, ciphertext and signature starts with one tag
//! byte. The high nibble names the parameter set and the low nibble the kind
//! of value. The table in the crate docs lists every tag. Tag values are part
//! of the stored format: never change or reuse one.

// Without the feature `ml-kem-768` these two tags are unknown.
#[cfg(feature = "ml-kem-768")]
pub(crate) const ML_KEM_768_ENCAPSULATION_KEY: u8 = 0x11;
#[cfg(feature = "ml-kem-768")]
pub(crate) const ML_KEM_768_CIPHERTEXT: u8 = 0x12;
pub(crate) const ML_KEM_1024_ENCAPSULATION_KEY: u8 = 0x21;
pub(crate) const ML_KEM_1024_CIPHERTEXT: u8 = 0x22;
pub(crate) const ML_DSA_65_VERIFYING_KEY: u8 = 0x31;
pub(crate) const ML_DSA_65_SIGNATURE: u8 = 0x32;
pub(crate) const ML_DSA_87_VERIFYING_KEY: u8 = 0x41;
pub(crate) const ML_DSA_87_SIGNATURE: u8 = 0x42;

/// Prepends `tag` to `body`.
pub(crate) fn tagged(tag: u8, body: &[u8]) -> Box<[u8]> {
    let mut out = Vec::with_capacity(body.len().saturating_add(1));
    out.push(tag);
    out.extend_from_slice(body);
    out.into_boxed_slice()
}

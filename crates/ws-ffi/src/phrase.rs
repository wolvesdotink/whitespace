//! The recovery phrase of an account (identity section 6.1): the 32-byte
//! seed of the root key as 24 words, by BIP-39 with its English word list.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// The word list, unaltered: 2048 words of 3 to 8 ASCII letters, in order.
/// See `third_party/bip39/NOTICE.md`.
const ENGLISH: &str = include_str!("../third_party/bip39/english.txt");

const SEED_LEN: usize = ws_crypto::SIGNING_SEED_LEN;
/// The words of a phrase. The count is also its version: a later format
/// has another count (identity section 6.1).
const WORDS: u32 = 24;
const BITS_PER_WORD: u32 = 11;
/// The longest word of the list, in bytes.
const LONGEST_WORD: usize = 8;

/// Why a text is not a recovery phrase. It says where a wrong word stands
/// and never what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PhraseFault {
    /// A word is not in the word list.
    WrongWord {
        /// Where the first such word stands, from 1.
        position: u32,
    },
    /// There are not 24 words. Those before the 25th are all in the list.
    WrongCount,
    /// 24 words of the list whose checksum does not fit, so at least one
    /// is another word than the phrase has, or two are swapped.
    WrongChecksum,
}

/// The seed followed by the first byte of its SHA-256: the 264 bits that
/// the 24 words spell, 11 each, from the highest bit of the first byte.
fn with_checksum(seed: &[u8; SEED_LEN]) -> Zeroizing<[u8; SEED_LEN + 1]> {
    let mut bits = Zeroizing::new([0; SEED_LEN + 1]);
    bits[..SEED_LEN].copy_from_slice(seed);
    bits[SEED_LEN] = Sha256::digest(seed)[0];
    bits
}

/// The byte and the mask of bit `bit` of word `word`, both from 0.
fn place(word: u32, bit: u32) -> (usize, u8) {
    let at = word * BITS_PER_WORD + bit;
    ((at / 8) as usize, 0x80 >> (at % 8))
}

/// The phrase of `seed`: lowercase words with one space between them.
pub(crate) fn write(seed: &[u8; SEED_LEN]) -> Zeroizing<String> {
    let list: Vec<&str> = ENGLISH.lines().collect();
    let bits = with_checksum(seed);
    // Enough for every phrase, so the text never moves and leaves a copy.
    let mut phrase = Zeroizing::new(String::with_capacity(WORDS as usize * (LONGEST_WORD + 1)));
    for word in 0..WORDS {
        let index = (0..BITS_PER_WORD).fold(0, |index, bit| {
            let (byte, mask) = place(word, bit);
            index << 1 | usize::from(bits[byte] & mask != 0)
        });
        if word > 0 {
            phrase.push(' ');
        }
        phrase.push_str(list[index]);
    }
    phrase
}

/// The seed of `phrase`. Words are separated by any white space and ASCII
/// letters count in either case; nothing else is changed or guessed.
pub(crate) fn read(phrase: &str) -> Result<Zeroizing<[u8; SEED_LEN]>, PhraseFault> {
    let mut bits = Zeroizing::new([0; SEED_LEN + 1]);
    let mut count = 0;
    for word in phrase.split_whitespace() {
        if count == WORDS {
            return Err(PhraseFault::WrongCount);
        }
        let index = ENGLISH
            .lines()
            .position(|entry| entry.eq_ignore_ascii_case(word))
            .ok_or(PhraseFault::WrongWord {
                position: count + 1,
            })?;
        for bit in 0..BITS_PER_WORD {
            if index >> (BITS_PER_WORD - 1 - bit) & 1 == 1 {
                let (byte, mask) = place(count, bit);
                bits[byte] |= mask;
            }
        }
        count += 1;
    }
    if count != WORDS {
        return Err(PhraseFault::WrongCount);
    }
    let mut seed = Zeroizing::new([0; SEED_LEN]);
    seed.copy_from_slice(&bits[..SEED_LEN]);
    if with_checksum(&seed) != bits {
        return Err(PhraseFault::WrongChecksum);
    }
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::RootKey;

    #[derive(Deserialize)]
    struct Vectors {
        phrases: Vec<Phrase>,
        readings: Vec<Reading>,
        refused: Vec<Refused>,
    }

    #[derive(Deserialize)]
    struct Phrase {
        name: String,
        seed: String,
        phrase: String,
    }

    #[derive(Deserialize)]
    struct Reading {
        name: String,
        phrase: String,
    }

    #[derive(Deserialize)]
    struct Refused {
        name: String,
        phrase: String,
        fault: String,
        position: Option<u32>,
    }

    fn vectors() -> Vectors {
        serde_json::from_str(include_str!(
            "../../ws-protocol/tests/vectors/identity-phrase-v1.json"
        ))
        .unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        crate::encoding::hex(bytes)
    }

    fn seed_of(phrase: &str) -> Result<String, PhraseFault> {
        let root = RootKey::from_phrase(phrase)?;
        Ok(hex(&root.export_for_device_storage()[6..]))
    }

    #[test]
    fn the_word_list_is_the_one_its_notice_names() {
        assert!(
            include_str!("../third_party/bip39/NOTICE.md").contains(&hex(&Sha256::digest(ENGLISH))),
        );
    }

    #[test]
    fn a_root_key_and_its_phrase_give_each_other() {
        let vectors = vectors();
        for Phrase { name, seed, phrase } in &vectors.phrases {
            assert_eq!(seed_of(phrase).as_ref(), Ok(seed), "{name}");
            let root = RootKey::from_phrase(phrase).unwrap();
            assert_eq!(*root.phrase(), *phrase, "{name}");
        }
        let seed = &vectors.phrases.last().unwrap().seed;
        for Reading { name, phrase } in &vectors.readings {
            assert_eq!(seed_of(phrase).as_ref(), Ok(seed), "{name}");
        }
    }

    #[test]
    fn a_text_that_is_no_phrase_says_what_is_wrong_and_where() {
        for case in vectors().refused {
            let expected = match (case.fault.as_str(), case.position) {
                ("wrong_word", Some(position)) => PhraseFault::WrongWord { position },
                ("wrong_count", None) => PhraseFault::WrongCount,
                ("wrong_checksum", None) => PhraseFault::WrongChecksum,
                other => panic!("{}: {other:?}", case.name),
            };
            assert_eq!(seed_of(&case.phrase), Err(expected), "{}", case.name);
        }
    }
}

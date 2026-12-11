//! The post a creator signs.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, ContentId, Error, MediaType, ObjectRole, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{MAX_LANGUAGE_TAG_LEN, MAX_POST_BLOCKS},
    manifest::VerifiedManifest,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
    post::{Block, ImageBlock},
};

/// The post payload version this crate reads and writes.
pub const POST_VERSION: u8 = 1;

/// The language of a post's text: a well-formed language tag of RFC 5646
/// (BCP 47), in lowercase.
///
/// The rule is the syntax of RFC 5646, section 2.1: a `langtag` with its
/// language, extended language, script, region, variant, extension and
/// private use subtags, a private use tag such as `x-example`, or one of
/// the grandfathered tags the RFC lists. At most
/// [`MAX_LANGUAGE_TAG_LEN`] bytes. Language tags are not case-sensitive,
/// so the lowercase form gives each tag one encoding.
///
/// Not checked: whether the subtags are registered, and the two rules of
/// RFC 5646 section 2.2.9 that make a well-formed tag invalid, a variant
/// or an extension singleton that appears twice. They are validity rules,
/// not well-formedness.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LanguageTag(Box<str>);

/// The irregular grandfathered tags of RFC 5646, section 2.1, in
/// lowercase. They do not follow the `langtag` syntax. The regular
/// grandfathered tags, such as `zh-min-nan`, do, so the syntax accepts
/// them anyway.
const IRREGULAR_TAGS: [&str; 17] = [
    "en-gb-oed",
    "i-ami",
    "i-bnn",
    "i-default",
    "i-enochian",
    "i-hak",
    "i-klingon",
    "i-lux",
    "i-mingo",
    "i-navajo",
    "i-pwn",
    "i-tao",
    "i-tay",
    "i-tsu",
    "sgn-be-fr",
    "sgn-be-nl",
    "sgn-ch-de",
];

impl LanguageTag {
    /// Parses a language tag.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] for more than [`MAX_LANGUAGE_TAG_LEN`] bytes,
    /// and [`Error::Malformed`] for anything else that breaks the rule,
    /// including the empty string and capital letters.
    pub fn parse(tag: &str) -> Result<Self, Error> {
        if tag.len() > MAX_LANGUAGE_TAG_LEN {
            return Err(Error::OverLimit);
        }
        if !(IRREGULAR_TAGS.contains(&tag) || is_well_formed(tag)) {
            return Err(Error::Malformed);
        }
        Ok(Self(tag.into()))
    }

    /// The tag.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether `tag` follows the `langtag` or `privateuse` production of RFC
/// 5646, section 2.1, in lowercase:
///
/// ```text
/// langtag    = language ["-" script] ["-" region] *("-" variant)
///              *("-" extension) ["-" privateuse]
/// language   = 2*3ALPHA ["-" extlang] / 4ALPHA / 5*8ALPHA
/// extlang    = 3ALPHA *2("-" 3ALPHA)
/// script     = 4ALPHA
/// region     = 2ALPHA / 3DIGIT
/// variant    = 5*8alphanum / (DIGIT 3alphanum)
/// extension  = singleton 1*("-" (2*8alphanum))
/// privateuse = "x" 1*("-" (1*8alphanum))
/// ```
///
/// Each production can be told from the next one by its length and the
/// kind of its first character, so one pass from the left decides.
fn is_well_formed(tag: &str) -> bool {
    let alpha = |s: &str| s.bytes().all(|b| b.is_ascii_lowercase());
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let subtags: Vec<&str> = tag.split('-').collect();
    let subtags_ok = subtags.iter().all(|s| {
        (1..=8).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    if !subtags_ok {
        return false;
    }
    // Every subtag after "x" is a private use subtag of 1 to 8
    // characters, which every subtag already is. At least one must follow.
    let private_use = |rest: &[&str]| !rest.is_empty();
    let n = subtags.len();
    if subtags[0] == "x" {
        return private_use(&subtags[1..]);
    }
    let language = subtags[0];
    if !(language.len() >= 2 && alpha(language)) {
        return false;
    }
    let mut i = 1;
    if language.len() <= 3 {
        let mut extlangs = 0;
        while extlangs < 3 && i < n && subtags[i].len() == 3 && alpha(subtags[i]) {
            extlangs += 1;
            i += 1;
        }
    }
    if i < n && subtags[i].len() == 4 && alpha(subtags[i]) {
        i += 1;
    }
    if i < n
        && ((subtags[i].len() == 2 && alpha(subtags[i]))
            || (subtags[i].len() == 3 && digits(subtags[i])))
    {
        i += 1;
    }
    let is_variant =
        |s: &str| (5..=8).contains(&s.len()) || (s.len() == 4 && s.as_bytes()[0].is_ascii_digit());
    while i < n && is_variant(subtags[i]) {
        i += 1;
    }
    while i < n && subtags[i].len() == 1 && subtags[i] != "x" {
        i += 1;
        let first = i;
        while i < n && subtags[i].len() >= 2 {
            i += 1;
        }
        if i == first {
            return false;
        }
    }
    if i < n && subtags[i] == "x" {
        return private_use(&subtags[i + 1..]);
    }
    i == n
}

/// A post: an ordered list of typed blocks, signed by one device key of
/// the creator.
///
/// The signature says: the holder of this device key published exactly
/// these blocks, in this order, for this account, with the media of
/// exactly this manifest, in this language, with or without the
/// paid-partnership label. It says nothing about when the hub received
/// or published the post, how it ranks, or whether it still exists.
///
/// A post carries no counts, no styling and nothing about engagement.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Post {
    account: AccountId,
    created_at: UnixTime,
    language: Option<LanguageTag>,
    paid_partnership: bool,
    manifest: Option<ContentId>,
    blocks: Vec<Block>,
    extensions: Vec<Extension>,
}

/// A post envelope that has not been verified.
pub type SignedPost = Signed<Post>;

/// A post whose signature, account, time and media binding have been
/// verified.
pub type VerifiedPost = Verified<Post>;

impl Post {
    /// Builds a post with no language, no paid-partnership label and no
    /// extensions.
    ///
    /// `manifest` is the manifest id of the post's media manifest, from
    /// [`Verified::<Manifest>::id`](crate::VerifiedManifest), or `None`
    /// for a post without media.
    ///
    /// # Errors
    ///
    /// - [`Error::Malformed`] if `blocks` is empty, has an image block
    ///   while `manifest` is `None`, or has two image blocks with the same
    ///   original.
    /// - [`Error::OverLimit`] for more than [`MAX_POST_BLOCKS`] blocks.
    pub fn new(
        account: AccountId,
        created_at: UnixTime,
        manifest: Option<ContentId>,
        blocks: Vec<Block>,
    ) -> Result<Self, Error> {
        check_count(blocks.len())?;
        for (i, block) in blocks.iter().enumerate() {
            check_block(&blocks[..i], block, manifest.is_some())?;
        }
        Ok(Self {
            account,
            created_at,
            language: None,
            paid_partnership: false,
            manifest,
            blocks,
            extensions: Vec::new(),
        })
    }

    /// Sets the language of the post's text.
    pub fn with_language(mut self, language: Option<LanguageTag>) -> Self {
        self.language = language;
        self
    }

    /// Sets or clears the paid-partnership label.
    pub fn with_paid_partnership(mut self, paid_partnership: bool) -> Self {
        self.paid_partnership = paid_partnership;
        self
    }

    /// Replaces the extensions of the post.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account that publishes the post.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the creator's device signed the post, by its own clock. Feeds
    /// order by the hub's publication time, not by this.
    pub fn created_at(&self) -> UnixTime {
        self.created_at
    }

    /// The language of the post's text, if the creator's app set one.
    pub fn language(&self) -> Option<&LanguageTag> {
        self.language.as_ref()
    }

    /// Whether the post carries the paid-partnership label.
    pub fn paid_partnership(&self) -> bool {
        self.paid_partnership
    }

    /// The manifest id of the post's media manifest, if it has media.
    pub fn manifest(&self) -> Option<ContentId> {
        self.manifest
    }

    /// The blocks, in order.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The image blocks this version can show, in order.
    pub fn images(&self) -> impl Iterator<Item = &ImageBlock> {
        self.blocks.iter().filter_map(|block| match block {
            Block::Image(image) => Some(image),
            _ => None,
        })
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN).
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Signs the post with a creator device key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-DSA-65,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, key: &SigningKey) -> Result<SignedPost, Error> {
        envelope::sign(self, key)
    }

    /// Checks that `manifest` is the post's media manifest and that every
    /// image block shows one of its originals. Section 10 of the
    /// specification.
    fn check_media(&self, manifest: Option<&VerifiedManifest>) -> Result<(), Error> {
        let manifest = match (self.manifest, manifest) {
            (None, None) => return Ok(()),
            (Some(id), Some(manifest)) if id == manifest.id() => manifest.contents(),
            _ => return Err(Error::ManifestMismatch),
        };
        if manifest.expires_at().is_some() {
            return Err(Error::ExpiringManifest);
        }
        if manifest.account() != self.account {
            return Err(Error::WrongAccount);
        }
        for image in self.images() {
            let entry = manifest
                .object(&image.original())
                .filter(|entry| entry.role() == ObjectRole::Original)
                .ok_or(Error::UnknownSource)?;
            if entry.media_type().is_known() && !is_image(entry.media_type()) {
                return Err(Error::MediaMismatch);
            }
        }
        Ok(())
    }
}

/// Whether `media_type` is one of the image types of section 7.1 of the
/// storage protocol.
pub(crate) fn is_image(media_type: MediaType) -> bool {
    matches!(
        media_type,
        MediaType::Jpeg | MediaType::Png | MediaType::Webp | MediaType::Avif | MediaType::Heic
    )
}

fn check_count(count: usize) -> Result<(), Error> {
    if count == 0 {
        Err(Error::Malformed)
    } else if count > MAX_POST_BLOCKS {
        Err(Error::OverLimit)
    } else {
        Ok(())
    }
}

/// Checks a block against the blocks before it: an image block needs a
/// manifest and an original no earlier image block shows.
fn check_block(before: &[Block], block: &Block, has_manifest: bool) -> Result<(), Error> {
    let Block::Image(image) = block else {
        return Ok(());
    };
    let repeated = before
        .iter()
        .any(|b| matches!(b, Block::Image(other) if other.original() == image.original()));
    if !has_manifest || repeated {
        return Err(Error::Malformed);
    }
    Ok(())
}

impl Sealed for Post {}

impl Codec for Post {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(POST_VERSION);
        w.bytes(self.account.as_bytes());
        w.u64(self.created_at.as_secs());
        let language = self.language.as_ref().map_or("", LanguageTag::as_str);
        w.u8(narrow(language.len())?);
        w.bytes(language.as_bytes());
        w.u8(u8::from(self.paid_partnership));
        match self.manifest {
            None => w.u8(0),
            Some(id) => {
                w.u8(1);
                id.write(w);
            }
        }
        w.u8(narrow(self.blocks.len())?);
        for block in &self.blocks {
            block.write(w)?;
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != POST_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let created_at = UnixTime::from_secs(r.u64()?);
        let language_len = usize::from(r.u8()?);
        if language_len > MAX_LANGUAGE_TAG_LEN {
            return Err(Error::OverLimit);
        }
        let language = match language_len {
            0 => None,
            len => {
                let tag = core::str::from_utf8(r.bytes(len)?).map_err(|_| Error::Malformed)?;
                Some(LanguageTag::parse(tag)?)
            }
        };
        let paid_partnership = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Malformed),
        };
        let manifest = match r.u8()? {
            0 => None,
            1 => Some(ContentId::read(&mut r)?),
            _ => return Err(Error::Malformed),
        };
        let count = usize::from(r.u8()?);
        check_count(count)?;
        let mut blocks = Vec::with_capacity(count);
        for _ in 0..count {
            let block = Block::read(&mut r)?;
            check_block(&blocks, &block, manifest.is_some())?;
            blocks.push(block);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            created_at,
            language,
            paid_partnership,
            manifest,
            blocks,
            extensions,
        })
    }
}

impl Structure for Post {
    const STRUCTURE_TYPE: StructureType = StructureType::Post;
}

impl Signed<Post> {
    /// Verifies the envelope against the creator device key `device_key`,
    /// parses the post and checks it against `account` and `manifest`.
    ///
    /// The caller must have established, through the key directory, that
    /// `device_key` is a device key of `account`, and must have verified
    /// `manifest` by section 8 of the storage protocol, with a device key
    /// of the same account. A post without media takes `None`.
    ///
    /// `now` comes from the caller's [`TimeFloor`](crate::TimeFloor).
    ///
    /// # Errors
    ///
    /// In this order: the envelope errors ([`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`],
    /// [`Error::BadSignature`]), the payload errors
    /// ([`Error::UnknownVersion`], [`Error::Malformed`],
    /// [`Error::OverLimit`], [`Error::UnsupportedAlgorithm`],
    /// [`Error::UnknownCriticalExtension`]), then [`Error::WrongAccount`]
    /// if the post names another account, [`Error::NotYetValid`] if
    /// `created_at` is more than the allowed clock skew after `now`, then
    /// the media checks: [`Error::ManifestMismatch`],
    /// [`Error::ExpiringManifest`], [`Error::WrongAccount`] if the
    /// manifest names another account, and, for each image block in
    /// order, [`Error::UnknownSource`] and [`Error::MediaMismatch`].
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        manifest: Option<&VerifiedManifest>,
        now: UnixTime,
    ) -> Result<VerifiedPost, Error> {
        let post = envelope::open(self, device_key)?;
        if post.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(post.created_at, now)?;
        post.check_media(manifest)?;
        Ok(Verified::new(self.clone(), post))
    }
}

impl Verified<Post> {
    /// The post id: the content id of the envelope bytes.
    pub fn id(&self) -> ContentId {
        self.content_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::post::TextBlock;

    #[test]
    fn language_tags() {
        for tag in [
            "en",
            "de",
            "gsw",
            "zh-hant-tw",
            "sr-latn",
            "es-419",
            "en-a-bbb-x-a",
            // Extended language subtags, up to three.
            "zh-yue",
            "zh-yue-hk",
            "ar-aao-abh-abv",
            // A language of 4 and of 5 to 8 letters.
            "abcd",
            "english",
            // Variants: 5 to 8 characters, or a digit and 3 more.
            "de-ch-1901",
            "sl-rozaj-biske",
            "de-1996",
            // Extensions, private use and private use alone.
            "en-u-ca-gregory",
            "en-a-bbb-b-cc",
            "x-example",
            "x-a-b",
            "en-x-private",
            // Grandfathered tags, regular and irregular.
            "zh-min-nan",
            "art-lojban",
            "i-klingon",
            "en-gb-oed",
            "sgn-ch-de",
            // A duplicate variant or singleton is well-formed. RFC 5646
            // section 2.2.9 makes it invalid, which is not checked.
            "de-1996-1996",
            "en-a-bbb-a-ccc",
        ] {
            assert_eq!(
                LanguageTag::parse(tag).map(|t| t.0),
                Ok(tag.into()),
                "{tag}"
            );
        }
        for tag in [
            "",
            "e",
            "EN",
            "en-",
            "-en",
            "en--us",
            "en_us",
            "en-abcdefghi",
            "1a",
            // A singleton without a subtag, and with a one-letter one.
            "en-u",
            "en-a-b",
            "en-a-bbb-u",
            // Private use without a subtag.
            "x",
            "en-x",
            // Four extended language subtags, or one after a 4-letter
            // language.
            "ar-aao-abh-abv-abw",
            "abcd-aao",
            // Two scripts, two regions, a variant before a region.
            "sr-latn-cyrl",
            "de-de-ch",
            "de-1996-ch",
            // A single letter language other than x and i.
            "a-bc",
            "i-foo",
            "i",
            // A digit region of 2, a 4-character variant starting with a
            // letter.
            "en-12",
            "de-a996",
        ] {
            assert_eq!(LanguageTag::parse(tag), Err(Error::Malformed), "{tag}");
        }
        let long = format!("en{}", "-abcdefgh".repeat(4));
        assert_eq!(long.len(), 38);
        assert_eq!(LanguageTag::parse(&long), Err(Error::OverLimit));
        let at_limit = format!("en-{}-abcde", "abcdefgh-".repeat(2) + "abcdefgh");
        assert_eq!(at_limit.len(), MAX_LANGUAGE_TAG_LEN);
        assert!(LanguageTag::parse(&at_limit).is_ok());
        let long = format!("{at_limit}f");
        assert_eq!(LanguageTag::parse(&long), Err(Error::OverLimit));
    }

    #[test]
    fn constructor_rules() {
        let account = AccountId::from_bytes([1; 16]);
        let now = UnixTime::from_secs(1);
        let text = || Block::Text(TextBlock::new("x").unwrap());
        let image = |seed: &[u8]| {
            Block::Image(
                ImageBlock::new(ContentId::of(seed), crate::post::AspectRatio::Square, "").unwrap(),
            )
        };
        let manifest = Some(ContentId::of(b"m"));
        assert_eq!(Post::new(account, now, None, vec![]), Err(Error::Malformed));
        assert_eq!(
            Post::new(account, now, None, vec![text(); MAX_POST_BLOCKS + 1]),
            Err(Error::OverLimit)
        );
        assert!(Post::new(account, now, None, vec![text(); MAX_POST_BLOCKS]).is_ok());
        assert_eq!(
            Post::new(account, now, None, vec![image(b"a")]),
            Err(Error::Malformed)
        );
        assert_eq!(
            Post::new(
                account,
                now,
                manifest,
                vec![image(b"a"), text(), image(b"a")]
            ),
            Err(Error::Malformed)
        );
        assert!(Post::new(account, now, manifest, vec![image(b"a"), image(b"b")]).is_ok());
        // A manifest without image blocks is allowed: unsupported blocks
        // may show its media.
        assert!(Post::new(account, now, manifest, vec![text()]).is_ok());
    }
}

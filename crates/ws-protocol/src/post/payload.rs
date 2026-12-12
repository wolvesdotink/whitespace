//! The post a creator signs.

use ws_crypto::SigningKey;

use crate::{
    AccountId, ContentId, Error, MediaType, ObjectRole, SignedManifest, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{MAX_LANGUAGE_TAG_LEN, MAX_POST_BLOCKS},
    manifest::VerifiedManifest,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
    post::{Block, DirectoryAnswers, ImageBlock, Receipts, SignedPublication, VerifiedPublication},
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
/// The signature says: the holder of this device key signed exactly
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

/// A post a viewer may show as published: its verified publication
/// record, the verified post, and its verified manifest, if it has media.
/// [`SignedPost::verify_published`] returns it.
#[derive(Debug, Clone)]
pub struct PublishedPost {
    publication: VerifiedPublication,
    post: VerifiedPost,
    manifest: Option<VerifiedManifest>,
}

impl PublishedPost {
    /// The hub's publication record. Feeds order by its publication time.
    pub fn publication(&self) -> &VerifiedPublication {
        &self.publication
    }

    /// The post.
    pub fn post(&self) -> &VerifiedPost {
        &self.post
    }

    /// The post's manifest, verified at the time given, for the
    /// derivations of its originals. A viewer that keeps it checks its
    /// expiry again before each use, as for every manifest.
    pub fn manifest(&self) -> Option<&VerifiedManifest> {
        self.manifest.as_ref()
    }

    /// Verifies a post for a viewer from the bytes it received: the
    /// publication record, the post envelope and, for a post with media,
    /// the manifest envelope. All of section 11 of the specification, in
    /// its order.
    ///
    /// 1. Parses and verifies the record with the hub media key its signer
    ///    key id names in `directory`
    ///    ([`SignedPublication::verify`]).
    /// 2. Checks it against `requested_post` and `requested_account`, what
    ///    the viewer asked the hub for
    ///    ([`VerifiedPublication::check_requested`]).
    /// 3. Compares the content id of the raw post bytes with the record's
    ///    post id, and only then parses the post envelope.
    /// 4. to 11. Runs [`SignedPost::verify_published`], which compares the
    ///    content id of the raw manifest bytes with the post before it
    ///    parses the manifest envelope.
    ///
    /// So a post that is not the record's fails with
    /// [`Error::PublicationMismatch`] even when its envelope is broken,
    /// and a manifest envelope that is broken fails only at step 11.
    ///
    /// # What the caller must have checked
    ///
    /// `directory` comes from the trusted path
    /// [`DirectoryAnswers::from_hub_records`], and every answer in it holds
    /// at `now`. A viewer does not call this method directly: it calls
    /// [`DirectoryState::verify_published_post`](crate::directory::DirectoryState::verify_published_post),
    /// which resolves the answers from signed directory answers at the
    /// same `now` and then calls this method. A key without an answer is
    /// left out of `directory`, and the post is then refused at the step
    /// that looks the key up. For a viewer, `now` is one reading of its
    /// directory time floor, a [`TimeFloor`](crate::TimeFloor) it never
    /// lowers, the same reading the answers were resolved at.
    ///
    /// # Errors
    ///
    /// The first check that fails, in the order above, as each of the
    /// functions named there lists them, with the envelope parse errors of
    /// [`Signed::from_bytes`] for the record at step 1, the post at step 3
    /// and the manifest at step 11.
    pub fn verify_bytes(
        record: &[u8],
        post: &[u8],
        manifest: Option<&[u8]>,
        directory: &DirectoryAnswers<'_>,
        requested_post: Option<&ContentId>,
        requested_account: Option<&AccountId>,
        now: UnixTime,
    ) -> Result<Self, Error> {
        let publication = SignedPublication::from_bytes(record)?.verify(directory, now)?;
        publication.check_requested(requested_post, requested_account)?;
        if ContentId::of(post) != publication.contents().post() {
            return Err(Error::PublicationMismatch);
        }
        SignedPost::from_bytes(post)?.verify_published(&publication, directory, manifest, now)
    }
}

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

    /// Verifies the manifest envelope `manifest` as the post's media
    /// manifest and checks that every image block shows one of its
    /// originals. Section 10.3 of the specification, in its order.
    /// `received_at` is the hub's receipt time of the manifest.
    fn check_media(
        &self,
        directory: &DirectoryAnswers<'_>,
        manifest: Option<&[u8]>,
        received_at: Option<UnixTime>,
        now: UnixTime,
    ) -> Result<Option<VerifiedManifest>, Error> {
        let bytes = match (self.manifest, manifest) {
            (None, None) => return Ok(None),
            (Some(id), Some(bytes)) if id == ContentId::of(bytes) => bytes,
            _ => return Err(Error::ManifestMismatch),
        };
        // The receipts name this manifest whenever the post does, which
        // the caller checked before.
        let received_at = received_at.ok_or(Error::PublicationMismatch)?;
        let envelope = SignedManifest::from_bytes(bytes)?;
        let signer = directory
            .device_key(&envelope.signer_key_id())
            .ok_or(Error::WrongSigner)?;
        signer.check_received(received_at)?;
        let verified = envelope.verify(signer.key(), now)?;
        let manifest = verified.contents();
        if manifest.account() != signer.account() {
            return Err(Error::WrongSigner);
        }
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
        Ok(Some(verified))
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
    /// Verifies a post for a viewer that will show it as published: steps
    /// 4 to 11 of section 11 of the specification, after the check of
    /// step 3 that the record names this post id.
    ///
    /// For this verification, the caller must have completed steps 1 and 2
    /// for `publication` using the current directory answers and `now`
    /// ([`SignedPublication::verify`] and
    /// [`VerifiedPublication::check_requested`]). If either check needs
    /// refreshing, for example because the record was verified earlier
    /// and cached, the caller reruns it before calling this method. A
    /// viewer that starts
    /// from the bytes it received calls [`PublishedPost::verify_bytes`]
    /// instead, which also compares the post's content id with the record
    /// before it parses the post envelope.
    ///
    /// The checks: [`Error::PublicationMismatch`] if `publication` names
    /// another post id than this envelope's, then those of
    /// [`verify`](Self::verify) with the account and receipt times of the
    /// record.
    ///
    /// # What the caller must have checked
    ///
    /// As for [`verify`](Self::verify).
    ///
    /// # Errors
    ///
    /// The first check that fails, in the order above.
    pub fn verify_published(
        &self,
        publication: &VerifiedPublication,
        directory: &DirectoryAnswers<'_>,
        manifest: Option<&[u8]>,
        now: UnixTime,
    ) -> Result<PublishedPost, Error> {
        let record = publication.contents();
        if record.post() != self.content_id() {
            return Err(Error::PublicationMismatch);
        }
        let (post, manifest) = self.verify(
            directory,
            &record.account(),
            &record.receipts(),
            manifest,
            now,
        )?;
        Ok(PublishedPost {
            publication: publication.clone(),
            post,
            manifest,
        })
    }

    /// Verifies the post envelope, parses the post and verifies its media
    /// manifest: steps 4 to 11 of section 11 of the specification.
    ///
    /// A viewer calls [`verify_published`](Self::verify_published), which
    /// takes `account` and `receipts` from the hub's publication record.
    /// The hub calls this method when it receives a post: `account` is
    /// the account of the signed publication request, and `receipts` the
    /// times the hub records for the post and its manifest (section 12.1).
    ///
    /// `directory` holds the key directory's answers: this method looks
    /// up the signer key id of the post envelope in it at step 4, and the
    /// signer key id of the manifest envelope at step 11. `manifest` is
    /// the manifest envelope the post names, as the bytes the verifier
    /// received, or `None` for a post without media. It is compared with
    /// the post's manifest id before it is parsed, and both happen at
    /// step 11, so that the first error is the one the specification
    /// gives. For a viewer, `now` is one reading of its directory time
    /// floor, a [`TimeFloor`](crate::TimeFloor) it never lowers, the same
    /// reading the answers were resolved at.
    ///
    /// # What the caller must have checked
    ///
    /// `directory` comes from the trusted path
    /// [`DirectoryAnswers::from_hub_records`]: on the hub, the standing the
    /// hub recorded, holding at `now`. A key without an answer is left out
    /// of `directory`, and the post is then refused at the step that looks
    /// it up.
    ///
    /// # Errors
    ///
    /// In this order:
    ///
    /// 1. [`Error::WrongSigner`] if `directory` lists no device key for the
    ///    envelope's signer key id, the key is not a device key of
    ///    `account`, or the hub recorded its revocation at or before the
    ///    post's receipt time.
    /// 2. The envelope errors ([`Error::WrongStructureType`],
    ///    [`Error::UnsupportedAlgorithm`], [`Error::BadSignature`]) and the
    ///    payload errors ([`Error::UnknownVersion`], [`Error::Malformed`],
    ///    [`Error::OverLimit`], [`Error::UnsupportedAlgorithm`],
    ///    [`Error::UnknownCriticalExtension`]).
    /// 3. [`Error::WrongAccount`] if the post names another account than
    ///    `account`.
    /// 4. [`Error::PublicationMismatch`] if `receipts` name another
    ///    manifest than the post, or name one for a post without media, or
    ///    the reverse.
    /// 5. [`Error::NotYetValid`] if `created_at` is more than the allowed
    ///    clock skew after `now`.
    /// 6. The media checks: [`Error::ManifestMismatch`] if the post names
    ///    a manifest and `manifest` is missing or has another content id,
    ///    or the post names none and `manifest` is given; the envelope
    ///    parse errors of [`Signed::from_bytes`]; [`Error::WrongSigner`] if
    ///    `directory` lists no device key for the manifest's signer key id
    ///    or the hub recorded its revocation at or before the manifest's
    ///    receipt time; the errors of
    ///    [`SignedManifest::verify`](crate::SignedManifest::verify) with
    ///    that key; [`Error::WrongSigner`] if that key is not a device key
    ///    of the account the manifest names; [`Error::ExpiringManifest`];
    ///    [`Error::WrongAccount`] if the manifest names another account
    ///    than the post; and, for each image block in order,
    ///    [`Error::UnknownSource`] and [`Error::MediaMismatch`].
    pub fn verify(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: &AccountId,
        receipts: &Receipts,
        manifest: Option<&[u8]>,
        now: UnixTime,
    ) -> Result<(VerifiedPost, Option<VerifiedManifest>), Error> {
        let signer = directory
            .device_key(&self.signer_key_id())
            .ok_or(Error::WrongSigner)?;
        if signer.account() != *account {
            return Err(Error::WrongSigner);
        }
        signer.check_received(receipts.post())?;
        let post = envelope::open(self, signer.key())?;
        if post.account != *account {
            return Err(Error::WrongAccount);
        }
        let received_manifest = receipts.manifest();
        if received_manifest.map(|(id, _)| id) != post.manifest {
            return Err(Error::PublicationMismatch);
        }
        check_not_future(post.created_at, now)?;
        let manifest = post.check_media(
            directory,
            manifest,
            received_manifest.map(|(_, at)| at),
            now,
        )?;
        Ok((Verified::new(self.clone(), post), manifest))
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

//! The post a creator signs.

use ws_crypto::SigningKey;

use crate::{
    AccountId, ContentId, Error, ObjectRole, SignedManifest, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{MAX_LANGUAGE_TAG_LEN, MAX_POST_BLOCKS},
    manifest::VerifiedManifest,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
    post::{
        Block, DirectoryAnswers, Receipts, SignedPublication, VerifiedPublication, block::MediaUse,
    },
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
    let Some((&language, mut rest)) = subtags.split_first() else {
        return false;
    };
    if language == "x" {
        return private_use(rest);
    }
    if !(language.len() >= 2 && alpha(language)) {
        return false;
    }
    if language.len() <= 3 {
        // Up to three extended language subtags.
        for _ in 0..3 {
            match rest {
                [s, tail @ ..] if s.len() == 3 && alpha(s) => rest = tail,
                _ => break,
            }
        }
    }
    if let [s, tail @ ..] = rest
        && s.len() == 4
        && alpha(s)
    {
        rest = tail;
    }
    if let [s, tail @ ..] = rest
        && ((s.len() == 2 && alpha(s)) || (s.len() == 3 && digits(s)))
    {
        rest = tail;
    }
    let is_variant = |s: &str| {
        (5..=8).contains(&s.len())
            || (s.len() == 4 && s.as_bytes().first().is_some_and(u8::is_ascii_digit))
    };
    while let [s, tail @ ..] = rest
        && is_variant(s)
    {
        rest = tail;
    }
    while let [singleton, tail @ ..] = rest
        && singleton.len() == 1
        && *singleton != "x"
    {
        rest = tail;
        let before = rest.len();
        while let [s, tail @ ..] = rest
            && s.len() >= 2
        {
            rest = tail;
        }
        if rest.len() == before {
            return false;
        }
    }
    match rest {
        [] => true,
        ["x", tail @ ..] => private_use(tail),
        _ => false,
    }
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
    /// - [`Error::Malformed`] if `blocks` is empty, names an original
    ///   while `manifest` is `None`, or names the same original twice,
    ///   other than as the cover of several recordings.
    /// - [`Error::OverLimit`] for more than [`MAX_POST_BLOCKS`] blocks.
    pub fn new(
        account: AccountId,
        created_at: UnixTime,
        manifest: Option<ContentId>,
        blocks: Vec<Block>,
    ) -> Result<Self, Error> {
        check_count(blocks.len())?;
        for (i, block) in blocks.iter().enumerate() {
            let (before, _) = blocks.split_at_checked(i).ok_or(Error::Malformed)?;
            check_block(before, block, manifest.is_some())?;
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

    /// Every original the blocks name, in order, with what the block shows
    /// it as.
    pub(crate) fn originals(&self) -> impl Iterator<Item = (ContentId, MediaUse)> {
        self.blocks.iter().flat_map(Block::originals)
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
}

/// Verifies the manifest envelope `manifest` as the media manifest that a
/// post or a story of `account` names by `named`, and checks that each of
/// `named_originals` is one of its originals, of a type that can be shown
/// that way. Section 10.3 of the posts specification, in its order, and
/// section 9 of the stories
/// specification. `received_at` is the hub's receipt time of the manifest,
/// and `expiring` whether the manifest must have an expiry time, as a
/// story's does, or must not, as a post's.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one input of section 10.3"
)]
pub(crate) fn check_media(
    named: Option<ContentId>,
    account: AccountId,
    named_originals: impl IntoIterator<Item = (ContentId, MediaUse)>,
    expiring: bool,
    directory: &DirectoryAnswers<'_>,
    manifest: Option<&[u8]>,
    received_at: Option<UnixTime>,
    now: UnixTime,
) -> Result<Option<VerifiedManifest>, Error> {
    let bytes = match (named, manifest) {
        (None, None) => return Ok(None),
        (Some(id), Some(bytes)) if id == ContentId::of(bytes) => bytes,
        _ => return Err(Error::ManifestMismatch),
    };
    // The receipts name this manifest whenever the post or story does,
    // which the caller checked before.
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
    match (manifest.expires_at().is_some(), expiring) {
        (true, false) => return Err(Error::ExpiringManifest),
        (false, true) => return Err(Error::LastingManifest),
        (true, true) | (false, false) => {}
    }
    if manifest.account() != account {
        return Err(Error::WrongAccount);
    }
    for (original, shown_as) in named_originals {
        let entry = manifest
            .object(&original)
            .filter(|entry| entry.role() == ObjectRole::Original)
            .ok_or(Error::UnknownSource)?;
        if entry.media_type().is_known() && !shown_as.takes(entry.media_type()) {
            return Err(Error::MediaMismatch);
        }
    }
    Ok(Some(verified))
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

/// Checks a block against the blocks before it: each original it names
/// needs a manifest, and no earlier block and no other field of this one
/// names it. Only recordings share a cover.
fn check_block(before: &[Block], block: &Block, has_manifest: bool) -> Result<(), Error> {
    for (i, (original, used)) in block.originals().enumerate() {
        let mut earlier = before
            .iter()
            .flat_map(Block::originals)
            .chain(block.originals().take(i));
        if !has_manifest
            || earlier.any(|(other, other_use)| {
                other == original && (used, other_use) != (MediaUse::Cover, MediaUse::Cover)
            })
        {
            return Err(Error::Malformed);
        }
    }
    Ok(())
}

/// Writes the language length and the language tag, 0 and nothing for no
/// language. Posts and comments share the field (section 9.4 of the posts
/// specification).
pub(crate) fn write_language(language: Option<&LanguageTag>, w: &mut Writer) -> Result<(), Error> {
    let language = language.map_or("", LanguageTag::as_str);
    w.u8(narrow(language.len())?);
    w.bytes(language.as_bytes());
    Ok(())
}

/// Reads the language length and the language tag: [`Error::OverLimit`]
/// for a length above [`MAX_LANGUAGE_TAG_LEN`], [`Error::Malformed`] for a
/// tag that is not well-formed.
pub(crate) fn read_language(r: &mut Reader<'_>) -> Result<Option<LanguageTag>, Error> {
    let len = usize::from(r.u8()?);
    if len > MAX_LANGUAGE_TAG_LEN {
        return Err(Error::OverLimit);
    }
    match len {
        0 => Ok(None),
        len => {
            let tag = core::str::from_utf8(r.bytes(len)?).map_err(|_| Error::Malformed)?;
            Ok(Some(LanguageTag::parse(tag)?))
        }
    }
}

impl Sealed for Post {}

impl Codec for Post {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(POST_VERSION);
        w.bytes(self.account.as_bytes());
        w.u64(self.created_at.as_secs());
        write_language(self.language.as_ref(), w)?;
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
        Self::read_payload_detailed(bytes).map_err(PostError::error)
    }
}

/// A refusal of a post: the error code, and the index of the block at
/// fault when one block is, counted from 0.
///
/// [`SignedPost::verify_detailed`] returns it. The code is always the one
/// [`SignedPost::verify`] returns for the same input, so the order of the
/// checks and every test vector hold for both. The index is what section
/// 12.1 of the specification asks a hub to put into the `block` member of
/// its problem when one block is at fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PostError {
    error: Error,
    block: Option<usize>,
}

impl PostError {
    /// A refusal with `error`, at `block` if one block is at fault.
    pub const fn new(error: Error, block: Option<usize>) -> Self {
        Self { error, block }
    }

    /// The error code.
    pub const fn error(self) -> Error {
        self.error
    }

    /// The index of the block at fault, or `None` when no single block is.
    pub const fn block(self) -> Option<usize> {
        self.block
    }
}

impl From<Error> for PostError {
    fn from(error: Error) -> Self {
        Self::new(error, None)
    }
}

impl core::fmt::Display for PostError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.block {
            Some(i) => write!(f, "{} in block {i}", self.error),
            None => write!(f, "{}", self.error),
        }
    }
}

impl core::error::Error for PostError {}

impl Post {
    /// The payload parser of [`Codec::read_payload`], with the index of
    /// the block at fault: a block that does not parse, and a block with
    /// media that the blocks before it or the missing manifest rule out. Every
    /// other error names no block.
    fn read_payload_detailed(bytes: &[u8]) -> Result<Self, PostError> {
        let mut r = Reader::new(bytes);
        if r.u8()? != POST_VERSION {
            return Err(Error::UnknownVersion.into());
        }
        let account = AccountId::from_bytes(r.array()?);
        let created_at = UnixTime::from_secs(r.u64()?);
        let language = read_language(&mut r)?;
        let paid_partnership = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Malformed.into()),
        };
        let manifest = match r.u8()? {
            0 => None,
            1 => Some(ContentId::read(&mut r)?),
            _ => return Err(Error::Malformed.into()),
        };
        let count = usize::from(r.u8()?);
        check_count(count)?;
        let mut blocks = Vec::with_capacity(count);
        for i in 0..count {
            let at = |error| PostError::new(error, Some(i));
            let block = Block::read(&mut r).map_err(at)?;
            check_block(&blocks, &block, manifest.is_some()).map_err(at)?;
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
    ///    than the post; and, for each original the blocks name, in order,
    ///    [`Error::UnknownSource`] and [`Error::MediaMismatch`].
    pub fn verify(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: &AccountId,
        receipts: &Receipts,
        manifest: Option<&[u8]>,
        now: UnixTime,
    ) -> Result<(VerifiedPost, Option<VerifiedManifest>), Error> {
        self.verify_detailed(directory, account, receipts, manifest, now)
            .map_err(PostError::error)
    }

    /// As [`verify`](Self::verify), with the index of the block at fault
    /// when the payload parser refuses one block, see [`PostError`]. The
    /// error code and the order of the checks are those of `verify`.
    ///
    /// # Errors
    ///
    /// As for [`verify`](Self::verify).
    pub fn verify_detailed(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: &AccountId,
        receipts: &Receipts,
        manifest: Option<&[u8]>,
        now: UnixTime,
    ) -> Result<(VerifiedPost, Option<VerifiedManifest>), PostError> {
        let signer = directory
            .device_key(&self.signer_key_id())
            .ok_or(Error::WrongSigner)?;
        if signer.account() != *account {
            return Err(Error::WrongSigner.into());
        }
        signer.check_received(receipts.post())?;
        let post = envelope::open_parsed(self, Ok(signer.key()), Post::read_payload_detailed)?;
        if post.account != *account {
            return Err(Error::WrongAccount.into());
        }
        let received_manifest = receipts.manifest();
        if received_manifest.map(|(id, _)| id) != post.manifest {
            return Err(Error::PublicationMismatch.into());
        }
        check_not_future(post.created_at, now)?;
        let manifest = check_media(
            post.manifest,
            post.account,
            post.originals(),
            false,
            directory,
            manifest,
            received_manifest.map(|(_, at)| at),
            now,
        )?;
        Ok((Verified::new(self.clone(), post), manifest))
    }
}

impl Signed<Post> {
    /// The media manifest id the post's payload names, read without
    /// checking the signature or the signer.
    ///
    /// For a hub that must lock the manifest before it locks the keys
    /// that verification reads (section 12.1): it learns which manifest to
    /// lock from this, then verifies with [`verify`](Self::verify), which
    /// compares the verified post's manifest with the receipts it is
    /// given. Nothing else may rest on this answer.
    ///
    /// # Errors
    ///
    /// [`Error::WrongStructureType`], [`Error::UnsupportedAlgorithm`] and
    /// the payload errors of [`verify`](Self::verify).
    pub fn unverified_manifest(&self) -> Result<Option<ContentId>, Error> {
        Ok(envelope::read_unverified(self)?.manifest)
    }

    /// The account the post names, read without checking the signature or the
    /// signer: a hub asks with it whether the caller may publish for that
    /// account, then verifies against it. Nothing else may rest on it.
    ///
    /// # Errors
    ///
    /// Those of [`unverified_manifest`](Self::unverified_manifest).
    pub fn unverified_account(&self) -> Result<AccountId, Error> {
        Ok(envelope::read_unverified(self)?.account)
    }

    /// The post, read from an envelope without checking its signature. Only
    /// for a hub that verified these exact bytes when it accepted the post and
    /// reads them back from its own storage.
    ///
    /// # Errors
    ///
    /// As [`unverified_manifest`](Self::unverified_manifest).
    pub fn read_stored(&self) -> Result<Post, Error> {
        envelope::read_unverified(self)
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
    use std::num::NonZeroU32;

    use ws_crypto::SignatureAlgorithm;

    use super::*;
    use crate::post::{AspectRatio, AudioBlock, ImageBlock, SignedPost, TextBlock};

    /// A post payload written by hand: version 1, no language, no label,
    /// a manifest if `manifest`, the `blocks` as raw bytes, and no
    /// extensions.
    fn raw_payload(manifest: bool, blocks: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![POST_VERSION];
        out.extend([1u8; 16]);
        out.extend(1_800_000_000u64.to_be_bytes());
        out.extend([0, 0]);
        if manifest {
            out.push(1);
            out.extend(ContentId::of(b"manifest").to_bytes());
        } else {
            out.push(0);
        }
        out.push(u8::try_from(blocks.len()).unwrap_or(u8::MAX));
        for block in blocks {
            out.extend(block);
        }
        out.push(0);
        out
    }

    /// A block of `kind` with `body`.
    fn raw_block(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = kind.to_be_bytes().to_vec();
        out.extend(u32::try_from(body.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend(body);
        out
    }

    fn raw_text(text: &str) -> Vec<u8> {
        let mut body = u16::try_from(text.len())
            .unwrap_or(0)
            .to_be_bytes()
            .to_vec();
        body.extend(text.as_bytes());
        body.push(0);
        raw_block(1, &body)
    }

    fn raw_image(original: &[u8], aspect_ratio: u8) -> Vec<u8> {
        let mut body = ContentId::of(original).to_bytes().to_vec();
        body.extend([aspect_ratio, 0, 0, 0]);
        raw_block(2, &body)
    }

    #[track_caller]
    fn assert_refused(payload: &[u8], error: Error, block: Option<usize>) {
        assert_eq!(
            Post::read_payload_detailed(payload).map(|_| ()),
            Err(PostError::new(error, block))
        );
        // The parser without the index gives the same code.
        assert_eq!(Post::read_payload(payload).map(|_| ()), Err(error));
    }

    #[test]
    fn a_block_that_does_not_parse_carries_its_index() {
        let mut bad_algorithm = ContentId::of(b"a").to_bytes().to_vec();
        bad_algorithm[0] = 0x7f;
        bad_algorithm.extend([1, 0, 0, 0]);
        let cases: [(Vec<u8>, bool, Error); 9] = [
            // Type 0.
            (raw_block(0, &[]), false, Error::Malformed),
            // A text length of zero.
            (raw_block(1, &[0, 0, 0]), false, Error::Malformed),
            // A refused code point.
            (raw_block(1, &[0, 1, 0x1b, 0]), false, Error::Malformed),
            // A byte after the extension list, inside the block.
            (raw_block(1, &[0, 1, b'x', 0, 0]), false, Error::Malformed),
            // A length beyond the payload.
            (
                [&[0u8, 1, 0xff, 0xff, 0xff, 0xff][..], &[0, 1, b'x', 0]].concat(),
                false,
                Error::Malformed,
            ),
            // An image without a manifest.
            (raw_image(b"a", 1), false, Error::Malformed),
            // An image with aspect ratio code 0.
            (raw_image(b"a", 0), true, Error::Malformed),
            // An original with an unknown hash algorithm.
            (
                raw_block(2, &bad_algorithm),
                true,
                Error::UnsupportedAlgorithm,
            ),
            // A text that is not UTF-8.
            (raw_block(1, &[0, 1, 0xff, 0]), false, Error::Malformed),
        ];
        for (bad, manifest, error) in cases {
            for at in [0, 2] {
                let mut blocks = vec![raw_text("One."), raw_text("Two.")];
                blocks.insert(at, bad.clone());
                assert_refused(&raw_payload(manifest, &blocks), error, Some(at));
            }
        }
        // The same original twice: the second block is at fault.
        let blocks = [raw_text("One."), raw_image(b"a", 1), raw_image(b"a", 1)];
        assert_refused(&raw_payload(true, &blocks), Error::Malformed, Some(2));
    }

    #[test]
    fn the_unverified_manifest_and_account_are_read_without_the_signature() {
        let key =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let manifest = ContentId::of(b"manifest");
        let blocks = vec![Block::Image(
            ImageBlock::new(ContentId::of(b"a"), AspectRatio::Square, "")
                .unwrap_or_else(|e| panic!("{e}")),
        )];
        let post = Post::new(
            AccountId::from_bytes([1; 16]),
            UnixTime::from_secs(1_800_000_000),
            Some(manifest),
            blocks,
        )
        .and_then(|post| post.sign(&key))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(post.unverified_manifest(), Ok(Some(manifest)));
        // A changed signature byte changes nothing here.
        let mut bytes = post.as_bytes().to_vec();
        if let Some(last) = bytes.last_mut() {
            *last ^= 1;
        }
        let changed = SignedPost::from_bytes(&bytes).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(changed.unverified_manifest(), Ok(Some(manifest)));
        let account = AccountId::from_bytes([1; 16]);
        assert_eq!(changed.unverified_account(), Ok(account));
        let text = Post::new(
            AccountId::from_bytes([1; 16]),
            UnixTime::from_secs(1_800_000_000),
            None,
            vec![Block::Text(
                TextBlock::new("One.").unwrap_or_else(|e| panic!("{e}")),
            )],
        )
        .and_then(|post| post.sign(&key))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(text.unverified_manifest(), Ok(None));
    }

    #[test]
    fn an_error_of_the_whole_post_names_no_block() {
        let good = raw_payload(false, &[raw_text("One."), raw_text("Two.")]);
        assert!(Post::read_payload_detailed(&good).is_ok());
        // No blocks.
        assert_refused(&raw_payload(false, &[]), Error::Malformed, None);
        // Another payload version.
        let mut version = good.clone();
        version[0] = 2;
        assert_refused(&version, Error::UnknownVersion, None);
        // A byte after the extension list of the post.
        let mut trailing = good.clone();
        trailing.push(0);
        assert_refused(&trailing, Error::Malformed, None);
        // An unknown label value.
        let mut label = good;
        label[26] = 2;
        assert_refused(&label, Error::Malformed, None);
        assert_eq!(
            PostError::new(Error::Malformed, Some(1)).to_string(),
            format!("{} in block 1", Error::Malformed)
        );
    }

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
        // An album shows its cover beside each recording, and nowhere else.
        let track = |seed: &[u8], cover: &[u8]| {
            let track = AudioBlock::new(ContentId::of(seed), NonZeroU32::MIN, "x").unwrap();
            Block::Audio(track.with_cover(ContentId::of(cover), "").unwrap())
        };
        for (blocks, allowed) in [
            (vec![track(b"1", b"c"), track(b"2", b"c")], true),
            (vec![track(b"1", b"c"), track(b"1", b"c")], false),
            (vec![track(b"1", b"c"), image(b"c")], false),
        ] {
            let post = Post::new(account, now, manifest, blocks);
            assert_eq!(post.err(), (!allowed).then_some(Error::Malformed));
        }
        // A manifest without image blocks is allowed: unsupported blocks
        // may show its media.
        assert!(Post::new(account, now, manifest, vec![text()]).is_ok());
    }
}

//! Delist pages: the hub's signed answer to a provider that asks which
//! content ids were delisted after a cursor.

use std::collections::HashSet;

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    ContentId, Error, ProviderId, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{MAX_CLOCK_SKEW_SECS, MAX_DELIST_PAGE, MAX_DELIST_PAGE_AGE_SECS},
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The delist page payload version this crate reads and writes.
pub const DELIST_PAGE_VERSION: u8 = 1;

/// One page of the delist list the hub keeps for a provider, signed by the
/// hub grant key, section 16 of `docs/protocol/storage.md`.
///
/// The hub numbers the entries of each provider's list. A provider asks
/// for the entries after a cursor, starting at 0. The hub answers with a
/// page that names the provider and the cursor it answers, the entries
/// after that cursor in order, the cursor to ask with next, whether more
/// entries follow, and when the hub signed it. A provider that verified
/// the page records each delisting, stores [`next`](Self::next) durably
/// and asks again with it.
///
/// The page binds the provider and the cursor, so a page for another
/// provider or another cursor does not verify as the answer to a request.
/// Its issued at bounds how old a page a provider accepts, so a replayed
/// page can only delay delistings, never hide them for long.
///
/// As for every structure, an unverified page cannot be read:
///
/// ```compile_fail,E0599
/// use ws_protocol::SignedDelistPage;
///
/// fn peek(signed: &SignedDelistPage) {
///     let _ = signed.contents();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DelistPage {
    provider: ProviderId,
    after: u64,
    next: u64,
    issued_at: UnixTime,
    more: bool,
    content_ids: Vec<ContentId>,
    extensions: Vec<Extension>,
}

/// A delist page envelope that has not been verified.
pub type SignedDelistPage = Signed<DelistPage>;

/// A delist page whose signature, provider, cursor and age have been
/// verified.
pub type VerifiedDelistPage = Verified<DelistPage>;

impl DelistPage {
    /// Builds a page with no extensions.
    ///
    /// `after` is the cursor the page answers and `next` the cursor to ask
    /// with next: the sequence number of the last entry on the page, or
    /// `after` itself for an empty page.
    ///
    /// # Errors
    ///
    /// The checks that parsing makes, in the same order:
    /// [`Error::OverLimit`] for more than [`MAX_DELIST_PAGE`]
    /// content ids, [`Error::Malformed`] for no content ids with `more`
    /// set, for an empty page whose `next` is not `after`, for a page with
    /// content ids whose `next` is below `after` plus their number, and for
    /// a content id listed twice.
    pub fn new(
        provider: ProviderId,
        after: u64,
        next: u64,
        issued_at: UnixTime,
        more: bool,
        content_ids: Vec<ContentId>,
    ) -> Result<Self, Error> {
        check_head(after, next, more, content_ids.len())?;
        let mut seen = HashSet::with_capacity(content_ids.len());
        if !content_ids.iter().all(|id| seen.insert(*id)) {
            return Err(Error::Malformed);
        }
        Ok(Self {
            provider,
            after,
            next,
            issued_at,
            more,
            content_ids,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the page.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The only provider the page is for.
    pub fn provider(&self) -> ProviderId {
        self.provider
    }

    /// The cursor the page answers.
    pub fn after(&self) -> u64 {
        self.after
    }

    /// The cursor to ask with next.
    pub fn next(&self) -> u64 {
        self.next
    }

    /// When the hub signed the page, by its clock.
    pub fn issued_at(&self) -> UnixTime {
        self.issued_at
    }

    /// Whether more entries follow this page.
    pub fn more(&self) -> bool {
        self.more
    }

    /// The delisted content ids, in the order of their sequence numbers.
    pub fn content_ids(&self) -> &[ContentId] {
        &self.content_ids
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
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN), which no page
    /// within [`MAX_DELIST_PAGE`] is.
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Signs the page with the hub grant key.
    ///
    /// # Errors
    ///
    /// As for [`Manifest::sign`](crate::Manifest::sign).
    pub fn sign(&self, key: &SigningKey) -> Result<SignedDelistPage, Error> {
        envelope::sign(self, key)
    }
}

/// The checks on the count, the more flag and the cursors, in the order of
/// section 16 of the storage protocol.
fn check_head(after: u64, next: u64, more: bool, count: usize) -> Result<(), Error> {
    if count > MAX_DELIST_PAGE {
        return Err(Error::OverLimit);
    }
    if count == 0 && more {
        return Err(Error::Malformed);
    }
    // Every entry on the page has its own sequence number above `after`,
    // and `next` is the last of them, so `next - after` is at least the
    // count. An empty page leaves the cursor where it was.
    let moves_on = if count == 0 {
        next == after
    } else {
        next.checked_sub(after)
            .is_some_and(|gap| gap >= count as u64)
    };
    if moves_on {
        Ok(())
    } else {
        Err(Error::Malformed)
    }
}

impl Sealed for DelistPage {}

impl Codec for DelistPage {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(DELIST_PAGE_VERSION);
        w.bytes(self.provider.as_bytes());
        w.u64(self.after);
        w.u64(self.next);
        w.u64(self.issued_at.as_secs());
        w.u8(u8::from(self.more));
        w.u16(narrow(self.content_ids.len())?);
        for id in &self.content_ids {
            id.write(w);
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != DELIST_PAGE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let provider = ProviderId::from_bytes(r.array()?);
        let after = r.u64()?;
        let next = r.u64()?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let more = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Malformed),
        };
        let count = usize::from(r.u16()?);
        check_head(after, next, more, count)?;
        let mut content_ids = Vec::with_capacity(count);
        let mut seen = HashSet::with_capacity(count);
        for _ in 0..count {
            let id = ContentId::read(&mut r)?;
            if !seen.insert(id) {
                return Err(Error::Malformed);
            }
            content_ids.push(id);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            provider,
            after,
            next,
            issued_at,
            more,
            content_ids,
            extensions,
        })
    }
}

impl Structure for DelistPage {
    const STRUCTURE_TYPE: StructureType = StructureType::DelistPage;
}

impl Signed<DelistPage> {
    /// Verifies the envelope against the hub grant key, parses the page,
    /// and checks that it answers the request of `this_provider` for the
    /// delistings after `after`, and is fresh at `now`.
    ///
    /// A provider accepts a page while `issued_at - skew <= now <
    /// issued_at + age + skew`, with the skew [`MAX_CLOCK_SKEW_SECS`] and
    /// the age [`MAX_DELIST_PAGE_AGE_SECS`]. `now` is the provider clock.
    /// A provider that gets a page that is too old asks again. Section 16
    /// of the specification gives the steps.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors of
    /// [`Signed::<Manifest>::verify`](crate::SignedManifest::verify), then in
    /// this order: [`Error::WrongProvider`], [`Error::CursorMismatch`] if
    /// the page answers another cursor, [`Error::NotYetValid`], and
    /// [`Error::Expired`] if the page is too old.
    pub fn verify(
        &self,
        hub_grant_key: &VerifyingKey,
        this_provider: &ProviderId,
        after: u64,
        now: UnixTime,
    ) -> Result<VerifiedDelistPage, Error> {
        let page = envelope::open(self, hub_grant_key)?;
        if page.provider != *this_provider {
            return Err(Error::WrongProvider);
        }
        if page.after != after {
            return Err(Error::CursorMismatch);
        }
        check_not_future(page.issued_at, now)?;
        let fresh_until = page
            .issued_at
            .saturating_add(MAX_DELIST_PAGE_AGE_SECS + MAX_CLOCK_SKEW_SECS);
        if now >= fresh_until {
            return Err(Error::Expired);
        }
        Ok(Verified::new(self.clone(), page))
    }
}

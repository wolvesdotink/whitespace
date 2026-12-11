//! Pages of the delist list the hub keeps for each provider.

use std::collections::HashSet;

use crate::{
    ContentId, Error,
    codec::{Reader, Writer, narrow},
    limits::MAX_DELIST_PAGE,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The delist page version this crate reads and writes.
pub const DELIST_PAGE_VERSION: u8 = 1;

/// One page of the content ids the hub delisted for a provider, section 7
/// of `docs/protocol/storage-http.md`.
///
/// The hub numbers its delistings. A provider asks for the delistings
/// after a cursor, starting at 0, delists each content id of the page,
/// stores [`next`](Self::next) durably, and asks again with it while
/// [`more`](Self::more) is set. Delisting a content id twice changes
/// nothing, so a provider that loses its cursor starts again at 0.
///
/// A page is not signed. Section 7.3 of the HTTP document states what
/// that means.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DelistPage {
    next: u64,
    more: bool,
    content_ids: Vec<ContentId>,
    extensions: Vec<Extension>,
}

impl DelistPage {
    /// A page with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] for more than [`MAX_DELIST_PAGE`] content ids,
    /// and [`Error::Malformed`] for a content id listed twice, or for no
    /// content ids with `more` set.
    pub fn new(next: u64, more: bool, content_ids: Vec<ContentId>) -> Result<Self, Error> {
        if content_ids.len() > MAX_DELIST_PAGE {
            return Err(Error::OverLimit);
        }
        if more && content_ids.is_empty() {
            return Err(Error::Malformed);
        }
        let mut seen = HashSet::with_capacity(content_ids.len());
        if !content_ids.iter().all(|id| seen.insert(*id)) {
            return Err(Error::Malformed);
        }
        Ok(Self {
            next,
            more,
            content_ids,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// Parses a page.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::UnknownVersion`]; [`Error::Malformed`] for a
    /// more flag other than 0 or 1; [`Error::OverLimit`] for more than
    /// [`MAX_DELIST_PAGE`] content ids; [`Error::Malformed`] for a count of
    /// 0 with the more flag set; for each content id
    /// [`Error::UnsupportedAlgorithm`] for another hash algorithm and
    /// [`Error::Malformed`] for one equal to an earlier one; then the
    /// errors of the extension list, and [`Error::Malformed`] for truncated
    /// input or trailing bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != DELIST_PAGE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let next = r.u64()?;
        let more = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Malformed),
        };
        let count = usize::from(r.u16()?);
        if count > MAX_DELIST_PAGE {
            return Err(Error::OverLimit);
        }
        if more && count == 0 {
            return Err(Error::Malformed);
        }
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
            next,
            more,
            content_ids,
            extensions,
        })
    }

    /// The encoded page.
    ///
    /// # Errors
    ///
    /// None for a value this crate built or parsed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        w.u8(DELIST_PAGE_VERSION);
        w.u64(self.next);
        w.u8(u8::from(self.more));
        w.u16(narrow(self.content_ids.len())?);
        for id in &self.content_ids {
            id.write(&mut w);
        }
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }

    /// The cursor to ask with next.
    pub fn next(&self) -> u64 {
        self.next
    }

    /// Whether the hub has more delistings after this page.
    pub fn more(&self) -> bool {
        self.more
    }

    /// The delisted content ids, in the order the hub delisted them.
    pub fn content_ids(&self) -> &[ContentId] {
        &self.content_ids
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// Checks that this page can answer a request for the delistings after
    /// `after`: its cursor does not go back, and moves on if the page lists
    /// anything. A provider that skips this check can be kept asking for
    /// the same page forever.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if [`next`](Self::next) is below `after`, or
    /// equals it while the page lists content ids.
    pub fn check_after(&self, after: u64) -> Result<(), Error> {
        if self.next < after || (self.next == after && !self.content_ids.is_empty()) {
            return Err(Error::Malformed);
        }
        Ok(())
    }
}

//! The pictures of pages: of people, organisations and projects. The media
//! module holds them, the modules of the pages name them in their answers,
//! and the moderation module withholds them.

use std::any::Any;
use std::collections::HashMap;

use sqlx::PgConnection;
use ws_protocol::{AccountId, ContentId};

use crate::{AppState, LookupError, LookupFuture};

/// The picture a page has now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldPicture {
    /// The page. An account's page has the id of the account.
    pub page: AccountId,
    /// The content id of the picture.
    pub picture: ContentId,
    /// When it was set, by the hub clock, in seconds since the Unix epoch.
    pub set_at: i64,
    /// A case whose decision removed it, so that nobody is shown it.
    pub removed_by: Option<[u8; 16]>,
}

/// The pictures of pages. The media module implements it, on the caller's
/// connection, inside the caller's transaction. It knows nothing of a page but
/// its id, so whether the page itself is shown is the caller's question.
pub trait PagePictures: Any + Send + Sync + 'static {
    /// The picture of each of `pages` that has one, also a removed one, in no
    /// particular order. Locks nothing.
    fn held<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        pages: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<HeldPicture>>;

    /// The picture `page` shows, unless a decision removed it. It stays the
    /// picture of the page until the caller's transaction ends.
    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
    ) -> LookupFuture<'a, Option<HeldPicture>>;

    /// Withholds `picture` for the case `case_id` if it still is the picture of
    /// `page`, and refuses the same bytes for that page from then on. Returns
    /// whether it was.
    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        picture: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool>;

    /// Takes back what [`withhold`](Self::withhold) did for `case_id`. A
    /// picture that was replaced since does not come back.
    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        page: &'a AccountId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// Ends the picture of `page`, which its owner removed or which goes with
    /// the page. The bytes stay for a case that needs them.
    fn end<'a>(&'a self, conn: &'a mut PgConnection, page: &'a AccountId) -> LookupFuture<'a, ()>;

    /// Keeps the bytes of `picture` for `case_id` until
    /// [`MediaDelisting::release_media`](crate::MediaDelisting::release_media).
    fn keep<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        picture: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()>;

    /// The bytes of `picture` for a moderator who reads a case about it, or
    /// `None` once the hub holds them no more.
    fn for_case<'a>(
        &'a self,
        state: &'a AppState,
        picture: ContentId,
    ) -> LookupFuture<'a, Option<Vec<u8>>>;
}

/// The content id of the picture each of `pages` shows, as the answers name it.
/// A picture that a decision removed is left out, and so is every one of an app
/// without [`PagePictures`].
///
/// # Errors
///
/// Those of [`PagePictures::held`].
pub async fn shown_pictures(
    state: &AppState,
    conn: &mut PgConnection,
    pages: &[AccountId],
) -> Result<HashMap<AccountId, String>, LookupError> {
    let held = match state.page_pictures() {
        Some(pictures) if !pages.is_empty() => pictures.held(conn, pages).await?,
        _ => Vec::new(),
    };
    let shown = held.into_iter().filter(|held| held.removed_by.is_none());
    Ok(shown
        .map(|held| (held.page, held.picture.to_text()))
        .collect())
}

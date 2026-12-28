//! The small preview of a photo on somebody's own computer, for readers: what
//! an app shows while that computer is slow or silent. The hub holds it since
//! the scan (`store/previews.rs`), so nobody asks the computer.
//!
//! Who reads the post or the story gets the preview, by the same question as
//! at the [relay](crate::relay), and each time anew.

use ws_core::AppState;
use ws_protocol::ContentId;

use crate::error::Failure;
use crate::hosted::HostedMedia;
use crate::relay::{Viewer, not_found, shown_manifest};
use crate::store::previews;

/// The preview, a WebP, of the photo `photo` of the post or the story
/// `content` for `viewer`.
pub(crate) async fn preview(
    state: &AppState,
    hosted: &HostedMedia,
    content: ContentId,
    photo: ContentId,
    viewer: Viewer,
) -> Result<Vec<u8>, Failure> {
    let mut conn = state.pool().acquire().await?;
    let (_, manifest) = shown_manifest(state, &mut conn, &content, &viewer).await?;
    if crate::withheld(&mut conn, photo).await? {
        return Err(not_found());
    }
    drop(conn);
    let preview = previews::of_manifest(state.pool(), hosted, &manifest, &photo).await?;
    preview.ok_or_else(not_found)
}

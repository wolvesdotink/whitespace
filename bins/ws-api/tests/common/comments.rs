//! Comments with the real collaborators: signed comments of a device, and
//! a review round with a stand-in reviewer that passes every comment.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use ws_core::{CommentReviewer, ReviewFuture, ReviewInput, Verdict};
use ws_protocol::ContentId;
use ws_protocol::comment::Comment;

use super::Reply;
use super::devices::{Device, Setup, now};

/// A reviewer that passes every comment.
pub struct PassingReviewer;

impl CommentReviewer for PassingReviewer {
    fn review<'a>(&'a self, _input: &'a ReviewInput) -> ReviewFuture<'a> {
        Box::pin(async { Ok(Verdict::Pass) })
    }
}

/// A comment of `device` on `post`, signed now.
pub fn comment(device: &Device, post: &str, text: &str) -> Vec<u8> {
    let post = ContentId::from_text(post).unwrap_or_else(|err| panic!("{err}"));
    Comment::new(device.account, post, now(), text)
        .and_then(|comment| comment.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

/// The id of a signed comment.
pub fn comment_id(envelope: &[u8]) -> String {
    ContentId::of(envelope).to_text()
}

/// Sends `envelope` as `device`.
pub async fn send(setup: &Setup, device: &Device, envelope: &[u8]) -> Reply {
    let body = json!({"comment": URL_SAFE_NO_PAD.encode(envelope)}).to_string();
    let path = format!("/comments/{}", comment_id(envelope));
    setup.send(setup.signed(device, "PUT", &path, &body)).await
}

/// One review round, as the worker runs it, with [`PassingReviewer`].
pub async fn review(setup: &Setup) -> ws_comments::Round {
    let state = setup.state.clone().with_comment_reviewer(PassingReviewer);
    ws_comments::review_round(&state)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

//! Posts, stories and comments: a payload after its structure code. The hub
//! reads each before it checks the signature, so none has to be right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ws_fuzz::unsigned_envelope;
use ws_protocol::StructureType;
use ws_protocol::comment::SignedComment;
use ws_protocol::post::SignedPost;
use ws_protocol::story::SignedStory;

fuzz_target!(|data: &[u8]| {
    let Some((&code, payload)) = data.split_first() else {
        return;
    };
    let mut envelope = unsigned_envelope(code, &[0; 32], payload);
    // The tag and the length of an ML-DSA-65 signature.
    envelope.push(0x32);
    envelope.resize(envelope.len() + 3309, 0);
    if code == StructureType::Story.code() {
        let _ = SignedStory::from_bytes(&envelope).map(|story| story.unverified_content());
    } else if code == StructureType::Comment.code() {
        let _ = SignedComment::from_bytes(&envelope).map(|comment| comment.read_stored());
    } else if let Ok(Ok(post)) = SignedPost::from_bytes(&envelope).map(|post| post.read_stored()) {
        let _ = post.check_publishable(None);
    }
});

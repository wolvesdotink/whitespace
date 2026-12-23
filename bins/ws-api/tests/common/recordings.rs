//! Videos and files of sound as the client core makes them for a post or a
//! story.

use std::cell::RefCell;
use std::num::{NonZeroU16, NonZeroU32};

use ws_ffi::{CleanFile, CopyHost, clean_sound, clean_video};
use ws_protocol::ContentId;
use ws_protocol::post::{AudioBlock, Block, VideoBlock};

/// The files of a phone: the recording, and its clean copy.
struct Files<'a>(&'a [u8], RefCell<Vec<u8>>);

impl CopyHost for Files<'_> {
    fn source_len(&self) -> u64 {
        u64::try_from(self.0.len()).unwrap_or(0)
    }

    fn read_source(&self, offset: u64, length: u32) -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(length).ok()?)?;
        self.0.get(start..end).map(<[u8]>::to_vec)
    }

    fn write_copy(&self, piece: &[u8]) -> bool {
        self.1.borrow_mut().extend_from_slice(piece);
        true
    }
}

fn millis(file: &CleanFile) -> NonZeroU32 {
    let millis = u32::try_from(file.duration_millis).unwrap_or(0);
    NonZeroU32::new(millis).unwrap_or(NonZeroU32::MIN)
}

/// The clean copy of a video and its block, with `poster`.
pub fn video(recording: &[u8], poster: &[u8]) -> (Vec<u8>, VideoBlock) {
    let files = Files(recording, RefCell::default());
    let made = clean_video(&files, 600).unwrap_or_else(|err| panic!("{err:?}"));
    let size = [made.width, made.height].map(|side| {
        let side = u16::try_from(side).unwrap_or(0);
        NonZeroU16::new(side).unwrap_or(NonZeroU16::MIN)
    });
    let copy = files.1.into_inner();
    let (original, poster) = (ContentId::of(&copy), ContentId::of(poster));
    let block = VideoBlock::new(original, size, millis(&made.file), Some(poster), "Rain.");
    (copy, block.unwrap_or_else(|err| panic!("{err}")))
}

/// The clean copy of a file of sound and its block.
pub fn sound(recording: &[u8]) -> (Vec<u8>, Block) {
    let files = Files(recording, RefCell::default());
    let made = clean_sound(&files).unwrap_or_else(|err| panic!("{err:?}"));
    let copy = files.1.into_inner();
    let block = AudioBlock::new(ContentId::of(&copy), millis(&made), "Rain");
    let block = block.unwrap_or_else(|err| panic!("{err}"));
    (copy, Block::Audio(block))
}

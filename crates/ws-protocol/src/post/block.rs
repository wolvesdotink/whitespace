//! Blocks: the typed parts of a post, in order.

use core::num::{NonZeroU16, NonZeroU32};

use crate::{
    ContentId, Error, MediaType,
    codec::{Reader, Writer, narrow},
    limits::MAX_PAYLOAD_LEN,
    object::{Extension, normalize_extensions, read_block_extensions, write_extensions},
    post::text::{check_format, read_text},
};

/// The type code of a text block.
pub const TEXT_BLOCK: u16 = 1;

/// The type code of an image block.
pub const IMAGE_BLOCK: u16 = 2;

/// The type code of a video block.
pub const VIDEO_BLOCK: u16 = 3;

/// The type code of an audio block.
pub const AUDIO_BLOCK: u16 = 4;

/// One block of a post.
///
/// A reader turns every block this version defines into the variant of its
/// type. Every other block becomes [`Block::Unsupported`]: a block of a
/// type this version does not know, or a block of a known type that uses a
/// value this version does not know. An unsupported block is kept byte for
/// byte, so the signature still verifies, and a viewer shows a neutral
/// fallback card in its place, as it does for a video or an audio block it
/// has no player for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Block {
    /// Plain text.
    Text(TextBlock),
    /// One image, an original of the post's media manifest.
    Image(ImageBlock),
    /// One video with its poster, both originals of the post's media
    /// manifest.
    Video(VideoBlock),
    /// One sound recording with its title and cover, originals of the
    /// post's media manifest.
    Audio(AudioBlock),
    /// A block this version cannot show.
    Unsupported(UnsupportedBlock),
}

impl Block {
    /// The type code of the block.
    pub fn kind(&self) -> u16 {
        match self {
            Self::Text(_) => TEXT_BLOCK,
            Self::Image(_) => IMAGE_BLOCK,
            Self::Video(_) => VIDEO_BLOCK,
            Self::Audio(_) => AUDIO_BLOCK,
            Self::Unsupported(block) => block.kind,
        }
    }

    /// Whether this version defines the block and every value it uses.
    pub fn is_supported(&self) -> bool {
        !matches!(self, Self::Unsupported(_))
    }

    /// The originals the block names, each with what the block shows it as.
    /// A text block and an unsupported block name none.
    pub(crate) fn originals(&self) -> impl Iterator<Item = (ContentId, MediaUse)> {
        let image = |id| Some((id, MediaUse::Image));
        let (medium, picture) = match self {
            Self::Text(_) | Self::Unsupported(_) => (None, None),
            Self::Image(block) => (None, image(block.original)),
            Self::Video(block) => (
                Some((block.original, MediaUse::Video)),
                block.poster.and_then(image),
            ),
            Self::Audio(block) => (
                Some((block.original, MediaUse::Audio)),
                block.cover().map(|id| (id, MediaUse::Cover)),
            ),
        };
        medium.into_iter().chain(picture)
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let kind = r.u16()?;
        if kind == 0 {
            return Err(Error::Malformed);
        }
        let len = usize::try_from(r.u32()?).map_err(|_| Error::Malformed)?;
        let body = r.bytes(len)?;
        read_body(kind, body)
    }

    pub(crate) fn write(&self, w: &mut Writer) -> Result<(), Error> {
        let body = match self {
            Self::Text(block) => block.body()?,
            Self::Image(block) => block.body()?,
            Self::Video(block) => block.body()?,
            Self::Audio(block) => block.body()?,
            Self::Unsupported(block) => block.body.to_vec(),
        };
        w.u16(self.kind());
        w.u32(narrow(body.len())?);
        w.bytes(&body);
        Ok(())
    }
}

/// What a block shows an original as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaUse {
    /// An image or the poster of a video.
    Image,
    /// The cover of a recording, which other recordings may share.
    Cover,
    /// The video of a video block.
    Video,
    /// The recording of an audio block.
    Audio,
}

impl MediaUse {
    /// Whether an original of `media_type` can be shown this way. Section
    /// 10.2 of the specification.
    pub(crate) fn takes(self, media_type: MediaType) -> bool {
        match self {
            Self::Image | Self::Cover => media_type.is_image(),
            Self::Video => matches!(media_type, MediaType::Mp4 | MediaType::QuickTime),
            Self::Audio => media_type == MediaType::AudioMp4,
        }
    }
}

/// Reads a text with its length: a 16-bit count of bytes, then the text,
/// which must pass the format rule.
fn read_sized_text(r: &mut Reader<'_>) -> Result<Box<str>, Error> {
    let len = usize::from(r.u16()?);
    read_text(r.bytes(len)?)
}

fn write_sized_text(text: &str, w: &mut Writer) -> Result<(), Error> {
    w.u16(narrow(text.len())?);
    w.bytes(text.as_bytes());
    Ok(())
}

/// Reads the width or the height of a video in pixels, which is never 0.
fn read_side(r: &mut Reader<'_>) -> Result<NonZeroU16, Error> {
    NonZeroU16::new(r.u16()?).ok_or(Error::Malformed)
}

/// Reads a duration in milliseconds, which is never 0.
fn read_duration(r: &mut Reader<'_>) -> Result<NonZeroU32, Error> {
    NonZeroU32::new(r.u32()?).ok_or(Error::Malformed)
}

/// Parses the body of a block of type `kind`.
fn read_body(kind: u16, body: &[u8]) -> Result<Block, Error> {
    let unsupported = || {
        Block::Unsupported(UnsupportedBlock {
            kind,
            body: body.into(),
        })
    };
    match kind {
        TEXT_BLOCK => {
            let mut r = Reader::new(body);
            let text = read_sized_text(&mut r)?;
            if text.is_empty() {
                return Err(Error::Malformed);
            }
            let (extensions, critical) = read_block_extensions(&mut r)?;
            r.finish()?;
            if critical {
                return Ok(unsupported());
            }
            Ok(Block::Text(TextBlock { text, extensions }))
        }
        IMAGE_BLOCK => {
            let mut r = Reader::new(body);
            let original = ContentId::read(&mut r)?;
            let aspect_ratio = AspectRatio::from_code(r.u8()?)?;
            let alt_text = read_sized_text(&mut r)?;
            let (extensions, critical) = read_block_extensions(&mut r)?;
            r.finish()?;
            match aspect_ratio {
                Some(aspect_ratio) if !critical => Ok(Block::Image(ImageBlock {
                    original,
                    aspect_ratio,
                    alt_text,
                    extensions,
                })),
                _ => Ok(unsupported()),
            }
        }
        VIDEO_BLOCK => {
            let mut r = Reader::new(body);
            let original = ContentId::read(&mut r)?;
            let size = [read_side(&mut r)?, read_side(&mut r)?];
            let duration_ms = read_duration(&mut r)?;
            let poster = match r.u8()? {
                0 => None,
                1 => Some(ContentId::read(&mut r)?),
                _ => return Err(Error::Malformed),
            };
            let alt_text = read_sized_text(&mut r)?;
            let (extensions, critical) = read_block_extensions(&mut r)?;
            r.finish()?;
            if critical {
                return Ok(unsupported());
            }
            Ok(Block::Video(VideoBlock {
                original,
                size,
                duration_ms,
                poster,
                alt_text,
                extensions,
            }))
        }
        AUDIO_BLOCK => {
            let mut r = Reader::new(body);
            let original = ContentId::read(&mut r)?;
            let duration_ms = read_duration(&mut r)?;
            let title = read_sized_text(&mut r)?;
            if title.is_empty() {
                return Err(Error::Malformed);
            }
            let cover = match r.u8()? {
                0 => None,
                1 => Some((ContentId::read(&mut r)?, read_sized_text(&mut r)?)),
                _ => return Err(Error::Malformed),
            };
            let (extensions, critical) = read_block_extensions(&mut r)?;
            r.finish()?;
            if critical {
                return Ok(unsupported());
            }
            Ok(Block::Audio(AudioBlock {
                original,
                duration_ms,
                title,
                cover,
                extensions,
            }))
        }
        _ => Ok(unsupported()),
    }
}

/// A block of plain text.
///
/// Version 1 has no markup, no mentions and no links: a viewer shows the
/// text as it is, and makes no part of it a link.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextBlock {
    text: Box<str>,
    extensions: Vec<Extension>,
}

impl TextBlock {
    /// Builds a text block with no extensions.
    ///
    /// The text must pass the format rule, see
    /// [`is_refused_code_point`](crate::post::is_refused_code_point). The
    /// hub publishes it only if it also passes the publish rule, which
    /// [`Post::check_publishable`](crate::post::Post::check_publishable)
    /// checks, so the composer normalises the text to NFC and trims it
    /// before it builds the block.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for an empty text or a refused code point, and
    /// [`Error::OverLimit`] for a text longer than
    /// [`MAX_TEXT_LEN`](crate::limits::MAX_TEXT_LEN) bytes.
    pub fn new(text: &str) -> Result<Self, Error> {
        if text.is_empty() {
            return Err(Error::Malformed);
        }
        check_format(text)?;
        Ok(Self {
            text: text.into(),
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the block.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The extensions, sorted by type. All are optional.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    fn body(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        write_sized_text(&self.text, &mut w)?;
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }
}

/// The aspect ratio an image block is shown in. The composer
/// crops every image to one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AspectRatio {
    /// 1:1, code 1.
    Square,
    /// 4:5, portrait, code 2.
    Portrait4x5,
    /// 3:4, portrait, code 3.
    Portrait3x4,
    /// 9:16, portrait, code 4.
    Portrait9x16,
    /// 4:3, landscape, code 5.
    Landscape4x3,
    /// 16:9, landscape, code 6.
    Landscape16x9,
}

impl AspectRatio {
    /// Every aspect ratio of version 1, in code order.
    pub const ALL: [Self; 6] = [
        Self::Square,
        Self::Portrait4x5,
        Self::Portrait3x4,
        Self::Portrait9x16,
        Self::Landscape4x3,
        Self::Landscape16x9,
    ];

    /// The code of this aspect ratio.
    pub const fn code(self) -> u8 {
        match self {
            Self::Square => 1,
            Self::Portrait4x5 => 2,
            Self::Portrait3x4 => 3,
            Self::Portrait9x16 => 4,
            Self::Landscape4x3 => 5,
            Self::Landscape16x9 => 6,
        }
    }

    /// The aspect ratio for `code`, or `None` for a code this version does
    /// not know.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for code 0.
    pub const fn from_code(code: u8) -> Result<Option<Self>, Error> {
        Ok(Some(match code {
            0 => return Err(Error::Malformed),
            1 => Self::Square,
            2 => Self::Portrait4x5,
            3 => Self::Portrait3x4,
            4 => Self::Portrait9x16,
            5 => Self::Landscape4x3,
            6 => Self::Landscape16x9,
            _ => return Ok(None),
        }))
    }

    /// Width and height of the ratio, in lowest terms.
    pub const fn ratio(self) -> (u32, u32) {
        match self {
            Self::Square => (1, 1),
            Self::Portrait4x5 => (4, 5),
            Self::Portrait3x4 => (3, 4),
            Self::Portrait9x16 => (9, 16),
            Self::Landscape4x3 => (4, 3),
            Self::Landscape16x9 => (16, 9),
        }
    }

    /// Whether an image of `width` by `height` pixels has this aspect
    /// ratio, up to the rounding of one side to whole pixels: `2 * |width *
    /// b - height * a|` is at most the larger of `a` and `b`, for the ratio
    /// `a:b`. An image without pixels has no aspect ratio.
    pub const fn matches(self, width: u32, height: u32) -> bool {
        same_shape((width, height), self.ratio())
    }
}

/// Whether a picture of `width` by `height` pixels has the ratio `a:b`, by the
/// rule of [`AspectRatio::matches`].
const fn same_shape((width, height): (u32, u32), (a, b): (u32, u32)) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    // Two products of u32 values fit in u64, so neither check fails.
    let (Some(lhs), Some(rhs)) = (
        (width as u64).checked_mul(b as u64),
        (height as u64).checked_mul(a as u64),
    ) else {
        return false;
    };
    let max = if a > b { a } else { b };
    match lhs.abs_diff(rhs).checked_mul(2) {
        Some(twice) => twice <= max as u64,
        None => false,
    }
}

/// A block that shows one image: an original of the post's media
/// manifest, in a fixed aspect ratio, with an optional alt text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageBlock {
    original: ContentId,
    aspect_ratio: AspectRatio,
    alt_text: Box<str>,
    extensions: Vec<Extension>,
}

impl ImageBlock {
    /// Builds an image block with no extensions. An empty `alt_text` means
    /// none.
    ///
    /// # Errors
    ///
    /// As for [`TextBlock::new`] for the alt text, except that it may be
    /// empty.
    pub fn new(
        original: ContentId,
        aspect_ratio: AspectRatio,
        alt_text: &str,
    ) -> Result<Self, Error> {
        check_format(alt_text)?;
        Ok(Self {
            original,
            aspect_ratio,
            alt_text: alt_text.into(),
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the block.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The content id of the original in the post's manifest.
    pub fn original(&self) -> ContentId {
        self.original
    }

    /// The aspect ratio the image is shown in.
    pub fn aspect_ratio(&self) -> AspectRatio {
        self.aspect_ratio
    }

    /// The alt text, or `None` if the creator wrote none.
    pub fn alt_text(&self) -> Option<&str> {
        (!self.alt_text.is_empty()).then_some(&self.alt_text)
    }

    /// The extensions, sorted by type. All are optional.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    fn body(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        self.original.write(&mut w);
        w.u8(self.aspect_ratio.code());
        write_sized_text(&self.alt_text, &mut w)?;
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }
}

/// A block that shows one video: an original of the post's media manifest,
/// with its size, its duration, an optional poster and an optional alt text.
/// The poster is a second original of the same manifest, an image.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VideoBlock {
    original: ContentId,
    size: [NonZeroU16; 2],
    duration_ms: NonZeroU32,
    poster: Option<ContentId>,
    alt_text: Box<str>,
    extensions: Vec<Extension>,
}

impl VideoBlock {
    /// Builds a video block with no extensions. `size` is the width and the
    /// height the video is shown at. An empty `alt_text` means none.
    ///
    /// # Errors
    ///
    /// As for [`ImageBlock::new`], and [`Error::Malformed`] for a poster that
    /// is the video itself.
    pub fn new(
        original: ContentId,
        size: [NonZeroU16; 2],
        duration_ms: NonZeroU32,
        poster: Option<ContentId>,
        alt_text: &str,
    ) -> Result<Self, Error> {
        if poster == Some(original) {
            return Err(Error::Malformed);
        }
        check_format(alt_text)?;
        Ok(Self {
            original,
            size,
            duration_ms,
            poster,
            alt_text: alt_text.into(),
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the block.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The content id of the video in the post's manifest.
    pub fn original(&self) -> ContentId {
        self.original
    }

    /// The width and the height of the video in pixels, as it is shown.
    pub fn size(&self) -> [NonZeroU16; 2] {
        self.size
    }

    /// Whether a poster of `width` by `height` pixels has the shape of the
    /// video, up to the rounding of one side to whole pixels, as
    /// [`AspectRatio::matches`] has it.
    pub fn fits_poster(&self, width: u32, height: u32) -> bool {
        same_shape((width, height), self.shown_at())
    }

    /// Whether the video is as a hub publishes one: from 9:16 to 16:9, up to
    /// the rounding of one side to whole pixels. A viewer never asks.
    pub fn has_publishable_ratio(&self) -> bool {
        let (width, height) = self.shown_at();
        let (tall, wide) = (AspectRatio::Portrait9x16, AspectRatio::Landscape16x9);
        let between = width.saturating_mul(16) >= height.saturating_mul(9)
            && width.saturating_mul(9) <= height.saturating_mul(16);
        between || tall.matches(width, height) || wide.matches(width, height)
    }

    fn shown_at(&self) -> (u32, u32) {
        let [width, height] = self.size.map(|side| u32::from(side.get()));
        (width, height)
    }

    /// How long the video plays, in milliseconds, as the creator signed it.
    /// A viewer shows it until the player knows the file's own time, and
    /// never refuses or cuts a video because the two differ.
    pub fn duration_ms(&self) -> NonZeroU32 {
        self.duration_ms
    }

    /// The content id of the poster in the post's manifest, if the creator
    /// chose one.
    pub fn poster(&self) -> Option<ContentId> {
        self.poster
    }

    /// The alt text of the video, or `None` if the creator wrote none.
    pub fn alt_text(&self) -> Option<&str> {
        (!self.alt_text.is_empty()).then_some(&self.alt_text)
    }

    /// The extensions, sorted by type. All are optional.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    fn body(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        self.original.write(&mut w);
        for side in self.size {
            w.u16(side.get());
        }
        w.u32(self.duration_ms.get());
        match &self.poster {
            None => w.u8(0),
            Some(id) => {
                w.u8(1);
                id.write(&mut w);
            }
        }
        write_sized_text(&self.alt_text, &mut w)?;
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }
}

/// A block that plays one sound recording: an original of the post's media
/// manifest, with its duration, a title and an optional cover. The cover is
/// a second original of the same manifest, an image, with an optional alt
/// text of its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AudioBlock {
    original: ContentId,
    duration_ms: NonZeroU32,
    title: Box<str>,
    /// The cover and its alt text, empty for none.
    cover: Option<(ContentId, Box<str>)>,
    extensions: Vec<Extension>,
}

impl AudioBlock {
    /// Builds an audio block with no cover and no extensions.
    ///
    /// # Errors
    ///
    /// As for [`TextBlock::new`] for the title.
    pub fn new(original: ContentId, duration_ms: NonZeroU32, title: &str) -> Result<Self, Error> {
        if title.is_empty() {
            return Err(Error::Malformed);
        }
        check_format(title)?;
        Ok(Self {
            original,
            duration_ms,
            title: title.into(),
            cover: None,
            extensions: Vec::new(),
        })
    }

    /// Sets the cover and its alt text. An empty `alt_text` means none.
    ///
    /// # Errors
    ///
    /// As for [`ImageBlock::new`], and [`Error::Malformed`] for a cover that
    /// is the recording itself.
    pub fn with_cover(mut self, cover: ContentId, alt_text: &str) -> Result<Self, Error> {
        if cover == self.original {
            return Err(Error::Malformed);
        }
        check_format(alt_text)?;
        self.cover = Some((cover, alt_text.into()));
        Ok(self)
    }

    /// Replaces the extensions of the block.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The content id of the recording in the post's manifest.
    pub fn original(&self) -> ContentId {
        self.original
    }

    /// How long the recording plays, in milliseconds, as for
    /// [`VideoBlock::duration_ms`].
    pub fn duration_ms(&self) -> NonZeroU32 {
        self.duration_ms
    }

    /// The title, which is never empty.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The content id of the cover in the post's manifest, if the
    /// recording has one.
    pub fn cover(&self) -> Option<ContentId> {
        self.cover.as_ref().map(|(id, _)| *id)
    }

    /// The alt text of the cover, or `None` without a cover or if the
    /// creator wrote none.
    pub fn alt_text(&self) -> Option<&str> {
        let (_, alt_text) = self.cover.as_ref()?;
        (!alt_text.is_empty()).then_some(alt_text)
    }

    /// The extensions, sorted by type. All are optional.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    fn body(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        self.original.write(&mut w);
        w.u32(self.duration_ms.get());
        write_sized_text(&self.title, &mut w)?;
        match &self.cover {
            None => w.u8(0),
            Some((id, alt_text)) => {
                w.u8(1);
                id.write(&mut w);
                write_sized_text(alt_text, &mut w)?;
            }
        }
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }
}

/// A block this version cannot show, kept byte for byte.
///
/// Either its type is unknown, or it is a block of a known type with a
/// critical extension or an aspect ratio this version does not know. A
/// block of a known type is still parsed by its layout, and a block whose
/// body breaks that layout makes the whole post malformed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnsupportedBlock {
    kind: u16,
    body: Box<[u8]>,
}

impl UnsupportedBlock {
    /// Builds an unsupported block, for tests and for passing on a block
    /// unchanged.
    ///
    /// # Errors
    ///
    /// - [`Error::Malformed`] for type 0, and for a body of a known type
    ///   that this version can show: build that block with its own type.
    /// - The parse errors of the block's layout, for a known type.
    /// - [`Error::OverLimit`] for a body longer than
    ///   [`MAX_PAYLOAD_LEN`].
    pub fn new(kind: u16, body: &[u8]) -> Result<Self, Error> {
        if kind == 0 {
            return Err(Error::Malformed);
        }
        if body.len() > MAX_PAYLOAD_LEN {
            return Err(Error::OverLimit);
        }
        match read_body(kind, body)? {
            Block::Unsupported(block) => Ok(block),
            Block::Text(_) | Block::Image(_) | Block::Video(_) | Block::Audio(_) => {
                Err(Error::Malformed)
            }
        }
    }

    /// The type code.
    pub fn kind(&self) -> u16 {
        self.kind
    }

    /// The body bytes, exactly as signed.
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(bytes: &[u8]) -> Result<Block, Error> {
        let mut r = Reader::new(bytes);
        let block = Block::read(&mut r)?;
        r.finish()?;
        Ok(block)
    }

    fn encode(block: &Block) -> Vec<u8> {
        let mut w = Writer::new();
        block.write(&mut w).unwrap();
        w.into_vec()
    }

    #[test]
    fn text_block_layout() {
        let block = Block::Text(TextBlock::new("hi").unwrap());
        assert_eq!(encode(&block), [0, 1, 0, 0, 0, 5, 0, 2, b'h', b'i', 0]);
        assert_eq!(decode(&encode(&block)), Ok(block));
    }

    #[test]
    fn image_block_layout() {
        let id = ContentId::of(b"photo");
        let block = Block::Image(ImageBlock::new(id, AspectRatio::Portrait4x5, "").unwrap());
        let bytes = encode(&block);
        assert_eq!(&bytes[..6], [0, 2, 0, 0, 0, 33 + 1 + 2 + 1]);
        assert_eq!(&bytes[6..39], id.to_bytes());
        assert_eq!(&bytes[39..], [2, 0, 0, 0]);
        assert_eq!(decode(&bytes), Ok(block));
    }

    #[test]
    fn video_and_audio_bodies_end_with_their_extensions() {
        let id = ContentId::of;
        let (ms, size) = (NonZeroU32::MIN, [NonZeroU16::MIN; 2]);
        let video = VideoBlock::new(id(b"v"), size, ms, Some(id(b"p")), "alt").unwrap();
        let audio = AudioBlock::new(id(b"a"), ms, "title").unwrap();
        for block in [
            Block::Video(video),
            Block::Audio(audio.with_cover(id(b"c"), "alt").unwrap()),
        ] {
            let mut bytes = encode(&block);
            assert_eq!(decode(&bytes), Ok(block.clone()));
            bytes.push(0);
            let longer = read_body(block.kind(), &bytes[6..]);
            assert_eq!(longer, Err(Error::Malformed), "a byte after {block:?}");
        }
    }

    #[test]
    fn unknown_types_and_values_are_kept() {
        // An unknown type with any body.
        let bytes = [0, 9, 0, 0, 0, 3, 1, 2, 3];
        let block = decode(&bytes).unwrap();
        assert_eq!(block.kind(), 9);
        assert!(!block.is_supported());
        assert_eq!(encode(&block), bytes);
        // A text block with a critical extension.
        let bytes = [0, 1, 0, 0, 0, 8, 0, 1, b'x', 1, 0, 2, 0, 0];
        let block = decode(&bytes).unwrap();
        assert!(matches!(block, Block::Unsupported(_)));
        assert_eq!(encode(&block), bytes);
        // An image block with aspect ratio 7.
        let mut bytes = vec![0, 2, 0, 0, 0, 37];
        bytes.extend(ContentId::of(b"p").to_bytes());
        bytes.extend([7, 0, 0, 0]);
        let block = decode(&bytes).unwrap();
        assert!(matches!(block, Block::Unsupported(_)));
        assert_eq!(encode(&block), bytes);
    }

    #[test]
    fn known_types_must_follow_their_layout() {
        // Type 0.
        assert_eq!(decode(&[0, 0, 0, 0, 0, 0]), Err(Error::Malformed));
        // Length beyond the input.
        assert_eq!(decode(&[0, 9, 0, 0, 0, 4, 1]), Err(Error::Malformed));
        // Empty text.
        assert_eq!(decode(&[0, 1, 0, 0, 0, 3, 0, 0, 0]), Err(Error::Malformed));
        // A refused code point.
        assert_eq!(
            decode(&[0, 1, 0, 0, 0, 4, 0, 1, 0x1b, 0]),
            Err(Error::Malformed)
        );
        // A byte after the extension list, inside the block.
        assert_eq!(
            decode(&[0, 1, 0, 0, 0, 5, 0, 1, b'x', 0, 0]),
            Err(Error::Malformed)
        );
        // A critical extension does not excuse a broken extension list:
        // nine complete extensions, ascending, the first critical.
        let nine = |types: &[u16]| {
            let mut body = vec![0, 1, b'x', types.len() as u8];
            for kind in types {
                body.extend(kind.to_be_bytes());
                body.extend([0, 0]);
            }
            let mut block = vec![0, 1];
            block.extend((body.len() as u32).to_be_bytes());
            block.extend(body);
            block
        };
        assert_eq!(
            decode(&nine(&[2, 3, 5, 7, 9, 11, 13, 15, 17])),
            Err(Error::OverLimit)
        );
        assert!(matches!(
            decode(&nine(&[2, 3, 5, 7, 9, 11, 13, 15])),
            Ok(Block::Unsupported(_))
        ));
        // Complete extensions, duplicate or descending.
        assert_eq!(decode(&nine(&[5, 5])), Err(Error::Malformed));
        assert_eq!(decode(&nine(&[7, 5])), Err(Error::Malformed));
        assert!(matches!(decode(&nine(&[5, 7])), Ok(Block::Text(_))));
        // Aspect ratio 0 and an unknown hash algorithm.
        let mut bytes = vec![0, 2, 0, 0, 0, 37];
        bytes.extend(ContentId::of(b"p").to_bytes());
        bytes.extend([0, 0, 0, 0]);
        assert_eq!(decode(&bytes), Err(Error::Malformed));
        bytes[6] = 2;
        assert_eq!(decode(&bytes), Err(Error::UnsupportedAlgorithm));
    }

    #[test]
    fn unsupported_blocks_built_by_hand() {
        assert_eq!(UnsupportedBlock::new(0, b""), Err(Error::Malformed));
        assert!(UnsupportedBlock::new(9, b"anything").is_ok());
        // A text body this version shows is not unsupported.
        assert_eq!(
            UnsupportedBlock::new(TEXT_BLOCK, &[0, 1, b'x', 0]),
            Err(Error::Malformed)
        );
        assert_eq!(
            UnsupportedBlock::new(TEXT_BLOCK, &[0, 1, b'x']),
            Err(Error::Malformed)
        );
        assert!(UnsupportedBlock::new(TEXT_BLOCK, &[0, 1, b'x', 1, 0, 2, 0, 0]).is_ok());
    }

    #[test]
    fn aspect_ratios() {
        for (i, ratio) in AspectRatio::ALL.iter().enumerate() {
            assert_eq!(usize::from(ratio.code()), i + 1);
            assert_eq!(AspectRatio::from_code(ratio.code()), Ok(Some(*ratio)));
        }
        assert_eq!(AspectRatio::from_code(0), Err(Error::Malformed));
        assert_eq!(AspectRatio::from_code(7), Ok(None));
        let r = AspectRatio::Portrait4x5;
        assert!(r.matches(1080, 1350));
        assert!(r.matches(1081, 1351));
        assert!(!r.matches(1080, 1352));
        assert!(!r.matches(1350, 1080));
        assert!(!r.matches(0, 0));
        assert!(AspectRatio::Landscape16x9.matches(1920, 1080));
        assert!(AspectRatio::Landscape16x9.matches(1919, 1079));
        assert!(!AspectRatio::Landscape16x9.matches(1919, 1080));
        assert!(AspectRatio::Square.matches(u32::MAX, u32::MAX));
    }
}

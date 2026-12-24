//! Object entries: what a manifest or a derivation says about one object.

use core::num::NonZeroU16;

use crate::{
    ContentId, Error, ProviderId,
    codec::{Reader, Writer, narrow},
    limits::{
        MAX_EXTENSION_LEN, MAX_EXTENSIONS, MAX_HLS_PLAYLIST_SIZE, MAX_HLS_SEGMENT_SIZE,
        MAX_LOCATIONS, MAX_OBJECT_SIZE, MAX_PREVIEW_SIZE, MAX_RENDITION_SIZE,
    },
};

/// The media type of an object, as a registered code.
///
/// A code instead of a free-form string keeps types such as `text/html`
/// out of the protocol, so a provider never serves active content. Code 0
/// is invalid. Codes this version does not know parse as
/// [`MediaType::Unknown`]: viewers skip such objects, and providers refuse
/// grants for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaType {
    /// `image/jpeg`, code 1.
    Jpeg,
    /// `image/png`, code 2.
    Png,
    /// `image/webp`, code 3.
    Webp,
    /// `image/avif`, code 4.
    Avif,
    /// `image/heic`, code 5.
    Heic,
    /// `video/mp4`, code 16. Also used for fragmented MP4 HLS segments.
    Mp4,
    /// `video/quicktime`, code 17.
    QuickTime,
    /// `video/mp2t`, code 18, for MPEG-TS HLS segments.
    Mp2t,
    /// `application/vnd.apple.mpegurl`, code 19, for HLS playlists.
    HlsPlaylist,
    /// `audio/mp4`, code 20: a file of sound alone. Also used for the
    /// fragmented MP4 HLS segments of one.
    AudioMp4,
    /// `application/octet-stream`, code 32: the sealed attachment of a private
    /// message. Its type travels inside the message. No manifest lists one.
    Sealed,
    /// A code this version does not know. Never 0 and never a known code.
    Unknown(u16),
}

impl MediaType {
    /// The code of this media type.
    pub const fn code(self) -> u16 {
        match self {
            Self::Jpeg => 1,
            Self::Png => 2,
            Self::Webp => 3,
            Self::Avif => 4,
            Self::Heic => 5,
            Self::Mp4 => 16,
            Self::QuickTime => 17,
            Self::Mp2t => 18,
            Self::HlsPlaylist => 19,
            Self::AudioMp4 => 20,
            Self::Sealed => 32,
            Self::Unknown(code) => code,
        }
    }

    /// The media type for `code`.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for code 0.
    pub const fn from_code(code: u16) -> Result<Self, Error> {
        Ok(match code {
            0 => return Err(Error::Malformed),
            1 => Self::Jpeg,
            2 => Self::Png,
            3 => Self::Webp,
            4 => Self::Avif,
            5 => Self::Heic,
            16 => Self::Mp4,
            17 => Self::QuickTime,
            18 => Self::Mp2t,
            19 => Self::HlsPlaylist,
            20 => Self::AudioMp4,
            32 => Self::Sealed,
            other => Self::Unknown(other),
        })
    }

    /// The MIME type string, or `None` for an unknown code.
    pub const fn mime(self) -> Option<&'static str> {
        Some(match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Avif => "image/avif",
            Self::Heic => "image/heic",
            Self::Mp4 => "video/mp4",
            Self::QuickTime => "video/quicktime",
            Self::Mp2t => "video/mp2t",
            Self::HlsPlaylist => "application/vnd.apple.mpegurl",
            Self::AudioMp4 => "audio/mp4",
            Self::Sealed => "application/octet-stream",
            Self::Unknown(_) => return None,
        })
    }

    /// Whether this version knows the code.
    pub const fn is_known(self) -> bool {
        !matches!(self, Self::Unknown(_))
    }

    /// Whether this is one of the image types of section 7.1: the types an
    /// image block of a post may name (posts protocol section 10).
    pub const fn is_image(self) -> bool {
        matches!(
            self,
            Self::Jpeg | Self::Png | Self::Webp | Self::Avif | Self::Heic
        )
    }
}

/// What an object is for within a post.
///
/// Code 0 is invalid. Codes this version does not know parse as
/// [`ObjectRole::Unknown`], and viewers skip such objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectRole {
    /// The file the creator uploaded, code 1. Only a creator's manifest
    /// lists originals.
    Original,
    /// A resized image or a re-encoded video, code 2.
    Rendition,
    /// A small image shown while the real media loads, code 3.
    Preview,
    /// An HLS playlist, code 4.
    HlsPlaylist,
    /// One HLS media segment, code 5.
    HlsSegment,
    /// A code this version does not know. Never 0 and never a known code.
    Unknown(u8),
}

impl ObjectRole {
    /// The code of this role.
    pub const fn code(self) -> u8 {
        match self {
            Self::Original => 1,
            Self::Rendition => 2,
            Self::Preview => 3,
            Self::HlsPlaylist => 4,
            Self::HlsSegment => 5,
            Self::Unknown(code) => code,
        }
    }

    /// The role for `code`.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for code 0.
    pub const fn from_code(code: u8) -> Result<Self, Error> {
        Ok(match code {
            0 => return Err(Error::Malformed),
            1 => Self::Original,
            2 => Self::Rendition,
            3 => Self::Preview,
            4 => Self::HlsPlaylist,
            5 => Self::HlsSegment,
            other => Self::Unknown(other),
        })
    }

    /// The largest object size this role allows, in bytes.
    pub const fn max_size(self) -> u64 {
        match self {
            Self::Original | Self::Unknown(_) => MAX_OBJECT_SIZE,
            Self::Rendition => MAX_RENDITION_SIZE,
            Self::Preview => MAX_PREVIEW_SIZE,
            Self::HlsPlaylist => MAX_HLS_PLAYLIST_SIZE,
            Self::HlsSegment => MAX_HLS_SEGMENT_SIZE,
        }
    }

    /// Whether this version knows the code.
    pub const fn is_known(self) -> bool {
        !matches!(self, Self::Unknown(_))
    }
}

/// An optional field added by a later revision of the protocol.
///
/// An extension is a 16-bit type and a value of at most
/// [`MAX_EXTENSION_LEN`] bytes. An even type is critical: a parser that does
/// not know it must reject the whole structure. An odd type is optional: a
/// parser that does not know it keeps it, and it stays covered by the
/// signature. The types this version knows are read into fields of their
/// structure, as the words of a [`Story`](crate::story::Story) and the pixel
/// size of a rendition, see [`ObjectEntry::pixel_size`]: a critical one here is
/// unknown, and [`Extension::new`] refuses to build one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Extension {
    kind: u16,
    value: Box<[u8]>,
}

impl Extension {
    /// Builds an optional extension.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownCriticalExtension`] if `kind` is even, and
    /// [`Error::OverLimit`] if `value` is longer than [`MAX_EXTENSION_LEN`].
    pub fn new(kind: u16, value: &[u8]) -> Result<Self, Error> {
        if is_critical(kind) {
            return Err(Error::UnknownCriticalExtension);
        }
        if value.len() > MAX_EXTENSION_LEN {
            return Err(Error::OverLimit);
        }
        Ok(Self {
            kind,
            value: value.into(),
        })
    }

    /// An extension of a type its structure knows, critical or not. `value`
    /// must keep to [`MAX_EXTENSION_LEN`], or it cannot be read again.
    pub(crate) fn of_known_type(kind: u16, value: &[u8]) -> Self {
        Self {
            kind,
            value: value.into(),
        }
    }

    /// The extension type.
    pub fn kind(&self) -> u16 {
        self.kind
    }

    /// The value bytes.
    pub fn value(&self) -> &[u8] {
        &self.value
    }
}

/// The extension type of an object entry that holds a pixel size: width and
/// height, a `u16` each (section 7.4).
const PIXEL_SIZE: u16 = 1;

const fn is_critical(kind: u16) -> bool {
    kind.is_multiple_of(2)
}

/// Sorts extensions by type and checks the limits, for constructors.
pub(crate) fn normalize_extensions(mut list: Vec<Extension>) -> Result<Vec<Extension>, Error> {
    if list.len() > MAX_EXTENSIONS {
        return Err(Error::OverLimit);
    }
    list.sort_by_key(Extension::kind);
    if list.array_windows().any(|[a, b]| a.kind == b.kind) {
        return Err(Error::Malformed);
    }
    Ok(list)
}

pub(crate) fn read_extensions(r: &mut Reader<'_>) -> Result<Vec<Extension>, Error> {
    read_extensions_beside(r, &[])
}

/// As [`read_extensions`], for a structure that knows the critical types
/// `known` and takes them out of the list itself.
pub(crate) fn read_extensions_beside(
    r: &mut Reader<'_>,
    known: &[u16],
) -> Result<Vec<Extension>, Error> {
    let (list, _) = read_extension_list(r, |kind| !known.contains(&kind))?;
    Ok(list)
}

/// Reads an extension list that may hold critical extensions this version
/// does not know, as a block of a post may. Returns the list and whether it
/// holds such an extension. Every other rule is that of
/// [`read_extensions`].
pub(crate) fn read_block_extensions(r: &mut Reader<'_>) -> Result<(Vec<Extension>, bool), Error> {
    read_extension_list(r, |_| false)
}

/// Reads an extension list. A critical extension of a type that `refuses` is
/// an error. Any other is kept and reported.
fn read_extension_list(
    r: &mut Reader<'_>,
    refuses: impl Fn(u16) -> bool,
) -> Result<(Vec<Extension>, bool), Error> {
    let count = usize::from(r.u8()?);
    if count > MAX_EXTENSIONS {
        return Err(Error::OverLimit);
    }
    let mut list: Vec<Extension> = Vec::with_capacity(count);
    let mut critical = false;
    for _ in 0..count {
        let kind = r.u16()?;
        if list.last().is_some_and(|previous| previous.kind >= kind) {
            return Err(Error::Malformed);
        }
        if is_critical(kind) {
            if refuses(kind) {
                return Err(Error::UnknownCriticalExtension);
            }
            critical = true;
        }
        let len = usize::from(r.u16()?);
        if len > MAX_EXTENSION_LEN {
            return Err(Error::OverLimit);
        }
        list.push(Extension {
            kind,
            value: r.bytes(len)?.into(),
        });
    }
    Ok((list, critical))
}

pub(crate) fn write_extensions(list: &[Extension], w: &mut Writer) -> Result<(), Error> {
    w.u8(narrow(list.len())?);
    for extension in list {
        w.u16(extension.kind);
        w.u16(narrow(extension.value.len())?);
        w.bytes(&extension.value);
    }
    Ok(())
}

/// One object listed in a manifest or a derivation: its content id, size,
/// media type, role, and where to fetch it.
///
/// Locations are hints. The bytes are checked against the content id and
/// size wherever they come from, so a viewer may also fetch from a location
/// the hub suggests later, such as a proxy.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjectEntry {
    id: ContentId,
    size: u64,
    media_type: MediaType,
    role: ObjectRole,
    locations: Vec<ProviderId>,
    extensions: Vec<Extension>,
}

impl ObjectEntry {
    /// Builds an entry with no extensions.
    ///
    /// # Errors
    ///
    /// - [`Error::Malformed`] if `size` is 0, a location appears twice, or
    ///   `media_type` or `role` was built from an invalid code.
    /// - [`Error::OverLimit`] if `size` is above the role's limit, see
    ///   [`ObjectRole::max_size`], or there are more than
    ///   [`MAX_LOCATIONS`] locations.
    pub fn new(
        id: ContentId,
        size: u64,
        media_type: MediaType,
        role: ObjectRole,
        locations: Vec<ProviderId>,
    ) -> Result<Self, Error> {
        check_size(size, role)?;
        // Unknown(0) or Unknown(1) built by hand would not round-trip.
        MediaType::from_code(media_type.code())
            .ok()
            .filter(|parsed| *parsed == media_type)
            .ok_or(Error::Malformed)?;
        ObjectRole::from_code(role.code())
            .ok()
            .filter(|parsed| *parsed == role)
            .ok_or(Error::Malformed)?;
        check_locations(&locations)?;
        Ok(Self {
            id,
            size,
            media_type,
            role,
            locations,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of this entry.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] for more than [`MAX_EXTENSIONS`] extensions, and
    /// [`Error::Malformed`] if a type appears twice.
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The content id.
    pub fn id(&self) -> ContentId {
        self.id
    }

    /// The exact size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The media type.
    pub fn media_type(&self) -> MediaType {
        self.media_type
    }

    /// The role.
    pub fn role(&self) -> ObjectRole {
        self.role
    }

    /// The providers that hold the object, in order of preference.
    pub fn locations(&self) -> &[ProviderId] {
        &self.locations
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// States the width and height of a rendition that is an image, in place
    /// of what the entry stated before.
    ///
    /// # Errors
    ///
    /// As for [`with_extensions`](Self::with_extensions).
    pub fn with_pixel_size(self, [width, height]: [NonZeroU16; 2]) -> Result<Self, Error> {
        let [a, b] = width.get().to_be_bytes();
        let [c, d] = height.get().to_be_bytes();
        let mut extensions = self.extensions.clone();
        extensions.retain(|extension| extension.kind != PIXEL_SIZE);
        extensions.push(Extension::new(PIXEL_SIZE, &[a, b, c, d])?);
        self.with_extensions(extensions)
    }

    /// The width and height the entry states. `None` for one that is no
    /// rendition or no image, that states none, or states something else than
    /// two sides: a viewer then shows the original.
    pub fn pixel_size(&self) -> Option<[NonZeroU16; 2]> {
        if self.role != ObjectRole::Rendition || !self.media_type.is_image() {
            return None;
        }
        let stated = self.extensions.iter().find(|e| e.kind == PIXEL_SIZE)?;
        let [a, b, c, d] = *stated.value.as_array()?;
        Some([
            NonZeroU16::new(u16::from_be_bytes([a, b]))?,
            NonZeroU16::new(u16::from_be_bytes([c, d]))?,
        ])
    }

    /// Whether a viewer should use this object: both its media type and
    /// its role are known to this version.
    pub fn is_known(&self) -> bool {
        self.media_type.is_known() && self.role.is_known()
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let id = ContentId::read(r)?;
        let size = r.u64()?;
        let media_type = MediaType::from_code(r.u16()?)?;
        let role = ObjectRole::from_code(r.u8()?)?;
        check_size(size, role)?;
        let locations = read_locations(r)?;
        let extensions = read_extensions(r)?;
        Ok(Self {
            id,
            size,
            media_type,
            role,
            locations,
            extensions,
        })
    }

    pub(crate) fn write(&self, w: &mut Writer) -> Result<(), Error> {
        self.id.write(w);
        w.u64(self.size);
        w.u16(self.media_type.code());
        w.u8(self.role.code());
        write_locations(&self.locations, w)?;
        write_extensions(&self.extensions, w)
    }
}

fn check_size(size: u64, role: ObjectRole) -> Result<(), Error> {
    if size == 0 {
        Err(Error::Malformed)
    } else if size > role.max_size() {
        Err(Error::OverLimit)
    } else {
        Ok(())
    }
}

/// The providers that hold an object, after their count (storage section 7.3).
pub(crate) fn read_locations(r: &mut Reader<'_>) -> Result<Vec<ProviderId>, Error> {
    let count = usize::from(r.u8()?);
    if count > MAX_LOCATIONS {
        return Err(Error::OverLimit);
    }
    let mut locations = Vec::with_capacity(count);
    for _ in 0..count {
        locations.push(ProviderId::from_bytes(r.array()?));
    }
    check_locations(&locations)?;
    Ok(locations)
}

pub(crate) fn write_locations(locations: &[ProviderId], w: &mut Writer) -> Result<(), Error> {
    w.u8(narrow(locations.len())?);
    for location in locations {
        w.bytes(location.as_bytes());
    }
    Ok(())
}

pub(crate) fn check_locations(locations: &[ProviderId]) -> Result<(), Error> {
    if locations.len() > MAX_LOCATIONS {
        return Err(Error::OverLimit);
    }
    for (i, location) in locations.iter().enumerate() {
        if locations.iter().take(i).any(|other| other == location) {
            return Err(Error::Malformed);
        }
    }
    Ok(())
}

/// Reads `count` entries and rejects a content id that appears twice.
pub(crate) fn read_entries(r: &mut Reader<'_>, count: usize) -> Result<Vec<ObjectEntry>, Error> {
    let mut entries: Vec<ObjectEntry> = Vec::with_capacity(count);
    for _ in 0..count {
        let entry = ObjectEntry::read(r)?;
        if entries.iter().any(|e| e.id == entry.id) {
            return Err(Error::Malformed);
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// Rejects a content id that appears twice, for constructors.
pub(crate) fn check_unique(entries: &[ObjectEntry]) -> Result<(), Error> {
    for (i, entry) in entries.iter().enumerate() {
        if entries.iter().take(i).any(|e| e.id == entry.id) {
            return Err(Error::Malformed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(role: ObjectRole, size: u64) -> Result<ObjectEntry, Error> {
        ObjectEntry::new(ContentId::of(b"x"), size, MediaType::Jpeg, role, vec![])
    }

    fn encode(entry: &ObjectEntry) -> Vec<u8> {
        let mut w = Writer::new();
        entry.write(&mut w).unwrap();
        w.into_vec()
    }

    fn decode(bytes: &[u8]) -> Result<ObjectEntry, Error> {
        let mut r = Reader::new(bytes);
        let entry = ObjectEntry::read(&mut r)?;
        r.finish()?;
        Ok(entry)
    }

    #[test]
    fn media_type_codes_round_trip() {
        for code in 1..=u16::MAX {
            let media_type = MediaType::from_code(code).unwrap();
            assert_eq!(media_type.code(), code);
            assert_eq!(media_type.is_known(), media_type.mime().is_some());
        }
        assert_eq!(MediaType::from_code(0), Err(Error::Malformed));
        assert_eq!(MediaType::Avif.mime(), Some("image/avif"));
        assert_eq!(MediaType::AudioMp4.mime(), Some("audio/mp4"));
        assert_eq!(MediaType::from_code(6), Ok(MediaType::Unknown(6)));
    }

    #[test]
    fn role_codes_round_trip() {
        for code in 1..=u8::MAX {
            assert_eq!(ObjectRole::from_code(code).unwrap().code(), code);
        }
        assert_eq!(ObjectRole::from_code(0), Err(Error::Malformed));
        assert_eq!(ObjectRole::from_code(6), Ok(ObjectRole::Unknown(6)));
        assert!(!ObjectRole::Unknown(6).is_known());
    }

    #[test]
    fn size_limits_per_role() {
        let cases = [
            (ObjectRole::Original, MAX_OBJECT_SIZE),
            (ObjectRole::Rendition, MAX_RENDITION_SIZE),
            (ObjectRole::Preview, MAX_PREVIEW_SIZE),
            (ObjectRole::HlsPlaylist, MAX_HLS_PLAYLIST_SIZE),
            (ObjectRole::HlsSegment, MAX_HLS_SEGMENT_SIZE),
            (ObjectRole::Unknown(9), MAX_OBJECT_SIZE),
        ];
        for (role, max) in cases {
            assert!(entry(role, max).is_ok());
            assert!(entry(role, 1).is_ok());
            assert_eq!(entry(role, max + 1), Err(Error::OverLimit));
            assert_eq!(entry(role, 0), Err(Error::Malformed));
        }
    }

    #[test]
    fn invalid_codes_built_by_hand_are_rejected() {
        let id = ContentId::of(b"x");
        let bad_type = ObjectEntry::new(id, 1, MediaType::Unknown(0), ObjectRole::Original, vec![]);
        assert_eq!(bad_type, Err(Error::Malformed));
        let masked = ObjectEntry::new(id, 1, MediaType::Unknown(1), ObjectRole::Original, vec![]);
        assert_eq!(masked, Err(Error::Malformed));
        let bad_role = ObjectEntry::new(id, 1, MediaType::Jpeg, ObjectRole::Unknown(0), vec![]);
        assert_eq!(bad_role, Err(Error::Malformed));
        let masked = ObjectEntry::new(id, 1, MediaType::Jpeg, ObjectRole::Unknown(2), vec![]);
        assert_eq!(masked, Err(Error::Malformed));
    }

    #[test]
    fn locations_limits() {
        let id = ContentId::of(b"x");
        let p = |n: u8| ProviderId::from_bytes([n; 32]);
        let four = vec![p(1), p(2), p(3), p(4)];
        assert!(ObjectEntry::new(id, 1, MediaType::Png, ObjectRole::Original, four).is_ok());
        let five = vec![p(1), p(2), p(3), p(4), p(5)];
        assert_eq!(
            ObjectEntry::new(id, 1, MediaType::Png, ObjectRole::Original, five),
            Err(Error::OverLimit)
        );
        assert_eq!(
            ObjectEntry::new(
                id,
                1,
                MediaType::Png,
                ObjectRole::Original,
                vec![p(1), p(1)]
            ),
            Err(Error::Malformed)
        );
    }

    #[test]
    fn entry_round_trips_with_extensions() {
        let e = ObjectEntry::new(
            ContentId::of(b"y"),
            1234,
            MediaType::Unknown(77),
            ObjectRole::Unknown(9),
            vec![ProviderId::from_bytes([5; 32])],
        )
        .unwrap()
        .with_extensions(vec![
            Extension::new(7, b"b").unwrap(),
            Extension::new(3, b"a").unwrap(),
        ])
        .unwrap();
        assert_eq!(e.extensions()[0].kind(), 3);
        assert!(!e.is_known());
        assert_eq!(decode(&encode(&e)), Ok(e));
    }

    #[test]
    fn extension_rules() {
        assert_eq!(Extension::new(2, b""), Err(Error::UnknownCriticalExtension));
        assert_eq!(
            Extension::new(1, &[0; MAX_EXTENSION_LEN + 1]),
            Err(Error::OverLimit)
        );
        let ext = Extension::new(1, &[0; MAX_EXTENSION_LEN]).unwrap();
        assert_eq!(ext.value().len(), MAX_EXTENSION_LEN);
        let dup = vec![
            Extension::new(1, b"").unwrap(),
            Extension::new(1, b"x").unwrap(),
        ];
        assert_eq!(normalize_extensions(dup), Err(Error::Malformed));
        let many: Vec<_> = (0..=MAX_EXTENSIONS as u16)
            .map(|i| Extension::new(2 * i + 1, b"").unwrap())
            .collect();
        assert_eq!(normalize_extensions(many), Err(Error::OverLimit));
    }

    fn read_ext(bytes: &[u8]) -> Result<Vec<Extension>, Error> {
        let mut r = Reader::new(bytes);
        let list = read_extensions(&mut r)?;
        r.finish()?;
        Ok(list)
    }

    #[test]
    fn extension_parsing() {
        assert_eq!(read_ext(&[0]), Ok(vec![]));
        assert_eq!(read_ext(&[1, 0, 3, 0, 1, 9]).unwrap()[0].value(), &[9]);
        // Not ascending.
        assert_eq!(
            read_ext(&[2, 0, 3, 0, 0, 0, 3, 0, 0]),
            Err(Error::Malformed)
        );
        assert_eq!(
            read_ext(&[2, 0, 5, 0, 0, 0, 3, 0, 0]),
            Err(Error::Malformed)
        );
        // Critical.
        assert_eq!(
            read_ext(&[1, 0, 4, 0, 0]),
            Err(Error::UnknownCriticalExtension)
        );
        // Too many.
        assert_eq!(read_ext(&[9]), Err(Error::OverLimit));
        // Too long a value.
        assert_eq!(read_ext(&[1, 0, 1, 0x04, 0x01]), Err(Error::OverLimit));
        // Truncated.
        assert_eq!(read_ext(&[1, 0, 1, 0, 2, 0]), Err(Error::Malformed));
    }

    #[test]
    fn parse_errors_in_field_order() {
        let e = entry(ObjectRole::Preview, 10).unwrap();
        let good = encode(&e);
        // Unknown hash algorithm.
        let mut bad = good.clone();
        bad[0] = 2;
        assert_eq!(decode(&bad), Err(Error::UnsupportedAlgorithm));
        // Size zero. The size is bytes 33..41.
        let mut bad = good.clone();
        bad[33..41].copy_from_slice(&0u64.to_be_bytes());
        assert_eq!(decode(&bad), Err(Error::Malformed));
        // Size over the preview limit.
        let mut bad = good.clone();
        bad[33..41].copy_from_slice(&(MAX_PREVIEW_SIZE + 1).to_be_bytes());
        assert_eq!(decode(&bad), Err(Error::OverLimit));
        // Media type 0.
        let mut bad = good.clone();
        bad[41..43].copy_from_slice(&[0, 0]);
        assert_eq!(decode(&bad), Err(Error::Malformed));
        // Role 0.
        let mut bad = good.clone();
        bad[43] = 0;
        assert_eq!(decode(&bad), Err(Error::Malformed));
        // Location count over the limit.
        let mut bad = good.clone();
        bad[44] = 5;
        assert_eq!(decode(&bad), Err(Error::OverLimit));
        // Duplicate location.
        let mut bad = good[..45].to_vec();
        bad[44] = 2;
        bad.extend_from_slice(&[7; 64]);
        bad.push(0);
        assert_eq!(decode(&bad), Err(Error::Malformed));
        // Truncated.
        assert_eq!(decode(&good[..good.len() - 1]), Err(Error::Malformed));
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let e = entry(ObjectRole::Original, 1).unwrap();
        assert_eq!(check_unique(&[e.clone(), e.clone()]), Err(Error::Malformed));
        let mut bytes = encode(&e);
        bytes.extend(encode(&e));
        assert_eq!(
            read_entries(&mut Reader::new(&bytes), 2),
            Err(Error::Malformed)
        );
    }
}

# ws-video

Reads untrusted MP4 and QuickTime files for the Whitespace hub, writes the clean copy a device uploads, and repackages it for streaming. [Decision record 0004](../../docs/decisions/0004-video-and-audio.md) says why.

The crate answers a description of the file or a refusal with a code. It decodes no frame. The client core (`crates/ws-ffi`, `clean_video` and `clean_sound`) writes the clean copies with it; the media module runs `repackage` in the hub. It is steps 1 to 3, 7 and 8 of the pipeline: read the box tree and judge the file, write it anew without what the parser does not know, filter what the samples hold, and cut the file into segments with playlists, for a video and for a file of sound alone. It is also step 2 of [decision record 0008](../../docs/decisions/0008-transcoding-service.md): it checks the smaller versions of a video that a service makes, and packs them beside the original.

## Entry points

- `describe` reads the box tree and returns a `VideoDesc` that includes any box types outside the allowlist. The client core uses it to understand a phone's recording.
- `clean_copy` takes a file `describe` accepts, with the caller's limit on the duration, and writes a new MP4 to a `std::io::Write`. It returns the description of the copy. `inspect` accepts the copy with the same limit: a file whose copy it would refuse is refused before the first byte is written. After `io_error` the output may hold a part of the copy, which the caller throws away.
- `inspect` refuses a file the hub must not store and serve as it is: one that is not a clean copy, whose durations disagree, or that exceeds a limit. The hub uses it.
- `repackage` accepts what `inspect` accepts and gives the caller, one by one, the objects a player streams. The hub stores and signs them.
- `repackage_with` is `repackage` with smaller versions, the renditions, for a player to choose from.
- `cuts` says where a rendition needs its key pictures.
- `convert::source` lists the pictures of a video for a decoder of the device, with their places and times, also of one in HEVC, in 4K or in HDR that `describe` refuses. `convert::clean_copy` then writes the clean copy of the pictures an encoder made of them, with the sound, the edit and the turn of the source, and refuses them where the encoder's parameter set and its label name two colour matrices. Only the web app uses them. They read HEVC no further than `hvcC`, and refuse Dolby Vision without a picture for other decoders, interlaced video and a second track of pictures. Of several tracks of sound the first stays: an iPhone writes its spatial sound as a second one.

All share one reader.

The module `audio` has the same four for a file of sound alone, such as an `.m4a`, without a limit on the duration. The caller says which of the two a file is meant to be. As audio, a track of pictures is one of another kind: `audio::clean_copy` leaves it out, as it does covers, chapters and names, and `audio::inspect` refuses it. So the sound of a video can become an audio file, and the hub never takes a video for one. `audio::frames` says where each frame of an accepted file lies, for a decoder. What follows holds for both where it does not name one.

## The clean copy

The file is `ftyp`, `moov`, `mdat`, in this order. Every field is a constant or follows from what the parser read. The same input gives the same bytes, and the copy of a copy is that copy.

| Taken from the source | |
|---|---|
| Movie | timescale |
| Track | timescale, language (three letters, else `und`), rotation, edit list |
| Samples | durations, composition offsets, the bytes of the sound but for what stands before it in a frame, and of the video the units that stay |
| `avc1` | width, height, the parameter sets, profile, constraint flags, level, the size of the length before a unit, `colr`, `pasp` |
| `mp4a` | the AudioSpecificConfig, and the rate and channels in it |

The sizes and the sync samples of the video follow from its units. What does not follow from these has one value: the brands `isom`, `avc1` and `mp42` with version 0, times of 0, empty names, a `dref` to this file, no bitrate in `esds`, and the standard's value in each reserved or predefined field. The first track is 1, the sound of a video 2. `tkhd` states the coded size, stretched by `pasp`, and the matrix moves the turned picture back to the corner.

**What an edit cuts away.** Each track is cut by its own edit list. The copy ends with the last sample in decoding order that is shown before the end of the edit. It starts with the last sync sample shown at or before the start of the edit; for sound, one frame earlier, which an AAC decoder needs for the first frame heard.

**What remains of the part that was cut away.** From that sync sample to the start of the edit, the pictures stay in the file, and so do pictures shown after the end that a picture before the end may need (B-frames follow the picture they refer to). A person who trims a recording uploads these too, and viewers can see them ("The segments and the playlists"). `inspect` allows one second of it before the start; a file that needs more is refused. An app that wants none of it encodes the ends of a trimmed recording again.

**How `inspect` knows a clean copy.** It plans the copy of the file it reads and compares the file with it, byte by byte up to the first sample. The plan of a copy is that copy, so this holds for every copy, and the chunks and the length of the file are part of it. Then it walks the samples with the code that filters them, and refuses a file of which that would change a sample.

## Inside the video samples

A sample is a row of units, each after its length in as many bytes as `avcC` states. The units must fill the sample exactly, none may be empty or have the forbidden bit set, and at least one slice must be among them.

| Unit | What happens |
|---|---|
| Slice (1, 5) | stays; its body is copied and never held |
| Access unit delimiter (9) | stays |
| SEI (6) | keeps the payloads of types 0 (buffering period) and 6 (recovery point); a unit without one goes |
| Parameter set (7, 8) | stays if it is, byte for byte, one of those in `avcC`; any other is a refusal |
| Every other type | goes |

An SEI unit loses its emulation prevention bytes before its payloads are read and gets them back when it is written, and a source that has more of them than the standard asks for loses the rest. All else that stays has the bytes of the source.

**Sync samples.** A sample is a sync sample if all its slices are of type 5, whatever `stss` says, and `inspect` refuses an `stss` that says otherwise. x264 through ffmpeg shows why `stss` cannot be believed: it also names pictures of an open group and of an intra refresh, whose slices are of type 1, and a player that starts there shows broken pictures at first. Such a file stays playable, but has fewer places to start from, so it can go over the limit from one sync sample to the next. The walk comes before the cut of the edit list, which starts at a sync sample; so a sample that is cut away can still refuse the file.

## Inside the frames of sound

A sample is one raw data block of AAC: a row of elements, each after three bits that say its kind, up to an end mark. Only the elements of the channels are sound.

| Element | Before the sound | After it |
|---|---|---|
| Fill (6), data stream (4) | what it holds becomes zeros; its length stays | stays, unread |
| Program config (5), which may hold a comment | a refusal | stays, unread |
| Coupling channel (2), bass channel (3) | a refusal: mono and stereo have none | stays, unread |
| One channel (0), a pair (1) | the walk stops here | |
| End (7) | zeros up to the next byte, and a refusal if more follows, as in a frame with an ADTS header | what follows stays, unread |

ffmpeg writes its name and version into a fill element at the start of the first frame and of every 256th, and the zeros take their place.

**What stays.** Whatever follows the first element of a channel: fill and data stream elements there, and bytes after the end mark behind them. An encoder pads with them, one with spectral band replication puts its data there, and any tool could write text. Where the sound ends shows only after its Huffman codes are decoded, which needs the code books and band tables of the standard, the larger part of a decoder. Decision 38 says why it is not here.

## The segments and the playlists

`repackage` copies the samples as they are into new boxes. The objects come in this order: the initialisation segment, the media segments, the media playlist, the multivariant playlist, which names the media playlist and is where a player starts. The same file gives the same objects.

**Every object belongs to one original.** The caller states the content id of the file, and each segment holds its 33 bytes in a box `free`, which players pass over. The playlists name segments, so they differ too. The hub delists an original with all that was made of it, by content id. Two videos of one phone model would else share an initialisation segment, and delisting one would take it from the other.

**How the caller names an object.** The playlists name each object by its content id, which only its bytes give. So `repackage` calls `store` with an `Object` and gets the 33 bytes of the id back, which it writes in their text form. An `Object` knows its size and its kind, and `write_to` writes its bytes as often as the caller asks: a caller can hash it first and upload it then, without the segment in memory. If `store` fails, the call ends with `io_error`.

**A media segment** is that `free`, one `moof` and one `mdat`, with the video samples first and then the sound that starts while these pictures are shown. It starts at a sync sample. It takes as many groups of pictures as fit into 6 seconds, rounded as a target duration is, and into 32 MiB. A group that is longer than that is a segment of its own, and the target duration follows the longest segment.

**Sound alone** goes the same way, each frame a group of its own, and its segments last up to 30 seconds. The multivariant playlist states the codec and no resolution. The encoder's first frame is what `EXT-X-START` skips.

**Time.** The initialisation segment has no edit list. Instead each track starts so much earlier or later that sound and picture are in step. Both are moved by the same number of whole seconds where a track would else start before 0, and in a video by at least two: one for what its edit skips, one for the delay of a rendition's encoder.

- The durations in the playlist are those between the sync samples, and add up to the duration in the description. If the video waits while the sound plays, the first segment lasts that much longer.
- Pictures from before the start of the edit are in the first segment. `EXT-X-START` asks the player to start after them, and nothing makes it do so. Some of them show at a normal start where the video waits behind the sound, since the player then starts with the sound, and in a player that counts from the first decoding time (hls.js, about two pictures). Whoever seeks back or fetches the first segment sees them all, in every version.
- Sound may last up to a second longer than the last segment says, as in the file.

**What fits.** At most 2,048 objects, so 2,045 media segments, each at most 32 MiB with its boxes. Sound alone stays far below both: `moov` is full first, after more than five hours at 44,100 or 48,000 Hz. A video of a post always stays far below that number; without the caller's limit on the duration, 100 minutes always fit, whatever the sync samples. The largest file is that of `inspect`, 1 GiB. With renditions, all versions together have at most 2,048 objects. What can fail is a long way from one sync sample to the next: at 25 Mbit/s, one every 10 seconds fits. `clean_copy` and `inspect` plan the segments too, so the device refuses such a file before the upload, and `repackage` before the first object.

## The renditions

`repackage_with` takes, beside the original, files of pictures that another program made of it, each with the size and the highest bit rate that were asked for. It decodes nothing, so **it cannot see that the pictures show something else**. What it refuses, before the first object:

- a file `inspect` would refuse, with sound, or not H.264 Main at level 3.1 or below;
- another size than asked for, pixels that are not square, a rotation;
- a picture shorter than a thirtieth of a second;
- a segment whose pictures take more than the highest rate gives in its time and two seconds more. The encoder may assume a buffer of that size (`-bufsize` of twice `-maxrate` in ffmpeg);
- a length that differs from the original's by more than one picture, of whichever has the longer last one;
- no sync sample within one picture of a cut. `cuts` gives the times to ask for. They are rounded down, so a program that takes the first picture at or after each finds the right one;
- a first picture that is decoded so long before it is shown that it cannot be shown when the original's is. A second always fits.

For the length and for a cut, a picture of the rendition counts for at most a second.

**Times count from the first picture a file holds,** whatever its edit list says, since a segment has none. So whoever makes a rendition passes over the edit list of the original, gives all its pictures, and counts from the first (in ffmpeg, `-ignore_editlist 1` before the input and `setpts=PTS-STARTPTS` as the first filter).

**What comes of it.** Each segment holds the pictures of the rendition and, byte for byte, the frames of sound that the original's segment of the same number holds. The media playlists of all versions state the same durations and the same start: those of the original, which are right for a rendition to one picture. A rendition holds the pictures from before the start of the edit too, so a player skips the same time in each version. Whoever can see them in the original can see them there, and nobody else.

**In which order.** The objects of each rendition come first, then those of the original, last the one multivariant playlist, which names the versions in the same order. A player may start with the first, so the caller puts the one to start with there; the original is always the last. Its segments, its initialisation segment and its media playlist are the objects `repackage` gives without renditions, so a caller that stored them need not store them again.

## What it checks

**Boxes.** The file holds exactly one `ftyp` (at most 33 brands), one `moov` and one `mdat`, and at most 256 boxes. One walker reads every container inside `moov` to its end. The caller names the children the container must hold and those it may hold. A second one of a named child and a missing required one are refused. Any other child is noted: the copy leaves it out, and `inspect` refuses the file.

| Container | Must hold | May hold |
|---|---|---|
| `moov` | `mvhd` | `trak` |
| `trak` | `tkhd`, `mdia` | `edts` |
| `edts` | `elst` | |
| `mdia` | `mdhd`, `hdlr`, `minf` | |
| `minf` | `vmhd` (video) or `smhd` (audio), `dinf`, `stbl` | |
| `dinf` | `dref` with one `url ` entry that points at this file | |
| `stbl` | `stsd` with one entry, `stts`, `stsc`, `stsz`, one of `stco` and `co64`, `stss` (video only) | `ctts` |
| `avc1` | `avcC` | `colr`, `pasp` |
| `mp4a` | one of `esds` and `wave` with `esds` | |

Every leaf holds its fields and no byte more. Inside `moov` a box states its size in 32 bits; only a box of the file itself may use a 64-bit size or the size 0. Of a track that is neither video nor audio only the handler is read, and of a track of pictures in an audio file too.

**Sample tables.** One function reads the rows of every table and refuses a count that does not fill the box exactly; a count never sizes an allocation. The `stsc` runs start at chunk 1 and increase, with at least one sample per chunk and entry 1. `stts` and `ctts` count as many samples as `stsz`. Each sample lies in a chunk, each chunk in `mdat`, and the chunks of a track follow each other without overlap. `stss` starts at sample 1 and increases. The result is one row a sample. A track has at most 1,048,576 samples, because the copy lists the size of each in 4 bytes of `moov`. `ctts` offsets are read as signed numbers in version 0 too, as QuickTime files hold them.

**Durations.** No stated duration may be zero: `mvhd`, and in each track `tkhd`, `mdhd`, the `stts` sum and each edit. For `inspect`, each of them is within the limit, and each is at most one second away from the `stts` sum of the video track, which is the duration the description gives; for an audio file, of its track. An edit list holds no edit, one media edit, or an empty edit and a media edit, at rate 1; `inspect` counts what an edit skips at the start as a difference too, so it may skip at most one second, and an empty edit may last at most one second.

**Rotation.** The `tkhd` matrix is one of the four right-angle rotations, and the `mvhd` matrix, which turns every track, turns nothing.

**Video.** Each sequence parameter set in `avcC` must state the profile, constraint flags and level of `avcC` and, after cropping, the width and height of `avc1`. It must be progressive, 8-bit and 4:2:0. The emulation prevention bytes come out of the whole set before anything of it is read, as decoders do it. `inspect` refuses the colour codes of high dynamic range (transfer 16 and 18), which `describe` reports.

**Audio.** The sample rate and channels come from the `AudioSpecificConfig`, and `mp4a` must state the same or 0. Its 16 bits cannot hold 88,200 and 96,000 Hz, so for these its rate is not compared. The config is two bytes: AAC-LC, a rate from the table, one or two channels, the three `GASpecificConfig` bits zero. The three bytes `56 E5 00`, which say that there is no SBR, may follow. A frame has at most 768 bytes a channel.

## Limits

| Limit | Value |
|---|---|
| File size | 1 GiB |
| `moov` | 4 MiB (both entry points) |
| Duration of a video | the caller's: 600 seconds for a post, 60 for a story |
| Longer and shorter side | 1920 and 1080 pixels |
| Average bitrate: the whole file over the shorter of the `mdhd` duration and the `stts` sum of the first track | 25 Mbit/s |
| A segment: from one sync sample to the next, or to the end, with the sound and the boxes | 32 MiB |
| Objects of a repackaged file | 2,048 |
| An SEI unit or a parameter set in a sample | 65,535 bytes |
| A frame of sound | 768 bytes a channel |

## What it accepts

H.264 Baseline, Main or High profile at 8 bits and 4:2:0, progressive only, with optional AAC-LC audio (mono or stereo), in MP4 or QuickTime. One video track and at most one audio track.

As audio: one track of AAC-LC at any rate of its table from 7,350 to 96,000 Hz, mono or stereo, in the same containers. Voice recorders of phones and the common tools export that. xHE-AAC, Apple Lossless, more than two channels and HE-AAC that its header names are refused as `unsupported_audio`, MP3, WAV, FLAC and Ogg files as no MP4 at all. HE-AAC whose header says AAC-LC passes as that, and its extra data stays. The app can tell a person to export as AAC in an M4A file.

## Refusals

| Code | When |
|---|---|
| `io_error` | Could not read the input, write the copy or store an object |
| `truncated` | The file ends before the box structure does |
| `malformed` | A structural fault: bad box size, missing required box, duplicate box, trailing bytes, tables that disagree, a zero duration, bad SPS or ESDS, dimension mismatch; for `clean_copy` and `inspect` also a sample whose units or payloads do not fill it, without a slice, or with a parameter set that `avcC` does not hold, and a frame of sound that ends within an element or goes on after an end mark with no sound before it; for `clean_copy` also an edit that shows no sample; for `clean_copy` and `inspect` also durations that disagree |
| `over_limit` | File size, duration, bitrate, sync gap, dimensions or moov size exceeded; for `clean_copy` and `inspect` also a time that 32 bits cannot hold, a unit or a frame of sound that is too long, and a file of too many segments |
| `fragmented` | `moof` at the top level or `mvex` inside `moov` |
| `no_video_track` | No track with handler type `vide` in a video |
| `no_audio_track` | No track with handler type `soun` in an audio file |
| `multiple_video_tracks` | More than one video track (`clean_copy` and `inspect`) |
| `multiple_audio_tracks` | More than one audio track (`clean_copy` and `inspect`) |
| `disallowed_track` | A track that is not video or audio, or in an audio file one that is not audio (inspect only) |
| `unsupported_codec` | The video sample entry is not `avc1` |
| `unsupported_profile` | Not Baseline, Main or High, or not 8-bit, or not 4:2:0, or interlaced, or a parameter set with another profile or level than `avcC`; for `inspect` also high dynamic range |
| `unsupported_rotation` | The `tkhd` matrix is not a right-angle rotation, or the `mvhd` matrix is not the identity |
| `unsupported_edit_list` | The edit list is outside the accepted pattern or the media rate is not 1 |
| `unsupported_audio` | The audio is not AAC-LC, or its config or descriptor flags have another shape than the accepted one; for `clean_copy` and `inspect` also a frame that starts with an element of other channels |
| `non_allowlist_boxes` | Boxes outside the allowlist are present (inspect only) |
| `not_a_clean_copy` | The file differs from what `clean_copy` writes (inspect only) |
| `not_as_asked` | A rendition is not what was asked for, or does not fit the original (`repackage_with` only) |

## Input

The parser reads through `VideoInput`, a trait with `read_at` and `len`. Implementations for `[u8]` and `Vec<u8>` are provided. The hub will implement it over a stream from storage; the client core implements it over a file that its host holds. A stream that only goes forward can serve `inspect` if it keeps the bytes before the samples, which are read twice and are little more than `moov`: the samples are read in rising order, and no byte of them twice. `repackage` reads the samples again after `inspect`, and goes back within each segment, from the video to its sound: a caller with a slow input keeps the part of the file it reads.

## Bounds on bytes read and memory

The parser reads the headers of the file's boxes and, once, `moov` into memory (bounded by `MAX_MOOV_BYTES`, 4 MiB). `inspect` then reads the bytes before the samples a second time, to compare them.

In the video samples `inspect` reads from the header of a unit 512 bytes, or what is left of the sample, and only what of an SEI unit or a parameter set lies beyond. It skips the rest of a slice. That is one read for a sample whose last unit starts within its first 512 bytes, as in a picture of one slice with little before it, and never more than one for each sample and one for each 512 bytes of the file. It reads each frame of sound once and whole, between the video samples in the order of the file.

`clean_copy` walks the samples the same way, keeps only their sizes, and then reads what it copies in pieces of at most 64 KiB. It walks a second time through the sound and the video samples that change. `repackage` reads as `inspect` does, and then for each `write_to` the samples of that object in the same pieces.

Memory is bounded by the sample tables: a row of 40 bytes a sample, 16 more during the walk, the planned `moov`, that buffer, and one unit of at most 65,535 bytes. `repackage` adds 16 bytes for each sample of the segment at hand and 33 for each object. `repackage_with` holds the rows of every version at once, those of the sound once for each. The moov of a ten-minute, 60-fps video with one AAC-LC audio track holds sample tables of about 1.5 MiB:

- Video (36,000 samples): stts 288 KB + ctts 288 KB + stss 1.2 KB + stsc 432 KB + stsz 144 KB + stco 144 KB = about 1.3 MiB
- Audio (25,900 frames at 44.1 kHz / 1024): stts ~24 B + stsz 103 KB + stco 103 KB = about 207 KB
- Overhead (mvhd, tkhd, mdhd, hdlr, stsd, etc.): about 2 KB

Total about 1.5 MiB. The 4 MiB bound covers it with margin.

## Fixtures

The test fixtures under `tests/fixtures/` are committed. The script `make_fixtures.sh` beside them states the exact ffmpeg commands and version (`n9.1-7-gb19b76de55-20261203`), including a post-processing step that recursively strips non-allowlist boxes (such as `btrt`, `udta`, `sgpd`, `sbgp`) from every container level including inside sample entries, and fixes chunk offsets. Each valid fixture decodes with `ffmpeg -v error -i <f> -f null -`. `rendition.mp4` is what ffmpeg wrote, so a test makes the clean copy first. The script is not run in CI.

## Decisions

1. **`avc3` is refused.** `avc3` stores parameter sets in-band rather than in `avcC`, which makes parsing more complex and is not what phone exports write. Rejected: accepting `avc3` with in-band SPS parsing, which the clean-copy step would strip anyway.

2. **10-bit and non-4:2:0 are refused for all profiles.** Baseline and Main are implicitly 8-bit 4:2:0. For High, the SPS is parsed to verify `chroma_format_idc == 1` and `bit_depth_luma_minus8 == 0`. Rejected: accepting 10-bit High for future HDR, which would need tone mapping the hub does not do.

3. **ICC profiles in `colr` are refused.** The `colr` box types `nclx` and `nclc` carry colour codes only. `rICC` and `prof` carry ICC profiles, which the allowlist does not accept. Rejected: accepting ICC profiles, which the clean copy would have to carry and the hub could not interpret.

4. **Unknown `colr` types are refused.** Any `colr` type other than `nclx`, `nclc`, `rICC` or `prof` is refused as malformed. Rejected: ignoring unknown colour types, which could carry data outside the allowlist.

5. **QuickTime `wave` box in `mp4a`.** QuickTime .mov files wrap the ESDS inside a `wave` box in the mp4a sample entry. The parser looks for `esds` both directly and inside `wave`. QuickTime version 1 audio entries have 16 extra bytes before child boxes. Version 2 is refused.

6. **The last segment counts too.** What follows the last sync sample must fit into a segment as every other group does. The first entry of `stss` must be sample 1; a file that does not start at a sync sample is refused. `stss` is required for the video track.

7. **SBR signalling without SBR active is accepted.** ffmpeg and phone encoders write `0x2B7` with `extAOT=5` and `sbrPresentFlag=0` in AAC-LC output. This signals SBR capability without enabling it. Only `sbrPresentFlag == 1` (SBR active) is refused. Rejected: refusing any `0x2B7` extension, which would refuse every standard AAC-LC file.

8. **Bitrate is computed from the whole file, not the video samples.** The average bitrate is `file_length * 8 * timescale / duration`, where duration is the shorter of `mdhd` and `stts` sum, so audio and container overhead count. Rejected: summing only the video sample sizes, which would undercount.

9. **Every SPS is validated.** Not just the first; `avcC` with zero SPSs is refused. Each SPS must have NAL type 7, `profile_idc`, constraint flags and `level_idc` matching the `avcC`'s, and for High profile, 4:2:0 chroma at 8 bits. Its cropped size must be that of `avc1`. Rejected: checking only the first SPS, which lets a hostile file carry an unchecked second SPS.

10. **ESDS structure is strict.** Only `ES_Descriptor` (tag 3) with no stream dependence, URL or OCR flags, containing `DecoderConfigDescriptor` (tag 4) and `SLConfigDescriptor` (tag 6, predefined 0x02) with no trailing data at any level. Rejected: ignoring extra descriptors, which could carry data outside the allowlist.

11. **Interlaced video is refused.** The decision asks for what phones' encoders write, which is progressive. Rejected: accepting interlaced, because no player path was tested.

12. **Audio channel configuration is restricted to mono or stereo.** Channel configurations above 2 are refused. Rejected: accepting multichannel, which the pipeline does not test.

13. **All durations of a file agree within one second.** Players take the length from different places: the movie, the track, the edit list, the samples. If one of them could say 1 second and another 10 minutes, the description would be true for some players only. One second leaves room for the encoder's delay and for a sound track that ends a little later. Rejected: comparing only within a track, which lets the sound run minutes longer than the described video. Audio more than one second longer or shorter than the video is therefore refused.

14. **`describe` does not judge the rest of `mdat` or whether durations agree.** A phone's recording interleaves the samples of its metadata track, and a trimmed one keeps samples its edit list skips. The clean copy leaves both out, so only `inspect` refuses them. Rejected: one rule for both, under which a recording with a metadata track could not be described.

15. **`inspect` compares bytes and holds no list of fixed fields.** The writer is the one owner of each fixed value. Rejected: a rule for each field, which would have to follow each change of the writer, and would miss the field nobody thought of.

16. **`clean_copy` runs `inspect` on its plan before it writes.** The device then learns of a refusal before the upload, and no copy leaves it that the hub would refuse. Rejected: leaving the check to the caller, who can forget it.

17. **Pictures shown after the end stay when a later sample is shown before it.** Whether another picture refers to them is in the bodies of the slices, which are not read. Rejected: dropping them, which breaks the B-frames before the end.

18. **Composition offsets are written without negative numbers, and the edit starts later by as much.** Players read version 0 of `ctts` with and without a sign. Rejected: version 1, which older players do not read.

19. **Times are written in 32 bits and offsets in `stco`.** Every player reads version 0, and a file of at most 1 GiB needs no 64-bit offset. A recording whose clock ticks so fast that its duration does not fit is refused. Rejected: version 1 and `co64` when a number needs them, a second form of each box that the limits leave without use.

20. **One chunk a track for each half second, the video first.** Rejected: a chunk for each sample, which makes the tables larger and the reads smaller; and the order of the source, which need not be one that plays while it loads.

21. **`nclc` stays `nclc`.** It does not say whether the range is full, and players then take that from the parameter set. Rejected: writing `nclx`, which would have to claim a range.

22. **`esds` states no bitrate and no buffer size.** Rejected: copying them, four fields that nothing checks against the samples.

23. **A parameter set in a sample must be one of `avcC`.** Those are checked, so no picture can have another size than the file states, and the set stays where it is, so decoding does not change. Rejected: a check of its own for each set, which would let a picture parameter set that nothing judges into the samples; and dropping the sets, which gives another picture where two of `avcC` share an id.

24. **The walk decides which samples are sync samples.** Rejected: refusing a file whose `stss` disagrees, which refuses recordings that play; and believing `stss`, after which a segment could start with a picture that needs an earlier one.

25. **A sample the walk does not understand is a refusal.** Rejected: dropping the unit in question, which would hide a fault of the parser as a missing piece of the recording.

26. **The samples are walked twice where they change.** Rejected: keeping the pieces found by the first walk, which a file of tiny units makes larger than the file.

27. **Sound and picture are in the same segments.** They cannot drift apart where a player loads or resumes one without the other, and a player opens one source and one request for each few seconds. Rejected: a rendition for the sound through `EXT-X-MEDIA`, which changes how every video is packed. With renditions it would save one copy of the sound for each, about 1 MB a minute.

28. **`store` returns the binary id.** Rejected: text from the caller, which could hold a line break or a URL and so another tag or address; and a plan of all segments first and playlists after, where the caller could mix up the order.

29. **An object is written on demand, not pushed.** An upload grant names the content id and the size before the bytes, so a caller needs the bytes twice. Rejected: a sink that gets the bytes once, which would make the caller hold each segment.

30. **The edit list becomes part of the times.** Players differ in how they read an edit list in a fragmented file: some ignore an empty edit, and then the sound is off. Rejected: copying the edit list; and leaving out the pictures before the start, which the first ones shown need.

31. **The planner owns the limit of 32 MiB.** Rejected: a limit on the video between two sync samples alone, which lets a file through that is too large with its sound.

32. **One `trun` a track, all fields in each row.** Rejected: runs in the order of the source, which spare the reader the way back but give players dozens of runs; and defaults for the sound, which save 8 bytes a frame for a second form of the row.

33. **`BANDWIDTH` is the peak as RFC 8216 defines it**, over segments in a row of half to one and a half target durations. Rejected: the highest single segment, which a last segment of one picture would decide.

34. **No `FRAME-RATE`.** Phones write pictures of varying durations, so the highest rate says little, and a rendition never has more pictures than a device that plays the original can show. Rejected: the average, which is not what the attribute means.

35. **Each segment names its original.** Rejected: letting an object stay while the manifest of another original names it, which needs a count that every delisting and every upload must agree on.

36. **It does so in `free`, before `moof` and after the `ftyp` of the initialisation segment.** ISO base media lets the box stand anywhere and says that its content means nothing. Rejected: `uuid`, whose type some players look up; a field of `styp` or `mvhd`, which would claim something else; and a box after `mdat`, which the bytes would have to follow the samples for.

37. **An audio file has functions of its own.** The caller knows from the signed media type what a file must be, and gets a description without the fields of a picture. Rejected: one `inspect` that answers either, where a caller who forgets to look publishes a video as sound.

38. **What stands before the sound of a frame is blanked, and what follows stays.** That removes the name the most used encoder writes, by reading a few bits. Rejected: decoding the Huffman codes to reach the end of each frame, a large parser on hostile bytes that would still leave room to hide data in the sound itself. The hub decodes sound for its peaks, but apart from the verdict, so that decoder filters nothing. Rejected too: refusing such a file, which refuses what ffmpeg writes; and cutting the elements out, which moves the bits of all that follows and breaks elements that start at a whole byte.

39. **A segment of sound lasts 30 seconds.** Its size is that of a few seconds of video. Rejected: 6 seconds, five times the requests, uploads and leases for the same sound.

40. **The size of `moov` bounds the length of an audio file.** Its tables are read into memory whole. Rejected: a larger `moov` for audio, whose rows take ten times its size in memory.

41. **A frame holds at most 6,144 bits a channel.** That is the room the standard gives a decoder. Rejected: no limit, which would let one frame be as large as the file.

42. **One call writes all versions.** It alone knows that all fit together into one derivation, and it refuses before it writes. Rejected: a call for each rendition, and a multivariant playlist put together by the caller, who would have to keep the bit rates of the original somewhere or read them from the old playlist.

43. **A rendition's playlist states the durations of the original's segments.** Players find the place in another version by adding them up, and all playlists need one target duration (RFC 8216, section 6.2.4). Rejected: the exact ones, which round to another target duration now and then.

44. **A video starts at two seconds or later.** Its edit may skip one, and the pictures of an encoder with B-frames are shown up to a few pictures after they are decoded; a rendition must start when the original does. Rejected: negative composition offsets in `trun`, which ffmpeg shows late by that delay; and renditions without B-frames, which look worse at the same rate.

45. **The highest rate is judged for each segment, with the encoder's buffer.** Rejected: the peak that `BANDWIDTH` states, which an encoder that keeps to its limit can exceed.

46. **The caller says what it asked for, and the crate holds no table of sizes.** The media module owns which renditions a video gets. Only what every phone plays stands here: Main, level 3.1, 30 pictures a second. Rejected: the table here too, a second owner.

47. **Inputs of two types go in as `dyn VideoInput`.** Rejected: a second type parameter on `Object`, which every caller would have to name.

48. **A rendition holds what the original holds, also from before the start of the edit.** Rejected: only the pictures shown. A player that starts with such a rendition skips the start of the video, and one that changes to the original jumps back.

## Rules taken from memory of a standard

These rules come from memory of ISO/IEC 14496-12, 14496-15, 14496-3 and the H.264 specification. They could not be checked against the standard's text:

- Box structure: 32-bit and 64-bit sizes, size 0 meaning "to end of file", size 1 meaning extended 64-bit size, minimum size of 8 (or 16 for extended)
- Full box header: version (1 byte) and flags (3 bytes) after the box type
- `tkhd` field layout: version 0 and version 1, the duration position, the matrix at offset 36/48 from body after version/flags
- `mvhd` and `mdhd` field layout: timescale and duration positions for version 0 and 1
- `avc1` visual sample entry: 78 bytes (8 SampleEntry + 70 VisualSampleEntry) before child boxes; width at byte 24, height at byte 26
- `avcC`: configurationVersion, profile_idc, constraint flags, level_idc, numSPS, SPS length and data, numPPS, PPS length and data, trailing High profile fields
- SPS: NAL type 7, profile_idc, constraint flags, level_idc; for High profile, chroma_format_idc, bit_depth, seq_scaling_matrix; then log2_max_frame_num, pic_order_cnt_type, max_num_ref_frames, pic_width_in_mbs_minus1, pic_height_in_map_units_minus1, frame_mbs_only_flag, cropping offsets
- Emulation prevention bytes: `0x00 0x00 0x03` in NAL unit data replaced by `0x00 0x00`; a unit needs one before each byte of at most 3 that follows two zeros
- Unit types 1, 5, 6, 7, 8 and 9, the forbidden bit, and that all slices of an instantaneous refresh picture are of type 5
- SEI: payload type and size as runs of `0xFF` and a last byte, payload types 0 and 6, and the byte `0x80` at the end
- That a sync sample of H.264 in MP4 is an instantaneous refresh picture. Files that ffmpeg writes were looked at: each of these is in `stss`, together with others
- `mp4a` audio sample entry: 28 bytes fixed data, version field at offset 8; QuickTime version 1 adds 16 bytes, version 2 has 72 bytes
- ESDS descriptor hierarchy: tags 3, 4, 5, 6; variable-length size encoding; flags byte in ES_Descriptor
- AudioSpecificConfig: audioObjectType in the top 5 bits, then freq index (4 bits, table of 13 rates), channel config (4 bits), GASpecificConfig (3 bits), optional `0x2B7` SBR extension
- `stss`, `stsz`, `stco`, `co64`, `stsc`, `stts`, `ctts` field layouts: full box header, then count, then entries
- Transformation matrix: 3x3 in 16.16 and 2.30 fixed-point, with the move to the corner in its last row
- The values of reserved and predefined fields that the copy writes, the flags of `tkhd`, `vmhd` and `url `, volume and rate, and the brands a file with H.264 and `esds` states
- The language code: three letters of 5 bits each, `und` for none
- AAC raw data blocks: the eight elements, the fields before the bytes of a fill and of a data stream element, that a decoder passes over zeros in both, and 6,144 bits a channel as the most a block has. Frames of ffmpeg's encoder were looked at
- Decoding: nothing after an instantaneous refresh picture refers to one before it, and an AAC-LC frame needs only the frame before it
- `dref` structure: full box, entry count, entries with self-contained flag
- That a reader passes over `free` wherever it stands, before a `moof` too
- Fragments: the fields and flags of `trex`, `mfhd`, `tfhd`, `tfdt` and `trun`, the flags of a sample, and the brand `iso6`
- That `RESOLUTION`, `CODECS` and `BANDWIDTH` are enough for a player to choose a version
- HLS (RFC 8216): version 6 for `EXT-X-MAP`, a target duration of at least each duration rounded to the nearest second, the peak bit rate, `TIME-OFFSET` counted from the start of the first segment, and `CLOSED-CAPTIONS=NONE`
- That AVPlayer, ExoPlayer and hls.js play sound and picture from one segment, and tracks that start above 0. ffmpeg, Media Source Extensions in Chromium and hls.js there were tried; AVPlayer and ExoPlayer were not
- Scaling list parsing in the SPS: 6 lists of 16 entries, 2 of 64 entries, each preceded by a present flag and containing signed exp-golomb deltas

## Not here yet

- What the units that stay hold: a kept SEI payload, a delimiter and a slice can carry any bytes, and only the type and the length are read
- What follows the sound in an AAC frame, see "Inside the frames of sound"
- The fields that go into the copy without being judged: the content of picture parameter sets, of a sequence parameter set after its cropping, of `pasp`, the timescales, and whether the length before a unit has a size the standard allows
- Changing between the versions while a video plays, in AVPlayer, ExoPlayer and hls.js: step 1 of decision record 0008. ffmpeg read each version, in step with the original, for sources of 10, 25, 29.97 and 60 pictures a second and one of varying rate
- Real phone recordings: the fixtures are synthetic. Short, impersonal clips from current iOS and Android stock cameras must be tested before this is used in production. For audio nobody has tried yet: a voice memo of an iPhone and of a Samsung and a Pixel phone, a song bought or encoded with Apple Music, exports of GarageBand and Audacity, a file of an encoder based on fdk-aac, and an audiobook with chapters
- Playing the segments of sound in AVPlayer and ExoPlayer: ffmpeg and Media Source Extensions in Chrome were tried

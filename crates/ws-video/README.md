# ws-video

Reads untrusted MP4 and QuickTime files for the Whitespace hub: box structure, codec checks and limits. [Decision record 0004](../../docs/decisions/0004-video-and-audio.md) says why.

The crate answers a description of the file or a refusal with a code. It writes no file, decodes no frame and nothing calls it yet. It is step 1 of the video pipeline: read the box tree and judge the file.

## Two entry points

- `describe` reads the box tree and returns a `VideoDesc` that includes any box types outside the allowlist. The client core uses it to understand a phone's recording before it writes the clean copy.
- `inspect` does the same and then refuses a file the hub must not store and serve as it is: a noted box or track, bytes of `mdat` that belong to no sample, durations that disagree, a limit exceeded. The hub uses it.

Both share one reader.

## What it checks

**Boxes.** The file holds exactly one `ftyp` (at most 33 brands), one `moov` and one `mdat`, and at most 256 boxes. One walker reads every container inside `moov` to its end. The caller names the children the container must hold and those it may hold. A second one of a named child and a missing required one are refused. Any other child is noted, and `inspect` refuses the file.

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

Every leaf holds its fields and no byte more. Inside `moov` a box states its size in 32 bits; only a box of the file itself may use a 64-bit size or the size 0. Of a track that is neither video nor audio only the handler is read.

**Sample tables.** One function reads the rows of every table and refuses a count that does not fill the box exactly; a count never sizes an allocation. The `stsc` runs start at chunk 1 and increase, with at least one sample per chunk and entry 1. `stts` and `ctts` count as many samples as `stsz`. Each sample lies in a chunk, each chunk in `mdat`, and the chunks of a track follow each other without overlap. For `inspect`, the chunks of both tracks together fill `mdat` from its first byte to its last. `stss` starts at sample 1 and increases. All of this is one pass over the rows; samples of one size take one step per chunk, however many there are.

**Durations.** No stated duration may be zero: `mvhd`, and in each track `tkhd`, `mdhd`, the `stts` sum and each edit. For `inspect`, each of them is within the limit, and each is at most one second away from the `stts` sum of the video track, which is the duration the description gives. An edit list holds no edit, one media edit, or an empty edit and a media edit, at rate 1; `inspect` counts what an edit skips at the start as a difference too, so it may skip at most one second, and an empty edit may last at most one second.

**Rotation.** The `tkhd` matrix is one of the four right-angle rotations, and the `mvhd` matrix, which turns every track, turns nothing.

**Video.** Each sequence parameter set in `avcC` must state the profile, constraint flags and level of `avcC` and, after cropping, the width and height of `avc1`. It must be progressive, 8-bit and 4:2:0. The emulation prevention bytes come out of the whole set before anything of it is read, as decoders do it. `inspect` refuses the colour codes of high dynamic range (transfer 16 and 18), which `describe` reports.

**Audio.** The sample rate and channels come from the `AudioSpecificConfig`, and `mp4a` must state the same or 0. Its 16 bits cannot hold 88,200 and 96,000 Hz, so for these its rate is not compared. The config is two bytes: AAC-LC, a rate from the table, one or two channels, the three `GASpecificConfig` bits zero. The three bytes `56 E5 00`, which say that there is no SBR, may follow.

## Limits

| Limit | Value |
|---|---|
| File size | 1 GiB |
| `moov` | 4 MiB (both entry points) |
| Duration | the caller's: 600 seconds for a post, 60 for a story |
| Longer and shorter side | 1920 and 1080 pixels |
| Average bitrate: the whole file over the shorter of the video track's `mdhd` duration and `stts` sum | 25 Mbit/s |
| Bytes from one sync sample to the next, or to the end | 32 MiB |

## What it accepts

H.264 Baseline, Main or High profile at 8 bits and 4:2:0, progressive only, with optional AAC-LC audio (mono or stereo), in MP4 or QuickTime. One video track and at most one audio track.

## Refusals

| Code | When |
|---|---|
| `io_error` | Could not read the input |
| `truncated` | The file ends before the box structure does |
| `malformed` | A structural fault: bad box size, missing required box, duplicate box, trailing bytes, tables that disagree, a zero duration, bad SPS or ESDS, dimension mismatch; for `inspect` also durations that disagree and an `mdat` that does not hold exactly the samples |
| `over_limit` | File size, duration, bitrate, sync gap, dimensions or moov size exceeded |
| `fragmented` | `moof` at the top level or `mvex` inside `moov` |
| `no_video_track` | No track with handler type `vide` |
| `multiple_video_tracks` | More than one video track (inspect only) |
| `multiple_audio_tracks` | More than one audio track (inspect only) |
| `disallowed_track` | A track that is not video or audio (inspect only) |
| `unsupported_codec` | The video sample entry is not `avc1` |
| `unsupported_profile` | Not Baseline, Main or High, or not 8-bit, or not 4:2:0, or interlaced, or a parameter set with another profile or level than `avcC`; for `inspect` also high dynamic range |
| `unsupported_rotation` | The `tkhd` matrix is not a right-angle rotation, or the `mvhd` matrix is not the identity |
| `unsupported_edit_list` | The edit list is outside the accepted pattern or the media rate is not 1 |
| `unsupported_audio` | The audio is not AAC-LC, or its config or descriptor flags have another shape than the accepted one |
| `non_allowlist_boxes` | Boxes outside the allowlist are present (inspect only) |

## Input

The parser reads through `VideoInput`, a trait with `read_at` and `len`. Implementations for `[u8]` and `Vec<u8>` are provided. The hub implements it over a stream from storage; the client core over a file on the device.

## Bound on bytes read

The parser reads the headers of the file's boxes and, once, `moov` into memory (bounded by `MAX_MOOV_BYTES`, 4 MiB). It never reads `mdat`. The moov of a ten-minute, 60-fps video with one AAC-LC audio track holds sample tables of about 1.5 MiB:

- Video (36,000 samples): stts 288 KB + ctts 288 KB + stss 1.2 KB + stsc 432 KB + stsz 144 KB + stco 144 KB = about 1.3 MiB
- Audio (25,900 frames at 44.1 kHz / 1024): stts ~24 B + stsz 103 KB + stco 103 KB = about 207 KB
- Overhead (mvhd, tkhd, mdhd, hdlr, stsd, etc.): about 2 KB

Total about 1.5 MiB. The 4 MiB bound covers it with margin.

## Fixtures

The test fixtures under `tests/fixtures/` are committed. The script `make_fixtures.sh` beside them states the exact ffmpeg commands and version (`n9.1-7-gb19b76de55-20261203`), including a post-processing step that recursively strips non-allowlist boxes (such as `btrt`, `udta`, `sgpd`, `sbgp`) from every container level including inside sample entries, and fixes chunk offsets. Each valid fixture decodes with `ffmpeg -v error -i <f> -f null -`. It is not run in CI. Total fixture size is about 230 KB.

## Decisions

1. **`avc3` is refused.** `avc3` stores parameter sets in-band rather than in `avcC`, which makes parsing more complex and is not what phone exports write. Rejected: accepting `avc3` with in-band SPS parsing, which the clean-copy step would strip anyway.

2. **10-bit and non-4:2:0 are refused for all profiles.** Baseline and Main are implicitly 8-bit 4:2:0. For High, the SPS is parsed to verify `chroma_format_idc == 1` and `bit_depth_luma_minus8 == 0`. Rejected: accepting 10-bit High for future HDR, which would need tone mapping the hub does not do.

3. **ICC profiles in `colr` are refused.** The `colr` box types `nclx` and `nclc` carry colour codes only. `rICC` and `prof` carry ICC profiles, which the allowlist does not accept. Rejected: accepting ICC profiles, which the clean copy would have to carry and the hub could not interpret.

4. **Unknown `colr` types are refused.** Any `colr` type other than `nclx`, `nclc`, `rICC` or `prof` is refused as malformed. Rejected: ignoring unknown colour types, which could carry data outside the allowlist.

5. **QuickTime `wave` box in `mp4a`.** QuickTime .mov files wrap the ESDS inside a `wave` box in the mp4a sample entry. The parser looks for `esds` both directly and inside `wave`. QuickTime version 1 audio entries have 16 extra bytes before child boxes. Version 2 is refused.

6. **The sync gap includes the last segment.** The gap from the last sync sample to the end of the track counts, not only gaps between consecutive sync samples. The first entry of `stss` must be sample 1; a file that does not start at a sync sample is refused. `stss` is required for the video track.

7. **SBR signalling without SBR active is accepted.** ffmpeg and phone encoders write `0x2B7` with `extAOT=5` and `sbrPresentFlag=0` in AAC-LC output. This signals SBR capability without enabling it. Only `sbrPresentFlag == 1` (SBR active) is refused. Rejected: refusing any `0x2B7` extension, which would refuse every standard AAC-LC file.

8. **Bitrate is computed from the whole file, not the video samples.** The average bitrate is `file_length * 8 * timescale / duration`, where duration is the shorter of `mdhd` and `stts` sum, so audio and container overhead count. Rejected: summing only the video sample sizes, which would undercount.

9. **Every SPS is validated.** Not just the first; `avcC` with zero SPSs is refused. Each SPS must have NAL type 7, `profile_idc`, constraint flags and `level_idc` matching the `avcC`'s, and for High profile, 4:2:0 chroma at 8 bits. Its cropped size must be that of `avc1`. Rejected: checking only the first SPS, which lets a hostile file carry an unchecked second SPS.

10. **ESDS structure is strict.** Only `ES_Descriptor` (tag 3) with no stream dependence, URL or OCR flags, containing `DecoderConfigDescriptor` (tag 4) and `SLConfigDescriptor` (tag 6, predefined 0x02) with no trailing data at any level. Rejected: ignoring extra descriptors, which could carry data outside the allowlist.

11. **Interlaced video is refused.** The decision asks for what phones' encoders write, which is progressive. Rejected: accepting interlaced, because no player path was tested.

12. **Audio channel configuration is restricted to mono or stereo.** Channel configurations above 2 are refused. Rejected: accepting multichannel, which the pipeline does not test.

13. **All durations of a file agree within one second.** Players take the length from different places: the movie, the track, the edit list, the samples. If one of them could say 1 second and another 10 minutes, the description would be true for some players only. One second leaves room for the encoder's delay and for a sound track that ends a little later. Rejected: comparing only within a track, which lets the sound run minutes longer than the described video. Audio more than one second longer or shorter than the video is therefore refused.

14. **`describe` does not judge the rest of `mdat` or whether durations agree.** A phone's recording interleaves the samples of its metadata track, and a trimmed one keeps samples its edit list skips. The clean copy leaves both out, so only `inspect` refuses them. Rejected: one rule for both, under which a recording with a metadata track could not be described.

## Rules taken from memory of a standard

These rules come from memory of ISO/IEC 14496-12, 14496-15, 14496-3 and the H.264 specification. They could not be checked against the standard's text:

- Box structure: 32-bit and 64-bit sizes, size 0 meaning "to end of file", size 1 meaning extended 64-bit size, minimum size of 8 (or 16 for extended)
- Full box header: version (1 byte) and flags (3 bytes) after the box type
- `tkhd` field layout: version 0 and version 1, the duration position, the matrix at offset 36/48 from body after version/flags
- `mvhd` and `mdhd` field layout: timescale and duration positions for version 0 and 1
- `avc1` visual sample entry: 78 bytes (8 SampleEntry + 70 VisualSampleEntry) before child boxes; width at byte 24, height at byte 26
- `avcC`: configurationVersion, profile_idc, constraint flags, level_idc, numSPS, SPS length and data, numPPS, PPS length and data, trailing High profile fields
- SPS: NAL type 7, profile_idc, constraint flags, level_idc; for High profile, chroma_format_idc, bit_depth, seq_scaling_matrix; then log2_max_frame_num, pic_order_cnt_type, max_num_ref_frames, pic_width_in_mbs_minus1, pic_height_in_map_units_minus1, frame_mbs_only_flag, cropping offsets
- Emulation prevention bytes: `0x00 0x00 0x03` in NAL unit data replaced by `0x00 0x00`
- `mp4a` audio sample entry: 28 bytes fixed data, version field at offset 8; QuickTime version 1 adds 16 bytes, version 2 has 72 bytes
- ESDS descriptor hierarchy: tags 3, 4, 5, 6; variable-length size encoding; flags byte in ES_Descriptor
- AudioSpecificConfig: audioObjectType in the top 5 bits, then freq index (4 bits, table of 13 rates), channel config (4 bits), GASpecificConfig (3 bits), optional `0x2B7` SBR extension
- `stss`, `stsz`, `stco`, `co64`, `stsc`, `stts`, `ctts` field layouts: full box header, then count, then entries
- Transformation matrix: 3x3 in 16.16 and 2.30 fixed-point
- `dref` structure: full box, entry count, entries with self-contained flag
- Scaling list parsing in the SPS: 6 lists of 16 entries, 2 of 64 entries, each preceded by a present flag and containing signed exp-golomb deltas

## Not here yet

- What the samples hold: a parameter set inside `mdat` can differ from the one in `avcC`, and nothing here sees it. The filter of step 3 walks the units and has to refuse it
- The fields the parser passes over without judging: the content of picture parameter sets, of a sequence parameter set after its cropping, of `pasp`, the `hdlr` name and the width and height in `tkhd`
- Writing the clean copy (step 2): fixed-value field checks (`ftyp` brands, zero times, empty names) belong to this step
- The SEI filter (step 3)
- Repackaging to fragmented MP4 segments (step 7)
- Audio-only files (step 8)
- Real phone recordings: the fixtures are synthetic. Short, impersonal clips from current iOS and Android stock cameras must be tested before this is used in production
- A fuzz target

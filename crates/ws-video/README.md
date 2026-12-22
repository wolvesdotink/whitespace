# ws-video

Reads untrusted MP4 and QuickTime files for the Whitespace hub: box structure, codec checks and limits. [Decision record 0004](../../docs/decisions/0004-video-and-audio.md) says why.

The crate answers a description of the file or a refusal with a code. It writes no file, decodes no frame and nothing calls it yet. It is step 1a of the video pipeline: read the box tree and judge the file.

## Two entry points

- `describe` reads the box tree and returns a `VideoDesc` that includes any box types outside the allowlist. The client core uses it to understand a phone's recording before it writes the clean copy.
- `inspect` does the same and then refuses if any limit is exceeded or if boxes outside the allowlist are present. The hub uses it.

Both share one reader. `inspect` is `describe` plus the limit checks.

## What it accepts

H.264 Baseline, Main or High profile at 8 bits and 4:2:0, with optional AAC-LC audio, in MP4 or QuickTime. One video track and at most one audio track.

## Refusals

| Code | When |
|---|---|
| `io_error` | Could not read the input |
| `truncated` | The file ends before the box structure does |
| `malformed` | A structural fault: bad box size, missing required box, bad SPS or ESDS |
| `over_limit` | File size, duration, bitrate, sync gap, dimensions or moov size exceeded |
| `fragmented` | `moof` at the top level or `mvex` inside `moov` |
| `no_video_track` | No track with handler type `vide` |
| `multiple_video_tracks` | More than one video track (inspect only) |
| `multiple_audio_tracks` | More than one audio track (inspect only) |
| `disallowed_track` | A track that is not video or audio (inspect only) |
| `unsupported_codec` | The video sample entry is not `avc1` |
| `unsupported_profile` | Not Baseline, Main or High, or not 8-bit, or not 4:2:0 |
| `unsupported_rotation` | The `tkhd` matrix is not a right-angle rotation |
| `unsupported_edit_list` | The edit list is outside the accepted pattern |
| `unsupported_audio` | The audio is not AAC-LC (object type 2 in the ESDS) |
| `non_allowlist_boxes` | Boxes outside the allowlist are present (inspect only) |

## Input

The parser reads through `VideoInput`, a trait with `read_at` and `len`. An implementation for `Vec<u8>` and `&[u8]` is provided. The hub implements it over a stream from storage; the client core over a file on the device.

## Bound on bytes read

The parser reads the `moov` box into memory (bounded by `MAX_MOOV_BYTES`, 4 MiB) and skips `mdat`. The moov of a ten-minute, 60-fps video with one AAC-LC audio track holds sample tables of about 1.5 MiB:

- Video (36,000 samples): stts 288 KB + ctts 288 KB + stss 1.2 KB + stsc 432 KB + stsz 144 KB + stco 144 KB = about 1.3 MiB
- Audio (25,900 frames at 44.1 kHz / 1024): stts ~24 B + stsz 103 KB + stco 103 KB = about 207 KB
- Overhead (mvhd, tkhd, mdhd, hdlr, stsd, etc.): about 2 KB

Total about 1.5 MiB. The 4 MiB bound covers it with margin.

## Edit lists

The parser accepts: no edit list, one entry with `media_time >= 0`, or two entries where the first is an empty edit (`media_time == -1`) and the second has `media_time >= 0`. Any other edit list is refused.

## Rotation

The `tkhd` transformation matrix must be one of the four right-angle rotations (0, 90, 180, 270 degrees clockwise). The identity, and the matrices that iPhones and Android cameras write for portrait recording. Any other matrix is refused. The displayed dimensions swap width and height for 90 and 270 degrees.

## Fixtures

The test fixtures under `tests/fixtures/` are committed. The script `make_fixtures.sh` beside them states the exact ffmpeg commands and version (`n9.1-7-gb19b76de55-20261203`). It is not run in CI. Total fixture size is about 238 KB.

## Decisions

1. **`avc3` is refused.** `avc3` stores parameter sets in-band rather than in `avcC`, which makes parsing more complex and is not what phone exports write. Rejected: accepting `avc3` with in-band SPS parsing, which the clean-copy step would strip anyway.

2. **10-bit and non-4:2:0 are refused for all profiles.** Baseline and Main are implicitly 8-bit 4:2:0. For High, the SPS is parsed to verify `chroma_format_idc == 1` and `bit_depth_luma_minus8 == 0`. Rejected: accepting 10-bit High for future HDR, which would need tone mapping the hub does not do.

3. **ICC profiles in `colr` are refused.** The `colr` box types `nclx` and `nclc` carry colour codes only. `rICC` and `prof` carry ICC profiles, which the allowlist does not accept. Rejected: accepting ICC profiles, which the clean copy would have to carry and the hub could not interpret.

4. **QuickTime `wave` box in `mp4a`.** QuickTime .mov files wrap the ESDS inside a `wave` box in the mp4a sample entry. The parser looks for `esds` both directly and inside `wave`. QuickTime version 1 audio entries have 16 extra bytes before child boxes.

5. **The sync gap includes the last segment.** The gap from the last sync sample to the end of the file counts, not only gaps between consecutive sync samples. A file without `stss` has every sample as a sync sample, so the gap is zero.

## Rules taken from memory of a standard

These rules come from memory of ISO/IEC 14496-12, 14496-15, 14496-3 and the H.264 specification. They could not be checked against the standard's text:

- Box structure: 32-bit and 64-bit sizes, size 0 meaning "to end of file", size 1 meaning extended 64-bit size, minimum size of 8 (or 16 for extended)
- Full box header: version (1 byte) and flags (3 bytes) after the box type
- `tkhd` field layout: version 0 (84 bytes of content) and version 1, the matrix at offset 36/48, width and height as 16.16 fixed-point after the matrix
- `mvhd` and `mdhd` field layout: timescale and duration positions for version 0 and 1
- `avc1` visual sample entry: 78 bytes (8 SampleEntry + 70 VisualSampleEntry) before child boxes
- `avcC`: configurationVersion, profile_idc, constraint flags, level_idc, numSPS, SPS length and data
- SPS: profile_idc at the start, then constraint flags, level_idc; for High profile, chroma_format_idc and bit_depth follow seq_parameter_set_id as exp-golomb coded values
- Emulation prevention bytes: `0x00 0x00 0x03` in NAL unit data replaced by `0x00 0x00`
- `mp4a` audio sample entry: 28 bytes fixed data, version field at offset 8; QuickTime version 1 adds 16 bytes
- ESDS descriptor hierarchy: tags 3 (ES_Descriptor), 4 (DecoderConfigDescriptor), 5 (DecoderSpecificInfo); variable-length size encoding
- AudioSpecificConfig: audioObjectType in the top 5 bits (2 = AAC-LC, 5 = SBR/HE-AAC)
- `stss`, `stsz`, `stco`, `co64` field layouts: full box header, then count, then entries
- Transformation matrix: 3x3 in 16.16 and 2.30 fixed-point; the four right-angle rotation matrices

## Not here yet

- Writing the clean copy (step 1b)
- The SEI filter (step 1c)
- Repackaging to fragmented MP4 segments (step 5)
- Audio-only files (step 6)
- Real phone recordings: the fixtures are synthetic. Short, impersonal clips from current iOS and Android stock cameras must be tested before this is used in production
- A fuzz target

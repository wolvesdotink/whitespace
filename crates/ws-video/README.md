# ws-video

Reads untrusted MP4 and QuickTime files for the Whitespace hub: box structure, codec checks and limits. [Decision record 0004](../../docs/decisions/0004-video-and-audio.md) says why.

The crate answers a description of the file or a refusal with a code. It writes no file, decodes no frame and nothing calls it yet. It is step 1 of the video pipeline: read the box tree and judge the file.

## Two entry points

- `describe` reads the box tree and returns a `VideoDesc` that includes any box types outside the allowlist. The client core uses it to understand a phone's recording before it writes the clean copy.
- `inspect` does the same and then refuses if any limit is exceeded or if boxes outside the allowlist are present. The hub uses it.

Both share one reader. `inspect` is `describe` plus the limit checks.

## What it checks

The allowlist is the one of decision 0004 "Metadata: an allowlist, and a file written anew". Any box at any level outside the allowlist goes on the non-allowlist list; `inspect` refuses such a file. Exactly one `ftyp`, one `moov`, one `mdat`. Inside `moov`: `mvhd`, tracks. Inside each track: `tkhd`, `edts`/`elst`, `mdia` with `mdhd`, `hdlr`, `minf` with `vmhd` or `smhd`, `dinf`/`dref` (self-contained only), and `stbl` with `stsd` (one entry), `stts`, `ctts`, `stss`, `stsc`, `stsz`, `stco` or `co64`. Inside `avc1`: `avcC`, `colr` (`nclx`/`nclc` only), `pasp`. Inside `mp4a`: `esds` or `wave`/`esds`. `free`, `skip`, `wide`, `udta`, `meta`, `uuid` and every other box go on the list.

The duration limit applies to the largest duration the file declares (the `mdhd` duration of the video track). Durations are compared without division, in `u128`. The average bitrate is the whole file's length times 8 over the video track's duration, in `u128`.

The `stts` sample count must equal the `stsz` count. Every sample's byte range, resolved from `stsc` + `stco`/`co64` + `stsz`, must lie inside `mdat`. The `stss` entries must start at sample 1, be strictly increasing and within the sample count.

The `tkhd` matrix must have `u == 0`, `v == 0`, `w == 0x40000000`, and `a`, `b`, `c`, `d` must form one of the four right-angle rotations. Box versions above 1 are refused.

Edit lists: no entries, one entry with `media_time >= 0` and `media_rate == 1.0`, or two entries where the first is empty (`media_time == -1`) and the second has `media_time >= 0` and `media_rate == 1.0`.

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
| `unsupported_rotation` | The `tkhd` matrix is not a right-angle rotation with the required `u`, `v`, `w` |
| `unsupported_edit_list` | The edit list is outside the accepted pattern or the media rate is not 1 |
| `unsupported_audio` | The audio is not AAC-LC, or has explicit SBR/PS, or the descriptor structure is wrong |
| `non_allowlist_boxes` | Boxes outside the allowlist are present (inspect only) |

## Input

The parser reads through `VideoInput`, a trait with `read_at` and `len`. Implementations for `[u8]` and `Vec<u8>` are provided. The hub implements it over a stream from storage; the client core over a file on the device.

## Bound on bytes read

The parser reads the `moov` box into memory (bounded by `MAX_MOOV_BYTES`, 4 MiB) and skips `mdat`. The moov of a ten-minute, 60-fps video with one AAC-LC audio track holds sample tables of about 1.5 MiB:

- Video (36,000 samples): stts 288 KB + ctts 288 KB + stss 1.2 KB + stsc 432 KB + stsz 144 KB + stco 144 KB = about 1.3 MiB
- Audio (25,900 frames at 44.1 kHz / 1024): stts ~24 B + stsz 103 KB + stco 103 KB = about 207 KB
- Overhead (mvhd, tkhd, mdhd, hdlr, stsd, etc.): about 2 KB

Total about 1.5 MiB. The 4 MiB bound covers it with margin.

## Fixtures

The test fixtures under `tests/fixtures/` are committed. The script `make_fixtures.sh` beside them states the exact ffmpeg commands and version (`n9.1-7-gb19b76de55-20261203`), including a post-processing step that strips non-allowlist boxes (such as `btrt`, `udta`, `sgpd`) and fixes chunk offsets. Each valid fixture decodes with `ffmpeg -v error -i <f> -f null -`. It is not run in CI. Total fixture size is about 228 KB.

## Decisions

1. **`avc3` is refused.** `avc3` stores parameter sets in-band rather than in `avcC`, which makes parsing more complex and is not what phone exports write. Rejected: accepting `avc3` with in-band SPS parsing, which the clean-copy step would strip anyway.

2. **10-bit and non-4:2:0 are refused for all profiles.** Baseline and Main are implicitly 8-bit 4:2:0. For High, the SPS is parsed to verify `chroma_format_idc == 1` and `bit_depth_luma_minus8 == 0`. Rejected: accepting 10-bit High for future HDR, which would need tone mapping the hub does not do.

3. **ICC profiles in `colr` are refused.** The `colr` box types `nclx` and `nclc` carry colour codes only. `rICC` and `prof` carry ICC profiles, which the allowlist does not accept. Rejected: accepting ICC profiles, which the clean copy would have to carry and the hub could not interpret.

4. **Unknown `colr` types are refused.** Any `colr` type other than `nclx`, `nclc`, `rICC` or `prof` is refused as malformed. Rejected: ignoring unknown colour types, which could carry data outside the allowlist.

5. **QuickTime `wave` box in `mp4a`.** QuickTime .mov files wrap the ESDS inside a `wave` box in the mp4a sample entry. The parser looks for `esds` both directly and inside `wave`. QuickTime version 1 audio entries have 16 extra bytes before child boxes. Version 2 is refused.

6. **The sync gap includes the last segment.** The gap from the last sync sample to the end of the file counts, not only gaps between consecutive sync samples. A file without `stss` has every sample as a sync sample, so the gap is zero. The first entry of `stss` must be sample 1; a file that does not start at a sync sample is refused.

7. **SBR signalling without SBR active is accepted.** ffmpeg and phone encoders write `0x2B7` with `extAOT=5` and `sbrPresentFlag=0` in AAC-LC output. This signals SBR capability without enabling it. Only `sbrPresentFlag == 1` (SBR active) or `extAOT == 22` (PS) is refused. Rejected: refusing any `0x2B7` extension, which would refuse every standard AAC-LC file.

8. **Bitrate is computed from the whole file, not the video samples.** The average bitrate is `file_length * 8 * timescale / duration_ticks`, so audio and container overhead count. Rejected: summing only the video sample sizes, which would undercount.

9. **Every SPS is validated.** Not just the first; `avcC` with zero SPSs is refused. Each SPS must have NAL type 7 and `profile_idc` matching the `avcC`'s. Rejected: checking only the first SPS, which lets a hostile file carry an unchecked second SPS.

10. **ESDS structure is strict.** Only `ES_Descriptor` (tag 3) with no stream dependence, URL or OCR flags, containing `DecoderConfigDescriptor` (tag 4) and `SLConfigDescriptor` (tag 6) with no trailing data. Rejected: ignoring extra descriptors, which could carry data outside the allowlist.

## Rules taken from memory of a standard

These rules come from memory of ISO/IEC 14496-12, 14496-15, 14496-3 and the H.264 specification. They could not be checked against the standard's text:

- Box structure: 32-bit and 64-bit sizes, size 0 meaning "to end of file", size 1 meaning extended 64-bit size, minimum size of 8 (or 16 for extended)
- Full box header: version (1 byte) and flags (3 bytes) after the box type
- `tkhd` field layout: version 0 (84 bytes of content) and version 1, the matrix at offset 36/48
- `mvhd` and `mdhd` field layout: timescale and duration positions for version 0 and 1
- `avc1` visual sample entry: 78 bytes (8 SampleEntry + 70 VisualSampleEntry) before child boxes
- `avcC`: configurationVersion, profile_idc, constraint flags, level_idc, numSPS, SPS length and data
- SPS: NAL type 7, profile_idc at the start, then constraint flags, level_idc; for High profile, chroma_format_idc and bit_depth follow seq_parameter_set_id as exp-golomb coded values
- Emulation prevention bytes: `0x00 0x00 0x03` in NAL unit data replaced by `0x00 0x00`
- `mp4a` audio sample entry: 28 bytes fixed data, version field at offset 8; QuickTime version 1 adds 16 bytes, version 2 has 72 bytes
- ESDS descriptor hierarchy: tags 3 (ES_Descriptor), 4 (DecoderConfigDescriptor), 5 (DecoderSpecificInfo), 6 (SLConfigDescriptor); variable-length size encoding; flags byte in ES_Descriptor
- AudioSpecificConfig: audioObjectType in the top 5 bits, then freq index, channel config, GASpecificConfig, and optional `0x2B7` SBR/PS extension with sbrPresentFlag
- `stss`, `stsz`, `stco`, `co64`, `stsc`, `stts` field layouts: full box header, then count, then entries
- Transformation matrix: 3x3 in 16.16 and 2.30 fixed-point; `u`, `v` at positions 2 and 5, `w` at position 8
- `dref` structure: full box, entry count, entries with self-contained flag in flags byte

## Not here yet

- Writing the clean copy (step 2): fixed-value field checks (`ftyp` brands, zero times, empty names) belong to this step
- The SEI filter (step 3)
- Repackaging to fragmented MP4 segments (step 7)
- Audio-only files (step 8)
- Interlaced H.264: decision 0004 does not mention interlaced; the parser accepts it
- Real phone recordings: the fixtures are synthetic. Short, impersonal clips from current iOS and Android stock cameras must be tested before this is used in production
- A fuzz target
- Whether `mdat` holds exactly the samples the tables name and no other bytes: the parser checks that every sample lies inside `mdat`, but does not check for extra bytes between or after samples

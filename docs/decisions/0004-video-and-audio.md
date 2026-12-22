# 0004: Video and audio pipeline

Status: proposed, 2026-12-22. Applies to `crates/modules/media` and the new crates it names.

## Decision

We start with a container parser in memory-safe Rust that reads one narrow form of MP4 and QuickTime, enforces limits, removes metadata, and repackages the same compressed samples as fragmented MP4 segments with an HLS playlist, one rendition at the original resolution. No compressed frame is ever decoded on the hub. The app removes metadata before upload, and the hub's parser refuses an original that still carries it, as `ws-imaging` does for images (`crates/ws-imaging/README.md` "Metadata", `crates/modules/media/README.md` near lines 172 to 189). In a second step we add a stateless transcoding service on its own servers, reached over HTTP as the comment reviewer is (`crates/ws-reviewer-http`): it gets bytes, returns bytes, holds no signing key and no database credential. The hub checks what comes back with the same parser and signs the derivation itself.

The plan says "ffmpeg for video" and "HLS for video". We change the first to: "a container parser in memory-safe Rust for the first rendition, a stateless transcoding service for extra renditions". The alternative we rejected is running ffmpeg from the start. The service, its servers and their confinement are more work and more cost than the parser, and step 1 needs none of it.

### What step 1 accepts

H.264 Baseline, Main or High profile at 8 bits, with AAC-LC audio, in MP4 or QuickTime. One video track and at most one audio track. The longest gap between keyframes is bounded so that each segment stays under the 32 MiB role limit of storage section 7.2: at 25 Mbit/s a 10-second gap gives about 31 MB, so the parser enforces a maximum of 10 seconds. The derivation's limit of 2,048 objects (storage section 9.2) bounds video duration: with 6-second segments, one master and one media playlist, about (2,048 minus 2) times 6 = 12,276 seconds, over three hours.

B-frames are carried: the parser preserves composition time offsets (`ctts`) in each segment. A single edit list entry that shifts the start is applied; more than one entry is refused. Everything else is refused before upload: 10-bit HEVC, HDR and Dolby Vision (the picker's H.264 export drops them), variable frame rate, fragmented MP4 as input, WebM, 3GP and Ogg.

Phones record HEVC by default. The app asks the operating system's picker for a compatible export (H.264), which the phone's own hardware encoder makes. This is a transcode on the device by the operating system. On iOS, `AVAssetExportSession` with the highest-quality H.264 preset takes about 2 to 10 seconds for a 60-second clip at 1080p; on Android, `MediaCodec`'s hardware encoder at a comparable preset takes a similar order of time (R, Apple and Android developer documentation; read, not measured on a device). It costs battery, though less than a software transcode. This is the part of "the device does the work" the proposal keeps. On the web the person picks a file; one that does not fit is refused with a message that names the accepted format.

Rotation: the `tkhd` transformation matrix is kept and players honour it (R, ISO 14496-12), so a rotated recording plays upright without a pixel transcode. No cropping and no trimming in step 1: both need sample-accurate edits or pixel decoding. The story viewer fits the video into its 9:16 frame.

Audio in step 1 is AAC-LC in MP4 only. Opus in Ogg is refused: Opus in fragmented MP4 over HLS does not play in Safari (R, Apple HLS authoring specification), and an Ogg-to-fMP4 repackage of Opus needs the transcoding service or a pure Rust decoder. Audio segments are 30 seconds each, so the 2,048-object limit covers about 17 hours.

### Metadata removal

The container parser is one crate, used twice: in the client core (`crates/ws-ffi`), where it writes a clean copy before upload, and in the hub's scan, where it refuses an original that still carries a listed box or field. The listed items:

- `udta` and `meta` boxes with their children: `©xyz`, `©too`, `©mod`, `©swr` and other location, make, model and software atoms.
- XMP in `uuid` boxes.
- Timed metadata tracks.
- Creation and modification times of `mvhd`, `tkhd` and `mdhd`: zeroed.
- Names in `hdlr` description fields.

A container-level copy does not touch SEI user data inside the stream: `ffmpeg -map_metadata -1 -c copy` leaves the `mdat` byte-for-byte identical, so the encoder's user-data SEI stays (M, tested with ffmpeg n9.1-7; the `mdat` of the original and the copy are the same bytes). The parser also drops user data from the SEI NAL units (NAL unit type 6) of the video samples: it reads NAL unit headers and the SEI payload headers, removes the payloads of type 4 (user data registered by ITU-T T.35) and type 5 (unregistered user data, where encoders write their name and settings; H.264 annex D), keeps the other payloads, and rewrites the sample sizes in `stsz`. Captions carried in type 4 go with them. No pixel decoding is needed.

What no step removes: anything in the picture or the sound itself.

### What one rendition means

Phones record 1080p at roughly 8 to 25 Mbit/s and 4K at 40 to 80 Mbit/s (R, Apple and Android camera documentation; ranges across devices and settings). One rendition at the phone's bitrate means a person on a slow connection waits or stalls. Step 1 addresses this with a limit the picker's export preset keeps: the app requests at most 1080p, and the parser enforces a maximum bitrate of 25 Mbit/s. A 4K original is refused.

A parser that never decodes makes every viewer's decoder the first to read hostile frames. The hub protects itself, not the viewer. That is not "the same risk as `ws-imaging`": `ws-imaging` decodes every pixel before publication.

### The poster and display hints

Without decoding, the hub has no frame. The app makes the poster from a frame with the operating system's own calls and uploads it as an image. The image scan of `ws-imaging` checks it like any other image, and the display hints (blurhash, dominant colour, luminance) come from that image. The hub cannot check that the poster is a frame of the video; a poster that misrepresents its video is a matter for a report, like a caption. In the posts protocol the poster is a creator-uploaded image the video block names (posts section 10.4), not a hub derivation.

For moderation: the publish-time scan covers the container and the poster, not any frame of the video. A moderator sees the poster blurred until opened, then the video in the player. The duties under the Digital Services Act and the Regulation on Terrorist Content that the plan names need legal review before video opens to the public.

### The transcoding service

`ws-worker` connects to Postgres (`bins/ws-worker/src/main.rs`), and only the hub binary holds the hub media key (`crates/ws-app/tests/module_boundaries.rs`). The later step is a stateless transcoding service on its own servers, reached over HTTP as the comment reviewer is: it gets bytes, returns bytes, holds no signing key and no database credential. The hub checks what comes back with the same container parser and signs the derivation itself.

What confinement cannot give: code that takes over ffmpeg can return renditions that show something other than the original, and the hub would sign them. What bounds that: the original stays the signed truth, and a viewer on the lowest rendition sees the forgery but can compare with the creator's original. This is why the proposal does not start with the service.

## Criteria

1. **Hostile input.** What code touches a stranger's bytes, in which process, with what it could reach if it went wrong.
2. **What a viewer gets.** Playback on iOS, Android and browsers; seeking; stories that start at once; audio waveform.
3. **What moderation needs.** Poster frame, preview, what a moderator sees.
4. **Privacy.** Metadata removal: location, device, recording time, in-stream encoder data.
5. **Licences and patents.** ffmpeg's licence, patent pools, what `deny.toml` sees. Needs legal review.
6. **Cost and energy.** CPU seconds per minute of video; storage for extra renditions.
7. **Determinism and tests.** Same input, same output bytes; what CI installs.
8. **The protocols.** What they already allow, what each way needs changed.

## Comparison

Each cell is marked M (measured on this machine, a Ryzen 7 5800X with 16 threads) or R (read in upstream documentation, source or advisories).

### Hostile input

| Way | What runs | What it can reach |
|---|---|---|
| 1. Transcoding service | C code (libavformat, libavcodec) in a stateless process with no signing key, no database, no network beyond the hub's HTTP requests (R) | The renditions it writes. A code-execution fault inside ffmpeg can forge renditions; the original stays the signed truth |
| 2. Container parser | Rust in the hub binary, under the hostile-input lints. No frame is decoded. The parser reads atoms, copies compressed samples, removes metadata and SEI user data (R) | Everything the hub process can. The hub protects itself; every viewer's decoder is the first to read the compressed frames |
| 3. Device transcodes | The hub runs only the parser (way 2). The hub cannot verify that device-made renditions match the original without decoding (R) | Same as way 2 for the container check |
| 4. Pure Rust codecs | Pure Rust decoders exist for AAC-LC and Opus (`symphonia` and others; R, crates.io) and for AV1 (`rav1d`; R). No usable memory-safe decoder exists for H.264 or HEVC (R) | For audio waveforms, `symphonia` could decode in memory-safe Rust. For video, not viable |
| 5. Mixture (2 now, 1 later) | Way 2 now; way 1 added for extra renditions later | Way 2's risk now; way 1's risk later, only on the service's servers |

### What a viewer gets

| Way | Renditions | Seeking | Stories | Audio |
|---|---|---|---|---|
| 1. Service | Multiple, adaptive bitrate (R) | Fast, aligned keyframes | Low rendition starts fast | Waveform extracted |
| 2. Parser | One, at the original bitrate | Works with regular sync samples | 1080x1920 at 2 to 6 Mbit/s (R), 4G handles it | Repackaged; no waveform without decoding |
| 3. Device | Whatever the device made | Depends on output | Waits for encode: 2 to 10 s for 60 s (R) | Same as way 2 for the hub |
| 5. Mixture | Way 2 now; way 1 later | Way 2 now | One rendition is enough | Waveform in the second step |

HEVC: not accepted in step 1; the picker exports H.264. For the record: Safari plays HEVC on all platforms (R). Chrome and Firefox play it when the system has a hardware decoder (R, caniuse.com 2026-12; read, not verified in a browser). Browsers can transcode through WebCodecs, with support that varies by browser and hardware (R, MDN); the reasons against device transcoding are that support is uneven and the hub cannot check a device-made rendition against the original without decoding. An HLS player starts on one variant; it does not probe several (R, HLS specification).

### Cost and energy

Measured with a synthetic silent 1080p video (`ffmpeg -f lavfi -i mandelbrot`, libx264 CRF 23, 30 fps). The measurement used ffmpeg as a stand-in for a parser that does not exist yet.

| Operation | Wall-clock for 60 s of 1080p | CPU time | Mark |
|---|---|---|---|
| Transcode to 3 H.264 HLS renditions (720p, 480p, 360p) | 14.7 s | 152 s | M |
| Remux to fMP4 HLS, one rendition, no re-encoding | 0.077 s | negligible | M |
| Extract one poster frame as JPEG | 0.087 s | negligible | M |
| Strip container metadata and remux | 0.057 s | negligible | M |

The `infra/` pools use `cpx22` for hub and worker (`infra/variables.tf`): 4 shared vCPU, 8 GB RAM ([Hetzner Cloud pricing](https://www.hetzner.com/cloud); R, `infra/README.md`). Extrapolation for the transcoding service: 152 CPU-seconds / 4 vCPU = 38 seconds wall-clock for 60 seconds of video, assuming full use of the shared vCPU. Shared scheduling can double that, so 38 to 76 seconds (not verified on that hardware).

Way 2 adds near-zero CPU cost: 0.077 seconds for 60 seconds of video (M). Storage: the original stays beside the derived segments, so step 1 stores about twice the upload. At 1080p and 10 Mbit/s average, one minute of video is about 75 MB uploaded and about 150 MB stored; each viewer streams about 75 MB per minute watched. For the public cost page: at the account's first minute of video, storage rises by about 150 MB and each view adds about 75 MB of traffic.

### Determinism and tests

Way 2 is deterministic: compressed samples are copied byte-for-byte, segment headers come from fixed templates with integer arithmetic. Same input, same output. Tests pin it, as `ws-imaging` pins its output. CI installs nothing. Way 1 (ffmpeg) is not deterministic across versions (R): tests pin the version by checksum and compare output by structure.

### Licences and patents

This paragraph needs legal review.

ffmpeg is LGPL-2.1-or-later in a minimal build, GPL-2.0-or-later with libx264 (R, ffmpeg.org). As a stateless service it is not linked into the hub binary, so `deny.toml` does not see it. The licence obligations of a packaged ffmpeg binary under AGPL-3.0 need a lawyer's review.

H.264 is covered by Via LA's AVC patent pool (R; Via LA, formerly MPEG LA for AVC). HEVC is covered by Via LA and Access Advance (R). AAC is covered by Via LA (R). Whether repackaging without encoding or decoding, or serving streams a user encoded, requires a licence from these pools requires legal review. AV1 and Opus are royalty-free (R, AOM patent licence, RFC 6716). AV1 hardware decoding on iPhones needs iPhone 15 Pro or later (R, Apple A17 Pro specifications; read, not verified).

## What changes in the plan and the protocols

**Plan.** The architecture table's "ffmpeg for video" becomes "a container parser in memory-safe Rust for the first rendition, a stateless transcoding service for extra renditions". "HLS for video" stays.

**Storage protocol.** Audio media types need a code for `audio/mp4` in section 7.1. Section 9.3 must allow `audio/mp4` segments in a media playlist. The 2,048-object limit of section 9.2 bounds both video and audio duration; "no length limit" for audio is not achievable within it.

**Posts protocol.** The video block (type 3, reserved in section 8.6) needs its fields: original content id, aspect ratio, duration, optional poster content id and alt text. An audio block needs a new type code with fields for the original, duration, title and optional cover-image content id.

**Stories protocol.** A video block in a story at 9:16, as an image block does. The expiry and leases work as for image stories.

**Media module.** Registration today buffers up to 64 MiB in one request (`crates/modules/media/README.md` near line 174); a video does not fit that. The video scan must read from the provider in a stream and run as a task of `ws-worker`, not in the registration request. Derivations (their storage, leases and signing) are not built yet and are a step of their own before repackaging can publish anything.

## Dependencies

**Way 2 (the first step).** One new crate, `ws-video`, with no dependencies beyond `ws-core`. It reads MP4 and QuickTime container structures in pure Rust, under the hostile-input lints. It goes into `HOSTILE_CRATES` in `scripts/rules.mjs`. It needs a fuzz target.

**Way 1 (the second step).** ffmpeg as an external binary on the transcoding service's servers, pinned by version and checksum in CI and in the deployment. It is not a Cargo dependency and `deny.toml` does not see it. The service needs its own server pool in `infra/`.

## Build steps

Each step is one change. A step that depends on another says so.

1. **The container parser as a crate.** `crates/ws-video`, with the hostile-input lints, reads MP4 and QuickTime atom trees. It accepts the subset of "What step 1 accepts" above: H.264 Baseline/Main/High at 8 bits, AAC-LC, one video track and at most one audio, up to 1920x1080, up to 25 Mbit/s, keyframe interval up to 10 seconds, up to 4 GiB. It strips metadata and SEI user-data NAL units. It reports duration, dimensions, codec, bit rate, frame rate and whether audio is present. Property tests and a fuzz target from the first commit.
2. **The parser in the client core.** `crates/ws-ffi` uses `ws-video` to write a clean copy before upload: metadata and SEI removed, the subset enforced. Depends on step 1.
3. **The picker's export and the refusal.** The app asks the operating system's picker for an H.264 export at up to 1080p. A file that does not fit is refused with a message that names the accepted format. Depends on step 2.
4. **Repackaging to fMP4 segments and an HLS playlist.** In `ws-video`: fragmented MP4 segments aligned on sync samples, each its own object with a content id, and a media playlist that names them by content id as storage section 9.3 requires. One rendition, no re-encoding. Depends on step 1.
5. **Audio repackaging.** In `ws-video`: parse AAC-LC in MP4, strip metadata, repackage as fMP4 segments (30-second) with a playlist. No waveform yet. Depends on step 1.
6. **Derivations.** The storage, leases and signing of derived objects in the media module. The hub signs a derivation (storage section 9) for each repackaged video or audio. Depends on steps 4 and 5.
7. **The video scan in the media module.** `crates/modules/media` calls `ws-video` to check and repackage video and audio originals. The scan reads from the provider in a stream and runs as a task of `ws-worker`, not in the registration request. It stores segments and playlists as derived objects through step 6. Depends on steps 4, 5 and 6.
8. **The poster from the device.** The app extracts a frame with the operating system's calls and uploads it as an image. The image scan checks it. Depends on step 7.
9. **The video block in the posts protocol.** Type 3 with its fields. The hub checks the aspect ratio against the video's dimensions. Update `ws-protocol`, the reference tests and the vectors. Depends on step 7.
10. **The audio block and audio media types.** A new block type, a code for `audio/mp4` in storage section 7.1, and the allowance in section 9.3. Depends on step 5.
11. **The app's video player.** Play HLS from the derivation: AVPlayer on iOS, ExoPlayer (Media3) on Android, hls.js on the web. Each segment through the protocol's verification path. Depends on step 9.
12. **The app's audio player and composer.** Play audio from HLS with a waveform display. The waveform is a placeholder until the transcoding service or a pure Rust decoder provides amplitude peaks. Depends on step 10.
13. **The composer's video block.** Pick a video, the picker exports to H.264, the client core strips and checks it, upload as an original. Depends on steps 3, 9 and 11.
14. **Stories with video.** A video story is one video block at 9:16. Expiry and leases work as for image stories. Depends on step 13.
15. **The stateless transcoding service.** A service on its own server pool in `infra/`. ffmpeg pinned by version and checksum. The hub sends the original over HTTP; the service transcodes to the requested renditions and returns segments. The hub checks them with `ws-video` and signs a derivation. The service holds no signing key and no database credential. Depends on step 7.
16. **Poster frame from the service.** The service extracts a JPEG from a keyframe near the start. The hub checks it with `ws-imaging` and stores it as a preview. Depends on step 15.
17. **Audio waveform.** The service, or `symphonia` for AAC-LC on the hub, extracts amplitude peaks for the waveform player. Depends on step 15 or step 5.

## Gaps we accept

- One rendition: every viewer plays the original bitrate, and slow connections wait or stall.
- No poster frame from the hub: the poster comes from the app and cannot be verified as a frame of the video.
- No frame-level scan at publish time: moderation covers the poster and the container, not the frames.
- No waveform for audio until the transcoding service or a pure Rust decoder.
- The hub does not decode video: a hostile compressed frame reaches the viewer's decoder without the hub checking it.
- No HEVC, no 4K in step 1: the picker exports H.264 at up to 1080p.
- No Ogg Opus until the transcoding service.

## Revisit when

- A share of uploads is refused because the picker's H.264 export does not fit the subset, or the bitrate limit is too low for the content creators use: triggers relaxing the subset or adding HEVC.
- A share of viewers stalls because one rendition at the phone's bitrate is too much: triggers the transcoding service (step 15).
- A memory-safe H.264 decoder matures in Rust: then the hub can decode frames for moderation.
- `symphonia` decodes AAC-LC reliably enough for waveforms on the hub, without the transcoding service.
- The legal review of the patent pools and the ffmpeg licence concludes.

## What stays open

These are for the owner:

1. **Music licensing for audio posts** (plan, open question 6). This decision does not answer it.
2. **Patent licences for serving H.264 and AAC** need legal review.
3. **Maximum video duration for posts and stories.** The 2,048-object limit allows over three hours; a lower limit is a proposal.
4. **When the second step is needed.** If stories at one rendition are enough for launch, the transcoding service follows.
5. **AV1 as a future rendition codec.** Royalty-free. iPhones play it only with a hardware decoder (iPhone 15 Pro and later); Android and the desktop browsers also decode it in software (R; read, not verified on devices). The trade-off is encoding cost against bandwidth.

Rule out, with the reason:

- A hosted transcoding service (not ours): the plan's hosting rules require servers the platform runs on declared infrastructure.
- GPU or hardware-encoder servers: Hetzner's Cloud API has no GPU server type (`infra/README.md`, "What the provider does not reach"), and hardware encoders are not available on shared vCPU.
- AV1 as the only codec: hardware decoding is limited to recent iPhones, and software decoding costs battery.

# 0004: Video and audio pipeline

Status: proposed, 2026-12-22. Applies to `crates/ws-media` and the new crates it names.

## Decision

We start with a container parser in memory-safe Rust that reads the structure of MP4 and QuickTime files, enforces limits (duration, dimensions, bit rate, codecs, tracks), strips metadata a person did not mean to publish, and repackages the same compressed samples as fragmented MP4 segments with an HLS playlist, one rendition at the original resolution. No compressed frame is ever decoded on the hub. In a second step, when phase 3 needs extra renditions, poster frames or a waveform, we add ffmpeg on a confined worker pool, fed by the job queue, with no network, its own user, a read-only root, resource limits and a seccomp filter.

The plan says "ffmpeg for video" and "HLS for video". We change the first to: "a container parser in memory-safe Rust for the first rendition, ffmpeg confined on a worker pool for extra renditions". The alternative we rejected is running ffmpeg from the start on every upload. Its C parsers would touch every byte a stranger sends, and no confinement makes a code execution inside the box harmless if the box holds the hub's signing keys or database. The container parser keeps the hub's house rule (no C code on bytes from strangers inside the hub binary) for the common path, and confines ffmpeg to a pool that holds nothing worth reaching.

The cost: one rendition means every viewer plays the original resolution, which costs bandwidth on slow connections and rules out adaptive bitrate until the second step. Stories are short and vertical, shot on current phones at 1080x1920 or higher, and start faster from one rendition than from an adaptive playlist that probes several. The first step covers them well.

## Criteria

1. **Hostile input.** What code touches a stranger's bytes, in which process, with what it could reach if it went wrong.
2. **What a viewer gets.** Playback on iOS, Android and browsers; seeking; stories that start at once; audio waveform.
3. **What moderation needs.** Poster frame, preview, what a moderator sees.
4. **Privacy.** Metadata removal: location, device, recording time.
5. **Licences and patents.** ffmpeg's licence, patent pools, what `deny.toml` sees.
6. **Cost and energy.** CPU seconds per minute of video; storage for extra renditions.
7. **Determinism and tests.** Same input, same output bytes; what CI installs.
8. **The protocols.** What they already allow, what each way needs changed.

## Comparison

Each cell is marked M (measured on this machine, a Ryzen 7 5800X with 16 threads) or R (read in upstream documentation, source or advisories).

### Hostile input

| Way | What runs | What it can reach |
|---|---|---|
| 1. ffmpeg confined | C code (libavformat, libavcodec) in a separate process with no network, its own uid, a read-only root, rlimits and a seccomp filter (R) | Nothing. No signing key, no database, no network socket. The worker feeds bytes over a pipe. Renditions are signed by the hub on another machine |
| 2. Container parser | Rust in the hub binary, under the hostile-input lints. No frame is decoded. The parser reads atoms, copies compressed samples (R) | Everything the hub process can. Same risk as `ws-imaging`, mitigated the same way |
| 3. Device transcodes | The hub runs only the parser (way 2). Compressed bytes come from the device's encoder (R) | Same as way 2 for the container check |
| 4. Pure Rust codecs | No usable memory-safe H.264 or HEVC decoder exists (R, crates.io 2026-12). `h264-reader` parses NAL units but does not decode. `openh264-rs` wraps C. No pure-Rust AAC decoder. `rav1e` (AV1 encoder) has unsafe SIMD (R) | Not viable |
| 5. Mixture (2 now, 1 later) | Way 2 now; way 1 added for extra renditions later | Way 2's risk now; way 1's risk later, only on the confined pool |

### What a viewer gets

| Way | Renditions | Seeking | Stories | HEVC | Audio |
|---|---|---|---|---|---|
| 1. ffmpeg confined | Multiple (1080p, 720p, 480p, 360p), adaptive bitrate (R) | Fast, with aligned keyframes | Start from the low rendition | Re-encoded to H.264 for all browsers | Waveform extracted; Opus or AAC in fMP4 |
| 2. Container parser | One, at the original resolution | Works if the original has sync samples at regular intervals | 1080x1920 at 2 to 6 Mbit/s (R), 4G handles it | Not re-encoded; plays on Safari and Android, not Firefox (R, caniuse.com) | Repackaged; no waveform without decoding |
| 3. Device transcodes | Whatever the device made. Web clients cannot transcode (R) | Depends on device output | Waits for device to finish encoding: 5 to 15 s for 60 s of video (R) | The device can encode H.264 | Same as way 2 for the hub |
| 5. Mixture | Way 2 now; way 1 later | Way 2 now | One rendition is enough for stories | Addressed in the second step | Waveform in the second step |

### What moderation needs

Way 1 gives a poster frame and a low-resolution rendition for the moderator to review in the admin app. A scan of what the frames show becomes possible once a `ModerationScanner` for video exists. Way 2 gives no poster frame and no preview without decoding: the moderator watches the video itself, streamed from HLS. Way 3 is the same as way 2; a device-made poster is unverified. The mixture starts with way 2's limits and gains way 1's poster later.

### Privacy

Video and audio files carry metadata in MP4 `udta` and `meta` atoms, QuickTime `loci` and `xyz` atoms (GPS), `CNMN` (camera model), `CNCN` (camera serial), and creation/modification timestamps in `mvhd`.

Way 1: ffmpeg strips everything with `-map_metadata -1`. Measured: a test file with GPS and device metadata came out clean (M).

Way 2: the container parser copies only the atoms it accepts, an enumerated list as `ws-imaging` does for EXIF: `ftyp`, `moov` with `mvhd`, `trak`, `mdia`, `minf`, `stbl` and their standard children for sample tables, and `mdat`. Everything else is refused or stripped. This is reliable by construction: an unknown atom does not pass.

Way 3: the app strips before upload. The hub's parser (way 2) verifies that no refused atom remains.

### Licences and patents

ffmpeg is LGPL-2.1-or-later in a minimal build, GPL-2.0-or-later with libx264 and libx265 (R, ffmpeg.org). As a separate process it is not linked into the hub binary, so `deny.toml` does not see it and the AGPL boundary question does not arise for the hub binary. The confined pool's servers would run a GPL binary, which is compatible with AGPL-3.0 for the deployment.

H.264 is covered by MPEG LA's AVC patent pool. HEVC is covered by three pools: MPEG LA, HEVC Advance and Access Advance (R). AAC is covered by Via Licensing (R). Encoding requires a licence from each. Whether serving (distributing streams a user encoded) requires one is a question for legal review. AV1 and Opus are royalty-free under the AOM patent licence and IETF RFC 6716 (R).

Way 2 (the container parser) does not encode or decode. It copies compressed samples it did not create into a different container. The patent question is narrower than for way 1. A lawyer must still confirm.

Way 3 (device transcodes) uses the OS codec, which the phone vendor licences. The hub copies bytes. Same narrow question as way 2.

### Cost and energy

Measured on a Ryzen 7 5800X, 16 threads:

| Operation | Wall-clock for 60 s of 1080p | CPU time |
|---|---|---|
| Transcode to 3 H.264 HLS renditions (720p, 480p, 360p), `libx264 -preset medium -crf 23` | 14.7 s (M) | 152 s (M) |
| Remux to fMP4 HLS, one rendition, no re-encoding | 0.077 s (M) | negligible (M) |
| Extract one poster frame as JPEG | 0.087 s (M) | negligible (M) |
| Strip metadata and remux | 0.057 s (M) | negligible (M) |

The `infra/` pools use `cpx22`: 4 shared vCPU, 8 GB RAM at Hetzner, about 8.50 EUR/month (R, Hetzner Cloud pricing 2026-12). One such server transcodes about 1.5 seconds of video per wall-clock second (estimated from the ratio of 16 threads to 4 vCPU and the measured 14.7 s, so about 60 / (14.7 * 16/4) = 1.0 to 1.5 s/s, not verified on that hardware). A 60-second video takes about 40 to 60 seconds. A story of 15 seconds takes about 10 to 15 seconds. Extra renditions roughly triple the storage per video.

Way 2 adds near-zero CPU cost: 0.077 seconds for 60 seconds of video. No extra storage beyond the segments, which together are close to the original's size.

Way 3 moves the CPU cost to the person's device: about 5 to 15 seconds and noticeable battery for a 60-second video on a recent phone (R, Apple and Android developer documentation on hardware encoders). Data cost rises: the device uploads multiple renditions, roughly 2 to 4 times the original.

### Determinism and tests

Way 2 (the container parser) is deterministic: it copies compressed samples byte-for-byte and writes segment headers from fixed templates with integer arithmetic. Same input gives same output. Tests pin it, as `ws-imaging` pins its output. CI installs nothing.

Way 1 (ffmpeg) is not deterministic across versions and builds: floating-point paths in filters, codec option changes, timestamp rounding (R). Tests must pin the ffmpeg version by checksum and compare output by structure (segment count, durations, codec parameters), not byte-for-byte. CI must install a pinned ffmpeg.

### The protocols

What already exists. Storage section 7.1 defines video media types: 16 (`video/mp4`), 17 (`video/quicktime`), 18 (`video/mp2t`) and 19 (`application/vnd.apple.mpegurl`). Section 7.2 defines roles: original (4 GiB), rendition (1 GiB), HLS playlist (1 MiB), HLS segment (32 MiB). Section 9 defines derivations with up to 2048 objects: about 10 minutes of video in 3 renditions with 6-second segments. Section 9.3 defines how HLS playlists name segments by content id. Posts section 8.6 reserves block type 3 for video.

What each way needs changed, in the protocols but not in this change:

- **Video block** (posts protocol): type 3 with fields for the original content id, aspect ratio, duration in milliseconds, a loop flag, an optional poster-frame content id, and alt text.
- **Audio block** (posts protocol): a new type code (such as 4) with fields for the original, duration, title and optional cover-image content id.
- **Audio media types** (storage protocol): codes for `audio/mp4` and `audio/ogg` or `audio/opus` in section 7.1.
- **The scan**: `ws-media` must accept video and audio types instead of refusing them with `media_type_not_supported`.
- Way 3 adds a problem: device-made renditions are originals in the manifest, not hub-signed derivations. The hub cannot verify they show the same video. No other way has this problem.

## Dependencies

**Way 2 (the first step).** One new crate, `ws-video`, with no dependencies beyond `ws-core`. It reads MP4 and QuickTime container structures in pure Rust, under the hostile-input lints. It goes into `HOSTILE_CRATES` in `scripts/rules.mjs`. It needs a fuzz target.

**Way 1 (the second step).** ffmpeg as an external binary on the worker pool, pinned by version and checksum in CI and in the deployment. It is not a Cargo dependency and `deny.toml` does not see it. The worker crate (`ws-worker`) calls it through `std::process::Command` with a timeout. The confined pool is a declared server pool in `infra/`.

## What changes in the plan and the protocols

**Plan.** The architecture table's "ffmpeg for video" becomes "a container parser in memory-safe Rust for the first rendition, ffmpeg confined on a worker pool for extra renditions". "HLS for video" stays.

**Storage protocol.** No change to version 1. Audio media types need codes in section 7.1.

**Posts protocol.** The video block (type 3) needs its fields in a revision. An audio block needs a new type code.

**Stories protocol.** A video block in a story works as an image block does, with the aspect ratio fixed at 9:16.

## Build steps

Each step is one change. A step that depends on another says so.

1. **The container parser as a crate.** `crates/ws-video`, with the hostile-input lints, reads MP4 and QuickTime atom trees. It accepts `ftyp`, `moov` and their standard children, and `mdat`. It enforces limits: duration, pixel dimensions (up to 3840x2160), bit rate, codec (H.264 baseline/main/high, HEVC main, AAC-LC, Opus), track count (one video and optionally one audio), file size (up to 4 GiB). It refuses or strips every metadata atom. It reports the duration, dimensions, codec, bit rate, frame rate and whether audio is present. Property tests and a fuzz target from the first commit.
2. **Repackaging to fMP4 segments and an HLS playlist.** In the same crate: write fragmented MP4 segments aligned on sync samples (keyframes), each its own object with a content id, and a media playlist that names them by content id as storage section 9.3 requires. One rendition. No re-encoding. Depends on step 1.
3. **Audio repackaging.** The same crate handles audio-only files (MP4 with AAC, Ogg Opus): parse, strip metadata, repackage as fMP4 segments with a playlist. No waveform yet. Depends on step 1.
4. **The video scan in the media module.** `ws-media` calls `ws-video` to check and repackage video and audio originals at registration, as it calls `ws-imaging` for images. It stores the segments and playlists as derived objects and signs a derivation. It keeps the video's dimensions and duration as display data. Depends on steps 2 and 3.
5. **The video block in the posts protocol.** Define block type 3 with its fields. The hub checks the aspect ratio against the video's dimensions. Update `ws-protocol`, the reference tests and the vectors. Depends on step 4.
6. **The audio block and audio media types.** Define an audio block type and assign audio codes in storage section 7.1. Depends on step 3.
7. **The app's video player.** Play HLS from the derivation. On iOS, AVPlayer. On Android, ExoPlayer (Media3). On the web, hls.js. The player fetches each segment through the protocol's verification path. Depends on step 5.
8. **The composer's video block.** Pick a video, choose an aspect ratio and crop, record or pick from the library. Upload as an original. Depends on steps 5 and 7.
9. **Stories with video.** A video story is one video block at 9:16. Expiry and leases work as for image stories. Depends on step 8.
10. **The confined worker pool for extra renditions.** A pool in `infra/`. ffmpeg pinned by version and checksum. Each job: send the original over a pipe, ffmpeg transcodes to the requested renditions, the worker reads the segments, verifies them, signs a derivation. The box has no network, no key, no database credential. Depends on step 4.
11. **Poster frame and preview.** ffmpeg on the pool extracts a poster frame (a JPEG from a keyframe near the start). The hub stores it as a preview and serves it with the display hints. Depends on step 10.
12. **Audio waveform.** ffmpeg or a Rust library (such as `symphonia` if it matures) on the pool extracts amplitude peaks for the waveform player. Depends on step 10.

## What stays open

These are for the owner:

1. **Music licensing for audio posts** (plan, open question 6). This decision does not answer it.
2. **Patent licences for serving H.264, HEVC and AAC.** The hub repackages without encoding or decoding. Whether that counts as "distribution" under the patent pools requires legal review.
3. **HEVC playback on Firefox and older Chrome.** HEVC from iPhones does not play in Firefox (R, 2026-12). The hub can refuse HEVC and require the composer to transcode to H.264, or accept it and serve only to clients that support it. The choice affects the composer.
4. **Maximum video duration.** A 10-minute limit for posts and 60 seconds for stories are proposals.
5. **Loop flag for short videos.** Whether a video under a threshold loops, and who decides.
6. **When the second step is needed.** If stories at one rendition are enough for launch, the pool can follow phase 3.
7. **AV1 as a future rendition codec.** Royalty-free, supported on iOS 16+, Android 10+ and all current browsers (R). The trade-off is encoding cost against bandwidth. A decision for the second step.
8. **The video scan for moderation.** What it means to scan video frames for content is open work that depends on the confined pool and a model.

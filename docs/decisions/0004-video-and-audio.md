# 0004: Video and audio pipeline

Status: proposed, 2026-12-22. Applies to `crates/modules/media` and the new crates it names.

## Decision

We start with a container parser in memory-safe Rust that reads one narrow form of MP4 and QuickTime, enforces limits, writes a new file from the boxes and fields it knows, and repackages the same compressed samples as fragmented MP4 segments with an HLS playlist, one rendition at the original resolution. No compressed frame is ever decoded on the hub. As `crates/ws-imaging/README.md` "Metadata" does for images: the client core writes a new file from the allowlist before upload, and the hub's parser refuses an original that holds anything outside it (`crates/modules/media/README.md` near lines 172 to 189). In a second step we add a stateless transcoding service on its own servers, reached over HTTP: the hub sends the original in a stream and gets a job; it fetches each output object on its own, checks it with the same parser and signs the derivation itself. The service holds no signing key and no database credential.

The plan says "ffmpeg for video" and "HLS for video". We change the first to: "a container parser in memory-safe Rust for the first rendition, a stateless transcoding service for extra renditions". The alternative we rejected is running ffmpeg from the start. The service, its servers and their confinement are more work and more cost than the parser, and step 1 needs none of it.

### What step 1 accepts

H.264 Baseline, Main or High profile at 8 bits, with AAC-LC audio, in MP4 or QuickTime. One video track and at most one audio track. Standard dynamic range only: a file that reaches the hub in 10-bit HEVC, HDR or Dolby Vision is refused. Everything else is refused before upload: fragmented MP4 as input, WebM, 3GP and Ogg.

The app transcodes on the device before upload, using the phone's own hardware encoder. On iOS, `AVAssetExportSession` with the preset `AVAssetExportPreset1920x1080` produces H.264 at most 1080p. On Android, AndroidX Media3 `Transformer` over `MediaCodec` produces H.264 at 8 bits, at most 1080p, standard dynamic range. A recording that already fits the subset is not encoded again. This is a transcode on the device, started by the app, not by the operating system's picker: on Android the photo picker does not convert HEVC to H.264 nor 4K to 1080p, and on iOS the picker's compatible representation and the highest-quality export preset both keep 4K (R, Apple and Android developer documentation). The transcode costs time and battery (read, not measured on a device). Nothing of it ran on a phone. The result is the original the creator signs, so the hub has no rendition to compare against anything. This is the part of "the device does the work" the proposal keeps. On the web, a file that does not fit is refused with a message that names the accepted format.

Recent iPhones record Dolby Vision by default. On iOS, `AVAssetExportSession` with `AVAssetExportPreset1920x1080` converts an HDR or Dolby Vision recording to 8-bit standard dynamic range through tone mapping; the preset gives no way to cap the bitrate, so step 1's test set must show whether exports of 60 fps and slow-motion recordings stay under 25 Mbit/s or the app needs `AVAssetReader` and `AVAssetWriter` instead (read, not verified on a device). On Android, Media3 `Transformer` keeps HDR unless the app asks for tone mapping to SDR, which works through OpenGL from Android 10 (API 29) and through `MediaCodec` on some devices from Android 12 or 13, and fails with an `ExportException` on older versions for HDR input or on a device without a working hardware H.264 encoder path (read, not verified on a device). A file from a device where the export fails and that does not already fit the subset is refused with a sentence that names the accepted format.

The parser enforces the 32 MiB role limit of storage section 7.2 on each segment it writes, not through a bitrate: segments end at a sync sample, aimed at 6 seconds, and an upload whose gap between sync samples makes a segment over the limit is refused. The bitrate limit of 25 Mbit/s is a separate, second limit for the viewer's connection. The proposed largest original is 1 GiB and the longest duration 10 minutes for a post and 60 seconds for a story. At 10 Mbit/s, 1 GiB is 8,589,934,592 bits / 10,000,000 = 858.99 seconds, about 14.3 minutes; at 25 Mbit/s, 8,589,934,592 / 25,000,000 = 343.60 seconds, about 5.7 minutes. An upload of 1 GiB in one request within the 3,900-second grant window needs about 2.2 Mbit/s upstream without interruption (8,589,934,592 / 3,900 = 2,202,547 bits/s). A link of 1 Mbit/s is capped at about 465 MiB until resumable uploads or longer grants exist (storage-http section 14, open question 1). These numbers are for the owner: see "What stays open".

The derivation's 2,048 objects hold the master playlist, the media playlist and the initialisation segment the playlist's `EXT-X-MAP` names, so 2,045 media segments. At 6-second segments, 2,045 times 6 is 12,270 seconds, about 204 minutes, which the original size and duration limits always reach first.

The bounds that bite first: storage-http section 5.1 gives an upload one request inside its grant window, at most 3,900 seconds (storage section 10.3); at 1 Mbit/s of upstream that is about 465 MiB. The default account quota of 10 GiB (`crates/modules/media/README.md`, `WS_STORAGE_MAX_ACCOUNT_BYTES`) holds the original and the segments, about twice the upload.

Variable frame durations: phone cameras write variable sample durations. The parser copies each sample's duration from `stts` into the segment's `trun`; it does not refuse variable frame rate. It accepts an edit list of one entry, and the common pair of an empty edit (`media_time = -1`) followed by one media edit, and applies both as a start offset, at most one second in a file the hub accepts; any other edit list is refused. Neither rule was tested against phone recordings. Build step 1 includes a set of real recordings from current iOS and Android stock cameras and from the two export calls above, which the parser must accept: the step is not done until it does. The test recordings are short, impersonal clips recorded for the test suite alone (a test pattern or a blank wall; no face, no speech, no real location; location services off), plus minimal one-off exports made with `AVAssetExportSession` and Media3 `Transformer` before step 5 exists. Each is a few seconds and a few hundred kilobytes; they live outside git, named by their checksum, so the repository stays small. Rejected: in git, because binary files inflate the clone and the history. No contributor's private recording enters the repository.

Rotation: the `tkhd` transformation matrix is kept and players honour it (R, ISO 14496-12), so a rotated recording plays upright without a pixel transcode. No cropping and no trimming in step 1.

Audio in step 1 is AAC-LC in MP4 only. Opus in Ogg is refused: Opus in fragmented MP4 over HLS does not play in Safari (R, Apple HLS authoring specification), and an Ogg-to-fMP4 repackage of Opus needs the transcoding service or a pure Rust decoder. Audio segments are 30 seconds each, so the 2,045 media segments cover about 17 hours.

### Metadata: an allowlist, and a file written anew

As `crates/ws-imaging/README.md` "Metadata" does for images: the client core does not edit the upload; it writes a new file from the boxes and fields the parser knows, and the hub refuses an original that holds anything else.

The allowlist of boxes: `ftyp` with one fixed list of brands and a fixed minor version that the clean copy writes and the hub checks (a file with another `ftyp` is refused; this keeps the clean copy from leaking which exporter or operating system wrote the input); `moov` with `mvhd`, and per track `tkhd`, `edts`/`elst` (see edit lists above), `mdia` with `mdhd`, `hdlr`, `minf` with `vmhd` (video) or `smhd` (audio), `dinf`/`dref` with the one self-contained entry, and `stbl` with `stsd` (`avc1` with `avcC`, `colr` restricted to types `nclx` and `nclc` (colour codes only; `rICC` and `prof`, which carry an ICC profile, are refused) and `pasp` (two 32-bit integers); `mp4a` with `esds` (`URL_Flag` 0, only the `DecoderConfigDescriptor` with the `AudioSpecificConfig` and the `SLConfigDescriptor`; any other descriptor or a URL string refused)), `stts`, `ctts`, `stss`, `stsc`, `stsz`, `stco` or `co64`; one `mdat` that holds exactly the samples the tables name, with no bytes between or after them. Without `colr` players guess the colour primaries and range; without `pasp` a recording with non-square pixels that skips the export shows distorted.

Fields with a fixed value, which the hub checks: creation and modification times of `mvhd`, `tkhd` and `mdhd` zero; `hdlr` names empty; the `compressorname` of `avc1` empty; a `dref` that points nowhere else. Every other box is refused: `udta`, `meta`, `uuid` of any kind, `free`, `skip`, `wide`, `meco`, `Xtra`, timed metadata tracks, unknown boxes.

Inside the video samples, the parser keeps an allowlist of SEI payload types and drops every other SEI payload. Kept: buffering period (type 0) and recovery point (type 6). Dropped: user data registered by ITU-T T.35 (type 4), unregistered user data (type 5, where encoders write their name and settings; H.264 annex D), picture timing with its clock timestamps (type 1), and every other type. Captions carried in type 4 go with them.

To walk the SEI payloads the parser removes the emulation prevention bytes (`0x00 0x00 0x03`), reads each payload's type and size, keeps or drops it, and writes the emulation prevention bytes again. Since the file is written anew, the NAL length prefixes, `stsz`, the chunk offsets and `mdat` all follow from the new content. No pixel decoding is needed. Dropping picture timing was not tested against phone recordings; the test set of build step 1 covers it.

What stays in the written file: the picture and the sound; the parameter sets (`SPS`, `PPS`) and how the encoder writes its stream, which can tell one encoder or phone family from another; `mdhd`'s language code; whatever an AAC encoder writes into fill elements, which the parser does not read. The hub can check each item of the allowlist and each fixed field without decoding a frame. The one item whose content is not decoded beyond its type and length: a kept SEI payload (types 0 and 6); the hub trusts that it holds what the standard says. No step removes anything in the picture or the sound itself.

### What one rendition means

The app asks for at most 1080p from the phone's encoder. Phones record 1080p at roughly 8 to 25 Mbit/s (R, Apple and Android camera documentation; ranges across devices and settings). One rendition at the original bitrate: a person on a slow connection waits or stalls. The parser enforces 25 Mbit/s as a separate limit for the viewer's connection.

A parser that never decodes makes every viewer's decoder the first to read hostile frames. The hub protects itself, not the viewer. That is not "the same risk as `ws-imaging`": `ws-imaging` decodes every pixel before publication.

### The poster and display hints

Without decoding, the hub has no frame. The app makes the poster from a frame with the operating system's own calls and uploads it as an image. The poster is a second original image entry of the manifest, which the video or audio block names by content id. The image scan of `ws-imaging` checks it like any other image, and the display hints (blurhash, dominant colour, luminance) come from that image. The hub cannot check that the poster is a frame of the video; a poster that misrepresents its video is a matter for a report, like a caption. The poster does not depend on the hub's video scan. An audio block's cover image goes the same way.

For moderation: the publish-time scan covers the container and the poster, not any frame of the video. A moderator sees the poster blurred until opened, then the video in the player. The duties under the Digital Services Act and the Regulation on Terrorist Content that the plan names need legal review before video opens to the public.

### The scan, the repackaging and signing

The scan and the repackaging run in the hub process, as a background task of the media module with a bound on how many run at once, reading the original from storage in a stream. They do not run in the registration request, and not in `ws-worker`, which has neither the hub media key nor hosted storage (`bins/ws-worker/src/main.rs` connects to Postgres and calls the comment reviewer over HTTP; `bins/ws-api/src/lib.rs` holds the media key and the hosted storage). The parser is memory-safe Rust under the hostile-input lints, as the image scan in the hub is. When the hub stops in the middle, the task starts again from the original; the objects are content-addressed, so a repeat converges.

Running the video scan outside the registration request departs from the media module's current decision ("The client waits for the scan in the registration request; the scan runs in a task the registration starts", `crates/modules/media/README.md` "Decisions"). Step 10 adds a path by which the app learns that the upload's scan is done before it registers the manifest, as storage section 2 step 4 allows ("It can start to make derived objects... at this point"), so that a story is signed after the scan.

Signing: storage section 9 has the hub sign a derivation. Today only the posts, comments and stories modules may ask for the hub's record signer (the test `only_the_modules_that_sign_records_ask_for_the_signer` in `crates/ws-app/tests/module_boundaries.rs`). The derivations step gives the media module a signer for derivation records only; the test in `module_boundaries.rs` and the row of `AGENTS.md` that names the allowed modules change with it. That is a decision of the derivations step.

### The transcoding service

The later step is a stateless transcoding service on its own servers, reached over HTTP. It is not "as the comment reviewer is" (`crates/ws-reviewer-http`): the reviewer sends a few kilobytes and reads at most 16 KiB in one call. What the transcoding service has in common with the reviewer: its own servers, no signing key, no database credential, and the hub checks what comes back. What differs, written as a boundary, not a design: the hub sends the original in a stream and gets a job; it asks for the job's state and fetches each output object on its own; every object is bound by the role limits of storage section 7.2 and checked by `ws-video` before the hub signs the derivation; a job has a time limit and the hub starts a failed one again a bounded number of times; each job runs ffmpeg in a fresh process and directory that are thrown away afterwards, so code that took over one job does not sit in the next. The service gets its own decision document before step 19 is built; this document fixes only that boundary.

What confinement cannot give: code that takes over ffmpeg can return renditions or a poster frame that show something other than the original, and the hub would sign them. What bounds that: the original stays the signed truth, and a viewer on the lowest rendition sees the forgery but can compare with the creator's original. This is why the proposal does not start with the service.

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

Only measured (M) and read (R) facts carry a mark; unmarked cells are analysis from the marked facts.

### Hostile input

| Way | What runs | What it can reach |
|---|---|---|
| 1. Transcoding service | C code (libavformat, libavcodec) in a stateless process with no signing key, no database, no network beyond the hub's HTTP requests (R) | The renditions and the poster it writes; a code-execution fault can forge them; the original stays the signed truth |
| 2. Container parser | Rust in the hub binary, under the hostile-input lints. No frame is decoded. The parser writes a new file from the allowlist and strips SEI payloads outside it (R) | Everything the hub process can reach. The hub protects itself; every viewer's decoder is the first to read the compressed frames |
| 3. Device transcodes | The hub runs only the parser (way 2). The hub cannot verify that device-made renditions match the original without decoding (R) | Same as way 2 for the container check |
| 4. Pure Rust codecs | Pure Rust decoders exist for AAC-LC and Opus (`symphonia` and others; R, crates.io) and for AV1 (`rav1d`; R). No usable memory-safe decoder exists for H.264 or HEVC (R) | For audio waveforms, `symphonia` could decode in memory-safe Rust. For video, not viable |
| 5. Mixture (2 now, 1 later) | Way 2 now; way 1 added for extra renditions later | Way 2's risk now; way 1's risk later, only on the service's servers |

### What a viewer gets

| Way | Renditions | Seeking | Stories | Audio |
|---|---|---|---|---|
| 1. Service | Multiple, adaptive bitrate (R) | Fast, aligned keyframes | Low rendition starts fast | Waveform extracted |
| 2. Parser | One, at the original bitrate | Works with regular sync samples | 1080x1920 at 8 to 25 Mbit/s; a slow connection stalls | Repackaged; no waveform without decoding |
| 3. Device | Whatever the device made | Depends on output | Waits for encode (read, not measured on a device) | Same as way 2 for the hub |
| 5. Mixture | Way 2 now; way 1 later | Way 2 now | A default phone recording (HEVC, 4K or HDR) waits for the device's export; one rendition; a slow connection stalls | Waveform in the second step |

HEVC: not accepted in step 1; the app exports H.264. For the record: Safari plays HEVC on all platforms (R). Chrome and Firefox play it when the system has a hardware decoder (R, caniuse.com 2026-12; read, not verified in a browser). Browsers can transcode through WebCodecs, with support that varies by browser and hardware (R, MDN); the reasons against device transcoding are that support is uneven and the hub cannot check a device-made rendition against the original without decoding. An HLS player starts on one variant; it does not probe several (R, HLS specification).

### Cost and energy

Measured with a synthetic silent 1080p video (`ffmpeg -f lavfi -i mandelbrot`, libx264 CRF 23, 30 fps). The measurement used ffmpeg as a stand-in for a parser that does not exist yet.

| Operation | Wall-clock for 60 s of 1080p | CPU time | Mark |
|---|---|---|---|
| Transcode to 3 H.264 HLS renditions (720p, 480p, 360p) | 14.7 s | 152 s | M |
| Remux to fMP4 HLS, one rendition, no re-encoding | 0.077 s | negligible | M |
| Extract one poster frame as JPEG | 0.087 s | negligible | M |
| Strip container metadata and remux | 0.057 s | negligible | M |

The `infra/` pools use `cpx22` for hub and worker (`infra/variables.tf`): 2 shared vCPU, 4 GB RAM; and `cpx32` for the database: 4 shared vCPU, 8 GB RAM ([Hetzner Cloud pricing](https://www.hetzner.com/cloud); read, not verified). `infra/README.md` names the server types but not these specifications. Extrapolation for the transcoding service: 152 CPU-seconds / 2 vCPU = 76 seconds wall-clock for 60 seconds of video, assuming full use. Shared scheduling can double that, so 76 to 152 seconds (not verified on that hardware).

Way 2 adds near-zero CPU cost: 0.077 seconds for 60 seconds of video (M). Storage: the original stays beside the derived segments, so step 1 stores about twice the upload. At 1080p and 10 Mbit/s average, one minute of video is about 75 MB uploaded and about 150 MB stored; each viewer streams about 75 MB per minute watched. For the public cost page: at the account's first minute of video, storage rises by about 150 MB and each view adds about 75 MB of traffic.

### Determinism and tests

Way 2 is deterministic: the file is written anew from the allowlist, with integer arithmetic. Same input, same output. Tests pin it, as `ws-imaging` pins its output. CI installs nothing. Way 1 (ffmpeg) is not deterministic across versions (R): tests pin the version by checksum and compare output by structure.

### Licences and patents

This paragraph needs legal review.

ffmpeg is LGPL-2.1-or-later in a minimal build, GPL-2.0-or-later with libx264 (R, ffmpeg.org). As a stateless service it is not linked into the hub binary, so `deny.toml` does not see it. The licence obligations of a packaged ffmpeg binary under AGPL-3.0 need a lawyer's review.

H.264 is covered by a patent pool administered, at the time of writing, by Via LA (read, not verified). AAC is covered by a patent pool administered, at the time of writing, by Via LA (read, not verified). Step 1 takes no HEVC. Whether repackaging without encoding or decoding, or serving streams a user encoded, requires a licence from these pools requires legal review. AV1 and Opus are royalty-free (R, AOM patent licence, RFC 6716). AV1 hardware decoding on iPhones needs iPhone 15 Pro or later (R, Apple A17 Pro specifications; read, not verified).

## What changes in the plan and the protocols

**Plan.** The architecture table's "ffmpeg for video" becomes "a container parser in memory-safe Rust for the first rendition, a stateless transcoding service for extra renditions". "HLS for video" stays. The plan's "Audio" section and "Decided" list promise "no length limit" for audio posts; the derivation's 2,048 objects bound length within that promise, and the plan's entry needs a note.

**Storage protocol.** Section 7.1: a media type code for `audio/mp4`. Section 9.2: the 2,048-object limit bounds video and audio duration. Section 9.3: `EXT-X-MAP` must allow `audio/mp4` segments beside `video/mp4` (the table restricts `EXT-X-MAP` to media type 16 today); a media segment URI line must allow the audio code.

**Posts protocol.** Section 7 rule 9: the manifest flag and duplicate-original checks extend to video and audio blocks. Sections 8.1 and 8.2: block type code 3 for video, a new code for audio, and the list of supported blocks that a viewer or hub accepts. Section 10.3 step 8: today it checks only image blocks and says a viewer must not show an original no image block names; both extend to video and audio blocks. Section 10.5: today it requires a crop to one of six ratios; a video block carries the video's own ratio within 9:16 to 16:9, and whether the poster image must match it. Section 12.1 step 3: the text rules and length limits apply to a video block's alt text and an audio block's title and alt text. Section 12.1 step 6: "decode the original" for a video is replaced by checks of the container and the parameter sets. Sections 7 and 8.6: the video block (type 3) with its fields: original content id, aspect ratio between 9:16 and 16:9, duration, poster content id and optional alt text. An audio block with a new type code, with fields for the original, duration, title, optional cover-image content id and optional alt text. Sections 10.2 and 12.1: a block may name two original entries of the manifest; an original that at least one block names counts as used; the hub checks the aspect ratio of a video block against the video's dimensions after rotation, within 9:16 to 16:9. The poster is a second original image entry the block names, so the image scan and the display hints of `ws-imaging` apply; the 64 KiB preview limit is in storage section 7.2 (and section 14), not in posts section 10.4.

**Stories protocol.** Section 7.3: the expiring manifest applies to video stories as it does to image stories. Section 7.2: a video block does not use the image ratio code (the six codes of posts section 8.4), and the display rule does not crop to 9:16; a video story takes only a video at exactly 9:16 after rotation (what a phone held upright records at 1080 by 1920); any other ratio is refused until cropping exists. Section 9 steps 9 and 12 and the display paragraph: they say "an image" and need to include video (step 9 says "names one for a text story, or names none for an image"; step 12 says "For an image, verifies the manifest"; the display paragraph says "For an image it shows only the original the block names"). Section 10: the manifest of a video story lists the video original and the poster, both originals; the check verifies both and checks `unused_media` against both.

**Media module.** Registration today buffers up to 64 MiB in one request (`crates/modules/media/README.md` near line 174); a video does not fit that. The video scan reads from the provider in a stream, as a background task of the hub process with bounded concurrency, not in the registration request and not in `ws-worker`. Derivations (their storage, leases and signing) are not built yet and are a step of their own before repackaging can publish anything.

## Dependencies

**Way 2 (the first step).** One new crate, `ws-video`, with no dependencies beyond `ws-core`. It reads MP4 and QuickTime container structures in pure Rust, under the hostile-input lints. It goes into `HOSTILE_CRATES` in `scripts/rules.mjs`. It needs a fuzz target.

**Way 1 (the second step).** ffmpeg as an external binary on the transcoding service's servers, pinned by version and checksum in CI and in the deployment. It is not a Cargo dependency and `deny.toml` does not see it. The service needs its own server pool in `infra/`.

## Build steps

Each step is one change. A step that depends on another says so.

1. **Read the box tree and judge the file.** Done. `crates/ws-video` reads an MP4 or QuickTime file through a `VideoInput` trait and answers a description or a refusal. It accepts the subset of "What step 1 accepts" and reports boxes outside the allowlist. Two entry points: `describe` for the client core and `inspect` for the hub. The moov is read into memory (bounded at 4 MiB). Synthetic fixtures from ffmpeg; real phone recordings are not here yet.
2. **Write the clean copy from the allowlist.** Done. `clean_copy` in `ws-video` writes a new file from the boxes and fields the parser knows, with fixed values in all others, and leaves out what an edit list cuts away. What a decoder needs before the start of the edit stays, at most one second. `inspect` accepts only what `clean_copy` writes: it compares the bytes before the samples with those of the copy it would write. Depends on step 1.
3. **Walk and filter the units of the samples.** Done. `clean_copy` in `ws-video` applies the allowlists of NAL unit types (1, 5, 6, 7, 8 and 9) and SEI payload types (0 and 6), rewrites emulation prevention bytes, and takes NAL lengths, sample sizes and sync samples from what is left. A parameter set inside a sample must be one of `avcC`, or the file is refused. `inspect` runs the same walk and refuses a file it would change. Whether players accept phone recordings without picture timing is still for the test set to show. Depends on step 2.
4. **The parser in the client core.** `crates/ws-ffi` uses `ws-video` to write a clean copy before upload: a new file from the allowlist, the subset enforced. Depends on steps 2 and 3.
5. **The app's export.** The app asks the phone's hardware encoder for H.264 at most 1080p, standard dynamic range: `AVAssetExportSession` with `AVAssetExportPreset1920x1080` on iOS, Media3 `Transformer` on Android. A file that does not fit is refused with a message that names the accepted format. Depends on step 4.
6. **Audio media types and playlist allowance.** A code for `audio/mp4` in storage section 7.1. Section 9.3 allows `audio/mp4` in `EXT-X-MAP` and in media segment URI lines.
7. **Repackaging to fMP4 segments and an HLS playlist.** In `ws-video`: fragmented MP4 segments aligned on sync samples, aimed at 6 seconds, each its own object with a content id, and a media playlist that names them by content id as storage section 9.3 requires, with a master playlist and an initialisation segment. One rendition, no re-encoding. Depends on steps 2 and 3.
8. **Audio repackaging.** In `ws-video`: parse AAC-LC in MP4, write a clean copy from the allowlist, repackage as fMP4 segments (30-second) with a playlist. No waveform yet. Depends on steps 2, 3 and 6.
9. **Derivations.** The storage, leases and signing of derived objects in the media module. The hub signs a derivation (storage section 9) for each repackaged video or audio. The derivations step gives the media module a signer for derivation records only; the test `only_the_modules_that_sign_records_ask_for_the_signer` in `module_boundaries.rs` and the `AGENTS.md` row change with it. Depends on steps 7 and 8.
10. **The video scan in the media module.** `crates/modules/media` calls `ws-video` to check and repackage video and audio originals. The scan reads from the provider in a stream and runs as a background task with bounded concurrency, not in the registration request and not in `ws-worker`. It stores segments and playlists as derived objects through step 9. When the hub stops in the middle, the task starts again from the original; content-addressed objects converge. Depends on steps 7, 8 and 9.
11. **The poster from the device.** The app extracts a frame with the operating system's calls and uploads it as an image, a second original entry of the manifest. The image scan checks it. Depends on step 4.
12. **The video block in the posts protocol.** Type 3 with its fields: original content id, aspect ratio between 9:16 and 16:9, duration, poster content id and optional alt text. The block names two originals. The hub checks the aspect ratio against the video's dimensions after rotation. Update `ws-protocol`, the reference tests and the vectors. Depends on step 10.
13. **The audio block in the posts protocol.** A new block type for audio with fields for the original, duration, title, optional cover-image content id and optional alt text. The block may name two originals (the audio and the cover image). Update `ws-protocol`, the reference tests and the vectors. Depends on step 10.
14. **The audio player.** Play audio from HLS. The waveform is a placeholder until the transcoding service or a pure Rust decoder provides amplitude peaks. Depends on step 13.
15. **The app's video player.** Play HLS from the derivation: AVPlayer on iOS, ExoPlayer (Media3) on Android, hls.js on the web. Each segment through the protocol's verification path. Depends on step 12.
16. **The audio composer.** Pick an audio file, the client core writes the clean copy, upload as an original. Depends on steps 4 and 13.
17. **The video composer.** Pick a video, the app exports to H.264, the client core writes the clean copy, upload the video original and the poster. Depends on steps 5, 11, 12 and 15.
18. **Stories with video.** A video story is one video block at exactly 9:16 after rotation; any other ratio is refused until cropping exists. Expiry and leases work as for image stories. Depends on step 17.
19. **The stateless transcoding service.** A service on its own server pool in `infra/`. ffmpeg pinned by version and checksum. The hub sends the original in a stream and gets a job; it fetches each output object on its own; every object checked by `ws-video` before the hub signs. A job has a time limit; the hub retries a failed one a bounded number of times. Each job runs ffmpeg in a fresh process and directory thrown away afterwards. This step gets its own decision document. Depends on step 10.
20. **Poster frame from the service.** The service extracts a JPEG from a keyframe near the start. The hub checks it with `ws-imaging` and stores it as a derived object in the hub-signed derivation; storage section 9.2 parsing rule 6 refuses an `original` entry in a derivation, so the step adds a poster role or uses the rendition role (storage section 7.2). Code that takes over ffmpeg can forge this poster, as it can forge a rendition; the original stays the signed truth. Depends on step 19.
21. **Audio waveform from the service.** The service, or `symphonia` for AAC-LC on the hub, extracts amplitude peaks for the waveform player. Depends on step 19 or step 8.

## Gaps we accept

- One rendition: every viewer plays the original bitrate, and slow connections wait or stall.
- No poster frame from the hub: the poster comes from the app and cannot be verified as a frame of the video.
- No frame-level scan at publish time: moderation covers the poster and the container, not the frames.
- No waveform for audio until the transcoding service or a pure Rust decoder.
- The hub does not decode video: a hostile compressed frame reaches the viewer's decoder without the hub checking it.
- No HEVC, no 4K in step 1: the app exports H.264 at most 1080p.
- No Ogg Opus until the transcoding service.
- A video story must be exactly 9:16 after rotation; any other ratio is refused until cropping exists.
- An original over 1 GiB or over the duration limits is refused.
- Dropping SEI picture timing (type 1) was not tested against phone recordings.
- HDR tone mapping on Android may fail on older devices or on a device without a working hardware H.264 encoder path; those files are refused.
- The bitrate of exports from `AVAssetExportSession` for 60 fps and slow-motion recordings has not been verified against the 25 Mbit/s limit on a device.

## Revisit when

- A share of uploads is refused because the app's H.264 export does not fit the subset, or the limits are too low for the content creators use: triggers relaxing the subset or adding HEVC.
- A share of viewers stalls because one rendition at the original bitrate is too much: triggers the transcoding service (step 19).
- A memory-safe H.264 decoder matures in Rust: then the hub can decode frames for moderation.
- `symphonia` decodes AAC-LC reliably enough for waveforms on the hub, without the transcoding service.
- The legal review of the patent pools and the ffmpeg licence concludes.
- The test set of real phone recordings finds a file the parser refuses or mishandles.

## What stays open

These are for the owner:

1. **Music licensing for audio posts** (plan, open question 6). This decision does not answer it.
2. **Patent licences for serving H.264 and AAC** need legal review.
3. **The size and duration limits.** The proposed largest original is 1 GiB, the longest duration 10 minutes for a post and 60 seconds for a story. At 10 Mbit/s, 1 GiB is 8,589,934,592 / 10,000,000 = 858.99 seconds, about 14.3 minutes; at 25 Mbit/s, 8,589,934,592 / 25,000,000 = 343.60 seconds, about 5.7 minutes. An upload of 1 GiB in one request within the 3,900-second grant window needs about 2.2 Mbit/s upstream without interruption; a link of 1 Mbit/s is capped at about 465 MiB until resumable uploads or longer grants exist (storage-http section 14, open question 1). The derivation's 2,045 media segments at 6 seconds cover about 204 minutes, which the original size always reaches first.
4. **When the second step is needed.** If stories at one rendition are enough for launch, the transcoding service follows.
5. **AV1 as a future rendition codec.** Royalty-free. iPhones play it only with a hardware decoder (iPhone 15 Pro and later); Android and the desktop browsers also decode it in software (R; read, not verified on devices). The trade-off is encoding cost against bandwidth.

Ruled out:

- A hosted transcoding service (not ours): the plan's hosting rules require servers the platform runs on declared infrastructure.
- GPU or hardware-encoder servers: Hetzner's Cloud API has no GPU server type (`infra/README.md`, "What the provider does not reach"), and hardware encoders are not available on shared vCPU.
- AV1 as the only codec: hardware decoding is limited to recent iPhones, and software decoding costs battery.

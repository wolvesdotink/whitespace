# 0004: Video and audio pipeline

Status: proposed, 2026-12-22. Applies to `crates/modules/media` and the new crates it names.

## Decision

We start with a container parser in memory-safe Rust that reads one narrow form of MP4 and QuickTime, enforces limits, writes a new file from the boxes and fields it knows, and repackages the same compressed samples as fragmented MP4 segments with an HLS playlist, one rendition at the original resolution. No compressed frame is ever decoded on the hub. As `crates/ws-imaging/README.md` "Metadata" does for images: the client core writes a new file from the allowlist before upload, and the hub's parser refuses an original that holds anything outside it. In a second step we add a stateless transcoding service on its own servers, reached over HTTP: the hub sends the original in a stream and gets a job; it fetches each output object on its own, checks it with the same parser and signs the derivation itself. The service holds no signing key and no database credential.

The alternative we rejected is running ffmpeg from the start. The service, its servers and their confinement are more work and more cost than the parser, and step 1 needs none of it.

### What step 1 accepts

H.264 Baseline, Main or High profile at 8 bits, with AAC-LC audio, in MP4 or QuickTime. One video track and at most one audio track. Standard dynamic range only: a file that reaches the hub in 10-bit HEVC, HDR or Dolby Vision is refused. Everything else is refused before upload: fragmented MP4 as input, WebM, 3GP and Ogg.

The app transcodes on the device before upload, with the phone's own hardware encoder. On iOS, `AVAssetExportSession` with the preset `AVAssetExportPreset1920x1080` writes H.264 at most 1080p ([Apple](https://developer.apple.com/documentation/avfoundation/avassetexportpreset1920x1080)) and converts HDR and Dolby Vision, which recent iPhones record by default, to standard dynamic range ([Apple, WWDC20 session 10010](https://developer.apple.com/videos/play/wwdc2020/10010/)). The preset sets the bitrate. `fileLengthLimit` caps the size of the file, so step 1's test set must show whether 60 fps and slow-motion exports stay under 25 Mbit/s, with that limit or with `AVAssetReader` and `AVAssetWriter` instead. On Android, AndroidX Media3 `Transformer` does the same, and keeps HDR unless the app asks for tone mapping, which works through OpenGL from Android 10 and through `MediaCodec` on some devices from Android 12 ([Android](https://developer.android.com/media/media3/transformer/supported-formats)). None of it ran on a phone, and its time and battery cost is not measured.

A recording that already fits the subset is not encoded again. A file that does not fit and that the device cannot export is refused with a message that names the accepted format; on the web, every file that does not fit is. The result of the export is the original the creator signs, so the hub has no rendition to compare against anything.

**Limits.** The proposed largest original is 1 GiB. The longest video is 10 minutes in a post and 60 seconds in a story. Audio has no duration limit of its own (plan, "Audio"). The size is the tighter limit at high bitrates: 1 GiB is about 14.3 minutes at 10 Mbit/s and 5.7 minutes at 25 Mbit/s. An upload is one request within its grant's window of at most 3,900 seconds (storage-http section 5.1), so 1 GiB needs 2.2 Mbit/s upstream without interruption, and a link of 1 Mbit/s ends at about 465 MiB until resumable uploads exist (storage-http section 14, question 1). The original and the segments count in the account's quota (`WS_STORAGE_MAX_ACCOUNT_BYTES`, 10 GiB by default), about twice the upload.

**Segments.** They end at a sync sample, aimed at 6 seconds for video and 30 seconds for audio. A gap between sync samples that makes a segment over the 32 MiB role limit of storage section 7.2 is refused. The bitrate limit of 25 Mbit/s is separate and protects the viewer's connection. A derivation holds 2,048 objects: the master playlist, the media playlist, the initialisation segment and 2,045 media segments, which is about 204 minutes of video. Audio ends sooner by another limit: the 4 MiB of `moov` that the parser reads hold the tables of more than five hours at 44.1 or 48 kHz.

**Time.** Phone cameras write variable sample durations. The parser copies each sample's duration from `stts` into the segment's `trun`. It accepts an edit list of one entry, and the pair of an empty edit (`media_time = -1`) and one media edit, as a start offset of at most one second in a file the hub accepts; any other edit list is refused.

**Test set.** Build step 1 includes recordings from current iOS and Android stock cameras and from the two export calls above, and is not done until the parser accepts them. They are clips of a few seconds, recorded for the test suite alone: a test pattern or a blank wall, no face, no speech, location services off. No contributor's private recording enters the repository. The files live outside git, named by their checksum. Rejected: in git, because binary files inflate the clone and the history.

**Rotation.** The `tkhd` matrix is kept and players honour it (R, ISO 14496-12), so a rotated recording plays upright without a pixel transcode. No cropping and no trimming in step 1.

**Audio.** AAC-LC in MP4 only. Opus is refused: Apple's [HLS authoring specification](https://developer.apple.com/documentation/http-live-streaming/hls-authoring-specification-for-apple-devices) does not list it, and developers report that it plays only from iOS 17 on (R, Apple developer forums, not verified on a device).

### Metadata: an allowlist, and a file written anew

The client core does not edit the upload. It writes a new file from the boxes and fields the parser knows, and the hub refuses an original that holds anything else.

The allowlist of boxes: `ftyp` with one fixed list of brands and a fixed minor version that the clean copy writes and the hub checks (a file with another `ftyp` is refused; this keeps the clean copy from leaking which exporter or operating system wrote the input); `moov` with `mvhd`, and per track `tkhd`, `edts`/`elst` (see edit lists above), `mdia` with `mdhd`, `hdlr`, `minf` with `vmhd` (video) or `smhd` (audio), `dinf`/`dref` with the one self-contained entry, and `stbl` with `stsd` (`avc1` with `avcC`, `colr` restricted to types `nclx` and `nclc` (colour codes only; `rICC` and `prof`, which carry an ICC profile, are refused) and `pasp` (two 32-bit integers); `mp4a` with `esds` (`URL_Flag` 0, only the `DecoderConfigDescriptor` with the `AudioSpecificConfig` and the `SLConfigDescriptor`; any other descriptor or a URL string refused)), `stts`, `ctts`, `stss`, `stsc`, `stsz`, `stco` or `co64`; one `mdat` that holds exactly the samples the tables name, with no bytes between or after them. Without `colr` players guess the colour primaries and range; without `pasp` a recording with non-square pixels that skips the export shows distorted.

Fields with a fixed value, which the hub checks: creation and modification times of `mvhd`, `tkhd` and `mdhd` zero; `hdlr` names empty; the `compressorname` of `avc1` empty; a `dref` that points nowhere else. Every other box is refused: `udta`, `meta`, `uuid` of any kind, `free`, `skip`, `wide`, `meco`, `Xtra`, timed metadata tracks, unknown boxes.

Order. The clean copy puts `moov` before `mdat` and the chunks of its two tracks in decode order, no more than one second apart, and the hub refuses another order. Phones often write `moov` last. Without this rule the hub could not repackage an original in one pass from a stream: a file with all pictures first and all sound last would need random access or the whole file in memory. The parser also bounds the size of `moov` and the number of samples before it allocates for them.

Inside the video samples, the parser keeps NAL units of types 1, 5, 6, 7, 8 and 9: slices, SEI, parameter sets and access unit delimiters. It drops every other type. Filler data (12) and the unspecified types (24 to 31) can carry any bytes, and the rest are markers a player does not need or belong to profiles the subset does not take (H.264, table 7-1). Of SEI payloads it keeps buffering period (type 0) and recovery point (type 6). It drops user data (types 4 and 5, where encoders write their name and settings and captions travel), picture timing with its clock timestamps (type 1), and every other type (H.264, annex D). The client drops, and the hub refuses an original that still holds one.

To walk the SEI payloads the parser removes the emulation prevention bytes, keeps or drops each payload, and writes them again. The NAL length prefixes, `stsz`, the chunk offsets and `mdat` follow from the new content. Whether players accept phone recordings without picture timing is for the test set to show.

What stays in the written file: the picture and the sound; the parameter sets (`SPS`, `PPS`) and how the encoder writes its stream, which can tell one encoder or phone family from another; `mdhd`'s language code; whatever an AAC encoder writes after the sound of a frame, which the parser does not read (what stands before the sound becomes zeros); and the bytes of a kept SEI payload, of which it checks type and length. No step removes anything in the picture or the sound itself.

### What one rendition means

One rendition at the original bitrate, roughly 8 to 25 Mbit/s for phone recordings at 1080p (R, ranges across devices and settings): a person on a slow connection waits or stalls.

A parser that never decodes makes every viewer's decoder the first to read hostile frames. The hub protects itself, not the viewer. That is not "the same risk as `ws-imaging`": `ws-imaging` decodes every pixel before publication.

### The poster and display hints

Without decoding, the hub has no frame. The app makes the poster from a frame with the operating system's own calls and uploads it as an image. The poster is a second original image entry of the manifest, which the video or audio block names by content id. `ws-imaging` scans it like any other image, and the display hints come from it. The hub does not check that the poster is a frame of the video; a poster that misrepresents its video is a matter for a report, like a caption. An audio block's cover image goes the same way.

For moderation: the publish-time scan covers the container and the poster, not any frame of the video. A moderator sees the poster blurred until opened, then the video in the player. The duties under the Digital Services Act and the Regulation on Terrorist Content that the plan names need legal review before video opens to the public.

### The scan, the repackaging and signing

The scan and the repackaging run in the hub process, as a background task of the media module with a bound on how many run at once, reading the original from storage in a stream. They do not run in the registration request, and not in `ws-worker`, which has neither the hub media key nor hosted storage. This departs from the media module's current decision, where the client waits for the scan in the registration (`crates/modules/media/README.md`, "Decisions"). The parser is memory-safe Rust under the hostile-input lints, as the image scan in the hub is.

The order for one video, which keeps a story's 300 seconds (storage section 8, "The age of a story") free of slow work:

1. The app uploads the original and the poster and tells the hub. The hub records a scan job in its database, one per content id and version of the parser. A second report of the same bytes finds the job.
2. The task checks the original, writes the segments and playlists to storage, which holds them for six hours like any upload (storage section 10.4), and records the verdict and the list of objects. If the hub stops in the middle, the job is still recorded and starts again. The objects are content-addressed, so a repeat converges.
3. The app learns the verdict and only then signs the manifest and the post or story.
4. The registration sends the leases for the originals and the derived objects and signs the derivation. The hub publishes the post only when the leases are acknowledged, so no viewer sees a video that cannot play. If a hold ended before, it answers `objects_missing` for an original, and runs the job again for derived objects.

The task checks the account's standing before it stores anything, so a deletion during a scan leaves no new objects.

**Delisting must reach the segments.** A derived segment is not in the manifest and has a content id of its own, so a removal that delisted only the objects of the post's manifest would leave the provider serving the video. So delisting an original also delists every object of every derivation of it, on every manifest that names it (moderation protocol, section 5; `MediaDelisting` in `ws-core`).

Signing: storage section 9 has the hub sign a derivation. The posts, comments and stories modules ask for the hub's record signer, and the media module for a signer of derivation records only, which the test `only_the_modules_that_sign_records_ask_for_the_signer` holds.

### The transcoding service

The later step is a stateless transcoding service on its own servers, reached over HTTP. It is not "as the comment reviewer is" (`crates/ws-reviewer-http`): the reviewer sends a few kilobytes and reads at most 16 KiB in one call. What the transcoding service has in common with the reviewer: its own servers, no signing key, no database credential, and the hub checks what comes back. What differs, written as a boundary, not a design: the hub sends the original in a stream and gets a job; it asks for the job's state and fetches each output object on its own; every object is bound by the role limits of storage section 7.2 and checked by `ws-video` before the hub signs the derivation; a job has a time limit and the hub starts a failed one again a bounded number of times; each job runs ffmpeg in a fresh process and directory that are thrown away afterwards, so code that took over one job does not sit in the next. The service gets its own decision document before step 19 is built; this document fixes only that boundary.

What confinement cannot give: code that takes over ffmpeg can return renditions or a poster frame that show something other than the original, and the hub would sign them. The original stays the signed truth, but a viewer sees the forgery. This is why the proposal does not start with the service.

## Comparison

Only measured (M) and read (R) facts carry a mark; unmarked cells are analysis from the marked facts.

### Hostile input

| Way | What runs | What it can reach |
|---|---|---|
| 1. Transcoding service | C code (libavformat, libavcodec) in a stateless process with no signing key, no database, no network beyond the hub's HTTP requests (R) | The renditions and the poster it writes; a code-execution fault can forge them; the original stays the signed truth |
| 2. Container parser | Rust in the hub binary, under the hostile-input lints. No frame is decoded. The parser writes a new file from the allowlist and strips SEI payloads outside it (R) | Everything the hub process can reach. The hub protects itself; every viewer's decoder is the first to read the compressed frames |
| 3. Device transcodes | The hub runs only the parser (way 2). The hub cannot verify that device-made renditions match the original without decoding (R) | Same as way 2 for the container check |
| 4. Pure Rust codecs | Pure Rust decoders exist for AAC-LC and Opus (`symphonia` and others; R, crates.io) and for AV1 (`rav1d`; R). Two for H.264 are new this year: [`rusty_h264-decoder`](https://crates.io/crates/rusty_h264-decoder) (its core forbids `unsafe`; Baseline and most of High) and [`rust_h264`](https://crates.io/crates/rust_h264) (Baseline to High, passes the conformance streams by its own account) (R, not tried) | Same process as way 2, with far more code on hostile bytes. Decodes for the waveform, a poster check or sampled frames. No encoder we would use for renditions |
| 5. Mixture (2 now, 1 later) | Way 2 now; way 1 added for extra renditions later | Way 2's risk now; way 1's risk later, only on the service's servers |

### What a viewer gets

| Way | Renditions | Seeking | Stories | Audio |
|---|---|---|---|---|
| 1. Service | Multiple, adaptive bitrate (R) | Fast, aligned keyframes | Low rendition starts fast | Waveform extracted |
| 2. Parser | One, at the original bitrate | Works with regular sync samples | 1080x1920 at 8 to 25 Mbit/s; a slow connection stalls | Repackaged; no waveform without decoding |
| 3. Device | Whatever the device made | Depends on output | Waits for encode (read, not measured on a device) | Same as way 2 for the hub |
| 5. Mixture | Way 2 now; way 1 later | Way 2 now | A default phone recording (HEVC, 4K or HDR) waits for the device's export; one rendition; a slow connection stalls | Waveform in the second step |

HEVC is not accepted in step 1. Safari plays it; Chrome and Firefox mostly need a hardware decoder ([caniuse](https://caniuse.com/hevc), read 2026-12-22).

### Cost and energy

Measured with a synthetic silent 1080p video (`ffmpeg -f lavfi -i mandelbrot`, libx264 CRF 23, 30 fps). The measurement used ffmpeg as a stand-in for a parser that does not exist yet.

| Operation | Wall-clock for 60 s of 1080p | CPU time | Mark |
|---|---|---|---|
| Transcode to 3 H.264 HLS renditions (720p, 480p, 360p) | 14.7 s | 152 s | M |
| Remux to fMP4 HLS, one rendition, no re-encoding | 0.077 s | negligible | M |
| Extract one poster frame as JPEG | 0.087 s | negligible | M |
| Strip container metadata and remux | 0.057 s | negligible | M |

The `infra/` pools use `cpx22` for hub and worker (`infra/variables.tf`): 2 shared vCPU, 4 GB RAM; and `cpx32` for the database: 4 shared vCPU, 8 GB RAM ([Hetzner](https://www.hetzner.com/cloud/regular-performance), read 2026-12-22). Extrapolation for the transcoding service: 152 CPU-seconds / 2 vCPU = 76 seconds wall-clock for 60 seconds of video, assuming full use. Shared scheduling can double that, so 76 to 152 seconds (not verified on that hardware).

Way 2 adds near-zero CPU cost: 0.077 seconds for 60 seconds of video (M). Storage: the original stays beside the derived segments, so step 1 stores about twice the upload. At 1080p and 10 Mbit/s average, one minute of video is about 75 MB uploaded and about 150 MB stored; each viewer streams about 75 MB per minute watched.

### Determinism and tests

Way 2 is deterministic: the file is written anew from the allowlist, with integer arithmetic. Same input, same output. Tests pin it, as `ws-imaging` pins its output. CI installs nothing. Way 1 (ffmpeg) is not deterministic across versions (R): tests pin the version by checksum and compare output by structure.

### Licences and patents

This paragraph needs legal review.

ffmpeg is LGPL-2.1-or-later in a minimal build, GPL-2.0-or-later with libx264 (R, ffmpeg.org). As a stateless service it is not linked into the hub binary, so `deny.toml` does not see it. The licence obligations of a packaged ffmpeg binary under AGPL-3.0 need a lawyer's review.

Via LA administers patent pools for [H.264](https://www.via-la.com/licensing-programs/avc-h-264/), with fees for streaming among its terms, and for [AAC](https://www.via-la.com/licensing-programs/aac/) (read 2026-12-22). Whether repackaging without encoding or decoding, or serving streams a user encoded, requires a licence from these pools requires legal review. AV1 and Opus are royalty-free (R, AOM patent licence, RFC 6716). AV1 hardware decoding on iPhones needs iPhone 15 Pro or later ([Apple](https://support.apple.com/en-us/111829)).

## What changes in the plan and the protocols

**Plan.** The plan's "Audio" section and "Decided" list promise "no length limit" for audio posts; the 4 MiB of `moov` bound length within that promise, at more than five hours, and the plan's entry needs a note.

**Storage protocol.** Section 7.1: a media type code for `audio/mp4` (done, step 6). Section 9.2: the 2,048-object limit bounds the duration of a video. Section 9.3: `EXT-X-MAP` and the media segment URI lines take that code for an audio original (done).

**Posts protocol.** Section 7 rule 9: the manifest flag and duplicate-original checks extend to video and audio blocks. Sections 8.1 and 8.2: block type code 3 for video, a new code for audio, and the list of supported blocks that a viewer or hub accepts. Section 10.3 step 8: today it checks only image blocks and says a viewer must not show an original no image block names; both extend to video and audio blocks. Section 10.5: today it requires a crop to one of six ratios; a video block carries the video's own size in pixels, a hub publishes one between 9:16 and 16:9, and the poster image must match that ratio. Section 12.1 step 3: the text rules and length limits apply to a video block's alt text and an audio block's title and alt text. Section 12.1 step 6: "decode the original" for a video is replaced by checks of the container and the parameter sets. Sections 7 and 8.6: the video block (type 3) with its fields: original content id, width and height as shown, duration, optional poster content id and optional alt text. An audio block with a new type code, with fields for the original, duration, title, and an optional cover-image content id with an optional alt text for it. Sections 10.2 and 12.1: a block may name two original entries of the manifest; an original that at least one block names counts as used; the hub checks the size of a video block against the video's dimensions after rotation and with its pixel aspect ratio (`pasp`), and that its ratio is within 9:16 to 16:9.

**Stories protocol.** Section 7.3: the expiring manifest applies to video stories as it does to image stories. Section 7.2: a video block does not use the image ratio code (the six codes of posts section 8.4), and the display rule does not crop to 9:16; a video story takes only a video at exactly 9:16 after rotation (what a phone held upright records at 1080 by 1920); any other ratio is refused until cropping exists. Section 9 steps 9 and 12 and the display paragraph: they say "an image" and need to include video (step 9 says "names one for a text story, or names none for an image"; step 12 says "For an image, verifies the manifest"; the display paragraph says "For an image it shows only the original the block names"). Section 10: the manifest of a video story lists the video original and the poster, both originals; the check verifies both and checks `unused_media` against both.

**Moderation protocol.** Section 5: a removal with `delist_media` delists the derived objects too.

**Media module.** The scan today reads at most 64 MiB and holds it in memory; a video does not fit that. Derivations (their storage, leases and signing) are a step of their own before repackaging can publish anything.

## Dependencies

**Way 2 (the first step).** One new crate, `ws-video`, with no dependency on another crate of the workspace, as `ws-imaging`: the client core uses it too, on phones and in the browser, and `ws-core` brings the database and the web server. It reads MP4 and QuickTime container structures in pure Rust, under the hostile-input lints. It goes into `HOSTILE_CRATES` in `scripts/rules.mjs`. It needs a fuzz target.

**Way 1 (the second step).** ffmpeg as an external binary on the transcoding service's servers, pinned by version and checksum in CI and in the deployment. It is not a Cargo dependency and `deny.toml` does not see it. The service needs its own server pool in `infra/`.

## Build steps

Each step is one change. A step that depends on another says so.

1. **Read the box tree and judge the file.** Done. `crates/ws-video` reads an MP4 or QuickTime file through a `VideoInput` trait and answers a description or a refusal. It accepts the subset of "What step 1 accepts" and reports boxes outside the allowlist. Two entry points: `describe` for the client core and `inspect` for the hub. The moov is read into memory (bounded at 4 MiB). Synthetic fixtures from ffmpeg; real phone recordings are not here yet.
2. **Write the clean copy from the allowlist.** Done. `clean_copy` in `ws-video` writes a new file from the boxes and fields the parser knows, with fixed values in all others, and leaves out what an edit list cuts away. What a decoder needs before the start of the edit stays, at most one second. `inspect` accepts only what `clean_copy` writes: it compares the bytes before the samples with those of the copy it would write. Depends on step 1.
3. **Walk and filter the units of the samples.** Done. `clean_copy` in `ws-video` applies the allowlists of NAL unit types (1, 5, 6, 7, 8 and 9) and SEI payload types (0 and 6), rewrites emulation prevention bytes, and takes NAL lengths, sample sizes and sync samples from what is left. A parameter set inside a sample must be one of `avcC`, or the file is refused. `inspect` runs the same walk and refuses a file it would change. Whether players accept phone recordings without picture timing is still for the test set to show. Depends on step 2.
4. **The parser in the client core.** Done. `clean_video` and `clean_sound` in `crates/ws-ffi` write the clean copy of a file the host holds, block by block, with neither file whole in memory, and answer its content id, size and duration, the size of the picture and whether it has sound, or one code of a closed set. A source that changes while it is read is refused. In the browser `packages/crypto` (`clean-copy`) runs this in a worker that reads with `FileReaderSync` and writes to the origin private file system, with progress and cancel ("Video and sound" in its README). The composer of the web build calls it, and `publishPost` sends its copy. On a phone `crates/ws-native` runs it from file to file on a thread of its own (`phone-copy`), for the composer of the phone apps. The web's was tried in Chromium only. Depends on steps 2 and 3.
5. **The app's export.** The export of "What step 1 accepts" on iOS and Android, and the refusal message. Done with `Transformer` on Android, tried in an emulator, and with `AVAssetExportSession` on an iPhone, whose exporter was tried alone, in a simulator and on a Mac. Not tried on a real phone. The emulator's graphics lack what HDR needs, so nobody has seen that converted on Android yet: see "A video that the hub does not take" in [the README of the app](../../apps/mobile/README.md). Depends on step 4.
6. **Audio media types and playlist allowance.** Done. Storage section 7.1 has code 20 for `audio/mp4`. Section 9.3 takes it in `EXT-X-MAP` and in media segment URI lines, in place of the types of a video and only where the original has it.
7. **Repackaging to fMP4 segments and an HLS playlist.** Done. `repackage` in `ws-video` writes fragmented MP4 segments that start at a sync sample, aimed at 6 seconds, with sound and picture in the same segment, an initialisation segment, a media playlist that names them by content id as storage section 9.3 requires, and a multivariant playlist. The caller stores each object and answers its content id. The edit list becomes part of the segments' times. `clean_copy` and `inspect` refuse a video that does not fit into segments. One rendition, no re-encoding. Played in AVPlayer and ExoPlayer, in a simulator and an emulator. Depends on steps 2 and 3.
8. **Audio repackaging.** Done. The module `audio` of `ws-video` has the four entry points for AAC-LC in an MP4 file without pictures, through the reader, the writer and the segments of the video, with segments of up to 30 seconds. The clean copy also blanks what an encoder writes before the sound of a frame, such as its name, for the sound of a video too. Its peaks are step 21. Not tried with files of real phones and tools, nor played in AVPlayer and ExoPlayer; step 14 must. Depends on steps 2, 3 and 6.
9. **Derivations.** Done: `store_derived` and `attach_derivation` of the media module store, lease and sign derived objects, `DerivationSigner` signs only their record, and delisting reaches them. The media README, "Derived objects", has the decisions. Depends on steps 7 and 8.
10. **The video scan in the media module.** Done. The app reports an upload with `PUT /media/scans/{media_type}/{content_id}` and reads the verdict with `GET`. The hub keeps one job per content id, media type and version of the parser, and two tasks of each hub process take the jobs, check the clean copy, store the segments and record the verdict with the list of the objects, the duration, the size as shown and whether there is sound. The registration takes a video or a file of sound only with a good verdict and attaches the derivation before it answers, also when it is sent again. If the segments are gone it runs the job again and answers `scan_pending`. The media README, "Videos and sound", has the limits and decisions. Depends on steps 7, 8 and 9. `repackage` writes the content id of the original into every segment, so delisting one original takes no object from another.
11. **The poster from the device.** The app extracts a frame with the operating system's calls and uploads it as an image, a second original entry of the manifest. The image scan checks it. Done on the web, where the browser draws the frame: the app suggests one from a tenth of the video, past a fade from black, and the person can take another. On the phones the system's player gives the picture, and the app writes it as it writes a photo. Depends on step 4.
12. **The video block in the posts protocol.** Done: posts section 8.6 has the fields and their decisions, and `ws-protocol` parses, builds and verifies type 3 with its poster. The hub publishes a post with one after the checks of posts section 12.1, with what the scan of step 10 found, and `GET /posts/{post_id}` answers the derivation a player needs. Depends on step 10.
13. **The audio block in the posts protocol.** Done: posts section 8.7, type 4, in the same state as step 12, with steps 14 and 16 for the app. The alt text describes the cover, so a block without a cover has none. Depends on step 10.
14. **The audio player.** Done on the web, with the player of step 15 and the waveform of step 21. On the phones too, behind `EXPO_PUBLIC_RECORDINGS`, as step 15. Depends on step 13.
15. **The app's video player.** Done on the web: the app checks the playlists and segments and hands them to the browser itself, without hls.js, which chooses between renditions that do not exist and would fetch by itself. It reads the derivation from `derivations` of `GET /posts/{post_id}`. Tried in Chromium; not in Safari or Firefox. The phones play it behind `EXPO_PUBLIC_RECORDINGS`, tried in a simulator and an emulator and not on a real phone. Play HLS from the derivation: AVPlayer on iOS, ExoPlayer (Media3) on Android. Each segment goes through the checks of storage section 9.3. On iOS, AVPlayer takes playlists but not media segments from an `AVAssetResourceLoaderDelegate` ([Apple developer forums](https://developer.apple.com/forums/thread/113063), not verified on a device), so the app must serve verified segments from a server on the phone's own loopback address. The app does so on both systems. Depends on step 12.
16. **The audio composer.** Pick an audio file, the client core writes the clean copy, upload as an original. Done on the web and the phones, with the same switch as step 17. Depends on steps 4 and 13.
17. **The video composer.** Pick a video, the app exports to H.264, the client core writes the clean copy, upload the video original and the poster. Done on the web, tried in Chromium only, behind a switch that is off (`EXPO_PUBLIC_RECORDINGS`). Moderators see a reported video in the admin app. The web converts other files where the browser can do it rightly ([0018](0018-video-quality.md#what-a-browser-converts)), and says of the rest what to do. The phones take the same files, behind the same switch, tried in an emulator and not on a real phone, and convert others. An iPhone's picker is asked for H.264, which is not tried. Depends on steps 5, 11, 12 and 15.
18. **Stories with video.** A video story is one video block at exactly 9:16 after rotation; any other ratio is refused until cropping exists. Expiry and leases work as for image stories. Done at the hub, for at most 60 seconds, behind a switch that is off (`WS_API_VIDEO_STORIES`), as [section 7.4 of the stories protocol](../protocol/stories.md) has it. The web app plays one and writes one, the latter behind a switch of its own that is off (`EXPO_PUBLIC_VIDEO_STORIES`), and a moderator sees one in its case. The phones do both behind `EXPO_PUBLIC_RECORDINGS`, and write one with that switch too. Depends on step 17.
19. **The transcoding service.** [Decision 0008](0008-transcoding-service.md) designs it and has its build steps. It departs from "The transcoding service" above in two points: one connection is one job, and the service returns one file of pictures for each rendition, which the hub cuts into segments. Depends on step 10.
20. **Poster frame from the service.** Dropped: the poster stays on the device, step 11. Decision 0008, section 2, says why.
21. **The peaks of the sound.** Done, for files of sound. The hub makes them after the scan with `symphonia`, not the service. Step 11 of decision 0008. Depends on steps 8 and 14.

## Gaps we accept

- One rendition: every viewer plays the original bitrate, and slow connections wait or stall.
- No poster frame from the hub: the poster comes from the app and cannot be verified as a frame of the video.
- No frame-level scan at publish time: moderation covers the poster and the container, and a hostile compressed frame reaches the viewer's decoder unchecked.
- No waveform for the sound of a video, nor for a sound scanned before step 21.
- HDR tone mapping on Android may fail on older devices or on a device without a working hardware H.264 encoder path; those files are refused.

## Revisit when

- A share of uploads is refused because the app's H.264 export does not fit the subset, or the limits are too low for the content creators use: triggers relaxing the subset or adding HEVC.
- A share of viewers stalls because one rendition at the original bitrate is too much: triggers the transcoding service (step 19).
- One of the two Rust H.264 decoders holds up in a trial (question 6 below).
- The legal review of the patent pools and the ffmpeg licence concludes.
- The test set of real phone recordings finds a file the parser refuses or mishandles.

## What stays open

These are for the owner:

1. **Music licensing for audio posts** (plan, open question 6). This decision does not answer it.
2. **Patent licences for serving H.264 and AAC** need legal review.
3. **The size and duration limits** of "What step 1 accepts".
4. **When the second step is needed.** If stories at one rendition are enough for launch, the transcoding service follows.
5. **AV1 as a future rendition codec.** Royalty-free. iPhones play it only with a hardware decoder (iPhone 15 Pro and later); Android and the desktop browsers also decode it in software (R; read, not verified on devices). The trade-off is encoding cost against bandwidth.
6. **Whether the hub decodes sampled frames in memory-safe Rust.** The decision was made when no such decoder was known. With one, the hub could check that the poster is a frame of the video, make the poster itself and give moderation frames, all without ffmpeg. Recommendation: build steps 1 to 18 as they stand, and try both decoders on the test set before step 19, in a process of their own with a memory and time limit. The alternative is to put the decoder into step 1. It delays the first video by the review of a young crate that reads hostile bytes.
7. **How far an upload is.** The app says the size, that it can take long and that the page must stay open, and shows no progress. `fetch` does not tell how much of a body has left. What would:
   - **Uploads in parts**, each a request of its own. Recommended. [Decision 0015](0015-uploads-in-parts.md) designs them. They also go on after a broken line. Section 5.8 of [the storage binding](../protocol/storage-http.md) says how a reservation outlives a connection.
   - `XMLHttpRequest` tells progress. Rejected: it follows redirects and has no way to refuse them, in the browser and in React Native. In Chromium, a provider that answered an upload with a 307 to another origin made it send the grant and the whole file there, and the page learned of it only afterwards. Section 5.2 forbids that, and `fetch` with `redirect: "error"` stops before it.
   - `XMLHttpRequest` of a frame whose own content security policy names only the provider. Rejected: the other origin then gets nothing, but a redirect within the provider is still followed, so section 5.2 would be looser for one kind of client. Tried in Chromium only, and no way for the phones.
   - `fetch` with a stream as its body. Rejected: it sends no `Content-Length`, which section 5.2 requires.

Ruled out:

- A hosted transcoding service (not ours): the plan's hosting rules require servers the platform runs on declared infrastructure.
- GPU or hardware-encoder servers: Hetzner's Cloud API has no GPU server type (`infra/README.md`, "What the provider does not reach"), and hardware encoders are not available on shared vCPU.

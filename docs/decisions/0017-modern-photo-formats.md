# 0017: Photos in a modern format

Status: proposed, 1 January 2027. Steps 1 to 3 under "Build steps" are built, and steps 4 to 6, added on 2 January 2027 (sections 3, 5 and 6). Changes the smaller versions of photos and the image types in [decision 0003](0003-image-library.md). Applies to `crates/ws-imaging`, `crates/ws-avif`, `crates/ws-native`, `crates/ws-photo-web`, `crates/ws-ffi`, `crates/modules/media`, `crates/modules/moderation`, `deploy/` and the app.

Marks: **[M]** measured for this document, **[R]** read in the linked source on 1 January 2027, in section 5 on 2 January, **[?]** not checked. Everything else is a decision or follows from the marked facts.

## Decision

**The hub makes the two smaller versions of a photo as AVIF instead of JPEG.** These are the files that every list of posts loads. Stories keep the original. At the same look they take 40 percent fewer bytes at 1440 pixels and 37 percent fewer at 720 [M]. A device that cannot draw AVIF gets the original, as it does today when a version is missing, or a sentence where that is an AVIF too (section 5).

**libaom encodes them, in a process of its own.** It is C, so it runs apart from the hub: systemd starts Ubuntu's `aomenc` for each picture, without a network, a file to write or a key in reach. Pixels go in, an AV1 stream comes out, and the hub puts it into a file.

**The author's device goes on doing what saves energy there:** it crops, scales to 2160 pixels and encodes once. It does not make the smaller versions. Sending them would take more energy than the hub needs to make them.

**The author's device is to send an AVIF instead of a JPEG** (section 5). At the same look that is about 27 percent fewer bytes for every copy of the original. The phone apps have an encoder that we ship, and the web app fetches one with the first photo. A JPEG stays possible everywhere: it is what a hub without the decoder takes, and what goes out when the device is too slow.

**The hub takes such a photo.** A process of its own decodes it, and its pixels go through every check of a JPEG.

## 1. Which format

Twelve photos, ten from [imagecompression.info](https://imagecompression.info/test_images/) and two from Wikimedia Commons (landscapes, buildings, animals, plants, a night scene; only few people), cropped and scaled as the app and the hub do it. Each format was written at several qualities. The table compares the sizes at the quality where SSIMULACRA2, a measure of how alike two pictures look, gives the same score as the JPEG of today. 1.00 is the JPEG. Mean, and in brackets the best and the worst photo. [M]

| | Original, 2160 pixels | 1440 pixels | 720 pixels | Time of one core for 1440 and 720 |
|---|---|---|---|---|
| JPEG of today, mean size | 758 KB | 242 KB | 71 KB | 0.1 s |
| WebP, libwebp | 1.00 (0.81 to 1.25) | 0.88 (0.68 to 1.10) | 0.83 (0.67 to 0.97) | 0.2 s |
| AVIF, libaom, speed 9 | | 0.75 (0.54 to 0.89) | 0.75 (0.60 to 0.82) | 0.2 s |
| AVIF, libaom, speed 8 | 0.74 (0.47 to 0.99) | 0.69 (0.50 to 0.86) | 0.68 (0.55 to 0.76) | 0.5 s |
| **AVIF, libaom, speed 6** | 0.69 (0.38 to 0.94) | **0.63 (0.40 to 0.81)** | **0.62 (0.43 to 0.72)** | **1.6 s** |
| AVIF, rav1e, speed 8 | | 0.75 (0.49 to 0.94) | 0.72 (0.56 to 0.88) | 6.1 s, about half with assembly |
| AVIF, zenav1-svt, speed 4 | | 0.69 (0.55 to 0.78) | 0.75 (0.60 to 0.90) | 2.7 s |
| AVIF, the browser's video encoder | 0.94 (0.83 to 1.23) | | | |

The column for the original used libaom's default tuning, the other two `tune=iq`, which scores higher at the same size. rav1e, zenav1-svt (a port of SVT-AV1 to Rust) and the browser ran on six to eight of the photos; zenav1-svt did not reach the score on all of them.

**The quality.** At level 26 of 63 the twelve photos score as the JPEG of today does on average: 0.2 points less at 1440 pixels, 0.9 more at 720, on a scale where 70 is "high" and 90 "very high" quality. The worst lost 3.3 points. They take 0.60 and 0.63 of its bytes, 153 and 47 KB. At level 24 no photo lost more than 1.3 points, for 0.69 and 0.72 of the bytes [M]. Rejected: 24. It buys two points for 15 percent more bytes, and no photo falls below 70 at 26.

**One level for every photo.** Since the hub compares each version (section 3), it could also choose a level for each photo, as it does for videos. Measured on the twelve photos at levels 18 to 34, with the likeness of boxes of 8 by 8 pixels as the guide. Against level 26 for all. The two rows that a guide chose take each photo's level from a line fitted to the other eleven photos, and the aim that did best afterwards. [M]

| | Bytes | Worst look | Mean look | More time of the encoder |
|---|---|---|---|---|
| 1440 pixels today | 153 KB | 70.1 | 76.6 | |
| Level from a first encoding of the same size | 0.99 | 73.7 | 75.6 | 0.93 |
| Level from the version of 720 pixels | 0.94 | 70.1 | 75.2 | none |
| The best possible levels, with SSIMULACRA2 itself as the guide, for the worst look of today | 0.80 | 70.1 | 72.0 | one encoding for each level |
| 720 pixels today | 47 KB | 73.3 | 76.4 | |
| Level from a first encoding of the same size | 0.95 | 72.6 | 75.4 | 0.64 |

Rejected. The worst photo gains clearly only when nearly every photo is encoded twice, far above the half more that we would spend, and at 720 pixels it gains nothing. The level from the smaller version costs no time, but it saves 6 percent only by taking 1.5 points from the mean, about what level 28 for all photos takes, and it leaves the worst photo where it is. Twelve photos are too few to trust a line that close. Look again with more photos.

The computer was busy with other work, so the times are good for comparing and too long in themselves.

**Where AVIF shows:** Android from version 12 by itself ([list](https://developer.android.com/media/platform/supported-formats)), and before that through the decoder that `expo-image` brings; iOS from 16, and we need 16.4; Chrome from 85, Firefox from 93, Safari from 16.4: 96.6 percent of the browsers in use ([list](https://caniuse.com/avif)) [R]. 1 percent cannot, and about the rest the list says nothing.

| Rejected | Why |
|---|---|
| WebP | Saves nothing at the quality of an upload and less than half of AVIF in the smaller versions. Shows in Safari 16.0 to 16.3 too, which is not worth that |
| JPEG XL | Chrome draws it again since version 155 ([post](https://developer.chrome.com/blog/jpeg-xl-in-chrome)), Firefox since 158, Safari in part ([list](https://caniuse.com/jpegxl)). Android's system does not [R]. Look again when it does: it packs an existing JPEG a fifth smaller without loss [?] |
| JPEG versions beside the AVIF ones | For 1 percent of browsers the hub would keep a third more bytes of each photo for ever. They get the original, which is larger and always there |
| AVIF at speed 8 | A third of the time, for 10 percent more bytes in each view and in storage |

## 2. Who makes them

**What a version made by the device would cost the hub.** Every one must show what the original shows, or a harmless original for the moderators could stand beside another picture for everybody on a phone. So the hub would decode each, compare it with the original and take its fingerprint for the list of known pictures ([decision 0010](0010-known-images.md)). Decoding both takes 0.1 seconds of one core [M], a fifteenth of making them.

**What it would cost in all.** The same encoding happens, only elsewhere, and the two files travel once more: about 200 KB over the connection of a phone.

| For one photo | Energy |
|---|---|
| The hub encodes both: 1.5 s of one core, at 10 W with its share of the server [?] | 4 mWh |
| The device sends both: 200 KB at 0.12 kWh for each GB of a mobile network, or 0.05 of a fixed one ([Traficom](https://www.traficom.fi/en), Finland 2021) [R] | 24 or 10 mWh |
| **What one view saves:** 89 KB at 1440 pixels, over the same networks | 11 or 4 mWh |

The numbers per GB are averages: a network spends much of that whether anybody uses it or not, so what 200 KB more really cost is less, and by how much is disputed. Even at a tenth the balance does not turn by much: the device's own encoding is not free either, and in a browser it runs several times slower than on the hub [?].

- **So the hub makes them.** It costs as much as one or two views save, and the hub trusts nobody's word for what they show. The list of known pictures is asked about the original, and the versions come from those same pixels.
- **This is principle 10 of the [plan](../PLAN.md)**, which puts work on the uploader's device where that saves energy overall. Here it does not.
- **What the device does, it does because it saves:** a photo of 12 megapixels and 4 MB becomes one of 758 KB before it travels.
- **Speed 6 and not 8** costs the hub 3 mWh more. Ten views at 720 pixels, or three at 1440, bring that back, and every month of storage after that is a gain.

## 3. How the encoder is kept apart

It reads no file of a stranger. The hub decodes the photo in Rust, as before, and hands over the plain pixels of one picture with its size. What a stranger chooses is the colour of each pixel. That is much less than a parser of a file sees, and still C code with a stranger's input. So:

- `ws-avif.socket` starts one process for each picture, as `ws-fetch.socket` does for a fetch. It has a user of its own, no network, no writable file, 256 MB, one minute, and ends with the picture. The unit runs `aomenc` itself, and nothing of ours stands between.
- **The package comes from Ubuntu** (`aom-tools` 3.13.1, with `libaom3` from the part that Ubuntu maintains), and the servers install its security updates by themselves. Rejected: building it from pinned sources as `deploy/ffmpeg.sh` does. That is right for ffmpeg, of which we need an unusual build with one decoder. Here it would be a build, a licence file and a weekly look for new versions, for nothing we measured.
- **The hub reads the answer as a stranger's.** It takes at most as many bytes as the original has, and only one whole picture of the size it asked for, with 8 bits, full range and 4:2:0. `ws-imaging` writes the AVIF around it, with the photo's colour profile. The encoder writes no part of that.
- **Another picture does not get through.** An encoder that the pixels of a photo took over could return one. So the hub has each version decoded and compares it with what it sent, see "Each version is compared" below. The server that converts videos has no such check ([decision 0008](0008-transcoding-service.md), section 3).
- **No service stands behind it** (principle 11). libaom comes from the Alliance for Open Media, which Google and other large companies founded. We run its open source ourselves, and nobody learns of a photo.
- **When it fails**, or `WS_AVIF_SOCKET` or `WS_AVIF_DECODER_SOCKET` is not set, as on a developer's computer, the hub writes that version as the JPEG of before, and logs why. Rejected: trying again later. The photo would show at its full size until then, and a second way through the queue would be needed.

| Rejected | Why |
|---|---|
| rav1e in the hub | Four times the time, for 16 to 19 percent more bytes than libaom. About 50 crates, with unsafe code of its own beside the hub's keys |
| zenav1-svt in the hub | Safe Rust and fast, but version 0.2 and brand new. The best candidate to get rid of the C code: look again in a year |
| libaom in the hub's process | A fault in C next to the keys of the hub |
| On the server that converts videos | Most hubs rent none, and photos would wait for it |

**A photo in shades of grey** keeps JPEG versions: its colour profile does not fit a picture in colour. The app never uploads one.

### Each version is compared

The process of section 5 decodes what the encoder wrote. The hub compares its planes with those it sent, before any change of colours, and stores and signs the version only if they show the same picture. **Built**, in `alike` of `crates/ws-imaging/src/avif.rs`.

**The measure.** Each plane is cut into boxes of 8 by 8 values, and every box has to pass:

1. Its mean moved by at most 8 of 255.
2. The squares of its differences are on average at most 64 and a quarter of the variance of what was sent.

The first finds another shade, the second another pattern. An encoder drops fine detail first, so the second allows more where there is much. Each box counts for itself, so a large picture hides no small swap. It is arithmetic in integers and needs no new dependency.

**How far real encodings stay from the limits.** 274 pictures with the encoder and the level of today: the twelve photos at both sizes, 171 pieces of 16 large pictures at full and half size (also at ISO 1600), and 79 hard cases: noise, text from 7 pixels, lines and checks of 1 to 3 pixels, flat colours, black and white, photos in grey with grain, strips 1 to 33 pixels high or 1 to 7 wide, and colours as in Display P3. All passed. [M]

| The worst box of a picture | Limit | Worst of all | 99 percent of the pictures below | Median |
|---|---|---|---|---|
| Mean moved, brightness | 8 | 4.2 | 2.9 | 1.5 |
| Mean moved, colours | 8 | 2.3 | 1.6 | 1.0 |
| Squares above a quarter of the variance, brightness | 64 | 35 | 24 | 7 |
| The same, colours | 64 | 18 | 16 | 5 |

**The limits belong to level 26.** At level 35, 4 of the 24 versions of the twelve photos would fail and become JPEGs. So whoever changes the level measures again.

**What it still finds**, in 60 pictures of 1440 pixels with squares from another photo, or from another place in the same one, put in at random. "Visible" are those that differ by 10 or more, as the root of the mean square. [M]

| Side of the swapped square | Visible ones found | The largest difference that it missed |
|---|---|---|
| 4 pixels | 78 percent | 64 |
| 8 pixels | 96 percent | 33 |
| 12 pixels | 99.5 percent | 19 |
| 16 pixels | 99.95 percent | 11 |
| 24 pixels and more | all | 8 |

One digit in place of another, dark on white: found in 90 percent at 8 pixels of type, 99 at 10, all at 12. Light grey on grey: 44 percent at 10 pixels and all only at 24. A whole other photo laid over faintly: found from 5 percent of it on, a quarter of the time at 3.

**What it costs for one photo**, both versions, mean of the twelve photos on the Ryzen 7 5800X of section 5, busy with other work. [M]

| | Before | Now |
|---|---|---|
| Time of a core | 0.97 s | 1.06 s: 73 ms to decode, 18 ms to compare |
| Memory of the hub for the larger version | 2.3 MB for the planes that it sends | 4.7 MB, for the planes again and those that come back |
| Memory in another process | 37 MB for the encoder | After it has ended, 31 MB for the decoder |

It opens no connection to anybody and sends no byte more.

**No answer means no AVIF.** Without a decoder the hub asks no encoder either, and says so when it starts: `AvifEncoder` cannot be made without one. When the decoder fails, that version is a JPEG, with a warning in the log that names no person and no photo.

**When it is busy, the version waits.** The comparison takes one of the two scan slots of the hub, which bound how many pictures are decoded at once. Nobody waits for the version, and the original shows until then. Without the slot, a version could take the last of the three connections from a photo that somebody is posting, and the hub would refuse that one with `scan_failed`.

| Rejected | Why |
|---|---|
| Storing the version unchecked when the decoder fails or is missing | Whoever took over the encoder could write a stream that the decoder fails on. Then the check would stop nobody |
| Trying again later when the decoder fails | As for the encoder above: the JPEG is there now, and a stream that no decoder takes would come back for ever |
| A hub that does not start with the encoder alone | Without an encoder it makes JPEGs and runs. The same here is enough |
| One number for the whole picture, such as the mean error or SSIMULACRA2 | A swapped face is a thousandth of it. SSIMULACRA2 also takes a dependency and more time |
| The fingerprint of [decision 0010](0010-known-images.md) | It is made to find a picture that was changed a little |
| One limit for the squares without the variance | Grain that an encoder drops needs 272 in our pictures, and with that a pattern of 16 shades up and down would pass in a clear sky |
| A mean of smaller boxes | It moves by up to 7.4 in ours with 4 by 4 pixels, so the limit would have to rise too |

**What is left:** a change of a few pixels or of a faint shade, as in the tables. And somebody who takes over both processes with one photo: the decoder reads what the encoder wrote, and both are libaom. They would need a fault in each, and a file that holds both pictures.

## 4. What a viewer gets

- The hub signs each version with its media type and pixels, as before. The protocol does not change: a version may have any image type (storage section 9.4), and the hub's own objects count as scanned (section 9.2).
- The app asks the browser once, at its start, to draw an AVIF of 8 by 8 pixels. If it cannot, the app leaves the AVIF versions out and loads the original, and if that is an AVIF too, it says that the browser is too old. On phones it does not ask.
- `filesFor` in `apps/mobile/src/images/versions.ts` chooses the file. A wish to save data goes there.
- The app and the admin app show an AVIF original like a JPEG, so moderators see what they judge.
- **Storage** of a photo falls from 1,071 KB to 958 KB, with the same number of files. Storage nodes get no versions, so nothing changes there.
- Versions that exist stay JPEG. Nothing is live, so nobody makes them anew.

## 5. The upload as AVIF

### What it saves

The twelve photos of section 1 at 2160 pixels, libaom 3.15.3 with `tune=iq` and 4:2:0. Sizes are compared at the SSIMULACRA2 score of the JPEG that the app sends today (758 KB, 82.9 points on average). Times are processor time of one core of a Ryzen 7 5800X, in the browser of one thread in Chrome 159. [M]

| Encoder | Bytes at the same look | One core | In the browser |
|---|---|---|---|
| libaom, speed 6 | 0.67 (0.36 to 0.94) | 2.4 s | 9.2 s |
| **libaom, speed 8** | 0.73 (0.45 to 0.98) | 0.85 s | 2.0 to 3.1 s |
| **libaom, speed 9** | 0.77 (0.48 to 1.00) | 0.30 s | 0.4 to 1.0 s |
| zenav1-svt 0.2.0, speed 6 | 0.77, and 3 of 12 photos never reach the look | 0.52 s | |
| zenav1-svt 0.2.0, speed 8 | 0.80, the same 3 | 0.25 s | 0.55 s in Node |
| rav1e 0.8.1, speed 8 and 10 | not scored | 4.1 and 1.3 s | 16 and 4.3 s in Node |

The browser and rav1e ran on one of the photos only.

**With one fixed level** the app needs no search. Speed 8 at level 15 gives 553 KB, 0.73 of the bytes of all twelve; the look falls by 0.26 points on average and 1.2 at worst, and no file is larger than its JPEG. Speed 9 at level 14 gives 603 KB, 0.80 of the bytes, with the look unchanged on average and 0.7 points less at worst. [M]

**What the encoder adds:** 1.8 MB to the download of a phone app, 3.7 MB installed, measured on the library for Android on arm64. To the web 0.70 MB with brotli, in a file of its own, built for size with SIMD, about as fast as the build for speed. It takes 101 MB of memory while it works. [M]

### The energy

For one photo at speed 8, 205 KB less:

| | Energy |
|---|---|
| Saved on the way up, and by everybody who opens the original: with the numbers of section 2, mobile and fixed | 25 and 10 mWh |
| The same with the lowest numbers of [decision 0019](0019-electricity.md), 0.025 and 0.0016 kWh for a GB | 5 and 0.3 mWh |
| Saved in storage, at the 1 to 10 Wh for a GB a month of decision 0019 | 2.5 to 25 mWh a year |
| Spent on an old phone, 8 times slower than the computer above: 7 s of a core at about 1 W [?] | 2 mWh |
| Spent in the browser of a desktop, 0.4 to 1 s at 15 W [?] | 2 to 4 mWh |
| Spent on the hub for decoding, 0.2 s at 10 W [?] | 0.6 mWh |

- **It pays in every row but one.** On a fixed network at the lowest number, the photo's storage has to pay for it, which takes at most a year or so. For a photo that is deleted the same day it does not pay. That is principle 10 of the plan: work on the uploader's device where it saves energy overall.
- **The battery:** 2 mWh of about 15,000. Sending 205 KB less over a mobile network saves the phone some of that again [?].
- **The wait:** with four threads the work is the same and takes a third of the time [M], so 2 to 3 seconds on that old phone [?]. It happens while the person writes.
- **On the web** the encoder's own file costs its 0.71 MB once for each version of it. Four to five photos bring that back, see "The web app sends it".

### The decision for each platform

| Platform | Decision |
|---|---|
| Android | **Yes:** libaom through `crates/ws-native`, speed 8, level 15, up to four threads |
| iOS | **Yes:** the same |
| Web | **Yes:** libaom as WebAssembly in a worker, fetched when somebody picks a photo, speed 9, level 14. A JPEG goes out if it is not done after 10 seconds |
| Everywhere | The JPEG is made first, as today, and goes out whenever the AVIF fails or is not ready |

| Rejected | Why |
|---|---|
| Android's own encoder | It is there from [Android 14](https://developer.android.com/media/platform/supported-formats) on, as a video encoder and in `androidx.heifwriter` [R], not in `Bitmap.compress` or `expo-image-manipulator` [R]. Hardware differs by phone, and one developer reports broken pictures on a Pixel 8 Pro [R]. The hub takes one form of stream, and we could not say which phones write it |
| The encoder of iOS | Newer versions seem to write AVIF through ImageIO: a [library](https://github.com/koji-1009/platform_image_converter/pull/96) tests it on iOS 27 [R]. We found nothing from Apple about since when, and could not try it [?]. This corrects what this record said before, that iOS offers none |
| `canvas.toBlob` in the browser | Chrome 159 answers with a PNG [M], and so does Firefox [R]. Safari may write AVIF where its system does [?] |
| zenav1-svt | Three of twelve photos never reach the look of the JPEG, and it is no smaller than libaom as a library. It is safe Rust: look again in a year |
| rav1e | Several times slower |
| Speed 6 | A tenth smaller, for three times the work of a phone |

A fault in the encoder meets only the photo that the person chose, on that person's own device. The app's decoder has read that file before, and the encoder sees pixels.

### How the hub takes it

- **The file is read in Rust first, and in one form only:** the one `ws-imaging` writes. The reader finds the picture, its size and the colour profile, writes what stands before the picture again and compares every byte. So there is one still picture of 8 bits, 4:2:0 and full range, shown in the size it is stored in, and no grid, animation, second picture, Exif, place or XMP. Rejected: a reader for every AVIF, since nobody has another to send: the app encodes each photo anew.
- **At most 2160 pixels a side**, the largest the app writes, so nobody has the hub decode 67 million pixels in C.
- **`aomdec` decodes the stream inside**, in a process for each picture, like the encoder's: `ws-avif-decoder.socket`, no network, no writable file, a user of its own, 256 MB, 15 seconds. The largest takes 0.2 seconds of one core and 55 MB [M]. At most three run at a time.
- **Its pixels are a photo's pixels:** hints, preview, fingerprints, known pictures and smaller versions come from them as from a JPEG. The hub takes an answer only at the exact length that the size asks for.
- **No picture is no verdict.** The hub answers `scan_failed` (503) and keeps nothing, since it cannot tell a broken stream from a machine without memory. The app then sends the JPEG.
- **Without the decoder** (`WS_AVIF_DECODER_SOCKET`) the hub answers `media_type_not_supported` before it fetches anything.

| Rejected | Why |
|---|---|
| `dav1d` | The usual choice, and faster. But Ubuntu keeps it in `universe`, without the promise of security updates, and its program does not read from standard input [M]. `libaom3` is in `main`, and the server has `aom-tools` already |
| `rav1d-safe` in the hub | A port to safe Rust, a year old, whose last version but one was withdrawn [R]. Nobody has audited it. With it the process could go: look again in a year |
| A list of what an AVIF may hold | Each box it allows is a place to hide something. Comparing with what we write leaves none |

**What is left:** bytes after the last tile inside the coded picture, which only a decoder could find. A JPEG has such places too. And a decoder that was taken over by a photo could return other pixels for that one photo, so that the scan sees something harmless. It would take a fault in libaom that Ubuntu has not repaired, and a report still shows moderators the file itself.

### Who cannot draw AVIF

**1 percent of browsers**, and no phone that the app runs on. caniuse (17 December 2026) counts 0.97 percent of use in browsers without AVIF, and does not know the browser of another 2.4 percent, which this record first counted among them [R]. In most of them the web app does not run:

| Share of all use | Browsers | The web app |
|---|---|---|
| 0.34 percent | Internet Explorer 11, iOS 12, Safari 13 and 14, Chrome 70 to 79 | Does not run: too old for the client core [R] |
| 0.26 percent | Safari 15 | Does not run: it does not know `'wasm-unsafe-eval'` in our content security policy and refuses WebAssembly [R] |
| 0.10 percent | QQ 14.9 | [?] |
| 0.27 percent | Edge 109, 119 and 120, Safari 16.1 to 16.3 | Runs: both apps opened in Chromium 109 and 120 [M] |

**Those 0.27 percent read a sentence in place of the photo:** the browser is too old, update it or use another one. Nothing is fetched, and there is no "try again". The author's description stays. Moderators get the same sentence in the admin app. Where the hub made a JPEG version, people see that. This had to come before the first app sends AVIF, and nothing else has to. [The app's README](../../apps/mobile/README.md#browsers-we-support) lists the browsers we support.

| Rejected | Why |
|---|---|
| An AV1 decoder as WebAssembly, fetched only there | It works: `rav1d-safe` 0.8.3, a Rust port of dav1d, builds with our toolchain to 276 KB with brotli, decodes a photo of 2160 pixels in 0.7 to 0.8 seconds on a busy Ryzen 7 5800X with 23 to 28 MB, and gave the same pixels as libaom for four of four photos. With SIMD, which Safari has only from 16.4, 347 KB and 0.3 to 0.5 seconds [M]. But it is about 50 crates without an audit that we know of, four of its versions from December were withdrawn [R], and somebody would look after it for 0.27 percent of browsers. Newer versions of the same browsers draw AVIF |
| `rav1d` 1.1.0, `dav1d` or libaom for that | The first does not build for `wasm32-unknown-unknown` [M]. The other two need a C toolchain for WebAssembly |
| A JPEG beside each original | Takes more room than the AVIF saves |
| A JPEG that the hub makes when asked | Computing for anybody who asks, and bytes that no signature covers |

### The encoder in the phone apps

`crates/ws-native` holds it, and `encodePhoto` of `@whitespace/crypto/phone-photo` calls it: RGB pixels, width, height and an ICC profile go in, and the file the hub takes comes out.

- **libaom 3.15.3, the encoder alone,** with the settings that were measured above: all-intra, `tune=iq`, speed 8, level 15, 4:2:0, 8 bits, full range. The twelve photos come out at 553 KB on average, as above [M].
- **The file comes from the same Rust as the hub's.** `crates/ws-avif` writes it and reads it, and both use it. The hub's image crates stay out of the phone.
- **One photo at a time**, on threads of its own, at most four, at the priority of background work. On iOS only the first thread is known to have it: those that libaom starts get the default class [?].
- **Stopping is cheap, not instant.** A photo that waits never begins, and its pixels are freed at once. libaom cannot break off a picture, so one that runs goes on to its end, and its file is dropped.
- **C sees no file**, only pixels whose number Rust has checked. There is one `unsafe` call, in `src/libaom.rs`. libaom's settings are a structure of 900 bytes, so a C function of our own fills it.
- **A build without the encoder says so:** it answers `media_type_not_supported`, and a fault answers `unexpected`. A developer's computer builds without it and needs no new tool. A build for a phone without it fails.

| One photo of 2160 pixels | One thread | Four threads |
|---|---|---|
| Time until it is done, three photos | 0.5 to 2.4 s | 0.25 to 1.2 s |
| Time of a core, the same photos | 0.4 to 1.2 s | 0.5 to 1.2 s |
| Memory for the encoder | 60 to 63 MB | 60 to 78 MB |
| Memory for the pixels beside it | 15 MB | 15 MB |

Measured on the Ryzen 7 5800X of above with libaom's assembly, while it was busy with other work, so the waits are too long in themselves. [M]

| | Before | With the encoder |
|---|---|---|
| The library for Android on arm64, stripped | 7.07 MB | 10.76 MB |
| The same, packed as in the download | 3.10 MB | 4.88 MB |

ARM's code for SVE is 0.03 MB of that, packed, so it stays: libaom chooses it only on a processor that has it. [M]

| Rejected | Why |
|---|---|
| The sources of libaom in this repository | 6.6 MB packed, and we change none of it. They are fetched, and compared with a checksum |
| A crate that wraps libaom | It picks the version and the options for us |
| The settings written out as a Rust structure | A newer libaom may change its order, and no compiler would say so |
| Assembly on x86_64 | Only the emulator and a developer's computer have that processor. It would ask everybody for `nasm` |
| A function that is missing in a build without the encoder | The binding must be the same in every build. So the code says it |
| Several photos at once | Each takes four threads and about 90 MB |

### The phone apps send it

A photo of a post or a story goes up as AVIF if that is done and smaller when the person posts, and else as the JPEG. Nobody waits, and nothing on the screen speaks of it. **Built**, apart from the measurement on real phones, below.

- **The pixels.** Once the JPEGs of all picked photos are there, the app decodes the picked file again, crops it in the same way and frees the bitmaps. `WhitespacePixels`, in Kotlin and in Swift in `apps/mobile/modules/vault`, gives red, green and blue of each pixel over white, 14 MB at most. Nothing else of the file comes along, so no place and no name of a camera can. Android gives them in sRGB, without a profile. iOS gives a picture with wide colours in Display P3, with the profile of Apple's own Display P3, and every other one in sRGB, without a profile. The profile of the picture itself never goes along: that of a camera, a scanner or a calibrated screen can name a device or a person, and the hub refuses some of them (`image_personal_metadata`). Wide is also what comes in extended sRGB, as an iPhone with a wide screen scales every picture, so there a photo in sRGB goes out in Display P3 too, which costs 548 bytes.
- **One photo at a time**, for decoding and for encoding (`AvifPhotos` in `src/photos/photoFile.ts`). Removing the photo, another frame, the post itself and the end of the session stop the work and free it.
- **The choice** falls once for each photo, at the press and before anything is signed. What is not done by then stops for good, so another press sends the same file again and uploads nothing twice. A signed post or story keeps its files.
- **The way back.** On `media_type_not_supported`, `image_malformed`, `image_personal_metadata` or `scan_failed` for an AVIF with a JPEG beside it, the app sends the same post again by itself, with the JPEG of every photo, and sends JPEG until it starts again. That is the next value of the same pending post (`revisePost`): photos that stay are not uploaded again, and nothing was published yet, since the hub takes the files before the post. A story is signed anew in the same way.
- **`scan_failed` settles the try.** The hub says it with 503 and keeps nothing. Before, the app asked again with the same file, and the next value of the post had to wait up to 641 seconds for a late copy of the first one. Now it counts as an answer. But it is no verdict on the file, since the hub's decoder may only be busy. So it ends the try only for a photo that the app has as a JPEG too (`hasOther` in `packages/crypto`), and only while nothing is signed. Without a JPEG it is what it was: another try later, and the words for a server that fails. If a late copy still arrives and the hub takes it, no post names that manifest, and the hub deletes it after seven days.
- **A draft that comes back** takes an AVIF with its own type and bytes. It has no JPEG beside it, so if the hub says that it is malformed, the person reads that the photo could not be read. Another frame makes a JPEG of it again.
- **The kept stories** on the phone hold the file that was published, so that a highlight made of one names the same photo. Saved to the phone, it is called `.avif`.
- **Phones could not show an AVIF until now.** Their decoder asked for the size with the function that reads none of AVIF (`headerSize`), so each smaller version failed and the original was loaded after it. It reads them now, and a test keeps it so.

| Different from the plan | Why |
|---|---|
| The bitmap of the JPEG does not stay for the AVIF: the file is decoded twice | With ten photos picked, ten bitmaps of 14 to 19 MB would wait for an encoder that takes one at a time. It costs a second decoding, and the JPEG path, which covers, posters and messages share, stays as it was |
| Leaving the composer does not stop the encoding | The draft stays too, with its photos, and whoever comes back posts it. The work ends by itself after some seconds |
| One refusal turns every photo of the post into a JPEG, not only the one that was named | The reason is nearly always the hub and not the photo. One by one, a post with ten photos would be refused ten times |

| Rejected | Why |
|---|---|
| Asking the hub first whether it takes AVIF | One more answer to keep for a hub without the decoder, which is a mistake in its setup. There, the first photo after each start of the app goes up twice |
| Going back to the JPEG after any refusal | It would hide what the person has to know, such as a full storage, and would be refused again |
| Writing down the refusal on the phone | A hub that gets its decoder back would get JPEGs for ever |
| The JPEG beside an AVIF in a draft that comes back | The hub would have to keep a file that nobody shows |

**What it costs** (principles 10 and 11 of the plan), for one photo of 2160 pixels:

| | |
|---|---|
| Bytes | 205 KB less on the way up and for everybody who opens the original, 27 percent [M]. A photo that the hub refuses as AVIF goes up twice, once after each start of the app |
| Computing on the phone | 7 s of a core on an old phone [?], and the second decoding, a tenth of that or less [?]. Also for a photo that is removed again or posted before it is done |
| Battery | About 2 mWh of 15,000 [?] |
| Memory on the phone | At most 56 MB for the decoded photo, and after that 14 MB each in the app's two languages and about 80 MB for the encoder |
| The hub | 0.2 s of a core and 55 MB to decode it [M] |
| The web app | See the next part |

**Not solved:** a post that is signed keeps its AVIF. If the hub loses its decoder between the photo and the post, which are a second apart, the person presses "Edit the post" and then "Post". And both files count against the storage of the account until the hold of the refused upload ends, so somebody whose storage is nearly full can read that it is full.

### The web app sends it

It shares everything after the encoder with the phones: the choice at the press, the way back to the JPEG, one photo at a time. `webAvifEncoder` in `apps/mobile/src/photos/webPhotos.ts` is the one new part. **Built.**

- **One more file, when it is needed.** `packages/crypto/src/generated/photo.wasm` is libaom, `ws-avif` and the C library of Rust's target for WASI. Our own server sends it under a name with its hash, and the browser keeps it for a year. The first photo that somebody picks fetches it, after its JPEG is there.
- **The pixels alone.** The page draws the crop over white, as for the JPEG, and gives the worker that picture. The encoder gets its red, green and blue, and no function of the browser.
- **sRGB, without a profile**, as the JPEG. Wide colours are not nearly free here: a browser does not say which colours a picked file has, so each photo would be read twice to find out.
- **A worker for each photo.** It ends with the photo, and its memory goes at once. Ten seconds, the press and the removal of the photo end it in the middle of a picture, which no phone can do. The page keeps the compiled module, so the next worker starts without compiling.
- **Ten seconds are the last try.** Where one photo took longer while somebody saw the page, the next would too, so the page encodes none until somebody loads it again.
- **When the page closes,** the worker ends with it. Nothing is written down.
- **The policy of the page stays as it is.** It allowed workers of our own origin, WebAssembly and requests to our own origin before.

| Measured in Chrome 159 through the app and a test hub, on the busy computer of above [M] | |
|---|---|
| The file | 2.28 MB, 708 KB with Brotli |
| What a first visit loads more | 0.25 KB with gzip |
| Three photos of 2160 pixels | 474, 603 and 920 KB in place of 665, 797 and 1,039 KB as JPEG: 29, 24 and 11 percent less, 20 percent together |
| Time in the worker for each | 1.1 to 1.4 s, its start and the reading of the pixels included |
| Memory of WebAssembly | 85 MB |
| Memory of the page at its highest, above that before the photo | 104 to 173 MB, with the picked photo, both canvases and the JPEG in it |
| The hub | Took all three. `aomdec` gave each picture whole |

**Who pays more than they save:** somebody who posts one photo ever fetches 708 KB to send about 155 KB less, by the mean of the twelve photos. From the fifth photo on they are ahead. Whoever picks a photo and does not post it pays too. What the hub stores and what each reader of the original loads is less from the first photo on. An update of libaom or of Rust makes a new file, which everybody who posts fetches once.

| Rejected | Why |
|---|---|
| Emscripten | A compiler with Python, Node and a library of JavaScript, which would write the loader for us. We need 60 lines of one |
| The release of LLVM | 1.2 GB packed, and brings no C library |
| wasm-bindgen, as for the client core | It does not serve the target for WASI. On the other one, Rust and libaom would each manage the memory |
| The module as hex in a script, as the client core was then | A tenth more bytes, and a browser compiles a file while it arrives |
| Built for speed | The same time within the noise, and 135 KB more with Brotli [M] |
| The exceptions of WebAssembly for `setjmp`, which libaom uses to give up on a picture | One more thing that a browser must have, in an older form or a newer one. Here giving up ends the instance, and the JPEG goes out |
| A crate for libaom that the phones' library and this one share | It moves the phones' build and its tests to share 60 lines of Rust. `ws-photo-web` takes that source by its path |
| The file in the app's `public` folder | It needs a name with a hash by hand. Metro gives one |
| A worker that stays for the next photo | It would hold 85 MB until a clock ends it, to save a few milliseconds |
| Threads | They need the page to be isolated from other origins, and the page takes photos from any storage node |
| Asking first how many photos somebody posts, or whether they save data | The first would be a record of behaviour. The second says nothing in most browsers |

**A browser without SIMD** fetches nothing and sends JPEG. Every browser that we support has it, unless somebody turned it off.

### Measure it on a phone

For one person with an old Android phone, in about ten minutes once the app is built. What decides: if the time is longer than people write, speed 9 at level 14 is the next choice.

1. Build the library for the phone: `apps/mobile/scripts/build-native.sh android`.
2. In `apps/mobile/src/photos/nativePhotos.ts`, put this line above the last `return` of `asJpeg`:

   ```ts
   console.warn("JPEG", new Date().toISOString(), width, height, bytes.length);
   ```

   And change `nativeAvifEncoder` like this. Do not commit either.

   ```diff
   -    const read = async (copy: ImageRef) =>
   -      signal.aborted ? null : requireNativeModule<Pixels>("WhitespacePixels").of(copy);
   +    let began = 0;
   +    const read = async (copy: ImageRef) => {
   +      began = Date.now();
   +      return requireNativeModule<Pixels>("WhitespacePixels").of(copy);
   +    };
   ```

   ```diff
          const { width, height } = pixels;
   -      return encodePhoto(pixels, signal).then((made) =>
   +      const had = Date.now();
   +      const told = (made: PhoneEncoder.PhotoResult) => {
   +        const bytes = made.kind === "encoded" ? made.file.length : made.kind;
   +        const times = [had - began, Date.now() - had];
   +        console.warn("AVIF", new Date().toISOString(), width, height, bytes, ...times);
   +        return made;
   +      };
   +      return encodePhoto(pixels, signal).then(told).then((made) =>
   ```
3. Start a test hub that takes AVIF: `DATABASE_URL=postgres://whitespace:whitespace@localhost:54320/whitespace WS_TEST_HUB_AVIF=yes WS_TEST_HUB_PORT=20080 cargo run --locked -p ws-api --example test_hub`. It needs the Postgres of `CONTRIBUTING.md` and the package `aom-tools`, and prints its root key.
4. Connect the phone, and run `adb reverse tcp:20080 tcp:20080`. Then, in `apps/mobile`, with the key from step 3: `EXPO_PUBLIC_HUB_URL=http://127.0.0.1:20080 EXPO_PUBLIC_HUB_ROOT_KEY=<key> pnpm exec expo run:android --device`.
5. Sign up, and add one photo of the phone's own camera to a post. The terminal prints two lines, each with the time of day, the two sides and the bytes of the file: one for the JPEG and one for the AVIF. The line of the AVIF ends with two times in milliseconds: that for reading the pixels, and that of the encoder. Write both lines down.
6. Add ten photos at once. Write down the time of day in the first and in the last line, and whether the phone is warm in the hand, and read `adb shell dumpsys battery` (`temperature`, in tenths of a degree) before and after.
7. Post one photo, and look at it in the profile. Compare its colours with the gallery's.

An iPhone needs a Mac and a hub with a certificate, since nothing leads its port 20080 to the computer. Build with `build-native.sh ios` and `expo run:ios --device --configuration Release`: in a debug build Swift's loop over the pixels is many times slower. A release build prints to the log of the phone, which Apple's app Console shows on the Mac once its menu Action includes info messages. The other steps are the same. Use a photo of the phone's own camera there too: it is in Display P3, and its reds show whether its colours came along.

## 6. Photos in private messages

**The sender's device sends an AVIF here too**, with the encoders and the rules of section 5. Everybody who gets a photo loads this one file: it is sealed, so the hub cannot make a smaller version. **Built.**

### What it saves and costs

A message takes the photo in the size of a post, at most 2160 pixels, so these are the twelve photos of section 1 again, encoded with what ships. Sealing adds 40 bytes to either file. Times on the busy Ryzen 7 5800X of section 5. [M]

| Mean of a photo | Bytes | Of the JPEG | Best and worst | Time of a core |
|---|---|---|---|---|
| JPEG of today | 758 KB | | | |
| From a phone: speed 8, level 15 | 553 KB | 0.73 | 0.56 and 0.92 | 1.4 s |
| From the web app: speed 9, level 14 | 603 KB | 0.80 | 0.60 and 0.98 | 0.5 s in Node |

| For one photo in a direct chat | |
|---|---|
| Bytes | 205 KB less up and 205 KB less for each device that opens it, or 155 KB from the web. The app keeps no opened photo, so each time a device loads it again saves as much again. In a group of ten, about 2 MB less |
| The encoder of the web app | 708 KB once. For who sends alone, the fifth photo brings it back, in a direct chat with what the other side saves the third |
| Energy on the way, with the numbers of section 5 | 50 and 20 mWh less, and 10 and 0.7 with the lowest. The encoder takes about 2 [?] |
| Battery of the sender | About 2 mWh of 15,000 [?], and less sending |
| Drawing it | Not measured. AV1 takes a decoder more work than JPEG [?] |
| The hub | Nothing to compute, and a fifth to a quarter less to store |
| The client core of the messages | 11 KB more, 3.5 KB with Brotli, for the check below |

### Decisions

- **The choice falls at the press**, as in a post: the AVIF if it is there and smaller, else the JPEG, and nobody waits. What is not done stops. It is the same code, `PhotoFile`, with the same queue. A device that was too slow once sends JPEG in messages and posts alike, and so does an app whose posts a hub without the decoder refused. That hub would take a sealed AVIF, but a second memory for it is not worth a photo until the next start.
- **The receiver makes the check that the hub makes for a post.** Until now a message could hold no AVIF, since the decoder of each receiver would have read a stranger's file unchecked. Now the client core compares it to the byte with what `ws-avif` writes (`is_photo`) once it is unsealed, and gives the app nothing else. That leaves the AV1 stream itself, which the system's or the browser's decoder reads without the hub having decoded it. The same holds for the JPEG, PNG and WebP of a message. And a photo of somebody whom the person never answered loads on a press only.
- **The reference says `image/avif`, code 4, and the size of the AVIF.** Both were in the protocol. `HUB_IMAGE_TYPES` is now the one list of types for posts and messages, and the vectors stay as they are.
- **A moderator sees it.** The hub checks a reported message as before, and it took this type before. When it opens the photo it makes the same check, since nobody read the file before. Nothing scans the photo, as before.
- **Who cannot draw AVIF reads the sentence of section 5**, in the app and in the admin app: the browser is too old, update it or use another one. Nothing is fetched, and the description stays. Such a browser writes no AVIF either, so its person sees the photos they send. For a post some of them still get a JPEG version. Here there is none, so for 0.27 percent of browsers the photo is not there until they are updated. The sealed file stays at the hub meanwhile, and another device of the same person shows it.
- **The sender cannot know that before.** The protocol says nothing of what a device decodes: the capabilities in every key package are the same by rule (messaging section 6.1).

| Rejected | Why |
|---|---|
| A JPEG beside the AVIF | 553 and 758 KB in place of 758: it costs more than it saves, in every message |
| A device says whether it draws AVIF | Every member and the hub would learn how old it is. And a group would go by its oldest device |
| The AV1 decoder as WebAssembly for the old browsers | As in section 5: 50 crates without an audit, for 0.27 percent |
| "Ask for a JPEG" as an answer to the sender | The sender's device no longer has the picked file, and the request says what the capability would |
| Waiting for the encoder after the press | One to three seconds on a phone, to send 205 KB less. People who send at once want it gone at once |
| The check in TypeScript, in `headerSize` | A second copy of what the file may hold, beside the Rust that writes it |
| Any AVIF that the receiver's decoder takes | Its container has room for other pictures, a place and a name, and a parser for all of it would read what a stranger wrote |
| The hub decoding a reported AVIF with `aomdec` | It scans no photo of a message. The moderator's browser decodes it in its own sandbox |

## Build steps

1. The hub scales photos and wraps AV1 into AVIF (`ws-imaging`), asks the encoder (`ws-media`) and signs the result. **Built.**
2. Setup installs the encoder and its unit; the proof of a release checks that it works. **Built.**
3. The app shows AVIF where the device can, on the web and on phones. **Built.**
4. **The upload as AVIF** (section 5), in slices:
   1. The hub takes it. **Built.**
   2. The phone apps have the encoder and send what it makes. **Built**, and not measured on a phone.
   3. The web app encodes it. **Built.**
   4. A sentence in browsers that cannot draw AVIF, before the web app or a phone sends the first one. **Built.**
5. **Each version compared with what was encoded**, with the decoder of step 4 (section 3). **Built.**
6. **Photos in messages**, which only the sender's device can make smaller: with the encoder of step 4 (section 6). **Built.**

## Not checked

- No real phone has shown one of these files yet. An emulator with Android 12 has: it posted a photo as AVIF to a test hub and drew it from there, and to a hub without the decoder it sent the JPEG by itself [M]. Only the first is in a flow.
- The set holds few faces, and no test with people was made. SSIMULACRA2 follows such tests well, but it is not one.
- The comparison of step 5 has run on files of `aomenc` 3.13.1 with the options of the unit, started by hand, and not yet through the two sockets on a server. The proof of a release does that.
- The energy of a server, a phone and a network is from averages and estimates, not measured.
- No real phone has run the encoder. Its times come from a computer, and "8 times slower" is an estimate. The code for a phone's processor has run in an emulator only, and that for iOS in CI's build only.
- `PixelsModule.swift` was written on a computer that cannot compile it. CI compiles it, but nothing runs it: that the colours of a photo in Display P3 stay right on an iPhone has to be seen there. That a phone with a wide screen scales in extended sRGB is read from Expo's source and Apple's documentation. The hub's check takes the profile of Display P3 that Apple made in 2015 [M]; one that a newer iOS writes has not been tried. If the hub refuses it, the JPEG goes out.
- The memory of the pixels on a phone is counted from their number, not measured.
- The encoder of iOS, and what Safari answers to `toBlob`.
- The web app's encoder has run in Chrome alone, not in Firefox or Safari, and in no browser of a phone. Where it takes more than ten seconds there, people send JPEG as before, and have fetched the file for nothing.
- The module is built on Linux on x86_64 alone. Nobody compared what another system makes.
- How often a message goes before its AVIF is done. Nobody counts that, and it is how much of the saving of section 6 is lost.
- A photo of a message as AVIF on a phone with an Android before 12. The decoder that `expo-image` brings has to draw it there, as for a post.

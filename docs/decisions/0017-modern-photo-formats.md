# 0017: Photos in a modern format

Status: proposed, 1 January 2027. Steps 1 to 3 under "Build steps" are built. Changes the smaller versions of photos in [decision 0003](0003-image-library.md). Applies to `crates/ws-imaging`, `crates/modules/media`, `deploy/` and the app.

Marks: **[M]** measured for this document, **[R]** read in the linked source on 1 January 2027, **[?]** not checked. Everything else is a decision or follows from the marked facts.

## Decision

**The hub makes the two smaller versions of a photo as AVIF instead of JPEG.** These are the files that every list of posts loads. Stories keep the original. At the same look they take 40 percent fewer bytes at 1440 pixels and 37 percent fewer at 720 [M]. A device that cannot draw AVIF gets the original, as it does today when a version is missing.

**libaom encodes them, in a process of its own.** It is C, so it runs apart from the hub: systemd starts Ubuntu's `aomenc` for each picture, without a network, a file to write or a key in reach. Pixels go in, an AV1 stream comes out, and the hub puts it into a file.

**The author's device goes on doing what saves energy there:** it crops, scales to 2160 pixels and encodes once. It does not make the smaller versions. Sending them would take more energy than the hub needs to make them.

**The upload stays a JPEG for now.** No phone system and no browser writes a smaller file of the same look by itself. Step 4 changes that with an encoder that we ship.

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

The column for the original used libaom's default tuning, the other two `tune=iq`, which scores higher at the same size. rav1e, zenav1-svt (a port of SVT-AV1 to Rust) and the browser ran on six to eight of the photos; zenav1-svt did not reach the score on all of them. **The quality.** At level 26 of 63 the twelve photos score as the JPEG of today does on average: 0.2 points less at 1440 pixels, 0.9 more at 720, on a scale where 70 is "high" and 90 "very high" quality. The worst lost 3.3 points. They take 0.60 and 0.63 of its bytes, 153 and 47 KB. At level 24 no photo lost more than 1.3 points, for 0.69 and 0.72 of the bytes [M]. Rejected: 24. It buys two points for 15 percent more bytes, and no photo falls below 70 at 26.

The computer was busy with other work, so the times are good for comparing and too long in themselves.

**Where AVIF shows:** Android from version 12 by itself ([list](https://developer.android.com/media/platform/supported-formats)), and before that through the decoder that `expo-image` brings; iOS from 16, and we need 16.4; Chrome from 85, Firefox from 93, Safari from 16.4: 96.6 percent of the browsers in use ([list](https://caniuse.com/avif)) [R].

| Rejected | Why |
|---|---|
| WebP | Saves nothing at the quality of an upload and less than half of AVIF in the smaller versions. Shows in Safari 16.0 to 16.3 too, which is not worth that |
| JPEG XL | Chrome draws it again since version 155 ([post](https://developer.chrome.com/blog/jpeg-xl-in-chrome)), Firefox since 158, Safari in part ([list](https://caniuse.com/jpegxl)). Android's system does not [R]. Look again when it does: it packs an existing JPEG a fifth smaller without loss [?] |
| JPEG versions beside the AVIF ones | For 3 percent of browsers the hub would keep a third more bytes of each photo for ever. They get the original, which is larger and always there |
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
- **What is left:** an encoder that was taken over by the pixels of a photo could return another picture for that one photo. The same holds for the server that converts videos ([decision 0008](0008-transcoding-service.md), section 3), which sees many. Here the process knows one photo and ends with it. Rejected for now: decoding each version and comparing it, which needs the decoder of step 4 first.
- **No service stands behind it** (principle 11). libaom comes from the Alliance for Open Media, which Google and other large companies founded. We run its open source ourselves, and nobody learns of a photo.
- **When it fails**, or `WS_AVIF_SOCKET` is not set, as on a developer's computer, the hub writes that version as the JPEG of before, and logs why. Rejected: trying again later. The photo would show at its full size until then, and a second way through the queue would be needed.

| Rejected | Why |
|---|---|
| rav1e in the hub | Four times the time, for 16 to 19 percent more bytes than libaom. About 50 crates, with unsafe code of its own beside the hub's keys |
| zenav1-svt in the hub | Safe Rust and fast, but version 0.2 and brand new. The best candidate to get rid of the C code: look again in a year |
| libaom in the hub's process | A fault in C next to the keys of the hub |
| On the server that converts videos | Most hubs rent none, and photos would wait for it |

**A photo in shades of grey** keeps JPEG versions: its colour profile does not fit a picture in colour. The app never uploads one.

## 4. What a viewer gets

- The hub signs each version with its media type and pixels, as before. The protocol does not change: a version may have any image type (storage section 9.4), and the hub's own objects count as scanned (section 9.2).
- The app asks the browser once, at its start, to draw an AVIF of 8 by 8 pixels. If it cannot, the app leaves the AVIF versions out and loads the original. On phones it does not ask.
- `filesFor` in `apps/mobile/src/images/versions.ts` chooses the file. A wish to save data goes there.
- The app refuses an AVIF as an original, as before: the hub does not scan one.
- **Storage** of a photo falls from 1,071 KB to 958 KB, with the same number of files. Storage nodes get no versions, so nothing changes there.
- Versions that exist stay JPEG. Nothing is live, so nobody makes them anew.

## Build steps

1. The hub scales photos and wraps AV1 into AVIF (`ws-imaging`), asks the encoder (`ws-media`) and signs the result. **Built.**
2. Setup installs the encoder and its unit; the proof of a release checks that it works. **Built.**
3. The app shows AVIF where the device can, on the web and on phones. **Built.**
4. **The upload as AVIF.** It saves 31 percent of what an author sends, of most of the storage, and of each photo somebody opens. It takes three pieces, each a slice of its own:
   1. A decoder on the hub: `dav1d` in a process like the encoder's, whose pixels go through the checks of every photo. It reads files of strangers, so the container is read in Rust first, and a fuzz target comes with that. Rejected for now: `rav1d-safe`, a port to safe Rust, which is 11 months old, had several versions withdrawn, and nobody has audited.
   2. An encoder in the app. Android has one from version 14, in hardware on some phones; iOS and browsers offer none [R]. So: libaom or a Rust encoder in `crates/ws-native` and as a WebAssembly module loaded with the composer. What 2160 pixels take on an old phone decides the speed, and whether a browser does it at all [?].
   3. A JPEG of the original for who cannot draw AVIF, made by the hub when somebody asks for it.
5. **Each version compared with its original**, once the decoder of step 4 is there.
6. **Photos in messages**, which only the sender's device can make smaller: with the encoder of step 4.

## Not checked

- No real phone has shown one of these files yet. That phones can is read, not seen.
- The set holds few faces, and no test with people was made. SSIMULACRA2 follows such tests well, but it is not one.
- The energy of a server and of a network is from averages, not measured.

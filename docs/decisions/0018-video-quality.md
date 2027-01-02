# 0018: How good videos look, and what they weigh

Status: proposed, 2027-01-01. The owner asked for the best quality for whoever wants it, good-looking videos at few bytes for everybody else, and work on people's own devices where that saves energy. It carries out principle 10 of the [plan](../PLAN.md) for videos. Changes section 2 of [0008](0008-transcoding-service.md). Applies to `packages/crypto`, `apps/mobile`, from step 2 on `bins/ws-transcode` and `crates/modules/media`, and from step 3 on `crates/ws-video` and `crates/ws-ffi`. Steps 1, 2 and 3 are built.

Marks: **[M]** measured for this document, **[R]** read in the linked source in the last days of 2026, **[?]** assumed and not checked. Everything else is a decision or follows from the marked facts.

## Decision

1. **H.264 stays** for the upload and for the three smaller versions. It is the one format every device we support plays with little energy.
2. **AV1 comes as one more version, of 720 lines, for videos that many people watch.** It saves a third of the bytes at the same look, and costs twice the computing and more storage. It is made once a video has about a hundred views, for devices that decode it in hardware. The lawyer's answer on patents comes first.
3. **The best quality is the original, at most 1080p in normal range (SDR), as today.** Whoever asks for it now also gets it on a phone. 1440p is the next step up and 4K is not: it takes twice the bytes of 1080p and looks hardly better than 1440p.
4. **A person's device makes one good, small original, and not the smaller versions.** The hub could check those for a third of the work of making them. But sending them over a phone's network takes many times the energy that this saves.
5. **All three smaller versions are made for every video, at once.** The first viewer already saves more than they cost.
6. **One setting for photos and videos, kept on the device:** automatic, save data, best quality. The player offers the versions of the video on screen. The hub hears of neither.

## 1. H.264, HEVC or AV1

### Bytes and computing

Three clips of 5 seconds (`pedestrian_area`, `crowd_run` with a marathon, `life` with a close-up) from the [Xiph collection](https://media.xiph.org/video/derf/), 1080p at 25 to 30 pictures a second. Each was first written as a phone would upload it, H.264 at 10 Mbit/s, and then made into 720 lines. VMAF compares the result, enlarged to 1080p, with the clip before that. Each encoder ran at three qualities, and the table compares at equal VMAF.

| Encoder, 720 lines | Bytes against today's, per clip | On average | CPU time against today's, decoding included |
|---|---|---|---|
| x264 `veryfast`, today's | | | 1, 68 CPU seconds for a minute |
| x264 `medium` | -10, -18, -22 % | -17 % | 2.0 |
| x265 `fast` (HEVC) | -37, -10, -32 % | -26 % | 3.3 |
| SVT-AV1, preset 10 | -33, -2, -4 % | -13 % | 1.0 |
| SVT-AV1, preset 8 | -44, -16, -40 % | **-33 %** | **1.8** |
| SVT-AV1, preset 6 | -55, -26, -52 % | -44 % | 3.1 |

All [M], with ffmpeg on a Ryzen 5800X that other work kept busy. CPU seconds are therefore high, and their ratios are what counts. Three short clips show the direction and no exact share. Meta reports about 40 % fewer bits for SVT-AV1 at the energy of x264 `veryfast` ([white paper](https://engineering.fb.com/wp-content/uploads/2025/09/Meta-AV1-White-Paper-FINAL.pdf)) [R]. Our clips show less, because they were compressed once before.

### Who can play it

| | H.264 | HEVC | AV1 |
|---|---|---|---|
| Browsers, by use ([AV1](https://caniuse.com/av1), [HEVC](https://caniuse.com/hevc)) [R] | all we support | 18 % fully, 77 % only where the device has a decoder | 81 % fully, 15 % in part |
| iPhone [R] | all | all | from the 15 Pro on, and no other way: Safari has no decoder in software |
| Android [R] | 1080p is the most the [rules](https://source.android.com/docs/compatibility/16/android-16-cdd) ask for | usual in hardware | Android 16 asks for a decoder, and for one in hardware only in its class of fast phones |
| Phones with a decoder in hardware [R] | practically all | over 95 % | [9.8 %](https://scientiamobile.com/av1-codec-hardware-decode-adoption/) in mid-2024. We found no newer figure to trust |

**Without the hardware, AV1 costs the viewer battery.** A hardware decoder takes less than 9 % of the energy of a good software one ([study](https://arxiv.org/pdf/2402.09001)) [R]. In software, AV1 took 16 to 51 % more CPU time than H.264 here [M]. So a device gets AV1 only if it says that it plays it efficiently: `MediaCapabilities.decodingInfo` answers with `powerEfficient`.

**As the format of the upload AV1 is out.** We found no iPhone that encodes it. Android asks for an encoder up to 480p, and only in the class of fast phones [R]. HEVC would work on phones, but not in every browser, so the original would no longer play everywhere.

### Patents

This needs the lawyer, like question 3 of [0008](0008-transcoding-service.md#6-questions-for-the-owner).

- **H.264** costs a platform of our size 100,000 dollars a year by the [price list](https://www.via-la.com/licensing-2/avc-h-264/) [R], if we owe it at all. A [list kept by volunteers](https://meta.wikimedia.org/wiki/Have_the_patents_for_H.264_MPEG-4_AVC_expired_yet%3F) says that the last European patents on the profile we use ended in January 2025, and that those in the United States run to 2027 or later [R]. Another source disputes Europe.
- **AV1 is not free of claims,** other than 0004 says. Sisvel sells [licences for devices](https://www.sisvel.com/licensing-programmes/audio-and-video-coding-decoding/video-coding-platform-av1/). Access Advance has had [one for streaming](https://accessadvance.com/licensing-programs/vdp-pool/) since January 2025, which covers HEVC and AV1 and leaves small platforms free by a yearly credit. A member of that pool [sued Snap](https://www.financialcontent.com/article/accwirecq-2026-3-24-access-advance-licensor-sues-snap-inc-for-av1-and-hevc-patent-infringement) over both in March 2026 [R].
- **HEVC** has the same claims and more, and saves no more than AV1.

Rejected: HEVC as the second format, since AV1 saves more with less computing and plays in more browsers. AV1 in place of H.264, since older iPhones would show nothing. AV1 with a fallback in software, since the bytes saved would come back as battery.

## 2. The best quality

What a better original brings on a 4K screen, by the VMAF model for 4K, and what it takes. Two clips from a 4K camera (`crowd_run`, and `in_to_tree` with trees from the air), one second each at 50 pictures a second, H.264.

| Original | VMAF | Traffic, a minute watched | Kept, a minute published | The same a month | Fits into 10 GiB |
|---|---|---|---|---|---|
| 1080p, 6 Mbit/s | 60, 78 | 45 MB | 119 MB | 0.7 cents | 90 minutes |
| **1080p, 10 Mbit/s, as today** | 69, 79 | 75 MB | 179 MB | 1.0 cents | 60 minutes |
| 1440p, 16 Mbit/s | 76, 81 | 120 MB | 269 MB, or 306 with a 1080p version | 1.8 cents | 35 minutes |
| 4K, 25 Mbit/s | 78, 80 | 188 MB | 442 MB, with a 1080p version | 2.5 cents | 24 minutes |

VMAF [M]; the clips were harder than their target rate and came out between 21 % below and 32 % above it. The rest is computed. What is kept is the original twice, as a file and in pieces, and 29 MB of smaller versions. A GB costs 0.0572 euros a month (0008), and 10 GiB is what an account may keep by default. A 1080p version at 5 Mbit/s is 37 MB a minute, and with a larger original it is needed: Android promises H.264 up to 1080p only.

- **1080p stays.** Most people watch on a phone, whose screen has 1080 to 1440 lines [?].
- **1440p is worth a later step:** 1 to 7 points for 60 % more bytes.
- **4K is not.** It gave -1 to +2 points over 1440p, for 56 % more bytes and twice the decoding [M]. A higher rate would show more, and cost more.
- **No HDR for now.** It needs 10 bits, and so HEVC or AV1 as the original, a second version in normal range for all other screens, and a parser that reads both. Phones already turn HDR into normal range before the upload ([app README](../../apps/mobile/README.md)).

## 3. What the device does

**It makes the original, as today.** A phone turns HEVC, HDR and 4K into 1080p H.264 at 8 Mbit/s with its own hardware before it uploads ([`convert.ts`](../../apps/mobile/src/recordings/convert.ts)). That is the device's best contribution: a 4K file of 25 Mbit/s becomes a third, so the upload, the storage and each view shrink with it. Rejected: 6 Mbit/s, which 0008 suggested. It lost 2 and 9 points against 10 Mbit/s [M], in the one file that the best quality is made of.

**A browser does the same where it can** (step 3), see "What a browser converts".

### What a browser converts

A picked file goes to the clean copy first. Only if that refuses it for its codec, its colours, the size of its picture, its bits per second or the size of the file does the browser convert it. `ws-video` in the client core reads the MP4 or QuickTime file, and a worker ([`convertVideo.worker.ts`](../../packages/crypto/src/convertVideo.worker.ts)) hands the pictures one by one to WebCodecs: at most 1080p, H.264 with at most 8 Mbit/s and twice the rate of the source, and 60 pictures a second. The clean copy then takes the new pictures, and the sound, the times and the turn from the picked file. The hub checks the result like every upload.

**Who gets it.** 92 % of browsers by use have WebCodecs and 4 % in part: Chrome and Edge from 94, Firefox on a desk from 130, Safari from 26, and from 16.4 in part ([support](https://caniuse.com/webcodecs)) [R]. That covers 4K and high rates in H.264. HEVC and the HDR of phones also need a decoder for HEVC, which most browsers have only where the device has one (section 1). So a file straight from an iPhone is converted on some computers and refused on others.

**What came of it** [M], on a busy Ryzen 5800X, always with the browser's own encoder in software:

| File | Browser | Time | Size |
|---|---|---|---|
| 4K H.264, 6 s, 49 Mbit/s | Chrome 159, decoded in software | 4.5 to 12 s | 37 to 6.0 MB |
| The same | Firefox 159, in software | 11 to 18 s | 37 to 6.0 MB |
| 4K HEVC, 6 s | Chrome 159, decoded by the graphics chip | 4.5 to 17 s | 34 to 6.0 MB |
| 4K H.264, 18 s, 3.1 GB | Chrome 159, decoded in software | 30 to 85 s | 3,078 to 18 MB |

The two times are of a calmer and a busier moment; with a load of 50 on 16 threads Firefox once took 55 seconds for 4. During the file of 3.1 GB all processes of Chrome together held 1.1 GB from the fifth second to the last, half of it before the work began. VMAF against the 4K clip at 1080p, average and low end: 92 and 89 for the close-up, 59 and 44 for the marathon, 90 and 86 for a night club. x264 with `veryfast`, at 6.7 to 8.2 Mbit/s, made 93 and 85, 69 and 47, 90 and 81. Chrome's encoder in software is weak on the marathon, where everything moves.

**What it costs.** The client core grows by 42 KB before compression, 1,717 to 1,760 KB, for everybody who loads it [M]. The worker itself arrives with the first conversion. The computing and the battery are those of the person who posts, once for each video, for the time in the table. Nobody measured the battery. The servers do nothing more than for any upload, and get a sixth of the bytes of the 4K files above.

**The colours are tried first.** Two of the three set-ups that we tried got them wrong without a word:

- Firefox 159 writes a canvas and its own decoded pictures in the matrix of older video (BT.601) and says BT.709. Its file now says BT.601, and Chrome then shows it as it was.
- Chrome 159 on Linux read what an AMD graphics chip had decoded as BT.601. The frames themselves hold the wrong colours then. Its decoder in software is right, so H.264 goes there, and HEVC is refused on such a computer. The HEVC row above is from before this check.
- Firefox draws HDR as if it were normal range, so it comes out grey. It refuses such files.

So before each conversion the worker sends four known colours through the encoder and the decoder, and a strong red in HDR through the canvas. If they come back changed in a way that a label cannot mend, the browser says that it cannot convert the file.

The decoder also hears the colours that the file states beside its pictures, which players go by. Known limit: a small video that states none anywhere. Chrome plays it in the colours of older video and converts it in those of HD, so its copy is a little greener or redder.

Rejected:

- **An npm package that reads MP4**, such as `mp4box` or `mediabunny`. `ws-video` already reads these files with strict limits, and the client core ships it. A second reader would be a second opinion on hostile bytes and a licence more.
- **Writing the result as an MP4 in TypeScript, or a second file with the sound.** The worker writes nothing but pictures, and Rust puts them beside the sound of the picked file, so the sound is never copied twice and the rules of the copy stay in one place.
- **A canvas for every picture.** It gave Chrome's file full range instead of the usual one. Only HDR goes through it, since the encoder does not bring that into normal range.
- **ffmpeg as WebAssembly.** Megabytes to load and no hardware. Not tried.
- **Trusting the name of the colours that a browser gives.** See above.
- **Converting the sound too.** The phones do. WebCodecs has no encoder for AAC in Firefox [?], and nearly every phone records AAC. Other sound is refused as today.
- **10 Mbit/s.** 8 is what the phones send, for the same reasons.

### Why not the smaller versions too

A phone's hardware could make them. The hub would have to know that they show the same video, or somebody could show the moderator a harmless large version and everybody on a phone another one. The hub would decode all four files and compare small pictures of each.

| For a minute of video | Energy |
|---|---|
| The hub makes the three versions: 120 to 151 CPU seconds here under load [M], 94 in 0008 | 0.13 Wh at 94 |
| The hub checks three versions from a device: 39 to 47 CPU seconds if it compares every picture, 29 to 34 for one a second [M] | 0.04 Wh |
| The device uploads 27 MB more | 1.3 Wh on a fixed line, 3.2 Wh on a phone's network |

- **The check is cheaper than making them: a third of the work.** But it saves 0.09 Wh, and the upload takes 15 to 36 times as much.
- Assumed: 5 watts for a busy core of a server [?]. For the network, [0.05 kWh a GB on fixed lines and 0.12 on mobile ones](https://traficom.fi/en/news/first-study-energy-consumption-communications-networks), measured in Finland for 2021 [R]. That is an average: a network that runs anyway takes less for one more GB. The result holds until the true figure is 15 times smaller.
- The check is also weaker. Comparing small pictures misses a line of text that was changed. And the hub, or its service, would still decode what a stranger made.
- A phone would spend battery and time while somebody waits for their post.

Rejected too: letting the viewers' devices pass pieces to each other. Each would show its address to strangers, and say what it watches.

## 4. When a version is made

| | Costs once | Costs each month | Saves for each minute watched |
|---|---|---|---|
| The three H.264 versions | 94 CPU seconds, 0.13 Wh | 29 MB, 0.2 cents | 59 MB, 2.9 to 7.1 Wh, for a viewer who gets 720p instead of the original |
| One AV1 version of 720 lines | about 125 CPU seconds, 0.17 Wh | 11 MB, 0.06 cents | 5 MB, 0.3 to 0.6 Wh |

**The three pay with the first viewer,** also if the network takes a twentieth of the average. So they are made right after the publication, as today. Waiting for a tenth view would save 0.13 Wh for a video nobody watches, and give the first ten viewers the slow start that 0008 exists to end. Rejected too: two versions instead of three, for the reason in 0008.

**AV1 pays in energy from the first views and in money late.** A TB of traffic costs 1 euro once the included 20 are used, so its storage is earned back with about 125 minutes watched a month for each minute of video. So the hub makes it once the count of views that it keeps for the author anyway reaches a hundred. That count is one number for a post and names nobody, so nothing new is stored.

### Bits where the picture needs them

Until step 2 every video got the same average rate: 2.5, 1.1 and 0.5 Mbit/s. A calm video got bits that nobody sees, and a fast one too few. Now x264 holds a quality (`crf`, where a lower number looks better) under the same highest rates, with the same buffer:

| Lines | `crf` | Mbit/s over the mix, before and now | VMAF on a phone, before and now: average, low end |
|---|---|---|---|
| 720 | 24 | 2.45, **2.03** (-17 %) | 92.9 and 85.6, **94.0 and 89.8** |
| 480 | 24 | 1.06, **1.02** (-3 %) | 82.9 and 70.8, **84.4 and 78.3** |
| 360 | 26 | 0.47, **0.49** (+4 %) | 66.2 and 45.9, **67.6 and 58.7** |
| All three, as kept | | 3.99, **3.55** (-11 %) | |

All [M], on 24 clips of 4 to 6 seconds, with the ffmpeg that ships. Each was first written as a phone would upload it, at 10 Mbit/s, and VMAF compares with that upload. The low end is the average of the worst 5 % of the pictures, each third one measured. Sound comes on top.

**The mix is a guess [?]:** 25 % people who talk, 20 % filmed by hand outside, 15 % animals, plants and calm scenes, 12 % dark scenes, 12 % sport, water and leaves, 6 % recorded screens, 4 % animation, 4 % still pictures with sound, 2 % smooth skies. With each clip counted once all three take 6 % less, and 360 lines 7 % more. In six seconds x264 may spend its full buffer on top of the highest rate. Counted at no more than the highest rate, as in a long video, 360 lines take 1 % less than before.

Mbit/s, VMAF on a phone, and its low end:

| Clip | 720, before | 720, now | 360, before | 360, now |
|---|---|---|---|---|
| A dinner | 2.80, 99, 97 | 1.56, 97, 94 | 0.53, 80, 63 | 0.45, 78, 63 |
| A person in a call, upright | 2.49, 98, 93 | 1.21, 95, 93 | 0.47, 82, 64 | 0.20, 73, 67 |
| A close-up | 2.43, 95, 86 | 2.18, 95, 93 | 0.48, 56, 34 | 0.60, 64, 58 |
| A selfie under trees, upright | 2.54, 83, 68 | 4.24, 94, 75 | 0.50, 42, 23 | 0.85, 57, 38 |
| A street, by hand, upright | 2.43, 92, 85 | 3.25, 97, 92 | 0.48, 55, 32 | 0.87, 74, 62 |
| People on a square | 2.40, 98, 96 | 1.95, 97, 94 | 0.47, 67, 52 | 0.58, 73, 65 |
| Trees against the sky | 2.55, 100, 93 | 1.63, 100, 99 | 0.50, 80, 50 | 0.46, 80, 74 |
| A bee on a sunflower | 2.51, 100, 94 | 1.05, 98, 91 | 0.47, 88, 51 | 0.28, 81, 65 |
| Bees on a thistle, upright | 2.33, 99, 94 | 1.07, 96, 93 | 0.44, 71, 31 | 0.32, 68, 60 |
| Cars in haze | 2.43, 99, 94 | 1.50, 95, 93 | 0.47, 80, 61 | 0.40, 78, 72 |
| A DJ in the dark, upright | 2.50, 99, 97 | 1.70, 97, 93 | 0.50, 86, 77 | 0.47, 85, 78 |
| A night club, with noise | 2.42, 93, 87 | 2.28, 93, 90 | 0.47, 55, 43 | 0.65, 64, 58 |
| Fireworks, upright | 3.07, 93, 78 | 2.87, 93, 89 | 0.61, 56, 21 | 0.70, 60, 46 |
| A marathon | 2.55, 61, 37 | 4.23, 78, 70 | 0.50, 18, 5 | 0.85, 29, 19 |
| A kayak in white water | 2.38, 46, 10 | 4.23, 71, 55 | 0.47, 10, 0 | 0.85, 23, 12 |
| A river | 2.56, 56, 34 | 4.25, 75, 67 | 0.51, 32, 22 | 0.85, 40, 33 |
| Grass in the wind | 2.46, 89, 82 | 4.24, 96, 92 | 0.49, 42, 28 | 0.85, 54, 41 |
| A fountain | 2.57, 78, 71 | 4.45, 86, 81 | 0.50, 38, 32 | 0.89, 47, 42 |
| A phone's screen, scrolled | 2.61, 100, 98 | 1.36, 100, 98 | 0.48, 77, 57 | 0.41, 76, 66 |
| A desk's screen, somebody types | 0.87, 93, 91 | 0.10, 89, 89 | 0.15, 55, 34 | 0.04, 44, 44 |
| A bright cartoon | 2.88, 99, 98 | 0.93, 95, 94 | 0.56, 82, 65 | 0.20, 69, 62 |
| A dark cartoon | 2.55, 98, 96 | 1.27, 93, 90 | 0.49, 73, 63 | 0.32, 64, 49 |
| A still picture with sound | 1.66, 100, 99 | 0.11, 98, 98 | 0.27, 93, 69 | 0.04, 82, 82 |
| A sky at dusk, generated | 2.49, 99, 98 | 0.11, 96, 95 | 0.47, 89, 83 | 0.02, 82, 80 |

What the other values gave over the mix, as Mbit/s, VMAF on a phone and its low end [M]:

| `crf` | 720 lines | 480 lines | 360 lines |
|---|---|---|---|
| Before | 2.45, 93, 86 | 1.06, 83, 71 | 0.47, 66, 46 |
| 22 | 2.46, 95, 92 | 1.21, 87, 81 | 0.67, 74, 65 |
| 23 | 2.23, 95, 91 | 1.11, 86, 80 | 0.62, 73, 64 |
| 24 | **2.03, 94, 90** | **1.02, 84, 78** | 0.58, 72, 63 |
| 25 | 1.86, 93, 89 | 0.94, 83, 77 | 0.54, 70, 61 |
| 26 | 1.71, 92, 87 | 0.86, 81, 74 | **0.49, 68, 59** |
| 27 | 1.55, 90, 86 | 0.78, 79, 71 | 0.45, 65, 56 |

- **24 and not 23 for 720 lines.** 23 takes 10 % more bytes for 1 point, above 94, where hardly anybody sees one. 25 takes 8 % less, and then the blocks in a smooth sky become plain. 22 takes as many bytes as the average rate did.
- **24 and not 23 for 480 lines.** 24 takes a little less than before and still lifts the low end by 7 points. 23 gives 2 points more, for 5 % more bytes than before. 25 would save 8 % and cost 1 point, which is close: it is what a new measurement should look at first.
- **26 for 360 lines and not 24.** It is the first version that plays and the one for the slowest lines, so it should not take more than before. 24 would add 23 %. The price: a calm video is softer in 360 lines than before. But its 480 lines now often take about what its 360 lines took.
- **Rejected: more bits for dark areas (`aq-mode` 3).** At `crf` 24 it makes a smooth sky smoother and adds 1 point to the dark clip. It adds 2 % to the bytes of all three, and takes 3 to 4 points from the low end of the marathon, the river and the kayak, which are at the highest rate already and the worst of all.
- **Rejected: a higher highest rate** for the clips that still look poor. It would make the first piece larger and shut out slower lines.

**What the eye saw** in still pictures side by side, since VMAF is weak there:

- *Dark:* in the night club and with the DJ a little noise and the cloth in the shadows are smoother than before. Faces and edges are the same. The dark cartoon loses threads of the beard and the weave of the cloth.
- *Smooth skies:* the generated sky shows faint blocks at 720 lines, where it had none at twenty times the bytes. With more contrast they are plain. This is the one thing that looks worse in 720 lines. 23 shows them too.
- *Text:* small letters on a desk's screen are as sharp as before in 720 and 480 lines. In 360 lines they are softer and can just be read.

**Computing** stays about the same: between 8 % less for a calm clip and 9 % more for a hard one, measured in turns [M].

**Playback.** No piece is above what the highest rate and the buffer allow, and the hub took every version of every clip, also of a video of 36 seconds with calm and hard parts and one of 18 with the river alone [M]. But hard videos now come near that limit: six seconds of the river are 3.2 MB in 720 lines instead of 1.9, and 0.64 instead of 0.38 in the 360 lines that play first. On a line of 1 Mbit/s that is 2 seconds more until the first picture. A calm video starts sooner. And the player asks for a line that carries the largest piece of a version, so a hard video climbs to 720 lines on faster lines only, and a calm one on slower ones than before.

**Videos that exist keep their versions.** Making them again costs 94 CPU seconds, 0.13 Wh, and a new signature and about 29 MB of writing for each minute of video. It saves 3 MB of storage, 0.02 cents a month, and 3 MB for each minute watched in 720 lines. Most old videos are hardly watched any more, and the hard ones would take more bytes. Each row of `media.renditions` names its recipe, so an operator can find the old ones and delete the rows of those worth it. No server for conversions is rented yet, so none of ours exist.

## 5. What a person sees

| Choice | Videos | Photos |
|---|---|---|
| **Automatic**, the default | The best version the line carries and the picture on screen can show, at most 720 lines on a phone. 30 seconds ahead | The smallest version that fills the frame |
| **Save data** | The smallest version that still looks right: at least three quarters of the pixels on each side, at most 480 lines. 6 seconds ahead, one piece | Half the pixels on each side |
| **Best quality** | The original from the first piece on, also on a phone. A smaller one only if the line proves too slow | The original |

- **If the system is set to save data,** automatic becomes save data: `navigator.connection.saveData` in Chromium, Low Data Mode on an iPhone, Data Saver on Android. Safari and Firefox do not tell. A choice of the person's own wins.
- **480 lines and not 360.** 480 lines scored 84 to 91 on the phone model of VMAF on the dinner, the square and the close-up, and 360 lines 64 to 78. The marathon looks bad in both, with 53 and 29 [M]. A wide video in a narrow post still gets 360.
- **In the player** a button opens the versions of the video on screen, by their lines. One that is chosen stays, however slow the line. What was loaded of another version is loaded again, since the person asked for it. The next video follows the setting again.
- **The hub hears nothing.** The choice lies in the device's storage beside the account, and goes at sign-out. Each piece is fetched by its content id, as before. So whoever serves the pieces can see which version was fetched, as today, and not why.

Rejected:

- **A setting for Wi-Fi and one for mobile data.** Six choices in place of three. The system's switch already tells the two apart where the person wants that.
- **The setting kept with the account at the hub.** It would follow to a new device, and tell the hub how somebody watches.
- **"Save data" as the default.** At 480 lines a video that fills a phone looks visibly softer.
- **The button in stories.** The viewer of stories has its own controls and no room, and the setting holds there.

## 6. Build steps

In the order of gain for the effort. The sizes are estimates.

| Step | What | Needs | Lines |
|---|---|---|---|
| 1 | **Done.** The setting, the player's choice, the system's signal, save data and best quality for videos, and the wish for photos | Nothing | 900 |
| 2 | **Done.** `crf` under the same highest rate in `ws-transcode`, as the recipe `h264 r2`, tried on 24 clips | Nothing | 100 |
| 3 | **Done.** The browser turns a file that the hub refuses into 1080p H.264 with WebCodecs, as the phones do. Tried in Chrome and Firefox on Linux alone | A reader for HEVC in MP4, and a trial of each browser's encoder | 1,500 |
| 4 | The AV1 version: `ws-video` reads AV1 in MP4, the service gets SVT-AV1 and its decoder for the check, the hub asks for it at a hundred views, the players take it where it is `powerEfficient` | The lawyer. Real phones | 1,200 |
| 5 | 1440p originals, with a 1080p version beside them | The owner's word on the costs in section 2 | 500 |
| 6 | HDR | 4, 5 | 1,500 |

## 7. Questions for the owner

1. **Is 1080p enough as the best quality for now?** Recommendation: yes. 1440p costs 60 to 70 % more traffic and storage, for a difference that a large screen shows and a phone does not.
2. **Does the lawyer also look at AV1?** Recommendation: yes, in the same letter as H.264. Step 4 waits for it.

## Not checked

- No real phone was used: neither how VideoToolbox or MediaCodec encode, nor what decoding takes from a battery, nor whether Low Data Mode and Data Saver are reported as the systems document it.
- The conversion in Safari, on macOS, Windows or Android, and with an encoder in hardware anywhere: on this computer the browsers used their own. Nor a file from a real phone: ffmpeg wrote ours.
- Whether a graphics chip that decodes H.264 rightly does so for HEVC too. The four colours go through it as H.264.
- The energy of our own server. We computed it from CPU seconds and an assumed 5 watts.
- What people will post, and so the mix of section 4, and the share of each version in what is watched.
- Clips longer than 36 seconds, and VMAF on any longer than 6. With one rate for all, a short clip may look worse at its start than a long one does on average, which flatters the change.
- Smooth skies and dark scenes on a real phone at night, where faint blocks show more. Our sky is generated.
- Uploads by a real phone's encoder. x264 wrote ours.

## Revisit when

- Nine of ten phones decode AV1 in hardware: then it can take the place of a version, and not only join them.
- The lawyer's answers arrive.
- A network study gives the energy of one more GB, and not the average.

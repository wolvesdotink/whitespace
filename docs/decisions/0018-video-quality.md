# 0018: How good videos look, and what they weigh

Status: proposed, 2027-01-01. The owner asked for the best quality for whoever wants it, good-looking videos at few bytes for everybody else, and work on people's own devices where that saves energy. It carries out principle 10 of the [plan](../PLAN.md) for videos. Changes section 2 of [0008](0008-transcoding-service.md). Applies to `packages/crypto`, `apps/mobile` and, from step 2 on, `bins/ws-transcode` and `crates/modules/media`. Step 1 is built.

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
| 1080p, 6 Mbit/s | 60, 78 | 45 MB | 124 MB | 0.7 cents | 86 minutes |
| **1080p, 10 Mbit/s, as today** | 69, 79 | 75 MB | 184 MB | 1.1 cents | 58 minutes |
| 1440p, 16 Mbit/s | 76, 81 | 120 MB | 274 MB, or 311 with a 1080p version | 1.8 cents | 35 minutes |
| 4K, 25 Mbit/s | 78, 80 | 188 MB | 447 MB, with a 1080p version | 2.6 cents | 24 minutes |

VMAF [M]; the clips were harder than their target rate and came out between 21 % below and 32 % above it. The rest is computed. What is kept is the original twice, as a file and in pieces, and 34 MB of smaller versions. A GB costs 0.0572 euros a month (0008), and 10 GiB is what an account may keep by default. A 1080p version at 5 Mbit/s is 37 MB a minute, and with a larger original it is needed: Android promises H.264 up to 1080p only.

- **1080p stays.** Most people watch on a phone, whose screen has 1080 to 1440 lines [?].
- **1440p is worth a later step:** 1 to 7 points for 60 % more bytes.
- **4K is not.** It gave -1 to +2 points over 1440p, for 56 % more bytes and twice the decoding [M]. A higher rate would show more, and cost more.
- **No HDR for now.** It needs 10 bits, and so HEVC or AV1 as the original, a second version in normal range for all other screens, and a parser that reads both. Phones already turn HDR into normal range before the upload ([app README](../../apps/mobile/README.md)).

## 3. What the device does

**It makes the original, as today.** A phone turns HEVC, HDR and 4K into 1080p H.264 at 8 Mbit/s with its own hardware before it uploads ([`convert.ts`](../../apps/mobile/src/recordings/convert.ts)). That is the device's best contribution: a 4K file of 25 Mbit/s becomes a third, so the upload, the storage and each view shrink with it. Rejected: 6 Mbit/s, which 0008 suggested. It lost 2 and 9 points against 10 Mbit/s [M], in the one file that the best quality is made of.

**A browser should do the same** (step 3). Today it refuses an HEVC or 4K file. WebCodecs is in Chrome, in Firefox on a desk and in Safari from 26 on ([support](https://caniuse.com/webcodecs)) [R].

### Why not the smaller versions too

A phone's hardware could make them. The hub would have to know that they show the same video, or somebody could show the moderator a harmless large version and everybody on a phone another one. The hub would decode all four files and compare small pictures of each.

| For a minute of video | Energy |
|---|---|
| The hub makes the three versions: 120 to 151 CPU seconds here under load [M], 94 in 0008 | 0.13 Wh at 94 |
| The hub checks three versions from a device: 39 to 47 CPU seconds if it compares every picture, 29 to 34 for one a second [M] | 0.04 Wh |
| The device uploads 31 MB more | 1.5 Wh on a fixed line, 3.7 Wh on a phone's network |

- **The check is cheaper than making them: a third of the work.** But it saves 0.09 Wh, and the upload takes 17 to 40 times as much.
- Assumed: 5 watts for a busy core of a server [?]. For the network, [0.05 kWh a GB on fixed lines and 0.12 on mobile ones](https://traficom.fi/en/news/first-study-energy-consumption-communications-networks), measured in Finland for 2021 [R]. That is an average: a network that runs anyway takes less for one more GB. The result holds until the true figure is 17 times smaller.
- The check is also weaker. Comparing small pictures misses a line of text that was changed. And the hub, or its service, would still decode what a stranger made.
- A phone would spend battery and time while somebody waits for their post.

Rejected too: letting the viewers' devices pass pieces to each other. Each would show its address to strangers, and say what it watches.

## 4. When a version is made

| | Costs once | Costs each month | Saves for each minute watched |
|---|---|---|---|
| The three H.264 versions | 94 CPU seconds, 0.13 Wh | 34 MB, 0.2 cents | 55 MB, 2.8 to 6.6 Wh, for a viewer who gets 720p instead of the original |
| One AV1 version of 720 lines | about 125 CPU seconds, 0.17 Wh | 13.5 MB, 0.08 cents | 6 MB, 0.3 to 0.7 Wh |

**The three pay with the first viewer,** also if the network takes a twentieth of the average. So they are made right after the publication, as today. Waiting for a tenth view would save 0.13 Wh for a video nobody watches, and give the first ten viewers the slow start that 0008 exists to end. Rejected too: two versions instead of three, for the reason in 0008.

**AV1 pays in energy from the first views and in money late.** A TB of traffic costs 1 euro once the included 20 are used, so its storage is earned back with about 125 minutes watched a month for each minute of video. So the hub makes it once the count of views that it keeps for the author anyway reaches a hundred. That count is one number for a post and names nobody, so nothing new is stored.

### Bits where the picture needs them

Today every video gets the same average rate. x264 can hold a quality instead (`crf` 23, and 24 for 360 lines) under the same highest rate. On four clips at 720 lines:

| Clip | Today: Mbit/s, VMAF on a phone | With `crf`: Mbit/s, VMAF on a phone |
|---|---|---|
| A dinner, little movement | 2.9, 99 | **1.8**, 98 |
| People on a square | 2.3, 96 | 2.2, 96 |
| A close-up | 2.8, 93 | 2.9, 94 |
| A marathon | 2.6, 58 | **4.3, 73** |

All [M]. In all it takes 5 % more bytes, a calm video takes 39 % less, and the worst one looks much better. It costs no more computing. That is step 2.

## 5. What a person sees

| Choice | Videos | Photos |
|---|---|---|
| **Automatic**, the default | The best version the line carries and the picture on screen can show, at most 720 lines on a phone. 30 seconds ahead | The smallest version that fills the frame |
| **Save data** | The smallest version that still looks right: at least three quarters of the pixels on each side, at most 480 lines. 6 seconds ahead, one piece | Half the pixels on each side |
| **Best quality** | The original from the first piece on, also on a phone. A smaller one only if the line proves too slow | The original |

- **If the system is set to save data,** automatic becomes save data: `navigator.connection.saveData` in Chromium, Low Data Mode on an iPhone, Data Saver on Android. Safari and Firefox do not tell. A choice of the person's own wins.
- **480 lines and not 360.** At today's rates 480 lines scored 80 to 94 on the phone model of VMAF on three clips, and 360 lines 56 to 81. The marathon looks bad in both, with 38 and 22 [M]. A wide video in a narrow post still gets 360.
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
| 2 | `crf` under the same highest rate in `ws-transcode`, as a new recipe. First try it on twenty clips, also dark ones and recorded screens | Nothing | 100 |
| 3 | The browser turns a file that the hub refuses into 1080p H.264 with WebCodecs, as the phones do | A reader for HEVC in MP4, and a trial of each browser's encoder | 600 |
| 4 | The AV1 version: `ws-video` reads AV1 in MP4, the service gets SVT-AV1 and its decoder for the check, the hub asks for it at a hundred views, the players take it where it is `powerEfficient` | The lawyer. Real phones | 1,200 |
| 5 | 1440p originals, with a 1080p version beside them | The owner's word on the costs in section 2 | 500 |
| 6 | HDR | 4, 5 | 1,500 |

## 7. Questions for the owner

1. **Is 1080p enough as the best quality for now?** Recommendation: yes. 1440p costs 60 to 70 % more traffic and storage, for a difference that a large screen shows and a phone does not.
2. **Does the lawyer also look at AV1?** Recommendation: yes, in the same letter as H.264. Step 4 waits for it.

## Not checked

- No real phone was used: neither how VideoToolbox or MediaCodec encode, nor what decoding takes from a battery, nor whether Low Data Mode and Data Saver are reported as the systems document it.
- The energy of our own server. We computed it from CPU seconds and an assumed 5 watts.
- Clips longer than 5 seconds, dark ones, recorded screens and animation.

## Revisit when

- Nine of ten phones decode AV1 in hardware: then it can take the place of a version, and not only join them.
- The lawyer's answers arrive.
- A network study gives the energy of one more GB, and not the average.

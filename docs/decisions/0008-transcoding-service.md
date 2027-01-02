# 0008: The service that converts videos

Status: proposed, 2026-12-23. The decision document that step 19 of [0004](0004-video-and-audio.md) asks for. Applies to `crates/ws-video`, `crates/modules/media`, a new crate and a new program, `deploy/` and `infra/`. Steps 2 to 10 are built. [0018](0018-video-quality.md) decides on other formats, on what the device makes, and on the rate of each version.

Marks: **[M]** measured for this document, **[R]** read in the linked source on 2026-12-23, **[?]** not checked. Everything else is a decision or follows from the marked facts.

## Decision

We build the service for the first version, as the last part of video, and nothing waits for it. A video is published with the one rendition it has. Minutes later the hub adds three smaller ones, which a program with ffmpeg makes on a server of its own.

Each job is one connection. systemd starts a new, locked-in process for it, which ends with it. The process gets the original and returns pictures alone, one MP4 for each rendition. The hub checks each with `ws-video`, adds the sound of the original, cuts the segments, writes the playlists and signs. The service holds no key, no password and no list of jobs.

The poster stays with the device. The peaks of the sound are made on the hub, in Rust. Neither needs the service. The records stay as they are: a derivation already takes several renditions. Section 9.3 of the [storage protocol](../protocol/storage.md) gains their order, and that a viewer may play the others if one playlist is rejected.

## 1. Whether the first version needs it

### What a person sees without it

A viewer checks each segment against its content id before the player gets a byte of it (storage section 9.3), so the first picture waits for the whole first segment, 6 seconds of video. `ws-video` accepts up to 25 Mbit/s. Android's Media3 asks its encoder for 8.7 Mbit/s at 1080p and 30 pictures a second, and for twice that at 60 ([source](https://github.com/androidx/media/blob/release/libraries/transformer/src/main/java/androidx/media3/transformer/DefaultEncoderFactory.java), `getSuggestedBitrate`) [R]. Apple publishes no rate for its export preset. So 10 Mbit/s stands for a usual video here.

Seconds until the first picture, from the sizes alone, without the time to connect. Bold: the line is slower than the video, so it also stops again and again.

| Rendition, the smaller ones with 128 kbit/s of sound | First segment | 1 Mbit/s | 2 Mbit/s | 5 Mbit/s | 10 Mbit/s | 50 Mbit/s | A minute costs |
|---|---|---|---|---|---|---|---|
| Original at 25 Mbit/s | 18.8 MB | **150** | **75** | **30** | **15** | 3.0 | 188 MB |
| Original at 10 Mbit/s | 7.5 MB | **60** | **30** | **12** | 6.0 | 1.2 | 75 MB |
| 720p at 2.0 Mbit/s | 1.6 MB | **13** | **6.5** | 2.6 | 1.3 | 0.3 | 16 MB |
| 480p at 1.0 Mbit/s | 0.9 MB | **6.9** | 3.5 | 1.4 | 0.7 | 0.1 | 9 MB |
| 360p at 0.5 Mbit/s | 0.5 MB | 3.7 | 1.9 | 0.7 | 0.4 | 0.1 | 5 MB |

The smaller ones hold a quality, so these are averages over many videos ([0018](0018-video-quality.md#bits-where-the-picture-needs-them)). A calm video takes a fraction of them. A hard one takes up to the highest rate, and its first segment up to 3.8, 1.7 and 0.8 MB.

- **On a slow line** a video starts after half a minute and then stops every few seconds. In practice it does not play.
- **On an old phone** it may not play at all. Android promises 1080p only on a screen with that many lines, at 30 pictures a second and 20 Mbit/s. What every Android phone with H.264 must play is Main profile, level 3.1, up to 720p at 30 ([Android 16 compatibility definition](https://source.android.com/docs/compatibility/16/android-16-cdd), section 5.3.4) [R].
- **On a full-size desk** with a usual line nothing is missing. The service makes nothing larger than the original.
- **A small data plan** pays 75 MB for a minute that a phone could show for 9.

**What opens without it:** every video the hub accepts, on a line faster than the video and a device that plays 1080p. **What does not:** the bold cells, and 1080p on phones that promise 720p only. **What the service does not change:** a file the hub refuses, such as HEVC, HDR, 4K or WebM in the browser, stays refused, because the original the creator signs must pass the parser. Rejected: taking such files for the service to convert. Their original would keep what the parser removes, such as the place of a recording.

### Recommendation

Build it, after steps 5 to 18 of 0004 and before the first version is called complete. Video can open without it: if it is late, people on slow lines wait for it, not the release.

| Alternative | Why not |
|---|---|
| No service in the first version | The table: no video on a slow line. It stays the state of an operator who runs none |
| The device makes a small second version and uploads it | No server and no cost, and the creator signs it. But the two can show different things: a harmless large version for the moderator and another one for everybody on a phone. It also needs a new field in the post, costs battery, and does nothing for files a browser uploads as they are. The way out if the lawyer or the budget stops the service |
| Shorter segments, 2 seconds instead of 6 | Starts three times sooner and stops as often. Apple asks for 6 ([authoring specification](https://developer.apple.com/documentation/http-live-streaming/hls-authoring-specification-for-apple-devices), 7.5) [R] |
| ffmpeg in the hub, or beside it on its server | C code that reads strangers' files, next to the keys of the hub |
| A conversion service of another company | The hosting rule of the plan |

One thing helps every operator and costs nothing: step 5 of 0004 should ask the phone's encoder for 6 Mbit/s at 1080p, a rate in Apple's own table (same page) [R], instead of taking its default.

### What it costs

**The work.** One minute of 1080p at 30 pictures a second takes 94 CPU seconds for the three renditions with x264's preset `veryfast`, and 171 with `medium` [M]. At 60 pictures a second it takes 104, since we make 30 of them [M]. Measured with ffmpeg n9.1 on 15 seconds of three [test clips of moving people and trees](https://media.xiph.org/video/derf/) at 10.5 Mbit/s, on a busy Ryzen 5800X. A shared core of a rented server may do half of that [?], so we plan with 200 CPU seconds for each minute of video. A server with two cores then needs 1.7 times the length of a video, and converts about 430 minutes a day if it is busy half of the time.

**Prices**, per month without VAT, IPv4 and 20 TB of traffic included, read on 2026-12-23 at Hetzner: [shared AMD servers](https://www.hetzner.com/cloud/regular-performance), [volumes](https://www.hetzner.com/cloud/block-storage/). They rose in [April](https://www.hetzner.com/pressroom/statement-price-adjustment/) and [June](https://www.hetzner.com/pressroom/standardization-and-price-adjustment-of-our-server-products/) 2026, and fell by 15 percent in Helsinki on [10 November](https://www.hetzner.com/pressroom/price-reduction-cloud-servers-in-helsinki-now-15-percent-cheaper/).

| | Start: 50 minutes of video a day | Ten times: 500 a day |
|---|---|---|
| Server in Helsinki | 1 `cpx22` (2 cores, 4 GB): 16.99 euros, 6 percent busy | 1 `cpx32` (4 cores, 8 GB): 30.49 euros, 29 percent busy |
| The same in Nuremberg | 19.99 euros | 35.99 euros |
| Storage the renditions add in each month, at 0.0572 euros a GB | 44 GB: 2.50 euros | 442 GB: 25.30 euros |
| For comparison: what the videos add without the service | 225 GB: 12.90 euros | 2,250 GB: 128.70 euros |

- **The servers stay cheap, the storage does not.** Every month adds its line to the month before, as long as people keep their videos. The service adds 20 percent to what a video takes anyway. In return a viewer's minute falls from 75 MB to 5 to 16.
- A single `cpx22` reaches its limit at about nine times the start. Ten times that limit, 4,300 minutes a day, needs five `cpx32`: 152.45 euros.
- `cpx12` (1 core, 2 GB, 9.99 euros) would do for the start, but a video of ten minutes would hold up all others for more than half an hour. Hetzner's cheaper line (`cx33`, 4 cores, 8.99 euros) showed "not available" on that day, and its [page](https://www.hetzner.com/cloud/cost-optimized) says that it is limited.
- **The defaults of `infra/` need a look before any `apply`:** that day the price page listed `cpx22` and `cpx32` in Nuremberg and Helsinki, and not in Falkenstein (`fsn1`), where `infra/variables.tf` puts the hub and the database.

## 2. What it makes

| Rendition | Shorter side | Quality (`crf`), highest rate | Pictures a second | Codec |
|---|---|---|---|---|
| Original (the hub, as today) | as uploaded | as uploaded | as uploaded | as uploaded |
| Large | 720 | 24, 3.75 Mbit/s | at most 30 | H.264 Main, level 3.1 at most |
| Middle | 480 | 24, 1.65 Mbit/s | at most 30 | the same |
| Small | 360 | 26, 0.75 Mbit/s | at most 30 | the same |

- **The quality** is x264's `crf`, where a lower number looks better. It replaced one average rate for every video: 2.5, 1.1 and 0.5 Mbit/s. Why, and what other values gave: [0018](0018-video-quality.md#bits-where-the-picture-needs-them).
- **The highest rate** is x264's `maxrate`, with a buffer of two seconds of it. Where a video would need more, its quality gives way.
- **A rendition is made only if it helps:** its shorter side is below the original's, or equal to it at a highest rate below the original's average. A video that is small already gets fewer or none.
- **The original stays in the list**, so a good line gets what the creator uploaded, on a phone up to 720p, and one rendition is always free of anything the service did. Rejected: a new 1080p at 5 Mbit/s in its place. It saves storage, and gives that up.
- **H.264 Main.** Every phone must play it, see section 1, and `ws-video` reads it. Rejected: High, which Android does not promise; HEVC, which most browsers play only with a hardware decoder; AV1, which iPhones before the 15 Pro do not play (0004) and which would have to come in addition.
- **Preset `veryfast`.** `medium` takes 1.8 times the work and gains 2 points of 100 in VMAF at 720p (88.6 to 90.9) and 4 at 480p (75.2 to 78.7) [M]. Change it when the server has time to spare.
- **Three, not two.** Two (720p, and 360p at 0.6 Mbit/s) take 72 CPU seconds instead of 94 [M] and leave lines of 1.5 to 3 Mbit/s with the smallest picture.
- **The same cuts.** HLS wants the same target duration in all renditions and the same content at the same time ([RFC 8216](https://www.rfc-editor.org/rfc/rfc8216), section 6.2.4) [R]. The hub sends the times at which the original's segments start, counted from the first picture the file holds (`ws_video::cuts`), and ffmpeg puts a key picture there. It did so exactly in a trial from 60 to 30 pictures a second [M]. Our web player changes from the 360p rendition to an untouched 1080p original, or to the 720p rendition, at the start of a segment. In Chromium 159 it showed each of the 900 pictures of 30 seconds, and in Firefox 159 it did not stop there [M]. Safari, AVPlayer and ExoPlayer are not tried: step 1.
- **What a person trimmed away.** A trimmed recording keeps up to a second from before its new start, because the first pictures shown need the ones before them. These pictures are in the file and in its first segment today: players start after them, but whoever seeks back or downloads the video sees them. The renditions hold them too (ffmpeg reads with `-ignore_editlist 1` and `setpts=PTS-STARTPTS`), no more and no less visible. Rejected: renditions without them. A player that starts with one skips up to a second of the video, and jumps back when it changes to the original; and the original would still show them. Only a new encoding on the device takes them out of the file, and an app that trims should do that for the first second.
- **The sound comes from the original**, byte for byte, in every rendition. So nobody who takes over the service can put words into a person's mouth, no second encoder is involved, and a change of rendition cannot be heard. Rejected: sound at a lower rate, which saves about 60 kbit/s in the smallest one; a separate sound rendition, which Apple prefers (same page, 9.5) and which would change how every video is packed today. This settles decision 27 of `ws-video`.
- **Limits.** What the scan accepted: 10 minutes, 1080p, 25 Mbit/s, 1 GiB. With four renditions a video has at most about 830 objects, of the 2,048 a derivation may hold.

**The poster (step 20 of 0004) stays on the device, and the step goes.** The device's poster is there before the post is published, the creator chooses and signs it, and it needs no new role in the storage protocol. One from the service would come minutes late and could be forged. A video without a poster shows a plain box, as posts section 8.6 says.

**The peaks (step 21) are made on the hub**, right after the scan of a file of sound, with [`symphonia`](https://github.com/pdeljanov/Symphonia): safe Rust, reads AAC-LC, MPL-2.0, which `deny.toml` allows [R]. An operator without the service then has waveforms too. They are the hub's data in the answer of a post, like the display hints of an image: 200 values of one byte. An hour of sound takes about 7 seconds and 9 MB beside the blocks of the file on a busy machine [M]. The verdict stands and the slot of the scan is free before the decoder starts, so one that fails or takes more than a minute costs the peaks alone, and the player shows a plain bar. They go with the last live manifest of the sound. Rejected: making them inside the scan, where a decoder that fails takes the verdict with it; a waveform for videos, whose picture already shows what plays; ffmpeg for sound, a second decoder in C on strangers' bytes; peaks by the device, which would add a signed field that nobody can check.

## 3. The boundary

### One connection is one job

0004 sketched jobs with an id whose state the hub asks for, and an object fetched at a time. This document replaces both: the connection is the job, and the hub alone knows which jobs there are.

1. The hub opens a connection to a server's private address, port 8090, and sends `POST /jobs` over HTTP/1.1. The body is one line of JSON and then the original. The line names the original's size, the renditions (width, height, quality and highest rate) and the times of the cuts. It names no account, post or content id. The hub holds the original back until step 2.
2. systemd starts a process for this connection (`Accept=yes`). It answers `200` once it has read the line, before it reads the video, or `400` if something the hub decides is not what it was made for. What follows from the file, such as a size, never gives a `400`: that is no try, and the video would come back for ever.
3. The answer is a row of frames, each a kind and a length: `working`, sent every 10 seconds; `rendition` with its number and its MP4, in the order asked for; `failed` with one code of a closed set; `done`.
4. The connection ends, and with it the process and its files.

What happens when something goes wrong:

| Case | What the hub does | Counts as a try |
|---|---|---|
| No connection, or no `200` within 10 seconds: closed before it (systemd drops it when all places are taken), or another status, as from a service of another version | Tries the next server, then again after 30 seconds, and twice as long each further time, up to ten minutes | No |
| No byte for 30 seconds, a broken connection, a rendition larger than its highest rate allows, `failed`, or a file the checks refuse | Closes, and tries again after 1, then 10 minutes | Yes |
| Longer than 2 minutes and ten times the video's length | The same | Yes |
| Three tries | Stops for good and logs it. The original stays the only rendition | |
| The hub cannot read the original or write a rendition | Tries again after the same pauses | No |
| The hub restarts | The job is lost, and begins anew after a minute | Yes |

Rejected:

- **Jobs with ids, states and files that wait on the service.** It would then have a store, a clean-up and a process that lives on between jobs, for one gain: a conversion that survives a restart of the hub.
- **The service asks the hub for work.** The least trusted server would then send requests to the hub. As it is, it answers and never calls.
- **The service makes segments and playlists.** The hub would have to check four kinds of files, and a playlist can name other addresses. The hub has the code that writes them.
- **A token or TLS.** The process that reads hostile files would hold the secret. The firewall of the server takes port 8090 from the hub's private address alone. Traffic crosses the private network unencrypted, as the database's does; Hetzner calls it [isolated, not encrypted](https://docs.hetzner.com/cloud/networks/faq/) [R].

### How a job is confined

One process per connection, from `ws-transcode@.service`: a user made for the service (`DynamicUser`), a process namespace of its own (`PrivatePIDs`), no network (`PrivateNetwork`, `RestrictAddressFamilies=none`), its own empty `/var/tmp` that goes with it, nothing else it may write, no secret in reach, no capabilities, the system call filter of `ws@.service`, 1 GiB of memory, two hours at most, and a limit on each file. `MaxConnections` is the number of places: one for each core. ffmpeg took 260 MB [M].

A trial with systemd 259 showed that such a process talks over the connection it was given and can open no other, and that systemd drops one connection too many [M]. It also showed that systemd **goes on without `PrivateNetwork` where it may not set it up**, with a line in the journal alone. So the program checks at its start that both walls stand, no interface and no socket, and refuses to work if one is missing. The second alone is not enough: `io_uring` opens sockets past it, so the unit leaves those calls out.

**The wall between two jobs is the process namespace.** All instances of a template have one user, and a process may open the files of another process of its user through `/proc`, also files without a name: a review overwrote the rendition of a job beside it that way [M]. With `PrivatePIDs` a job sees no process but its own, and none of them outlives it. systemd has it from version 257 on, and Ubuntu 26.04, which `infra/` names, has 259 [M]. The program refuses to work unless it is process 1 of the namespace that `/proc` shows. Rejected: one job at a time for each server, which leaves the second core idle.

ffmpeg runs as a child of our program, reads a file and not an address, and knows only what it needs: the MP4 reader, the H.264 decoder, three filters and those that turn a picture, x264 and the MP4 writer. We build it so, from sources pinned by checksum. Rejected: Ubuntu's package. It holds hundreds of decoders, and its security updates come only with [Ubuntu Pro](https://ubuntu.com/security/CVE-2026-64835) (`+esm`) [R]. The price is that we have to follow [ffmpeg's list of security fixes](https://ffmpeg.org/security.html) ourselves: step 5.

**Better still: no C code reads the video at all.** Two decoders in Rust, [`rust_h264`](https://github.com/roticv/rust_h264) and [`rusty_h264`](https://github.com/remade-with-rust/rusty_h264), are under a year old; the second says that `unsafe` code stands only in its part for fast CPU instructions, which can be left out, and claims to match 130 of the 135 official test streams and to take 1.7 times as long as ffmpeg [R, not tried]. If one passes step 1, our program decodes with it, and ffmpeg gets plain pictures. Nothing else here changes. Rejected for now: `rusty_h264` as the encoder too, whose quality at these rates nobody has shown.

### What the hub checks before it signs

It writes each rendition to an unnamed file on its own disk, so what it checks is what it stores, and then asks `ws-video`:

1. It is a clean copy, as for an original: known boxes only, none of the encoder's notes, H.264 at 8 bits, no high dynamic range. Our program makes it with `clean_copy` in the same confinement.
2. It holds pictures and no sound, is as wide and high as asked, is Main at level 3.1 or below, and stays under the highest rate asked for: no segment has more than that rate gives in its time and two seconds more, the encoder's buffer.
3. It is as long as the original to one picture, with at most 30 pictures a second, has a key picture within one picture of each cut, and can start when the original does.

Then it adds the sound, cuts, stores each object it does not have yet with `store_derived`, writes a new multivariant playlist and signs a new derivation, which takes the place of the first (`attach_derivation` does that today). Before it stores, it asks again whether the post still exists and is not delisted.

Two renditions with the same samples in one segment, such as two highest rates that a still picture reaches neither of, give two segments with one content id, and storage section 9.2 refuses a derivation that names an id twice. So where `store` meets an id again, the hub leaves out the later of the two renditions and writes the rest anew. Rejected: a failed try, since each further try would give the same.

### What a taken-over service can do

| It can | It cannot |
|---|---|
| Return other pictures for the video of its job, and the hub signs them | Change the original, the sound, the poster or a text |
| Waste its server's time, and return nothing | Sign, read the database, or reach the hub or the internet from a job |
| After breaking out of the process as well: forge the pictures of all later videos, and see those not yet published | Reach a video of before: files go with each process |

The hub cannot see that pictures are false. What limits the damage: the original is always among the renditions; **a moderator is shown the original's rendition, never a smaller one**; and the hub can throw away all renditions of a recipe and sign the original alone again. Open: with a Rust decoder, the hub could compare a few small pictures of each rendition with the original.

### For the lawyer

1. **The patents on H.264, before any video opens, with or without the service.** Via LA's [price list](https://www.via-la.com/licensing-2/avc-h-264/) now names a yearly fee for streaming by "social media" with fewer than 500 million active users: 100,000 dollars [R]. It counts for [licences taken from 2026 on](https://www.streamingmedia.com/Articles/News/Online-Video-News/H.264-Streaming-Fees-What-Changed-Whos-Affected-and-What-It-Means-173935.aspx) [R]. Whether a free platform in Germany needs one, which patents still hold there, and what an operator of an own hub owes, is for the lawyer. It is far more than the servers cost.
2. **The encoder.** The same list charges nothing for the first 100,000 encoders a year [R]. Does a program that converts on a server count as one?
3. **The licences of ffmpeg and x264.** With x264, ffmpeg falls under the GPL ([ffmpeg](https://ffmpeg.org/legal.html), [x264](https://www.videolan.org/developers/x264.html)) [R]. It is a program of its own, and the release archive would hold it. We plan to put its source and build commands beside the archive. Is that enough?

## 4. How it runs

**Order and state.** One table of the media module, `media.renditions`, has a row for each original and recipe that a claim came to: working, done or stopped, the tries, and the objects made. A video without a post yet has one with no try. No row means that nothing was tried. So the queue is a question to the database: which original of a live manifest has a good scan and no finished row? Newest first, one at a time for each account, and accounts with fewer conversions in the last hour before others. Counted are the videos that are still there, for everybody who posted them, so whoever deletes each video after its conversion is not held back; the limit on posts bounds that. Rejected: counting turns apart from the videos, a record of what a person did with videos they deleted. The recipe is a name such as `h264 r2` and changes with the table of section 2. A finished video keeps what an older recipe made, and its row says which one.

- A video posted while the service is away, or before an operator had one, is converted later, with nothing to repair.
- Under too much load new videos come first, and old ones wait. Rejected: oldest first, where a story would be over before its turn.
- The job starts after the publication. Rejected: before it, which would convert what nobody publishes and make the post wait. A job that looks for known pictures, once there is one, may see a video before the publication, so that a match withholds the post from the first moment ([0010](0010-known-images.md#pictures-inside-videos)).
- A second post with the same original gets the finished renditions when it is registered.
- `ws-api` runs the jobs, as the scan. `ws-worker` has neither the media key nor hosted storage.
- The renditions count towards the storage of the account, as all derived objects. If it is full, the job stops and the original stays.
- The time of a job goes into the metering that exists for it (`transcode_milliseconds`), measured by the hub.

**While the service is away or behind,** nothing fails and nobody sees an error: videos play in the original. `watch.sh` tells the operator when a video was put off for an hour, and `check.sh` when the hub gave up a video and finished none for a day.

**An operator without it** leaves `WS_TRANSCODER_URLS` empty. The hub says so once at its start, as for the reviewer, and everything of section 1 "What opens without it" holds. Setting it later converts what is there, newest first.

**`infra/`:** a pool `transcoder`, `cpx22` in `hel1`, size 0 within 0 to 5, no volume and no public port. The private network spans all three locations. Rejected: the location of the hub, 15 percent dearer for a job in which a few milliseconds do not matter; and starting a server only when a video waits, which needs the token that can delete every server.

**`deploy/`:** `setup.sh transcoder` installs the program, its ffmpeg and the two units, opens port 8090 to the hub's private address, and refuses connections from this server to the rest of the private network. `keys.sh pack` writes it a folder with the site file and no secret. `release.sh` builds and packs ffmpeg. `watch.sh` and `check.sh` learn the socket and the two lines above. An update replaces the program while running jobs go on. A lost server is set up anew: it holds nothing.

## 5. Build steps

Each is one change of at most about 500 lines with its tests. The sizes are estimates.

| Step | What | Needs | Tested without the server by | Lines |
|---|---|---|---|---|
| 1 | **Two trials**, results in this document. AVPlayer, ExoPlayer and our web player in Safari change between an original and renditions made by hand. The two Rust decoders read the test set of 0004, in step with ffmpeg | The players of 0004, step 15; a phone of each kind | It is the test | 150 |
| 2 | **Done:** `repackage_with` and `cuts` in [`ws-video`](../../crates/ws-video/README.md). Pictures of one file with the sound of another, at given cuts and with the original's start; the checks of section 3; a multivariant playlist of several renditions | Nothing | Small files made with ffmpeg once, as the present ones | 500 |
| 3 | **Done:** [`crates/ws-transcode-http`](../../crates/ws-transcode-http/README.md). The line of the request, the frames, the hub's client with its time limits. In `HOSTILE_CRATES` | Nothing | A double on 127.0.0.1 that sends good, cut off, late and endless answers | 450 |
| 4 | **Done:** [`bins/ws-transcode`](../../bins/ws-transcode/README.md). One job from standard input to output, the check that there is no network, `clean_copy` of what ffmpeg wrote | 2, 3 | A script in the place of ffmpeg that copies a fixture, hangs, or writes too much | 450 |
| 5 | **Done:** [`deploy/ffmpeg.sh`](../../deploy/ffmpeg.sh). The build of ffmpeg and x264 from pinned sources, in CI and `release.sh`, one real conversion there that passes the checks of step 2, the source beside the archive, and a weekly CI job that fails when a fixed version is out | 4 | It is the test | 250 |
| 6 | **Done:** [`ws-media`](../../crates/modules/media/README.md), "Smaller versions of videos". The table, the question for the next video, the claim, the tries; deletion and export | Nothing | Postgres, as the scan's jobs | 450 |
| 7 | **Done:** [`ws-media`](../../crates/modules/media/README.md), "Smaller versions of videos", and `WS_TRANSCODER_URLS`. Run a job, check, store, sign for every live manifest and at a later registration; leave out a rendition that repeats a segment; the metering | 2, 3, 6 | The double of step 3, a real Postgres and storage: a viewer reads a derivation with four renditions; with the double away, the original plays | 500 |
| 8 | **Done:** [`packages/crypto`](../../packages/crypto/README.md), `readPlayback` and `attach`. The app's player starts with the smallest rendition and changes by itself; `readPlayback` gives a moderator's player the original's alone | 7; 0004, step 15 | The browser suite, with a derivation from fixtures | 300 |
| 9 | **Done:** [`infra/`](../../infra/README.md) and [`deploy/`](../deploy.md), "Smaller versions of videos", section 4. The hub's unit gets `TMPDIR=/var/tmp`: it holds up to half a gigabyte of returned files for each job, and `/tmp` can be memory | 4, 5, 7 | `tofu test`; the units in step 10 | 450 |
| 10 | **Done:** end to end in `deploy/prove/run.sh`: a fourth container. A video is posted and plays at once; it gets three more renditions; the service is stopped, a second video is posted and plays, and is converted after the start; the server opens no connection to the private network, and a job leaves no file. **Open:** Chromium plays the smallest; two jobs side by side do not see each other | 7, 8, 9 | It is the test | 350 |
| 11 | **Done.** The peaks on the hub, and the waveform in the player | 0004, step 14 | Recordings with known loud and quiet parts | 400 |

Step 1 waits for phones, and what is built does not rest on it: if AVPlayer or ExoPlayer cannot change between the renditions, the hub offers it one list with the original and one with the renditions, and the app chooses once at the start. That changes step 7 and those apps alone, since the web player stays with its first rendition by itself where it cannot change. The servers' real speed shows only after step 9, on a rented one.

## 6. Questions for the owner

1. **May videos open before the smaller versions exist?** Recommendation: yes. They play for everybody with a good connection, and the smaller versions follow for all videos already there.
2. **Do we rent the extra server, 16.99 euros a month without VAT, on the day videos open?** Recommendation: yes, in Helsinki. At ten times as many videos it costs 30.49 euros.
3. **Do we ask a lawyer about the patents on the video format before any video opens?** Their holders list 100,000 dollars a year for a platform like ours. We do not know whether we owe it. Recommendation: yes, now, and no video for the public before the answer.
4. **Do the smaller versions count towards the storage a person has?** Then 1 GB holds not quite six minutes of video instead of seven. Recommendation: yes. It is what they really take up, and the limit can be raised for everybody at any time.
5. **A video without a cover picture shows a plain box until somebody starts it. Is that enough?** Recommendation: yes. The app suggests a picture from the video, so this is rare.
6. **May an attacker's worst case be a false small version of a video?** Whoever breaks into this one server could change what people on slow lines see, though not the sound or the original. Recommendation: yes, with the protection of section 3. The only way to rule it out is to have no small versions.

## Revisit when

- Step 1 shows a Rust decoder that reads the whole test set, or a player that cannot change renditions.
- The lawyer's answers arrive.
- The server is busy for more than half of a day, or a new video waits longer than ten minutes for its turn.
- Storage costs more than people's support covers: then the first thing to drop is the second copy of the original that its segments are.

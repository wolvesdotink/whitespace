# 0015: Uploads in parts

Status: proposed, 28 December 2026. All three steps are built. Answers question 7 of [decision 0004](0004-video-and-audio.md) and adds section 5.8 to [the storage binding](../protocol/storage-http.md).

## Decision

**The provider keeps an upload whose connection broke for ten minutes, in memory, and takes the rest in further requests.** The app sends a video or sound in pieces of 4 MiB. A cut then costs seconds, and the app knows after each piece how far it is.

This is the much smaller step. A provider is one process, which claims its database and its files. A running upload is one value in it: the open file, or the parts in the bucket, and the hash so far. Today that value ends with its connection, and it only has to outlive it. Database, bucket and recovery stay as they are.

The price: a restart of the hub loses unfinished uploads, as today. Rejected for now: uploads that survive a restart. They need a migration, files and bucket uploads that open again, a second read of up to 1 GiB for the hash, and new rules for recovery.

## What goes over the wire

Every request goes to `/v1/uploads` with the grant, as today. New is one header, `Whitespace-Upload-Offset`.

| Step | Request | Answer |
|---|---|---|
| Begin, and each part | `POST` with the offset of its first byte, 0 to begin, and any length up to what is missing | 202 with the offset reached, or 204 once the whole object is stored |
| State after a cut | `HEAD` | 204 with the offset reached, 0 if there is nothing |
| Finish | none: the last byte finishes | 204, as today |
| Give up, once the person takes the video out of the draft | `DELETE` | 204, and the bytes go at once |

- **Bytes count, not parts.** What arrived of a cut part stays. A part at a wrong offset gets 409 `offset_mismatch` with the right one and changes nothing.
- **A new request with the same grant ends the one before it.** After a change from Wi-Fi to mobile data the old connection can look alive for a minute.
- **A lost last answer:** `HEAD` says 0, and the app asks for the object itself, as today. The last part sent again begins no new upload, since its grant is used up.
- **No new right.** The grant names account, provider, size and content id, as now, and each part must bring the same one, byte for byte. The hash runs along and is compared with the content id at the end. Nobody can read an unfinished upload.
- **One new nuisance.** Whoever steals a grant can block its upload today. Now they can also end it or add wrong bytes. The hash finds that, and the app begins again with a new grant.
- **The deadline stays:** at most 65 minutes after the grant, interruptions included.

## What an unfinished upload costs a provider

| Limit | Value |
|---|---|
| Counted against the account | the whole size, from the first part, as today |
| Uploads of one account at once | 8, as today, waiting ones included |
| Waiting without a connection | 10 minutes after the last byte, and never past the deadline; at most 2 for each account and 32 in all, and the longest waiting goes first. The first 15 seconds do not count: that is the gap between two parts |
| One request | at most the missing bytes, and no more than 60 seconds without a byte, as today |

One task owns each upload, writes its bytes and ends it in time, so there is no new sweep. When strangers fill the 32 places, others lose only the waiting. An upload that sends a byte a minute can hold a place for an hour already.

**Disk and bucket.** The hub keeps files on its disk, where a waiting upload holds an open file and the hash, and no bytes in memory. A `ws-node` with a bucket collects parts of 5 MiB, whatever the app sends. There a waiting upload keeps up to 5 MiB in memory and one of the 64 places, hence at most 32. The 320 MiB in its README include them.

**Two servers behind one address.** The files stand on one hub alone (`infra/README.md`, "Before the hub pool grows"), so every upload has to reach that one already.

## Old and new together

- **An older app** sends the whole object without the header. That stays valid.
- **An older hub:** a newer one says `parts: true` beside the grant. Without it the web app sends the whole object, and a phone says that it cannot send it.
- **Somebody's own computer:** the app sends a video to the hub's storage first, in parts as any other, and the hub sends it on. That second way stays one request between two servers. Photos go to the computer directly and stay one request too. An updated `ws-node` takes parts anyway, with the same code, and nobody asks it to.
- **Photos, attachments and backups** stay one request: a second try costs little.
- **Phones** read a part of 4 MiB into memory, so they need no file upload by the system. The screen of the composer stays on meanwhile. In the background the upload stops, and goes on if the person is back within ten minutes. Expo's `fetch` refuses a redirect on both systems, as its source says.

## What the person sees

- A bar and "38 MB of 128 MB uploaded". No time left, since that would be a guess.
- The bar stays while the connection is gone, with "The connection is gone. What is uploaded stays, and the upload can go on from there." and the time of the next try. If the provider has let go: "The upload had to start again." The app tries for about two minutes, as today, and counts anew after each part that arrived. After that "Try again" goes on from the same place.
- A screen reader can read the bar at any time. By itself it hears that the upload began, that half is there, that the connection went and that it goes on. Rejected: a word at each part, up to 256 times.
- "Stop" keeps what arrived for the ten minutes, because it is the way to correct a word and then post. Rejected: giving the upload up there, which would cost the person all of it for a typing mistake.

**After the app was closed: later.** The draft and the copy of the video go with the page. Keeping them means files on the device with an end and a way to delete them, and gives little while the provider waits ten minutes.

## Rejected

- **tus:** a finished standard, but it makes an address for each upload, a second right beside the grant.
- **The resumable uploads of the IETF:** nearest to this, but still a draft (version 16, 30 November 2026), and with such an address too. We look again once browsers do it by themselves.
- **`Content-Range` on one resource:** RFC 9110, section 14.5, calls support inconsistent and in need of an agreement. A server that ignores it takes a part for the whole, and nothing in it asks what arrived.
- **Numbered parts, stored one by one:** they need a list in the database, a sweep and a second read for the hash.
- **Only progress,** asked for beside the one request: nearly the same work at the provider, and a cut still costs everything.

## Steps

| Step | What it gives by itself | Lines, estimated |
|---|---|---|
| 1. The provider: header, `HEAD`, `DELETE`, the waiting, the text of the binding, a check in `ws-conformance` | Any client can go on after a cut; our app does not yet | 300, and 250 of tests |
| 2. The client: `parts` beside the grant, the loop in `publish.ts` | Videos and sound survive a bad connection | 150, and 150 of tests |
| 3. The app: bar, sentences and announcements in the composer and the story writer, and a browser test that cuts the line | The person sees how far it is | 120, and 100 of tests |

## For the owner

1. **May a restart of the hub send unfinished videos back to zero?** Recommendation: yes, as today. It happens with a release or a failure.
2. **Should slow lines get more time?** 1 GiB needs 2.2 Mbit/s for the whole 65 minutes; at 1 Mbit/s it takes 2.4 hours. A grant of three hours would do it. It changes a limit of the storage protocol, and unpublished bytes may lie there longer. Recommendation: not now; first hear from people whether "did not arrive in the time" meets them.
3. **Should videos open to people before step 3?** They are switched off today. Recommendation: no.

## Not checked

The line counts are estimates. A phone's radio and a real line were not tried, only the times below.

## What 256 requests cost

Chromium, a hub built for development and its storage in memory, all on one computer that was busy with other work. The page called the hub from another origin and sent the parts with a loop of its own, not with `publish.ts`. The second line is one run each.

| Line | One request | Parts of 4 MiB | 8 MiB | 16 MiB |
|---|---|---|---|---|
| 1 GiB, no delay, two runs each | 3.3 s, 2.7 s | 4.1 s, 3.6 s | | |
| 128 MiB, 100 Mbit/s and 40 ms there and back | 10.9 s | 12.2 s | 11.5 s | 11.2 s |

Each part costs one way there and back, and about 3 ms of work. By that, 1 GiB in 256 parts takes about 10 seconds longer at 40 ms, on a line that needs 86 seconds for it at 100 Mbit/s and 7 minutes at 20. So the parts stay at 4 MiB. Rejected: 16 MiB, which saves most of these seconds, but on a line of 2 Mbit/s the bar would move once a minute instead of every 17 seconds.

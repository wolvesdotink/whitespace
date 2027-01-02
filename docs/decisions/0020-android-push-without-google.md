# 0020: a push for Android without Google

Status: proposed, 2 January 2027. Built as described here and tried with a real distributor on two emulators, see "What we saw".

An Android phone is told of something through Google alone today ([plan](../PLAN.md), "Services of others"). Who has no Google services, or wants none, learns nothing while the app is closed, not even that somebody else signed in to their account. This page picks a second way.

**[R]** read in the linked source on 2 January 2027, **[C]** calculated here, **[?]** not found.

## Decision

1. **UnifiedPush**, the open protocol, by its [specification for Android 3.1.0](https://codeberg.org/UnifiedPush/specifications/src/branch/main/specifications/android.md) [R]. The person installs a distributor, an app that holds one connection for all apps, and picks it in ours.
2. **Google's way stays** for who picks it. Nothing registers at either before a press.
3. **Our own code in the module `push`**, without a library.
4. **The hub sends 103 bytes that nobody can open**, because there is nothing in them.
5. **The hub reaches a distributor's server as it reaches a stranger's**: through the guarded fetcher, in its process without the private network, in a queue of its own.

## What exists

The hub wakes browsers by Web Push (RFC 8030), signed by RFC 8292, in `crates/ws-web-push`. It takes four named services and sends **no body**. UnifiedPush uses the same two standards and also RFC 8291: a message "MUST be an encrypted content that follows RFC8291", of 1 to 4096 bytes [R]. So what the hub sends to browsers does not fit. An empty push to a server of ntfy even becomes [the text "triggered"](https://github.com/binwiederhier/ntfy/blob/a42440e/server/server.go) [R].

## The ways

| | UnifiedPush | The app keeps its own connection | The app asks now and then (WorkManager) |
| --- | --- | --- | --- |
| How soon | Seconds | Seconds | 15 minutes [at the earliest](https://developer.android.com/reference/androidx/work/PeriodicWorkRequest) [R]. In Doze only in the system's [windows](https://developer.android.com/training/monitoring-device-state/doze-standby), and for an app in the "restricted" bucket [once a day](https://developer.android.com/topic/performance/appstandby) [R] |
| Battery | None for us. The distributor's one connection serves all apps: [0 to 1 percent in 17 hours](https://docs.ntfy.sh/faq/) by its maker [R], far more [on one phone with a weak network](https://discuss.grapheneos.org/d/16042-ntfy-high-battery-usage-on-cellular-but-not-wifi-pixel-8) [R]. We found no independent measurement [?] | The same again, for our app alone, and the radio wakes for each sign of life | 96 wake-ups of the radio a day at most, nearly all for nothing |
| Bytes on the phone | About 0.3 KB for a push. About 0.4 MB a day for the connection that is there anyway: a sign of life each 45 seconds, about 200 bytes with its answer [C] | About 0.4 MB a day [C] | About 10 KB for each question with its post-quantum signature and handshake, so 1 MB a day [C] |
| What it costs the hub | One request of about 1 KB and a TLS handshake for a push | An open connection for each phone | 96 signed requests a day for each phone |
| Who learns what | The distributor's server: that this phone was woken and when, and by which hub. The hub: the address of that server | Nobody else | Nobody else. The hub: when the phone is on |
| Also | A second app to install | A notification that stays, which Android asks of such a service, and an exception from battery saving. [Google's store](https://support.google.com/googleplay/android-developer/answer/13392821) wants a reason for it | The keys would have to open while nobody is there |

UnifiedPush alone is quick, saves energy and keeps the keys shut. Rejected: our own connection, because each app with one costs again what the distributor costs once; and asking now and then, because a warning of a stranger's sign-in that comes the next day is none.

## Who learns what

- **The distributor and whoever runs its server:** that the phone got a push, when, from which hub, and the hub's contact. Not why and not whose account. The hub sends the same bytes of chance and the same headers whatever happened. Also how the phone is connected, which that server knows without us.
- **The hub:** the address the distributor gave out. At a large server it says little. The address of somebody's own server can name them. The app says so before the press. The hub shows it to nobody, leaves it out of the export and the log, and deletes it with the target.
- **Google:** nothing, unless the distributor itself works through Google, as [one of them](https://unifiedpush.org/users/distributors/fcm/) does [R]. The app says so.

A target says more than before about a person who runs a server of their own, and the hub needs it. Rejected: a relay of ours between the two, which would learn the same.

## The body

16 bytes of salt, the record size, the hub's public key and 17 bytes, as RFC 8291 lays them out. Salt and the last 17 bytes are random. The app does not look at the body: a message under its secret token means "something waits", and it shows its two sentences.

Rejected: a real encryption of nothing. The hub would keep two more keys for each phone, and the app would need code for P-256, HKDF and AES-GCM, or a library. What it would add: the distributor's server, or who steals the address, could not ring the phone by themselves. What they gain by that is a general sentence on the screen, and the app then shows that nothing happened. Who runs the server can also hold back every push, and no encryption helps against that. If a push ever carries something, it needs the real one.

## The library

The project's own [`connector`](https://codeberg.org/UnifiedPush/android-connector) 3.3.6 (Apache-2.0, which fits the AGPL-3.0) brings `com.google.crypto.tink:tink` [R], a cryptography library by Google, for the body that we do not read, and a database. Four broadcasts and a receiver are less than the code to call it.

At the press the app also opens the distributor's "link activity", which shows nothing and closes at once. The specification recommends it for choosing. We need it for something else: Android 12 and later let an app start its lasting connection only shortly after it was in front, and the registration reaches the distributor in the background.

What we leave out of the specification, each a SHOULD or a MAY: the system's own choice of a default distributor, since our screen lists them all; and moving to the distributor that another one names. The person picked one, so the app tells them instead.

## When it ends

| What happens | What follows |
| --- | --- |
| The server says 404 or 410 | The hub drops the target and tries no more |
| The distributor is gone, or ended the registration | The app drops the target at its next check |
| Either, and the person opens the app | The app says that the notifications ended and offers the ways again. It registers nowhere by itself |
| The distributor gives a new address | The app gives it to the hub at once if it runs, and else when it opens. Until then no push arrives, as in a browser |
| The distributor does not answer, because Android or the person stopped it | After 30 seconds the app says that notifications could not be turned on, and offers the ways again and "Not now". It notices by itself once the distributor answers |
| The hub stops sending through the picked way | The app says that the notifications ended and offers what is left, or that nothing is |
| The server does not answer, or is full | The schedule of every push: 30 tries in six days |

## Limits

- **Addresses:** `https`, a name and port 443, TLS 1.3, and only if every address of the name is public. So a server at home needs a name and port 443.
- **Time:** 10 seconds for a push, at most 32 at once and fewer than 16 to one host, in a task of their own. A slow server takes none of the time of browsers, iPhones and Google's phones, and leaves the other distributors half of the places. A place that it holds is free again after 10 seconds, and its next try waits a minute, then two.
- **Abuse:** somebody can register an address that is no push server. It gets one request with a signature that is good for that host alone, and no more often than that person's device may be woken. Rejected: [a question that the phone has to answer first](https://unifiedpush.org/developers/intro/), since our pushes start at most one request for each event, and it needs content in the push.
- **The same as for the others:** how often, which kinds and the daily hour. There are no quiet hours yet for any.

## What we saw

On 2 January 2027 we tried the release build on emulators with Android 8.0 and 17, with ntfy 1.26.0 from F-Droid, a test hub and the real `ws-worker`, which sent to `ntfy.sh`:

- A sign-in elsewhere showed our two sentences after a few seconds, also when no process of the app ran. A press on them opened the notifications.
- `ntfy.sh` takes the 103 bytes as they are. It answers 507 while no phone has listened at the address yet, and the hub's next try arrived.
- With ntfy just installed on Android 17 and its question about the battery left open, no push came until we opened ntfy again. Since the app opens the link activity, it comes without that.
- Uninstalling ntfy, or removing the app in it, led to the sentence that the notifications ended. Turning off ended the registration at ntfy and at the hub.
- A stand-in distributor gave the answers that ntfy does not: a failed registration, a server that is down, and another address.

## Not checked

- Other distributors and servers than ntfy's, real phones, and days of use. So the battery figures above are still those of others.
- Google's way beside a distributor: the build had no Firebase project.
- How many people will install a distributor. In a shop without Google, ntfy's is one of several.

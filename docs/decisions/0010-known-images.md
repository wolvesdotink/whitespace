# 0010: known images of child abuse are found before anybody sees them

Status: proposed, 23 December 2026. Built and switched off: the fingerprint, in `crates/ws-imaging`, the question to a list, in `crates/modules/media`, the client for Shield, in `crates/ws-shield`, the case about a post, a story or the picture of a page, in `crates/modules/moderation`, and what a moderator sees and decides of it, in `apps/admin`. No hub asks a list until its operator has an access and sets it ([how](../deploy.md#a-list-of-known-pictures-of-child-abuse)). The reading of the law is ours, no lawyer checked it.

The plan says that the hub scans media at publish time ("Illegal content") and that a hit of the scan is a case ("Cases"). Today the scan reads whether a file is safe to open, not what it shows. This page proposes what looks at the picture, and what the owner has to do for it.

## What it does

1. The hub decodes every picture already before it accepts it. From the decoded picture it computes a fingerprint, PDQ: 256 bits that stay nearly the same when a picture is resized or saved again. A photo inside plain edges, such as black bars, gets a second one without them: they change the first as much as another photo would. The method is open, and there is a Rust version.
2. It asks a list whether the fingerprint is close to one of a known picture. Only the fingerprint leaves the hub: no picture, no account, no address.
3. Without a match the hub notes for the picture's content id that it was checked and when, and nothing about who sent it.
4. With a match the post, the story or the picture of a page is stored and withheld from the first moment, by a case that says `scan` started it. The page itself stays. Nobody sees the content while the case is open, and nobody can be sent its media. That holds before the publication too, such as for a draft that somebody else reads, and for a video beside its poster, unless another live manifest lists the video without a known picture. Rejected: withholding it whoever else lists it. Then anybody could name somebody else's photo beside a known picture and take it from everybody.
5. A person decides, never the list. "It matches": the removal delists the picture everywhere, closes the account as grave, and the operator tells the police (article 18 of the Digital Services Act, [decision 0009](0009-orders-of-authorities.md)). "It does not": the post appears.

The interface is `ModerationScanner` in `ws-core`, which the plan names: fingerprints go in; for each, nothing or a match comes out, with the list, its category, and whether it is exact or near. A list of another provider, or one on our own server, is another implementation.

**What it does not find.** New pictures, since a list holds known ones. Known ones that are mirrored, turned, drawn over, or inside edges with a pattern, a blur or a text. One inside plain edges that was published before the hub looked inside them: the hub does not go back to it by itself. It asks again only about a picture of a page that is set once more, and about a photo from somebody's own computer that is published once more after the hub dropped its preview. Rejected: scanning every stored picture anew. Videos: the hub looks at the poster alone. How it would look inside is under [Pictures inside videos](#pictures-inside-videos). Messages: they are encrypted, and nothing here touches them. A picture that joins the list after we asked: the hub asks once, and asking again would mean to keep every fingerprint.

## Who sees what, and what is kept

- Moderators see the case with the list's category, the picture in grey and blurred until they ask for it, and the account, as in every case. The match also goes to the people on call, as an order does.
- The author reads that the post waits for a person's check. Proposal: not why, until the police had time to act. Whether we may keep that back, and how long, is a question for the lawyer.
- Kept with the case: the content id, the list, the category, the time. The picture stays with the storage provider, served to nobody, until the police have it or say that they do not need it. Then it is deleted.
- The yearly report counts matches and how many a person confirmed.

**Built so (23 December 2026), for the lawyer to confirm.** The post stays in the author's list of what waits until they may read the removal: from the word of an owner that the police agree, and at the latest 28 days after the decision. If the moderator closes the account, the author learns that at once, and not why.

One answer covers all known pictures of a case. If one match is right and another wrong, the moderator says that it matches, and the wrongly matched picture stays withheld with the rest.

## When the list does not answer

The hub waits ten seconds. Then it accepts the post and asks again every five minutes until it has an answer; a match then withholds the post at once. After an hour the operator is told, once.

Rejected: no post with a picture while the list is away. Someone else's outage would then stop everybody here, and no law asks for the check: article 8 of the Digital Services Act forbids a general duty to monitor, and article 7 lets us look of our own accord.

## Pictures inside videos

Status: the design stands, 28 December 2026. We build it once Shield has answered the questions about videos under "What only the owner can do", except step 1. How many questions the list takes decides steps 3, 4 and 6, and no hub can switch any of it on before the owner has the access. Rejected: building it now against our test list, 3,050 lines on a guess.

**[M]** measured for this page on a busy desktop with clips made from still photos, **[?]** not known.

The server that converts videos (the converter, [decision 0008](0008-transcoding-service.md)) also looks at every picture of a video and returns fingerprints. The hub asks the list about them. A match counts for the whole video, under its content id, and does all that a match does above.

### Which pictures

**All that the file holds, up to 60 a second.** One becomes a question if its fingerprint differs by more than 16 of the 256 bits from the last one that did.

- **A short scene between two samples:** there is no between, one picture is enough. Rejected: one picture a second, or those at cuts. An attacker can shape a video around either.
- **Why 16:** saving a video again at 400 kbit/s moved a fingerprint by 8 bits at most [M], and PDQ calls 31 a match. Rejected: 24, which leaves too little for that.
- **Bars:** a photo with black bars in a wide video differs from itself by 114 to 132 bits, as much as a stranger's [M]. So a picture with plain edges is asked about with and without them. Rejected: only one of the two.
- **Not found,** as with photos today: a known picture that is small in a scene, mirrored, turned or drawn over.

### Who computes, and what the hub believes

**The converter sends fingerprints alone,** made with our own code: the number of the picture and 32 bytes. The hub takes the time from the file's own table, and refuses more fingerprints than the file can give.

It believes no more than "ask the list about this". A converter that was taken over can stay silent, which leaves us where we are today, or hide a video with the fingerprint of a known picture until a person has seen the original. It decides nothing. New is that it sees videos before they are published.

Rejected: small pictures, from which the hub computes. The hub could not tell false ones either, and copies of what may be child abuse would travel.

### When

A job of its own starts once the scan accepted the upload, in a place of its own beside the conversions.

| Case | What happens |
|---|---|
| Usual | The registration waits for the look, **at most 30 seconds**. A match withholds the post from the first moment |
| It takes longer | The post goes out. After a match nobody gets the video any more, and the post is withheld within five minutes, as with a list that answers late |
| No converter answers | Nobody waits. Videos are looked at later, newest first. After an hour the operator is told |
| Three jobs fail on the file itself | The video stays, and the operator is told |

- Rejected: waiting as long as it takes. One server that is away would stop every video, which we refused for the list.
- Rejected: looking during the conversion. It saves decoding twice, but comes minutes later and leaves out drafts and small videos.
- **The weak point is the last row:** a file that plays in browsers and breaks our ffmpeg is not looked at. Rejected: withholding it, which accuses people for a defect of ours.

### Which videos

- **On somebody's own computer:** the hub's copy is looked at, normally seconds after the upload. If the six hours pass first, the version kept for moderators. Rejected: a longer copy, which breaks what the app promises. The hub cannot stop that computer from serving a match.
- **Drafts of a collaboration:** from the upload on, so the other side is not sent a match. Rejected: only what is published.
- **Stories:** the same. With 60 seconds at most they are usually done in time.
- **From before:** after all new ones. Rejected: leaving them, as we do with old photos. The queue finds them without more code.

### What a moderator sees

The case names the video with up to 20 moments: "Test list, near, at 1:23". The first press shows the moment in the player, paused, grey and blurred, the second shows it clearly. Only then does Play work. The picture comes from the original, or from the version the hub kept. The case opens after all questions, so a harmless match cannot hide a second one. Rejected: a still from the converter, one more copy of such a picture from the machine we trust least.

**Expect more false matches:** a video asks some hundred times what a photo asks once, and each match calls the people on call. Look at this again after the first ten.

### Cost

- **Converter:** a minute of 1080p at 30 pictures a second takes 22 CPU seconds [M]: 10 to decode, 4 to scale, 8 for the fingerprints. On a rented core we plan 45, beside 200 for the conversion. At 60 pictures it is about twice that. No new server at the start.
- **List:** 220 to 1,100 questions a minute, for photos under a slow to fast moving camera [M]. A camera that stands still should ask fewer [?]. Our client sends one a request, and Shield's form takes a list: with 100 at a time that is 3 to 11 requests. How many it allows is unknown [?]. It could then tell which fingerprints belong together.
- **If Shield allows less:** first the pictures right after a cut, then the others evenly. Rejected as the first choice, since a slow fade gets past it.

### Off until an operator has a list

Without a list the hub sends no such job, writes no row and waits for nothing. With a list and no converter it looks at posters alone, as today, and says so at its start. An old converter refuses the new job, so it is updated first.

### Steps

| Step | What | Lines |
|---|---|---|
| 1 | **Done:** `ws-imaging`: the fingerprint with and without plain edges, for every picture the hub asks about today. Open: taking the plain pictures of step 3 | 200 |
| 2 | `ws-transcode-http`: the job, the answer, its limits. `ws-video`: when each picture shows | 400 |
| 3 | `ws-transcode`, `deploy/ffmpeg.sh`: plain pictures from ffmpeg, and what differs | 400 |
| 4 | `ws-core`, `ws-shield`: many fingerprints in one question, and which one matched | 250 |
| 5 | `ws-media`, `ws-api`: the queue, its tries, old videos last | 450 |
| 6 | `ws-media`: the questions, the match with its moments, the 30 seconds | 400 |
| 7 | `ws-media`: the late look at a video on somebody's own computer | 200 |
| 8 | `ws-moderation`, protocol, API: the moments | 250 |
| 9 | `apps/admin`: the player at the moment, in two presses | 350 |
| 10 | `deploy/`: a third place on the server, `watch.sh`, the proof, the guides | 350 |

Step 6 withholds videos, so an operator with a list gets 6, 8 and 9 in one release.

**The owner agreed on 28 December 2026:** a video post waits up to 30 seconds more, and videos already published are looked at too. What remains is Shield's answer.

## The lists

Read on 23 December 2026. "Not confirmed" means that we found no page of its owner that says it.

| List | What it holds | What it asks of us |
|---|---|---|
| Shield by Project Arachnid (Canadian Centre for Child Protection) | Child abuse, and pictures that harm a child without being illegal everywhere | No cost for providers, one sign-up. Takes PDQ fingerprints, as its own programming kits show, also one in Rust. What it stores of a request: not confirmed |
| Internet Watch Foundation, United Kingdom | 3.2 million fingerprints, each checked by people | Membership, 5,000 to 100,000 pounds a year and more. PhotoDNA, MD5 and SHA, no PDQ. A small platform was kept out for want of its own security staff |
| PhotoDNA Cloud Service, Microsoft | Lists of several hotlines | Free, but Microsoft chooses whom it admits and can end it at any time. The method is closed |
| NCMEC, United States | Fingerprints that hotlines and companies share | Access by agreement. Whether a small European company gets it: not confirmed |
| GIFCT | Terrorist content, about 123,500 fingerprints | Membership with yearly dues, a public transparency report, a published commitment to human rights |
| Bundeskriminalamt | Its own and Europol's fingerprints | No access for platforms. The interior ministers asked for one in December 2025 |

What a small network can expect: a pilot for eight servers of the open social web checked 1.86 million files and reported 80, about four in 100,000. It found the lists of the hotlines far better than those on sale, which gave most of its few false matches.

The European rules on scanning messages, which ended in April 2026 and came back in the summer until April 2028, concern messengers and not a service that publishes posts.

## Recommendation

**Shield, with fingerprints only, for every picture that is published: posts, stories, profile pictures, posters of videos.** It costs nothing, sends no picture away, comes from a hotline, and leaves us free to change, since PDQ is open. A match hides the post until a person decided. GIFCT later, once two yearly reports are published and there is money for dues.

Rejected: sending the pictures themselves, which finds a little more and hands every picture of everybody to a third party; PhotoDNA, for its closed method and a contract that Microsoft can end; a model that guesses what a picture shows, which accuses people of the worst crime on a guess.

**What a yes starts.** Four branches, in this order: the fingerprint, checked against the published examples of the method; the client for Shield behind the interface; the hold and the later check; the case in the admin app. The first two can be used without the others for a trial on pictures of our own.

**What only the owner can do**

1. Sign up at Shield as the operator, and ask in writing: whether fingerprints alone are welcome, what they keep of a request, and under which contract data goes to Canada. And for the program: whether a fingerprint without a match gets `null` or `no-known-match`, how many requests a minute they take, and which quality a fingerprint needs: the hub sends those of 50 and more, as PDQ advises. And for mirrored pictures, which the hub does not find: whether the list holds them, or else whether we may ask with both sides, which doubles the questions. And for videos: how many fingerprints they take in one request and in a minute, whether the answer says which of them matched, and whether they want near matches of pictures from videos at all.
2. Ask the lawyer: whether a moderator may open such a picture as part of their work (section 184b, paragraph 5, of the German Criminal Code excepts professional duties); the two questions about the notice below; whether a data protection impact assessment is due, which we expect.
3. Say yes or no to three points: a match hides the post before a person looked; a post appears when the list does not answer within ten seconds; no list for terrorist content at the start.

**The lawyer's questions about the notice**

1. May we keep the statement of reasons from the author until the police agree, at most 28 days? Article 17 of the Digital Services Act asks for it at the latest when the restriction begins, so the wait needs a reason in other law. Recommendation: wait, with that end, since a person who is told at once can destroy evidence. If the answer is no, `NOTICE_WAITS_SECS` becomes 0 and the statement goes out within the hour.
2. If the moderator closes the account, may the author learn at once that it is closed, and not why? Every request of the account is refused from then on, so the closing cannot stay hidden. Recommendation: yes, the notification goes out at once, and the reason follows with the statement.

## Sources

[Shield](https://projectarachnid.com/en/), [its kits](https://github.com/CdnCentreForChildProtection), [PDQ](https://github.com/facebook/ThreatExchange/tree/main/pdq), [fees](https://www.iwf.org.uk/membership/fees/) and [list](https://www.iwf.org.uk/our-technology/our-services/image-hash-list/) of the Internet Watch Foundation, [its pilot for small platforms](https://www.scotlandis.com/blog/cyacomb-internet-watch-foundation-iwf-and-blipfoto-have-gone-live-with-a-pilot-demonstrating-new-technology-that-allows-small-platforms-to-block-known-child-sexual-abuse-material/), [PhotoDNA](https://www.microsoft.com/en-us/photodna/termsofuse), [NCMEC](https://hashsharing.ncmec.org/npo), [GIFCT](https://gifct.org/membership/), [the ministers' request](https://www.landtag.ltsh.de/infothek/wahl20/unterrichtungen/00300/unterrichtung-20-00308.pdf), [the pilot of eight servers](https://about.iftas.org/2025/03/27/content-classification-system-post-mortem/), [the rules on messages](https://www.nicfab.eu/en/posts/eprivacy-derogation-online-child-sexual-abuse-2026/), [section 184b](https://www.gesetze-im-internet.de/stgb/__184b.html). The pages of PhotoDNA, of the ministers and of the pilot for small platforms we know from search results alone.

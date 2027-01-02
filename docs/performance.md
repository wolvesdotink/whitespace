# Performance

What people wait for and what it costs in bytes, computing and battery, as of January 2027: what we measured, what we changed for it, and what is left, the largest gain first. Principle 10 of [the plan](PLAN.md) asks for it. [Load tests](load-tests.md) says how many people a server carries.

All numbers are counts or bytes, which a busy machine does not change, unless a line says time. 1 KB is 1000 bytes.

## What changed

| What | Before | After | |
| --- | ---: | ---: | ---: |
| Scripts and fonts of a first visit to the web app, as Chrome gets them | 2010 KB | 1373 KB | -32% |
| The same with one language in place of two, in English | 1381 KB | 1290 KB | -7% |
| The same in German | 1381 KB | 1302 KB | -6% |
| The same with the client core as a file, in English | 1291 KB | 1259 KB | -2% |
| From the address to the welcome screen on a slow line, time | 10.9 s | 9.6 s | -12% |
| The same in German, time | 10.8 s | 9.8 s | -10% |
| From the address to the welcome screen with the client core as a file, on another slow line, time | 8.6 s | 8.2 s | -4% |
| The messenger, with the first look at messages on the web | 1649 KB | 827 KB | -50% |
| The same as a file | 827 KB | 774 KB | -6% |
| Scripts and client core of a visit to the admin app, with the core as a file | 939 KB | 906 KB | -4% |
| From the address to the first step of the admin app, the same change on the same line, time | 7.2 s | 6.6 s | -9% |
| A page of Explore, 20 posts of 20 authors | 527 KB | 384 KB | -27% |
| A page of 20 comments | 472 KB | 391 KB | -17% |
| 20 posts of one person | 289 KB | 211 KB | -27% |
| A page of the feed for somebody who follows 50, pages of 8 KiB that the database reads | 1327 | 777 | -41% |
| The same for somebody who follows 5000, its largest query alone | 120600 | 15000 | -88% |
| That query for somebody who follows 50 people and 20 organisations and projects each | 2199 | 311 | -86% |
| The names of 20 authors of a page or writers of comments, requests | 20 | 1 | -95% |
| The same, rounds of requests one after the other | 5 | 1 | -80% |
| The same, statements | 80 | 4 | -95% |
| The root keys of 20 authors whom the device has not met, requests | 20 | 1 | -95% |
| The same, rounds of requests one after the other | 7 | 1 | -86% |
| The same, statements | 180 | 9 | -95% |
| The same where the hub has to sign the answers first, statements | 400 | 20 | -95% |
| The check of a signature, statements | 11 | 2 | -82% |
| `GET /social/me`, statements | 17 | 8 | -53% |
| A look for messages, statements | 20 | 11 | -45% |
| A like, statements | 32 | 23 | -28% |
| The start of a transaction, messages to the database | 2 | 1 | -50% |

- **The hub's answers arrive packed.** Caddy sent them as they are. They are mostly keys and signatures, which do not pack, in base64, which adds a third. gzip takes that third away. Its level decides, because Go's gzip and zstd give up on text without repeats: level 6 takes 27 percent off a page of Explore, level 5 takes 9, level 1 takes 6 and zstd as Caddy sets it 15. Level 6 costs about 6 ms of processor time for a page of 527 KB. Rejected: zstd at its level `better`, which saves as much at the same cost and which Android's client does not take; packing in the hub, which adds a dependency for what the proxy does.
- **A release packs the web apps once.** `deploy/compress.mjs` writes each script, page, font and WebAssembly module a second time with Brotli at its highest level. Caddy packed them anew for each visitor, less tightly. Fonts and pictures of a bundle now stay in the browser for a year as the scripts do, since their names carry their hash, which saves each later visit two questions.
- **The WebAssembly modules are files of their own.** They stood in their scripts, as base64 at first and then as hex: 555 and 431 KB for the client core, against 393 KB as a file. A browser compiles a file while it arrives, where it had to parse a script of 3.4 MB, decode it and compile the result. The web app, the admin app and the encoder of photos load their modules by the same few lines. A start sends one request more. To keep that from costing a round, the first script asks for the core's module beside its script, and the admin app asks for it before the rest of its scripts runs (`src/ahead.ts` of each). Without that the admin app's slow line lay idle for 0.7 s while its scripts ran, and its start gained 0.15 s in place of 0.4 to 0.6. [How a module arrives](../packages/crypto/README.md#how-a-module-arrives) says where a module may come from and who could swap it. Rejected: a `preload` of the module in the admin app's page, which would save one more round. The browser gives a preloaded file only to a request of the same kind, and ours for the module is of the kind that refuses every origin but our own, which a `preload` cannot ask for.
- **The web app loads one language.** German and English stood in the first script, and each visitor got both. Now each is a script of its own, 102 and 89 KB, and the app asks for the one that the browser prefers as soon as its first script runs. The launch screen stays until the words are here, so nobody sees another language or the id of a message. A first visit sends one request more. When somebody changes the language of the browser, the page keeps its words until the others arrive, and asks again once the connection is back. If the first words do not arrive, the app says so in the person's language: six sentences are in the first script in both (`packages/i18n/messages/start`). The phone apps hold both languages as before. Rejected: the other language after the first screen, in case somebody changes it, which brings back the bytes. The admin app keeps both: a moderator answers an authority in German and in English on one page, and its few users would save 37 or 43 KB once for each release.
- **The client core is asked for before the app draws.** The app asked for it once the words were there and the session started. Now the first script asks for it before anything else runs (`apps/mobile/src/ahead.ts`), and the session joins that load, so it arrives once. Rejected: a `preload` in the page, which we built and measured. It asks for the core beside the first script, and both share the line. The welcome screen needs both and came as soon as it does now, 10.7 to 11.2 s against 10.5 to 10.7 on the same busy machine. The public pages, such as the costs, the legal texts and the page that stops a theft, do not wait for the core, and the one we measured came 2 to 2.5 s later: after 10.4 to 10.6 s in place of 8.0 to 8.4. `fetchpriority="low"` changed nothing. It would also need a step after each export, since the name of the script carries its hash.
- **A feed reads numbers first and posts last.** It took one batch of every followed account, fetched all those posts, and kept one batch. Now it reads their sequence numbers from an index that holds all it needs, and fetches the posts of one batch. The order, and who reads what, stay as they were. A profile costs 13 pages more than before, of 200. A page of the table counts for this only once a vacuum has seen it, so `posts.posts` asks for one after every hundredth new row. Without it a feed reads as much as before, and not more.
- **So it reads organisations and projects.** Their indexes now hold the two columns that a feed checks, whether a post is deleted or withheld. That takes about 29 bytes for each post in each of the two. Without `deleted` it would be 8 less, since no deleted post stands there, but then only a constraint of the table would keep one out of a feed. In time it shows only for somebody who follows thousands: 33 ms in place of 49 for 2000 people and 1500 of each kind, with everything in memory. Rejected: indexes without the withheld posts, as the one of the timelines; they would be smaller, but whoever deletes an organisation or a project, or leaves a project, finds the posts through them, the withheld ones too.
- **The names of a page come in one request.** The app asked for the profile of each author, four at a time, and showed the page when it had all. `GET /profiles/by-account` takes up to 32 accounts and answers for each what the single route does, by the same code. So a page of Explore, of the feed or of comments waits for one round in place of five, and so does each list that shows people, such as notices and stories. 20 profiles weigh 3.1 KB as before, and 0.7 KB packed in place of 3.0. The hub learns nothing new: it served the page a moment before. Rejected: the profiles in each page itself, since the app has most of them already. A page whose authors the app knows still asks for none.
- **The root keys of a page's unknown authors come in one request.** This is what somebody new waited for most: the app asked for each key, three at a time. `GET /directory/root-keys` takes up to 32 accounts and answers for each what the single route does, by the same code. The app checks each key as before, and one that fails fails alone. The bytes stay, since keys and signatures do not pack: 160 KB, and 120 KB packed. It costs something. An HTTP cache keeps an answer for up to 12 hours, and finds a list only for exactly the same accounts. The app asks in sorted order, so that the same accounts have the same address, and a single unknown author still goes by its own route. After a start of the app, some keys travel again. We accept that for one round in place of seven. Rejected: a request for each key, whose answer the cache has for every page; and root keys of other people kept over a start, which would say whose posts somebody saw, against principle 3.
- **A signed request takes two statements before its route begins.** One finds the key, without which the signature cannot be checked. Then one call of a function in the database does what took ten: it locks the key, moves and reads the hub clock, checks that the key still acts, deletes its expired nonces, records the new one, and reads whether the account is suspended. The steps, their order and their locks are the same, and each step sees what committed before it. Only while another request or a revocation holds the same key does it take six: the call finds the key locked, and a transaction waits for it and calls again. In the database the check took 0.8 to 0.9 ms in place of 1.6 to 2.2 (`pgbench` on one machine, busy), and every statement saved also saves a way to the database's server and back. Both statements use one connection, which saves two more: the pool asks a connection whether it still works when it hands it out and when it gets it back. Rejected: one statement that joins these steps, because all of it would read as of its start and could miss a revocation that commits just before it gets the lock; a memory of keys in the hub, which a second hub would not hear a revocation of; no nonce for a read, because the protocol lets a server act on no copy of a request.
- **A transaction starts with one message.** Nearly every request sent `BEGIN` and then its isolation level, which is a way to the database's server and back for each. `BEGIN ISOLATION LEVEL ...` is one. So a request takes one statement less for each of its transactions: `GET /social/me` and a look for messages one less than the table says, and a page of posts, which has several, more. Each transaction names its level as before, whatever the server's default is, and most modules begin theirs with the functions of `crates/ws-core/src/transaction.rs`, in place of a copy of their own. Rejected: the level as the default of the connection or of the database, which a setting could change unseen.

## What was fine

- **The hub asks nothing once for each item.** A page of the feed takes 39 statements and one of Explore 26, since each takes the ids of the whole page. No request reads a whole table of posts, follows, likes, comments or notices.
- **Nothing runs while nobody looks.** Only an open page of messages asks again and again: every 5 seconds until two minutes after the last message, then every 30, and not in the background or in a hidden tab. An own comment that waits for its review asks five times within four minutes, in front only. The look for new notices comes with a change of the tab and with the return to the app. We read this in the sources of `apps/mobile/src`, for each `setInterval`, `setTimeout` and `AppState`.
- **Scrolling draws no post again.** A row of `Timeline` is a `memo` whose item stays the same object until its post changes, and each post asks by itself whether it is near the screen. We read this in the sources and did not time it.

## What is left

The gain of each is computed from the counts above, unless it says measured.

1. **Keys that the app has already.** 286 of the 527 KB of a page of Explore are what the directory says about the keys of its authors, sent anew with each page. To leave them out, the app has to tell the hub whose keys it knows, which is whose posts it has read. That is a question for the owner, since principle 3 stands against it.

## Measure again

**The hub.** Fill one and count as [Load tests](load-tests.md) says; the numbers above are the second `look` at 8000 accounts with real signatures (80,000 posts, 396,000 follows). The line of 5000 follows is `EXPLAIN (ANALYZE, BUFFERS)` of `PAGE_SQL` over 5000 accounts with 100 short posts each, after a vacuum. The line of 50 people and 40 pages is the same over 60,000 posts of 2000 accounts, each post in an organisation and a project. Of the times, trust the proportion: other work ran on the machine.

**The signature.** The statements that Postgres logs with `log_min_duration_statement = 0` while `ws-load look` runs against a hub of 2000 accounts, `BEGIN`, `SET` and `COMMIT` included. `bins/ws-api/tests/authors.rs` holds the two.

**The names and the root keys.** For the names, `curl` for 20 accounts of a filled hub of 300, one by one and as a list, with `pg_stat_statements` reset before each. For the root keys, the same for 20 accounts of a hub of 40, with the statements that the hub logs. `gzip -6` for the packed bytes. `bins/ws-api/tests/authors.rs` counts the statements for one account and for five, and two tests of 20 authors in `session-posts.test.ts` count the requests.

**The answers.** A fill copies twelve posts, whose signatures repeat and so pack too well. For the table above each got random bytes in place of its signature, and Caddy 2 with `deploy/files/Caddyfile` sent the answers.

**The web app.** Export it, pack it and add up what the page loads at the start, the two `index-*.js`, `ws_ffi.*.wasm`, the script of one language and the fonts:

```sh
cd apps/mobile
EXPO_PUBLIC_HUB_URL=/ EXPO_PUBLIC_HUB_ROOT_KEY=... EXPO_PUBLIC_WEB_APP_URL=http://localhost \
  npx expo export --platform web --output-dir /tmp/app
node ../../deploy/compress.mjs /tmp/app
find /tmp/app -name '*.br' -size +20k -exec ls -l {} +
```

For the times, Caddy 2 with `deploy/files/Caddyfile` served the exports of before and after, and Chrome opened each five times with an empty cache, in turns, since the machine was busy: 1.44 Mbit/s, 562 ms for each request and a processor four times slower, as "Slow 4G" in its developer tools. The time is the median until the launch screen and the cover are gone. On 10 Mbit/s with 40 ms and the full processor it was 1.8 s before and 1.5 after. The page of costs took 7.0 s on the slow line before and after.

For the client core as a file, the line was made in the network of Caddy's container, so that requests share it as they do outside: `tc qdisc add dev eth0 root netem delay 150ms rate 1600kbit`, and a processor four times slower. Seven visits of each, in turns, with an empty cache. Without a hub the welcome screen says that it has a problem, so the time is the one until its heading shows and the launch screen and the cover are gone. On 50 Mbit/s with 20 ms and the full processor the web app took 0.65 s before and 0.64 after, and the admin app 0.80 and 0.71. A visit that finds everything in the browser's cache took 0.99 s before and 0.90 after, with the slower processor. The page of costs took 6.6 and 6.4 s, which is within what its runs differ by.

`expo export --source-maps` shows what is in a script. Of the 3.1 MB of the first one `expo-router` takes 0.5 MB, `react-native-web` 0.3, `react-dom` 0.2 and our own code most of the rest.

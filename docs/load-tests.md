# Load tests

What one hub carries, and what gives way first. `ws-load` (`bins/ws-load`) fills a new hub with people, counts what each of their requests asks of the database, and plays them against it.

**Our own program**, because a request of an app is signed with ML-DSA over its method, path and body, and what a person reads next depends on the answer before. A load generator such as k6 would need our signing core as an extension, and would still not fill the database.

## Which hub it can reach

Only one on the same machine: `ws-load` refuses an address that is not a loopback one, and looks up no names. It also plays only accounts whose keys `fill` wrote into the hub's database, so whoever runs it can sign in to the server and write to its database. A hub elsewhere is reached through an SSH tunnel, which again needs that sign-in. Rejected: a list of allowed addresses in a file on the tested server, which the tool would have to fetch from the server it is about to load.

`WS_LOAD_HUB` names the hub, such as `127.0.0.1:8080`, and `DATABASE_URL` its database. Neither has a default. `fill` stops at a database that holds an account, and before it publishes anything it asks the hub for an account id and looks for it in that database. So it cannot mix its people into a hub that somebody uses, also when one of the two names the wrong one. No release contains `ws-load`: `deploy/release.sh` names the programs it packs.

## The rate limits

They stay on, as in production. `ws-load` talks to `ws-api` in the place of the proxy, and names the address of each person in `X-Forwarded-For` as the proxy does; `WS_API_TRUSTED_PROXY_HOPS=1` is the setting of every real server. Each person has an address of their own from 198.18.0.0/15, the range kept for measurements, and acts far below an account's budgets. A 429 counts as an error. Rejected: a setting that turns the limits off, which could stay behind on a server.

What this leaves out: the proxy's own work for TLS.

## Fill a hub

**Never let people into a filled hub.** The keys of all its accounts come from one number in its database (`ws_load.world`), so whoever reads the database or a backup of it can sign as every account. Use servers and a backup folder made for the measurement. Afterwards delete the database, the files and the backups. On servers set up by `deploy/setup.sh`:

```sh
# On the hub's server
systemctl disable --now ws@api ws@worker whitespace-files-backup.timer
rm -r /srv/whitespace/files
# On the database's server
systemctl disable --now whitespace-database-backup.timer
pg_dropcluster --stop 19 main
```

Then delete the folder that `BACKUP_PATH` names, and the snapshots that hold it, in the console of the storage box.

Start a hub on an empty database with hosted storage, `WS_API_SIGN_UP=everybody`, `WS_API_LEGAL_TEXTS_DIR=none` and `WS_API_TRUSTED_PROXY_HOPS=1`, and Postgres with `shared_preload_libraries=pg_stat_statements`. Leave `ws-worker` off while you fill and look. Then:

```sh
cargo build --release -p ws-load
export WS_LOAD_HUB=127.0.0.1:8080 DATABASE_URL=...  # the hub's own
target/release/ws-load fill 50000
```

A template account signs up and publishes three texts, eight photos, a video, a comment and a story through the hub. `fill.sql` multiplies these rows, so each column has the form that the hub wrote. For each account there are 10 posts, spread over 100 days, 50 follows, 50 likes and 5 comments: 50,000 accounts have 500,000 posts and 5 million follows and likes. The first hundredth of the accounts gets a tenth of the follows and writes a tenth of the posts, and newer posts get more likes and comments. Each account has real keys and a real certificate, because the hub checks them when it serves a page. The lists of files, blocks and signed answers about keys are as long as they would be; messages stay empty.

- `fill 50000 thin` puts zeros in place of the signatures of posts, comments and stories. It takes about 4 GB instead of about 14, and has the same plans. Do not measure times on it.
- `fill 50000 VIDEO.mp4` takes your recording in place of a clip of a few kilobytes, so that the pieces weigh what real ones do.
- If `fill` stops after the sign-up, start again with a new database: it takes none with an account.
- Look and play on the same day: a story lives 24 hours, and Explore draws from the posts of the last day.

Rejected: sending every post through the hub, which signs and checks each one and would take days.

## Look at the queries

```sh
target/release/ws-load look
```

Three people do each thing once, one request after the other. For each kind of request `look` prints the statements and the pages of 8 KiB it read, then each plan that reads a whole table of more than a thousand rows, and the ten statements that read the most. These counts do not depend on how busy the machine is.

`look` counts with `pg_stat_statements`, forgets what that counted for this database before, and leaves the extension there. Only a superuser may allow both. On a server set up by `deploy/setup.sh` the hub's role is none, so once:

```sh
echo "shared_preload_libraries = 'pg_stat_statements'" >/etc/postgresql/19/main/conf.d/load.conf
systemctl restart postgresql@19-main
runuser -u postgres -- psql whitespace -c 'CREATE EXTENSION pg_stat_statements' \
  -c 'GRANT EXECUTE ON FUNCTION pg_stat_statements_reset TO whitespace'
```

Three things to know when you read it:

- Run it twice. In the first run after a fill the hub signs its answer about each author's key, which it then keeps.
- Postgres makes these plans without knowing the values, as it does for a statement that a connection has run often. The search of profiles is listed for that reason alone: its code asks for a plan with the values each time (`persistent(false)`), and that one uses the indexes.
- `BEGIN`, `COMMIT` and `SET` count as statements, because each costs a round trip to the database's server.

### What it showed

December 2026, Postgres 19, the second run of `look` in two hubs: a thin fill of 40,000 accounts, 400,000 posts and 4 million follows and likes, and a fill of 4,200 accounts with real signatures.

| Request | Statements | Pages of 8 KiB, large and thin | Small and real |
| --- | ---: | ---: | ---: |
| A page of Explore, 20 posts | 62 | 741 | 829 |
| A page of the feed | 52 | 1067 | 1253 |
| A page of comments | 25 | 136 | 88 |
| A photo of 480 KB | 28 | 21 | 24 |
| The posts of a profile | 18 | 80 | 255 |
| The look for messages | 18 | 46 | 35 |
| Notices | 17 | 53 | 45 |
| A search of profiles | 4 | 1022 | 688 |
| Publish a text | 30 | 145 | 143 |
| Publish a comment | 39 | 155 | 135 |

Postgres keeps real signatures outside the row, so a page of posts reads several more pages for each post than a thin fill shows: the 80 of a profile are 255. A hub of 40,000 accounts with real signatures reads more than either column.

No request reads a whole table of profiles, posts, follows, likes, comments, notices, blocks, files or answers about keys, and neither does the worker in 50 seconds without work. `look` names two: the search, for the reason above, and an upload in the small hub, where all photos are copies of eight, so that Postgres expects thousands of posts for one file. It says nothing about messages, revocations and what moderators removed, because these tables hold less than a thousand rows here. What costs is the number of statements:

1. **Two statements for each author of a page.** The directory locked and read the key of each author one by one: 42 of the statements of a page of Explore. Each lock is a write, so reading a page added 11 KB to the database's log and waited until the disk had it. **Changed since this measurement:** a lookup whose answers are stored and fresh takes no lock and writes nothing, and a page of Explore takes 20 statements in place of 60. The numbers above are from before.
2. **Three transactions for each photo.** The storage provider asked before each piece of 256 KiB whether the object is still served, with eight statements, two of which locked a row, one of them the same row for all downloads. A page of posts loads several photos, so these were likely the largest part of all statements. **Changed since this measurement:** one statement without a lock answers for a piece, so a photo of 480 KB takes 4 statements in place of 37 and writes nothing to the database's log. Only a refusal is still decided under the locks. The numbers above are from before.
3. **A post takes 16 KB in the database**, of which 5 KB are the request's body, the same post once more in base64. Half a million posts are 8 GB, as much as the memory of the database's server. Proposal: keep the hash of the body, which is stored already, and build the body again from the post when an export needs it. About 60 lines and a migration, and a decision about what we keep as evidence.
4. **The search reads the 1000 newest profiles first**, whatever it looks for. This does not grow with the hub.
5. **The draw of Explore reads every post of the last day**, once an hour: 1046 pages at 4000 posts a day in the thin fill, and fewer with real signatures, which it does not read. This grows with the posts of a day, not with the table.

6. **A feed fetched about 50 posts for each that it showed**, one batch of every followed account. **Changed since this measurement:** it reads the numbers of the posts from an index, and a page takes 41 percent fewer pages in all. [Performance](performance.md) has the numbers.
7. **Every signed request took eleven statements to check its signature.** **Changed since this measurement:** it takes two, so the signed requests of the table take nine fewer.

## Play people

Copy the tool and `bins/ws-load/server.sh` to the hub's server. On the database's server, `load.sh` says what `server.sh` needs to know, because `ssh` passes no settings on:

```sh
scp bins/ws-load/server.sh database:
ssh database 'umask 077; cat >load.sh' <<'END'
DATABASE_URL=... sh server.sh "$1"  # the address and the role that the hub uses
END
```

`server.sh` counts with `pg_stat_statements`, as `look` does, and the role needs the same leave. What the database refuses is printed, and the rest is measured. Then, on the hub's server, with `WS_LOAD_HUB` and `DATABASE_URL` set:

```sh
ws-load run 100,200,400,800,1600 5 'sh server.sh "$1"' 'ssh database sh load.sh "$1"' | tee result.md
```

It plays 100 people for five minutes, then 200, and so on, each after half a minute to settle. It stops once the 95th of a hundred takes more than half a second, of all reads, of the pages of the feed or of those of Explore, or one request in a hundred fails. For each number of people it prints a table with one line for each kind of request: how many a second, the middle, the 95th and the 99th of a hundred in milliseconds, and the errors. Below it stands what `server.sh` said on each server meanwhile: processor, memory, busiest processes in percent of all cores, and with `psql` and `DATABASE_URL` the connections and the ten statements that took the most time. Keep `result.md` and compare the next one with it.

Before the first table three people do each thing once, so a hub that refuses something stops the run instead of filling the table with errors. The line **Reads** holds the hub's own reads, without photos and pieces of videos.

`ws-load` signs for all its people on the hub's own processors. `server.sh` shows its share: if it is more than a tenth of all cores, run it on another server, through two SSH tunnels: one to the hub for `WS_LOAD_HUB`, one to the database for `DATABASE_URL`.

### What people do

Each person has the app open the whole time and does these things at random moments, so often in an hour:

| Act | An hour | Why |
| --- | ---: | --- |
| Feed page | 40 | Somebody who scrolls loads a page of 20 posts every minute and a half |
| Explore page | 20 | Half as much as the feed, which a person with follows opens first |
| Open a post with its comments | 15 | One post for every four pages |
| Profile | 8 | Every second opened post leads to its author |
| Row of stories | 6 | Read when the feed opens, every ten minutes |
| Notices | 6 | As the row of stories |
| Search | 2 | Rare: people follow links |
| Video | 4 | One post in a hundred has one, so somebody who scrolls passes twelve, and plays every third |
| Like | 10 | Two for every three opened posts |
| Comment | 1 | One for ten likes |
| Text, photo | 0.3 each | One post in an hour and a half |
| Sign-up | 0.05 | A twentieth of the people are new, as on a day in the news |
| Look for messages | 72 | One in ten has a chat open, where the app asks every 5 seconds; without one it does not ask |

These numbers are assumptions: nobody uses the hub yet, and we do not count what people do. The interval of the look for messages is the app's. A page of posts brings its photos, four at a time, and the root key of one author in ten: people who used the app before know the others. A person waits for an answer before the next act, so a slow hub gets fewer requests, as from real apps. An act that was due meanwhile is timed from the moment it is sent, so the table does not show how long it was late.

Not in it: TLS and the proxy, the disk behind the photos (eight photos stand for all, so the server holds them in memory), encrypted messages, and the worker, which you can leave on.

### What the last run gave

None on a quiet server yet. On a busy developer machine `run` was only tried, and its times mean nothing.

## What we would do at each limit

| What gives way | How it shows | What we do |
| --- | --- | --- |
| The database's processor | `server.sh` there shows it busy, and no single statement stands out | Repairs 1 and 2 above, then the next server type in `infra/` |
| The database's log | Many connections at work, processor idle | Repairs 1 and 2 above: reads then stop writing |
| The hub's connections to the database | Ten at work all the time, with the database idle | A larger `WS_DATABASE_POOL_SIZE` |
| The hub's processor | `ws-api` busy | A server type with more cores |
| The database's memory | The slowest statements are the ones of pages of posts, and grow with the table | Repair 3 above, then more memory |
| The network of the hub's server | Photos are slow, processor idle | A second storage server for photos and videos |

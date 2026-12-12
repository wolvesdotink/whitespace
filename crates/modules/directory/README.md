# ws-directory

The key directory module: the hub side of [the key directory protocol](../../../docs/protocol/directory.md), in the Postgres schema `directory`. It serves the hub key certificates the offline hub root key signed, and signs with the hub directory key the key standing answers, root key statements and provider entries a verifier needs. A verifier starts with the hub root public key, learns the hub key certificates, and authenticates and pins the account root before verifying a key standing. It checks the signature of every answer, so nothing here depends on TLS.

The module depends on no other module crate and reads no other module's tables. It reads the identity module's records (device certificates, revocations and sign-outs with R, root keys) through the `KeyRecords` of ws-core, and the hub clock through the `KeyDirectory`, both of which the identity module implements. Other modules ask it for answers through the `HubDirectory` of ws-core: the posts module does, to serve the answers a viewer needs next to each post.

## Routes

Mounted under `/directory`. None takes a signature or a query. A query gets 400 `malformed`.

| Route | Answer | `Cache-Control` |
|---|---|---|
| `GET /hub-keys` | Hub key certificates (structure type 48). Returns retained hub certificates in first-acceptance order, followed by newly configured certificates in file order, with duplicate envelopes omitted | `public, max-age=3600` |
| `GET /key-standings/{key_id}` | The key standing (type 49) of one device key. 404 `unknown_key` for a key the hub has no record of | `public, max-age=N` |
| `GET /accounts/{account}/key-standings` | The key standings of every device key of the account, revoked ones included, in ascending order of key id. 404 `unknown_account` | `public, max-age=N`, or `no-store` for an empty list |
| `GET /accounts/{account}/root-key` | The root key statement (type 50). 404 `unknown_account` | `public, max-age=N` |
| `GET /providers/{provider_id}` | The provider entry (type 51) of a provider in the settings. 404 `unknown_provider` | `public, max-age=N` |

The oldest answer and the remaining signing window determine `max-age` at the final clock reading. The signing window can reduce the lifetime below 21,600 seconds. `max-age` is at most 43,200 seconds minus the oldest answer's age, and a lifetime of 0 gives `no-store`. Every refusal is `no-store`.

A route that would have to sign or serve an answer while the hub may not sign with its directory key answers 503 `hub_key_unusable`, see "When a certificate runs out". An unknown key and an account without keys need no answer signed, so they get their 404 or empty list also then. Every route, the hub key certificate list included, answers 503 `hub_key_unusable` once another process activated a different configuration, see "Configuration".

The work limits of one process:

- At most 4 route requests run at once (`ROUTE_LOOKUPS`). Another one gets 503 `busy` with `Retry-After: 1` before it reads anything. Lookups for post reads do not count here.
- At most 2 signing transactions of route requests (`ROUTE_SIGNING_PERMITS`) and 2 of post reads (`POST_SIGNING_PERMITS`) run at once, so route traffic cannot take the signing capacity post reads need. A lookup gives its permit back after each signing transaction and queues again for the next.
- A key standing lookup signs at most 256 answers (`MAX_SIGNED_PER_REQUEST`), at most 32 per transaction (`SIGN_CHUNK`). Every signature counts, also one a later check discards. When none are left it may still serve stored answers, and answers 503 `busy` if one must be signed.
- A lookup starts at most 16 transactions. A lookup that keeps finding changed records can answer `busy` without storing anything.

## Answers and freshness

The module stores the last answer it signed for each device key, account and provider, in `key_standings`, `root_key_statements` and `provider_entries`. The rows are caches: deleting them is safe, and the next request signs again.

A request serves a stored answer only if, read in the request's transaction,

1. it states what the identity module's records or the provider settings say now. A lookup compares the cached facts with the current identity records or provider settings. Key standing lookups hold the device key's shared lock;
2. the current directory key signed it;
3. it is younger than 21,600 seconds at the final hub clock reading of the request, the one the request stores before it commits;
4. the hub may sign with the directory key at every clock reading the request took.

On demand, the hub refreshes answers whose stated facts changed or whose age reached 21,600 seconds. A lookup can commit usable answers in chunks and return 503 `busy` if it reaches its work limit. Committed answers remain available to subsequent requests while they are fresh. A new answer always carries the first R the hub recorded (section 7.2).

## Locking

`src/store.rs` gives the full lock order and the argument. In short, a key standing lookup takes:

0. only to sign: a signing permit of its class, route requests or post reads, before any database lock. A lookup that finds an answer to sign without one rolls back, waits for one and starts again. It gives the permit back after each signing transaction;
1. the row of `configuration`, shared;
2. the shared lock on each device key's row in the identity module, in ascending order of key id, which a revocation waits for;
3. no lock: it reads the stored answers and peeks at the hub clock;
4. only to sign: a transaction-scoped advisory lock per key (class `0x6469_7201`) for at most 32 keys, in ascending order of lock key, then it reads the stored answers and the clock again;
5. the hub clock row, which stores the final reading;
6. its own rows.

A route request takes its admission place before all of this, without waiting.

Then it checks every answer at the final reading, and if one turned stale, it commits and starts again. An account list reads the account's key ids before step 2 and again after it, and starts again if they changed, so an enrollment that commits in between is never missed.

Root key statements and provider entries take a permit if they sign, the configuration row, their own advisory lock (classes `0x6469_7202` and `0x6469_7203`), the clock row and their row. The start of a process takes the configuration row exclusively, the clock row, then rows of `hub_key_certificates` and `provider_entries`.

The identity module takes reservation rows, device key rows, then the clock row. A publication of the posts module takes a post id lock, the configuration row shared, a device key row, the publication counter, the clock row, then its own rows. Nobody else takes this module's permits, advisory locks or rows. So there is one order for all of them, each transaction takes its locks in that order, and no wait closes into a cycle.

No stale "active" answer: an answer without a revocation is signed by a transaction that holds the key's shared lock until it commits and read no revocation after the lock was granted. A revocation either committed before that, and then the lookup sees it, or waits for the lookup, and then reads the hub clock for R after the lookup committed its answered at A. So R is at or after A, and the answer was true when signed. R equal to A is possible and correct: the records held no revocation at A. A lookup whose shared lock is granted after a revocation commits sees that revocation. A lookup that held the lock first can finish sending its earlier answer after the revocation commits.

## Configuration

`ws-api` activates its hub key configuration at start, in one transaction that holds the row of `configuration` exclusively. It reads the certificates already in `hub_key_certificates`, adds the configured files, checks every key at the hub clock, then stores the configuration's fingerprint and the new certificates, and deletes the stored entries of providers no longer in the settings. Two starts never interleave.

The active fingerprint covers the hub root key, every working key and its role, the directory key, the provider settings and the certificate set the process loaded. Every directory route, the hub key certificate list and the check for an unknown provider included, the directory answers for post reads, and every publication take that row shared and refuse with 503 `hub_key_unusable` unless it names their own process's fingerprint. Processes with identical settings and certificate bytes serve side by side. A start with any other key, provider setting or certificate, a renewal included, stops every older process from serving and publishing, so start the new processes and then stop the old ones.

Version 1 does not support replacing the hub root in an existing deployment. Startup verifies retained certificates against the configured root and refuses a root under which they do not verify.

## Hub keys

The hub holds the root public key, the seeds of its working keys and the certificates, never the root key. `ws-api` reads them from its settings (see the root README) and calls `HubKeys::load` at start, with the hub clock. The certificate setting is one regular certificate file or a directory of regular certificate files. The loader accepts symbolic links to regular files and skips hidden entries and subdirectories when reading a certificate directory. It verifies the opened descriptor and reads at most the configured size limit plus one byte. It opens files without blocking, so a FIFO in place of a file is refused instead of stalling the start. `ws-api` refuses a working seed whose ML-DSA-87 key is the hub root key.

The hub stores every certificate it accepted in `hub_key_certificates`. Startup loads the certificates already committed to the database when it reads them, then adds the configured files. Omitting a file from a sequential restart preserves its stored certificate. The table is never cleaned up.

When it loads:

- Every certificate verifies under the root key and joins a keyring as a verifier's would. A file that does not, or that names a key the keyring holds for another role, stops the start and names the file and the protocol code.
- No verifying key is configured for two roles.
- The media key, the directory key and, if configured, the grant key each have certificates for their role, and the hub may sign with each at the current hub clock.

Each working key gets a signing window from its merged certificates: from 300 seconds before the earliest issued at, up to the latest valid until, or for a media or grant key the since of a retirement if that comes first. A revoked key has none, and neither has a retired directory key, whatever its since: a verifier refuses every answer of a retired directory key once it adds the retirement (section 11.3), so the hub refuses to start with one. The hub logs a warning at start for each key whose window ends within 60 days.

Certificates for keys the hub does not hold, such as a retired media key whose records the hub still serves, are kept and served. Posts answers carry the certificates of the media key of each record. If the hub holds none that lets a verifier use that key, or a revocation of it, the posts route answers 503 `hub_key_unusable` instead of an answer that would not verify.

### When a certificate runs out

The certificates are read once, at start. When the hub clock reaches the end of a window while the hub runs, the hub stops signing with that key instead of signing what no verifier accepts:

- Directory key: every request that would sign or serve a stored answer gets 503 `hub_key_unusable`, also when a stored answer is still fresh, because a verifier refuses it at the certificate's valid until plus the skew. The hub key certificates are still served.
- Media key: a new publication outside the media key's signing window returns 503 `hub_key_unusable` and commits the hub clock reading.

Each refusal logs an error that names the key and the reason. A renewed certificate takes effect when the hub starts again with it.

## Decisions

These are the choices of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where hub keys come from | Working seeds come from settings, the root public key comes from a file, and startup merges certificate files with retained certificates in the database | A key table in the database: the operator's offline root signs files, and a database copy would be a second place to keep in step |
| Audience | The key id of the configured root key. `WS_API_AUDIENCE` may only confirm it | A free setting: it could name another key than the one that certifies the hub |
| Refresh age | 21600 seconds, half of the 43200 a served answer may be old | Refreshing at 43200: an answer served at once would have no time left in caches |
| Cache invalidation | A lookup compares the cached facts with the current identity records or provider settings. Key standing lookups hold the device key's shared lock | Invalidating on identity events: the outbox delivers after the commit, so a stale answer could be served in between |
| One signer per answer | An advisory lock per subject, so concurrent lookups serve the same bytes | Letting each lookup sign: answers would differ per caller, and the table would see write races |
| A certificate that runs out while running | 503 `hub_key_unusable` and an error in the log, until a restart with a renewed certificate | Reloading files at run time: more moving parts for a 30-day renewal. Failing readiness: it would take the whole hub out of service, profiles and follows included |
| A stored answer after the directory key's window closed | Refused like a new one | Serving it while fresh: verifiers refuse it at valid until plus the skew, so it would fail unnoticed |
| Answers next to posts | Each read attempt asks the directory for one batch covering the page and its lookahead, and sends the standing and certificate material for the posts on the returned page | A root key statement per account too: the viewer pins it once per account and keeps it, so it fetches it from `GET /directory/accounts/{account}/root-key` |
| Posts and directory answers | The directory reads standings after the post snapshot. If a standing is missing, names a different account, or records R at or before a post's receipt time, the posts module retries the read, including the post that determines whether another page exists | One transaction: the directory may sign and store, which the posts module's read-only snapshot cannot do. A revocation in between can only make a viewer refuse a post the hub still served |
| Unknown device key | 404 `unknown_key` with no signed answer | A signed "no record" answer: the protocol defines none, section 7.1 |
| Providers | From a settings file, may be empty | A table: providers' registration is not in this change |
| Signing work per request | At most 256 signatures per key standing lookup, then 503 `busy`, at most 32 per transaction. Per process, 4 route requests at once and separate signing permits for route requests and post reads. No limit on an account's device keys | A device limit in the protocol: neither protocol document sets one, so this bounds the work per request instead |
| Several processes | One hub key configuration serves at a time, recorded at start, and older processes refuse every directory answer and publication | Trusting the operator to keep processes in step: two signers would replace each other's answers |
| Accepted certificates | Stored and merged at every start, never deleted | Reading only the files: a deployment that drops a revocation file would undo the revocation |
| A recorded certificate or revocation dated more than 300 seconds after the hub recorded it | Before signing a fresh standing, the hub verifies the stored certificate and any revocation or sign-out at their recording times. If that check fails, the lookup returns 500 and logs the evidence failure without returning a signed answer. Its times are not rewritten. The identity module checks new records, but can still accept activity from a legacy device whose recorded evidence fails this check, so a publish can succeed and a later read of that post fail with 500 | Signing it: no verifier accepts the answer. Rewriting certified at or R: the first R must stay |

## Tests

- `tests/routes.rs`: every route, verified as a viewer that pinned the account's root key; reuse at 21599 seconds and a new answer at 21600 and after, with the `max-age` of each; a revocation in the same second as a fresh answer (R equal to A) replaces it at once, and a later revocation or sign-out keeps the first R; a sign-out; unknown and malformed ids; an account's list, empty included; the root key statement; a provider entry, also for the wrong provider; the directory key's last second (99 of 100), its valid until and one second after; a retired directory key stops the start whatever its since, and a verifier refuses its answers; a query, a bare `?` included, on every route; an unknown key and an empty account after the directory key ran out; `max-age` capped by the signing window for new and reused answers and a list; an account with 300 keys answered over two requests, the first `busy`; a recorded certificate or revocation dated past the skew, not signed; two configurations, where the newer stops the older on every route, the hub key list and an unknown provider included, and the entries of a removed provider are deleted; and the API description.
- `tests/answers.rs`: the answers other modules get through `HubDirectory`: without standings, only the certificates asked for, none for an empty request; with a standing, the directory key certificate too, and the standing verifies.
- `src/tests/races.rs`, with test hooks: a revocation that waits for a lookup holding the key's lock gets an R at or after the lookup's answered at, and the next lookup serves the revocation; a lookup that waits for a revocation in progress serves it; two lookups of a stale answer sign once and serve the same bytes; a list whose other answer turns stale while it signs, because the clock jumps, signs that one too before it answers; a refresh that crosses the directory key's valid until stores nothing and stores the reading; a list cancelled in its second chunk keeps the first, and the next one signs only the rest; a lookup during a list waits for its signing lock and serves what the list signed.
- `src/tests/limits.rs`, with test hooks and small limits: a list that meets another lookup's signing lock signs partial chunks and never more than its budget; a cold post read signs while route requests hold every route place and signing permit, and a further route request gets `busy` at once; two overlapping batches with different stale subsets sign each answer once; a list gives its signing permit back between chunks.
- `src/keys.rs`: a FIFO behind a checked path, opened without blocking and refused; a retired media key at its since and a retired directory key that never signs; a symlinked retirement, a pipe in the directory, and oversized files; the signing window at its opening (from minus 1, from, from plus 1), a certificate issued at the clock skew ahead and one second more, valid until minus 1, at and after, the longest lifetime, the top of `u64`, issued at 0, a retirement before, at and after valid until, a retirement merged with an active certificate, a revocation with a since in the future, a key for the wrong role, one key for two roles, two certificates naming one key for two roles, a missing certificate, a forged and a malformed certificate, the order and deduplication of served certificates, and the renewal warning at 60 days.
- `src/fresh.rs`: reuse and `max-age` at 21599, 21600, 21601, 43199, 43200, 43201 and the top of `u64`, and `max-age` capped by the end of the signing window.
- `src/settings.rs`: the directory key from its seed, and the providers file: a provider listed twice, four addresses and five, an empty and a doubled address, unknown members, and a key of the wrong algorithm.
- `bins/ws-api/tests/viewer.rs`: the hub with its keys checked at start; an account publishes, and a viewer with only the root public key, which learned only the directory key certificates to pin the account's root key, verifies the served post with `DirectoryState::verify_published_post` and takes the media key certificate from the post answer; after a revocation, a post received before R still verifies, and one received at R is withheld and, with the new standing, refused.
- `bins/ws-api/tests/clock.rs`, with the real identity clock: the directory key and the media key at their last second, at valid until, after the system time goes back, and at a restart; a start that refuses, and one that accepts, stores the clock reading it decided at, checked by a restart with no request in between; a revocation left out of the files at a restart is still served; a post whose media key certificate is gone gets 503; a deployment with another media key and a revocation of the old one stops the older deployment from publishing, serving posts and directory answers and listing certificates while both routers stay live, and a third deployment with identical settings serves side by side with it; in the other start order, the deployment with the revoked key reads the revocation from the database and does not start, and the running one keeps serving; a start waits for, and reads, the certificates of a start before it.
- `bins/ws-api/tests/races.rs`, with the real identity module: an account list during an enrollment starts again and answers for the new key; a posts read, list and feed during a revocation of a post's key read again and leave the post out.
- `bins/ws-api/tests/process.rs`: the real binary refuses to start with an expired media key certificate, a grant key without a certificate, and one key for two roles, and names the key.

The tests here use a stand-in for the identity module's records and clock, in `tests/common`.

## Not here yet

- Key transparency.
- Re-signing publication records after a media key rotation or revocation.
- The hosted storage provider and its registration as a provider.
- Loading renewed certificates without a restart.

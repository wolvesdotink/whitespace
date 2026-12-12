# ws-directory

The key directory module: the hub side of [the key directory protocol](../../../docs/protocol/directory.md), in the Postgres schema `directory`. It serves the hub key certificates the offline hub root key signed, and signs with the hub directory key the key standing answers, root key statements and provider entries a verifier needs. A verifier that holds only the hub root key checks every answer, so nothing here depends on TLS.

The module depends on no other module crate and reads no other module's tables. It reads the identity module's records (device certificates, revocations and sign-outs with R, root keys) through the `KeyRecords` of ws-core, and the hub clock through the `KeyDirectory`, both of which the identity module implements. Other modules ask it for answers through the `HubDirectory` of ws-core: the posts module does, to serve the answers a viewer needs next to each post.

## Routes

Mounted under `/directory`. None takes a signature or a query. A query gets 400 `malformed`.

| Route | Answer | `Cache-Control` |
|---|---|---|
| `GET /hub-keys` | Every hub key certificate (structure type 48), as the hub read them at start, in file order, each once | `public, max-age=3600` |
| `GET /key-standings/{key_id}` | The key standing (type 49) of one device key. 404 `unknown_key` for a key the hub has no record of | `public, max-age=N` |
| `GET /accounts/{account}/key-standings` | The key standings of every device key of the account, revoked ones included, in ascending order of key id. 404 `unknown_account` | `public, max-age=N`, or `no-store` for an empty list |
| `GET /accounts/{account}/root-key` | The root key statement (type 50). 404 `unknown_account` | `public, max-age=N` |
| `GET /providers/{provider_id}` | The provider entry (type 51) of a provider in the settings. 404 `unknown_provider` | `public, max-age=N` |

N is 43200 minus the age of the oldest answer in the response, at the hub clock reading of the request: a cache keeps an answer until it is 43200 seconds old, as section 13 allows, and no longer. Every refusal is `no-store`.

A route that would have to sign while the hub may not sign with its directory key answers 503 `hub_key_unusable`, see "When a certificate runs out".

## Answers and freshness

The module stores the last answer it signed for each device key, account and provider, in `key_standings`, `root_key_statements` and `provider_entries`. The rows are caches: deleting them is safe, and the next request signs again.

A request serves a stored answer only if, read in the request's transaction,

1. it states what the identity module's records say now: the same certificate and certified at, and the same revocation with the same R, or none;
2. the current directory key signed it;
3. it is younger than 21600 seconds by the hub clock;
4. the hub may sign with the directory key at that clock reading.

Otherwise it signs a new answer at a fresh hub clock reading, stores it and serves it. So the hub never needs to be told about a change: every request compares. An answer is at most 21600 seconds old when the hub decides to serve it, signed again at least twice within the 43200 seconds a served answer may be old, and always carries the first R the hub recorded (section 7.2).

## Locking

`src/store.rs` gives the full lock order and the argument. In short, a key standing lookup takes:

1. the shared lock on each device key's row in the identity module, in ascending order of key id, which a revocation waits for;
2. no lock: it reads the stored answers and peeks at the hub clock;
3. only to sign: a transaction-scoped advisory lock per key (class `0x6469_7201`), in ascending order of lock key, then it reads the stored answers and the clock again;
4. only to sign: the hub clock row;
5. its own rows.

Root key statements and provider entries take their own advisory lock (classes `0x6469_7202` and `0x6469_7203`), the clock row and their row.

The identity module takes reservation rows, device key rows, then the clock row. The posts module takes a post id lock, a device key row, the publication counter, the clock row, then its own rows. Nobody else takes this module's advisory locks or rows. So there is one order for all of them, each transaction takes its locks in that order, and no wait closes into a cycle.

No stale "active" answer: an answer without a revocation is signed by a transaction that holds the key's shared lock until it commits and read no revocation after the lock was granted. A revocation either committed before that, and then the lookup sees it, or waits for the lookup, and then reads the hub clock for R after the lookup committed its answered at A. So R is at or after A, and the answer was true when signed. R equal to A is possible and correct: the records held no revocation at A.

## Hub keys

The hub holds the root public key, the seeds of its working keys and the certificates, never the root key. `ws-api` reads them from its settings (see the root README) and calls `HubKeys::load` at start, with the hub clock:

- Every certificate verifies under the root key and joins a keyring as a verifier's would. A file that does not, or that names a key the keyring holds for another role, stops the start and names the file and the protocol code.
- No verifying key is configured for two roles.
- The media key, the directory key and, if configured, the grant key each have certificates for their role, and the hub may sign with each at the current hub clock.

Each working key gets a signing window from its merged certificates: from 300 seconds before the earliest issued at, up to the latest valid until, or the since of a retirement if that comes first. A revoked key has none. The hub logs a warning at start for each key whose window ends within 60 days.

Certificates for keys the hub does not hold, such as a retired media key whose records the hub still serves, are kept and served.

### When a certificate runs out

The certificates are read once, at start. When the hub clock reaches the end of a window while the hub runs, the hub stops signing with that key instead of signing what no verifier accepts:

- Directory key: every request that would sign or serve a stored answer gets 503 `hub_key_unusable`, also when a stored answer is still fresh, because a verifier refuses it at the certificate's valid until plus the skew. The hub key certificates are still served.
- Media key: a publication gets 503 `hub_key_unusable` and stores nothing.

Each refusal logs an error that names the key and the reason. A renewed certificate takes effect when the hub starts again with it.

## Decisions

These are the choices of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where hub keys come from | Seeds in the settings, certificates in files, the root public key in a file, all checked at start | A key table in the database: the operator's offline root signs files, and a database copy would be a second place to keep in step |
| Audience | The key id of the configured root key. `WS_API_AUDIENCE` may only confirm it | A free setting: it could name another key than the one that certifies the hub |
| Refresh age | 21600 seconds, half of the 43200 a served answer may be old | Refreshing at 43200: an answer served at once would have no time left in caches |
| Cache invalidation | Every request compares the stored answer with the records under the key's shared lock | Invalidating on identity events: the outbox delivers after the commit, so a stale answer could be served in between |
| One signer per answer | An advisory lock per subject, so concurrent lookups serve the same bytes | Letting each lookup sign: answers would differ per caller, and the table would see write races |
| A certificate that runs out while running | 503 `hub_key_unusable` and an error in the log, until a restart with a renewed certificate | Reloading files at run time: more moving parts for a 30-day renewal. Failing readiness: it would take the whole hub out of service, profiles and follows included |
| A stored answer after the directory key's window closed | Refused like a new one | Serving it while fresh: verifiers refuse it at valid until plus the skew, so it would fail unnoticed |
| Answers next to posts | Key standings of the signing keys and certificates of the media keys and the directory key, one call per response | A root key statement per account too: the viewer pins it once per account and keeps it, so it fetches it from `GET /directory/accounts/{account}/root-key` |
| Posts and directory answers | The directory answers are read after the posts, in their own transaction | One transaction: the directory may sign and store, which the posts module's read-only snapshot cannot do. A revocation in between can only make a viewer refuse a post the hub still served |
| Unknown device key | 404 `unknown_key` with no signed answer | A signed "no record" answer: the protocol defines none, section 7.1 |
| Providers | From a settings file, may be empty | A table: providers' registration is not in this change |

## Tests

- `tests/routes.rs`: every route, verified as a viewer with only the hub root key; reuse at 21599 seconds and a new answer at 21600 and after, with the `max-age` of each; a revocation in the same second as a fresh answer (R equal to A) replaces it at once, and a later revocation or sign-out keeps the first R; a sign-out; unknown and malformed ids; an account's list, empty included; the root key statement; a provider entry, also for the wrong provider; the directory key's last second (99 of 100), its valid until and one second after; a retired key at its since; and the API description.
- `tests/answers.rs`: the answers other modules get through `HubDirectory`: without standings, only the certificates asked for, none for an empty request; with a standing, the directory key certificate too, and the standing verifies.
- `src/tests/races.rs`, with test hooks: a revocation that waits for a lookup holding the key's lock gets an R at or after the lookup's answered at, and the next lookup serves the revocation; a lookup that waits for a revocation in progress serves it; two lookups of a stale answer sign once and serve the same bytes.
- `src/keys.rs`: the signing window at its opening (from minus 1, from, from plus 1), a certificate issued at the clock skew ahead and one second more, valid until minus 1, at and after, the longest lifetime, the top of `u64`, issued at 0, a retirement before, at and after valid until, a retirement merged with an active certificate, a revocation with a since in the future, a key for the wrong role, one key for two roles, two certificates naming one key for two roles, a missing certificate, a forged and a malformed certificate, the order and deduplication of served certificates, and the renewal warning at 60 days.
- `src/fresh.rs`: reuse and `max-age` at 21599, 21600, 21601, 43199, 43200, 43201 and the top of `u64`.
- `src/settings.rs`: the directory key from its seed, and the providers file: a provider listed twice, four addresses and five, an empty and a doubled address, unknown members, and a key of the wrong algorithm.
- `bins/ws-api/tests/viewer.rs`: the hub with its keys checked at start; an account publishes, and a viewer with only the root public key, which learned only the directory key certificates to pin the account's root key, verifies the served post with `DirectoryState::verify_published_post` and takes the media key certificate from the post answer; after a revocation, a post received before R still verifies, and one received at R is withheld and, with the new standing, refused.
- `bins/ws-api/tests/process.rs`: the real binary refuses to start with an expired media key certificate, a grant key without a certificate, and one key for two roles, and names the key.

The tests here use a stand-in for the identity module's records and clock, in `tests/common`.

## Not here yet

- Key transparency.
- Re-signing publication records after a media key rotation or revocation.
- The hosted storage provider and its registration as a provider.
- Loading renewed certificates without a restart.

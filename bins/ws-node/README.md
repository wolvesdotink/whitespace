# ws-node

A self-hostable Whitespace storage provider: one binary that serves the [storage protocol's HTTP binding](../../docs/protocol/storage-http.md) for one hub, over a Postgres database of its own and a directory or an S3-compatible bucket. It holds no hub key that signs anything: it only verifies, with keys it learns from the hub itself.

## Running

Against a local hub:

```sh
export DATABASE_URL=postgres://${USER}:${PASSWORD}@localhost:5432/ws_node
export WS_NODE_DIR=.node/storage
export WS_NODE_HUB_BASE=http://127.0.0.1:8080
cargo run -p ws-node
```

| Command | What it does |
| --- | --- |
| `ws-node` | Serves until SIGINT or SIGTERM. Binds an empty database to an empty directory or bucket at the first start |
| `ws-node --print-provider-id` | Prints the provider id, 64 lowercase hex digits, for the hub's configuration. Needs only `DATABASE_URL`, and makes the identity key if there is none |
| `ws-node --connect <hub root key id> <account id> <https base URL>` | Records that the node serves this account, and prints the connect code. See "Serving an account". Needs only `DATABASE_URL` |
| `ws-node --disconnect <account id>` | Ends that for this account. See "Ending the service of an account". Needs only `DATABASE_URL` |
| `ws-node --adopt-storage` | Binds a database and a directory or bucket that hold objects but record no owner. Refuses unless each has a match of the right size in the other. The node then serves the accounts the database names. On storage that a node already owns it changes nothing |

The node serves the endpoints of the binding and nothing else: no route reads settings, health or metrics. [Section 11](../../docs/protocol/storage-http.md#11-what-a-provider-operator-sees) lists what its operator sees of the people who load media. A proxy in front terminates TLS. The node reaches its hub over HTTPS itself; delist pages and key certificates are signed, so no security property depends on it ([section 13](../../docs/protocol/storage-http.md#13-the-reference-provider)). The hub answers the delist polls of a node it has not connected with `404 not_found`, which the node logs.

## Settings

Read once at start. `ws-node` stops with a sentence that names the setting if one is missing or wrong.

| Variable | Default | Meaning |
| --- | --- | --- |
| `DATABASE_URL` | required | Postgres URL for the provider's state |
| `WS_DATABASE_POOL_SIZE` | `10` | Maximum pool connections, 1 to 1000 |
| `WS_LOG_FORMAT` | `text` | `text` or `json` |
| `RUST_LOG` | `info` | Log filter in `tracing-subscriber` syntax |
| `WS_NODE_ADDR` | `127.0.0.1:8070` | The address to listen on |
| `WS_NODE_DIR` | this or a bucket | The directory for the files |
| `WS_NODE_S3_BUCKET_URL` | this or a directory | The URL of the bucket itself, with its name in the host or in the path, without a slash at the end: `https://`, or `http://` with a loopback address. See "Files in a bucket" |
| `WS_NODE_S3_REGION` | required with a bucket | The region, as the service names it |
| `WS_NODE_S3_ACCESS_KEY_ID` | required with a bucket | The id of the key pair |
| `WS_NODE_S3_SECRET_ACCESS_KEY` | required with a bucket | Its secret. The node never logs it |
| `WS_NODE_HUB_BASE` | required | The hub's base URL, without a slash at the end: `https://`, or `http://` with a loopback address such as `127.0.0.1` for a hub or a proxy on the same machine |
| `WS_NODE_SWEEP_INTERVAL_SECS` | `300` | How often the provider sweeps, 1 to 600 |
| `WS_NODE_MAX_ACCOUNT_BYTES` | `10737418240` | The most bytes one account may store, 1 to 2^50 |
| `WS_NODE_MAX_UPLOADS` | `8` | The most uploads one account may run at once, 1 to 1024 |
| `WS_NODE_POLL_INTERVAL_SECS` | `60` | How often the provider polls for delistings, 1 to 300 |

## Files in a bucket

**Do not rely on this yet.** It has only been tested against our own double of the S3 API, never against a real service.

- **The service.** It needs TLS 1.3, `If-None-Match: *` for new objects, multipart uploads and `GetBucketVersioning`. The start tries out the condition and asks for the versioning, and says what is wrong. We recommend no service. Whether it runs in the EU and on renewable energy, and which contract you need for the data it holds for you, is yours to check.
- **The bucket.** An empty, private bucket for one node alone. Nothing else may write to it or delete from it, no lifecycle rule either. Versioning must never have been on: a deleted photo would stay as an old version, so the node refuses such a bucket.
- **The key pair.** It needs to read, write, delete and list the objects of this bucket, to run, list and abort multipart uploads, and to read the bucket's versioning. Give it no more.
- **Memory.** Up to 320 MiB for 64 uploads at once, those that wait for their next part included, and 1 GiB for 1,024 slow downloads. One more of either gets `503 unavailable`.
- **Requests.** The node renews its claim on the bucket every 10 seconds, about 17,000 requests a day without any visitor. Your service may charge for them.

One process at a time uses the bucket. The node holds a claim in it, also against a node with a copy of the database. After SIGTERM the next start goes on at once. After a crash it waits 30 seconds to see that the claim is no longer renewed. A node that cannot renew its claim for 20 seconds still serves what it has, but answers uploads with `503` and deletes nothing until it can. If another process took the claim, the node ends with an error.

A node cannot change from a directory to a bucket or back.

### Moving to another machine

1. Stop the node on the old machine and make sure that nothing starts it again there.
2. Move its database to the new machine, as it is after the stop. A start deletes the files that the database does not name, so an older copy costs you every photo that came after it.
3. Make a new key pair for the bucket and end the old one. An old node that comes back then cannot touch the bucket. While both keys work, it could take the bucket over as soon as the new node stops, and delete what its old database does not name.
4. Start the node on the new machine with the same bucket and the new key pair. If the old node crashed and did not stop in order, the start takes 30 seconds.
5. Run `--connect` with the node's address if that changed.

## Serving an account

A node takes uploads and leases only for accounts its operator connected. It refuses any other with `account_not_served`.

```sh
ws-node --connect <hub root key id> <account id> https://node.example.org
```

- The two ids are lowercase hex, 64 and 32 digits. The URL is the node's public address: `https`, a DNS name, port 443, at most 255 bytes, no slash at the end.
- The code goes to standard output, and until when it is good, 60 minutes, to standard error. The account's owner pastes the code in the app.
- Run it beside the serving node: the next request finds the account, without a restart. Running it again is safe and prints a fresh code, for a new address too. The hub takes only a code issued later than the last one it took, by the node's clock in whole seconds: if it says `expired`, check that clock and run the command again.
- The first run fixes the hub root key id for good. A node serves one hub, so a later run with another id is refused. Copy the id, do not type it.
- After an upgrade from a version without this command, restart the node before you run it. The first start or command of the new version records every account the node holds objects, leases or uploads for at that moment. Their renewals go on once the command has run: until then the node knows no hub key and refuses them, so run it at once. Unset `WS_NODE_HUB_GRANT_KEY`, `WS_NODE_RETIRED_GRANT_KEY` and `WS_NODE_GRANT_KEY_ROTATED_AT` first: they stop the start.

### Ending the service of an account

```sh
ws-node --disconnect <account id>
```

- Run it beside the serving node. From the next request on, the node refuses the account's uploads and new leases with `account_not_served`. A repeat says that nothing changed.
- What the node holds for the account stays readable until the leases on it end, and the node then deletes it. The hub renews a lease at half its term, so the first photos can end three and a half days after the command, and the last end after about seven. An object that another account also keeps stays.
- The hub is not told. The account's owner reads at the next photo that their own storage refuses it, or, without a new photo, on the page of the computer within three and a half days, and disconnects in the app, or asks you to run `--connect` again.
- `--connect` takes the account back at once. The hub still knows the node, so the owner needs the new code only for a new address, or after they disconnected in the app. Do it within three days. The hub tries a refused renewal again within about 70 minutes, and photos whose leases end before that are lost.

## The hub's keys

Before the first `--connect`, the node knows no hub key. It serves nobody and refuses every grant and lease with `wrong_signer`. Within seconds of the command it does the rest by itself:

1. It reads the hub root key from `GET /directory/hub-root-key` and takes it only if its key id is the one given to `--connect`.
2. It reads `GET /directory/hub-keys`, checks each certificate with that root key and stores those that verify. They name the hub grant keys, and say when a retired one stops counting and which are revoked ([directory section 6](../../docs/protocol/directory.md#6-hub-keys)).
3. It reads the certificates again every hour, and within a minute when a grant or lease names a signer it does not know. After a rotation the first request under the new key can therefore get `wrong_signer`, and a repeat works.

A read that fails changes nothing: the node keeps the keys it verified last, also over a restart, and tries again after a minute. The log says `could not read the hub's keys` and why. If it names another root key id, check `WS_NODE_HUB_BASE` and the id. A node that reaches no hub for long stops taking grants and leases when the last certificates end, at most 90 days after they were signed.

## The identity key

The first start makes an ML-DSA-65 key and stores its seed in the table `node.identity_key`. The provider id is the key id of its verifying key.

- Whoever reads the database can sign as the node. The seed is not encrypted at rest.
- Back up the database with the directory or the bucket. The database also holds the record of every object, so a node with a fresh database refuses the old directory or bucket. It then needs an empty one, and the hub does not know its new provider id.
- A database and a directory or bucket bound to another provider id stay bound to it: the start fails and names the conflict.

## Decisions

- **A binary of its own.** An operator runs it without the hub's keys, secrets or configuration. Rejected: a mode of `ws-api`, which would link the hub's modules and keys into every node.
- **Postgres holds the state.** `ws-storage` has one state store, `PgStateStore`. Rejected for now: an embedded store, which would make the node one binary to run, but needs a second implementation with its migrations and tests.
- **A claim in the bucket keeps a second node out, with 30 seconds of wait after a crash.** Rejected: the lock in the database alone, which does not see a node with a copy of the database, and that node would delete the first one's files.
- **A bucket with versions, or one whose service does not say, stops the start.** Rejected: a warning, because a deletion would leave people's photos behind.
- **The hub's grant keys come from its certificates, under the root key id the operator gave.** Rejected: settings, which an operator must change at each rotation of the hub's key, and a node whose operator does not loses all its media within seven days.
- **A certificate that does not verify holds up no other.** Each is signed on its own, so the rest of the answer still counts. Rejected: refusing the whole answer, with which one certificate of a later version would keep a revocation out.
- **A request never waits for a read of the keys.** The provider asks for a key under its locks. Rejected: holding a request with an unknown signer until the hub answered, which would let a stranger's junk hold requests open.
- **No setting trusts a further key.** `ws-conformance` plays a hub for a node of its own ([its README](../ws-conformance/README.md)). Rejected: a setting for the suite's key, which a real node could be left with.
- **The identity key's table belongs to this binary.** Rejected: `ws-storage`, where the hosted provider, whose id comes from settings, would carry a table it ignores.
- **The served accounts too, and the node asks on every request.** `ws-storage` asks through a trait, and the hub's own provider, which serves every account, sets none. Rejected: a table in `ws-storage`, which the hub would carry and ignore, and a set read at start, which needs a restart for each account.
- **Ending the service of an account lets its leases run out.** The person has some days to disconnect in the app or to be connected again. Rejected: deleting at once, which takes the photos from published posts without notice.
- **An upgraded node keeps serving the accounts it holds something for.** Rejected: an empty table, with which the node would refuse their renewals and delete their media.
- **The rule for the address comes from `ws-fetch`,** where the hub applies it. Rejected: a second copy, which could accept an address the hub refuses.

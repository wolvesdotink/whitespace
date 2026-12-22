# ws-node

A self-hostable Whitespace storage provider: one binary that serves the [storage protocol's HTTP binding](../../docs/protocol/storage-http.md) for one hub, over a directory of its own and its own state database. It holds no hub key that signs anything: it only verifies.

## Running

The node needs a Postgres database for its state and a directory for the bytes. With both ready:

```sh
export DATABASE_URL=postgres://${USER}:${PASSWORD}@localhost:5432/ws_node
export WS_NODE_DIR=/var/lib/ws-node/storage
export WS_NODE_HUB_BASE=http://hub.internal:8080
export WS_NODE_HUB_GRANT_KEY=<base64url ML-DSA-65 verifying key>
cargo run -p ws-node
```

Against a local hub for development:

```sh
export DATABASE_URL=postgres://whitespace:whitespace@localhost:54320/ws_node
export WS_NODE_DIR=.node/storage
export WS_NODE_HUB_BASE=http://127.0.0.1:8080
export WS_NODE_HUB_GRANT_KEY=<the hub's grant key, as ws-api --print-grant-key prints it>
cargo run -p ws-node
```

`WS_NODE_HUB_BASE` is a plain `http://` URL. The delist poll uses plain HTTP because delist pages are signed: a local proxy in front of the node reaches a hub behind TLS, and no security property depends on it ([section 13](../../docs/protocol/storage-http.md#13-the-reference-provider)).

## The identity key

At its first start the node generates an ML-DSA-65 identity key and stores its 32-byte seed in the `node.identity_key` table of its Postgres database. Every later start reads the same seed. The provider id is the key id of the identity key's verifying half, computed the same way every other key id in the protocol is. `GET /provider` serves it.

Whoever can read the node's database can derive the signing key and sign as the node. Losing the database loses more than the identity. The database also holds the record of every stored object and the tie to the storage directory, so with a fresh database the node refuses to start on the old directory: the bytes stay on disk, but the node can neither serve nor adopt them. It needs an empty directory then, generates a new key, and the hub does not know the new provider id. Back up the database with the directory.

To see the provider id before the node starts serving, or to get it for the hub's configuration:

```sh
ws-node --print-provider-id
```

It prints 64 lowercase hex digits and exits, creating the key if none exists yet. It needs only `DATABASE_URL`.

A database and directory that a previous start bound to a different provider id cannot be reused under the new key's id. The node ends its start with a message that names the conflict. Nothing migrates from an old id: start with a fresh database and directory.

## Adoption

An empty database binds to an empty directory at start. Existing unbound storage, such as one left by an older version that did not record its owner, needs validated adoption first:

```sh
ws-node --adopt-storage
```

It checks that every attached generation in the state has a file of the right size in the directory, and that every file in the directory has a record in the state. If they match, it binds them. The next start recovers as usual.

## What a stranger can reach

Only the binding's endpoints: the provider description, uploads under a hub-signed grant, leases from the hub, and object reads. No route reads settings, there is no health route, and there are no metrics. What the operator sees of the people who load media is what [section 11 of the binding](../../docs/protocol/storage-http.md#11-what-a-provider-operator-sees) lists. A proxy in front terminates TLS; no security property depends on it ([section 13](../../docs/protocol/storage-http.md#13-the-reference-provider)).

## Settings

Read once at start. `ws-node` stops with a sentence that names the setting if one is missing or wrong.

| Variable | Default | Meaning |
| --- | --- | --- |
| `DATABASE_URL` | required | Postgres URL for the provider's state |
| `WS_DATABASE_POOL_SIZE` | `10` | Maximum pool connections, 1 to 1000 |
| `WS_LOG_FORMAT` | `text` | `text` or `json` |
| `RUST_LOG` | `info` | Log filter in `tracing-subscriber` syntax |
| `WS_NODE_ADDR` | `127.0.0.1:8070` | The address to listen on |
| `WS_NODE_DIR` | required | The directory of the filesystem backend |
| `WS_NODE_HUB_BASE` | required | The hub's base URL for the delist poll, a plain `http://` URL |
| `WS_NODE_HUB_GRANT_KEY` | required | The hub grant key: an ML-DSA-65 verifying key in base64url without padding |
| `WS_NODE_RETIRED_GRANT_KEY` | none | The retired hub grant key, same encoding as above. With `WS_NODE_GRANT_KEY_ROTATED_AT`, or neither |
| `WS_NODE_GRANT_KEY_ROTATED_AT` | none | When the retired key stopped signing, seconds since the Unix epoch. Must be in the past |
| `WS_NODE_SWEEP_INTERVAL_SECS` | `300` | How often the provider sweeps, 1 to 600 |
| `WS_NODE_MAX_ACCOUNT_BYTES` | `10737418240` | The most bytes one account may store, 1 to 2^50 |
| `WS_NODE_MAX_UPLOADS` | `8` | The most uploads one account may run at once, 1 to 1024 |
| `WS_NODE_POLL_INTERVAL_SECS` | `60` | How often the provider polls for delistings, 1 to 300 |

## The state store

The plan promises one binary anyone can run. The state store still needs a Postgres server: `ws-storage` has only `PgStateStore`. An embedded state store, such as SQLite, is a later step. It removes the Postgres dependency and makes the node closer to "one binary".

Rejected: an embedded store in this change. It needs a second `StateStore` implementation, its migrations and its tests, and it changes what a provider runs on. The node works with what `ws-storage` has today, and an embedded store replaces only the state: the directory, the backend, the protocol and the HTTP binding stay the same.

## Decisions

- **A binary of its own, not a mode of `ws-api`.** The node runs no hub API, no module, no media pipeline: it only serves the storage binding. An operator runs it without the hub's keys, secrets or configuration. Rejected: a flag on the hub binary, which would link the hub's modules and keys into every node.
- **Hub grant keys from configuration, not from certificates.** Section 13 of the binding says the provider takes them from configuration today. Reading the hub key certificates is a later step that changes `ws-storage`'s key source. Rejected: reading certificates in this change, which needs a client for the hub's directory endpoint and a cache of the certificates, and changes what every provider does.
- **Not in `HOSTILE_CRATES`.** The binary reads settings and hands every byte from a stranger to `ws-storage-http`, which is in the list. The binary itself parses no byte from a stranger: it reads only environment variables and starts the adapter. Rejected: adding it, which would put the panic lints on code that only reads settings.
- **The identity key table belongs to the node binary, not to `ws-storage`.** The hosted provider has no identity key and gets its provider id from settings. Only the node uses it, so it owns the migration (the `node` schema). Rejected: putting it in `ws-storage`, which would add a table every hosted provider ignores and would couple a library to a feature only one binary needs.
- **Encrypting the key at rest is a known gap.** The seed sits in a Postgres column readable by anyone who can query the database. Encryption at rest with a passphrase or a key file is a later step.

## Not here yet

Each is a later change: `ws-conformance`; the connect flow by which an account names its node, and any hub change (the hub still answers `unsupported_location` for another location); reading hub key certificates in place of configured keys; an embedded state store; S3; HTTP/2; TLS; limits per address; a container image or a systemd unit; the app's footprint screen; encrypting the identity key at rest.

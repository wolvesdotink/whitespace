# ws-node

A self-hostable Whitespace storage provider: one binary that serves the [storage protocol's HTTP binding](../../docs/protocol/storage-http.md) for one hub, over a directory and a Postgres database of its own. It holds no hub key that signs anything: it only verifies.

## Running

Against a local hub:

```sh
export DATABASE_URL=postgres://${USER}:${PASSWORD}@localhost:5432/ws_node
export WS_NODE_DIR=.node/storage
export WS_NODE_HUB_BASE=http://127.0.0.1:8080
export WS_NODE_HUB_GRANT_KEY=<the hub's grant key, as ws-api --print-grant-key prints it>
cargo run -p ws-node
```

| Command | What it does |
| --- | --- |
| `ws-node` | Serves until SIGINT or SIGTERM. Binds an empty database to an empty directory at the first start |
| `ws-node --print-provider-id` | Prints the provider id, 64 lowercase hex digits, for the hub's configuration. Needs only `DATABASE_URL`, and makes the identity key if there is none |
| `ws-node --connect <hub root key id> <account id> <https base URL>` | Records that the node serves this account, and prints the connect code. See "Serving an account". Needs only `DATABASE_URL` |
| `ws-node --adopt-storage` | Binds a database and a directory that hold objects but record no owner. Refuses unless each has a match of the right size in the other. The node then serves the accounts the database names |

The node serves the endpoints of the binding and nothing else: no route reads settings, health or metrics. [Section 11](../../docs/protocol/storage-http.md#11-what-a-provider-operator-sees) lists what its operator sees of the people who load media. A proxy in front terminates TLS, and a local proxy reaches a hub behind TLS for the delist poll: delist pages are signed, so no security property depends on it ([section 13](../../docs/protocol/storage-http.md#13-the-reference-provider)).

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

## Serving an account

A node takes uploads and leases only for accounts its operator connected. It refuses any other with `account_not_served`.

```sh
ws-node --connect <hub root key id> <account id> https://node.example.org
```

- The two ids are lowercase hex, 64 and 32 digits. The URL is the node's public address: `https`, a DNS name, port 443, at most 255 bytes, no slash at the end.
- The code goes to standard output, and until when it is good, 60 minutes, to standard error. The account's owner pastes the code in the app.
- Run it beside the serving node: the next request finds the account, without a restart. Running it again is safe and prints a fresh code, for a new address too. The hub takes only a code issued later than the last one it took, by the node's clock in whole seconds: if it says `expired`, check that clock and run the command again.
- The first run fixes the hub root key id for good. A node serves one hub, so a later run with another id is refused. Copy the id, do not type it.
- After an upgrade from a version without this command, restart the node before you run it. The first start or command of the new version records every account the node holds objects, leases or uploads for at that moment, so their renewals go on.

## The identity key

The first start makes an ML-DSA-65 key and stores its seed in the table `node.identity_key`. The provider id is the key id of its verifying key.

- Whoever reads the database can sign as the node. The seed is not encrypted at rest.
- Back up the database with the directory. The database also holds the record of every object, so a node with a fresh database refuses the old directory. It then needs an empty directory, and the hub does not know its new provider id.
- A database and a directory bound to another provider id stay bound to it: the start fails and names the conflict.

## Decisions

- **A binary of its own.** An operator runs it without the hub's keys, secrets or configuration. Rejected: a mode of `ws-api`, which would link the hub's modules and keys into every node.
- **Postgres holds the state.** `ws-storage` has one state store, `PgStateStore`. Rejected for now: an embedded store, which would make the node one binary to run, but needs a second implementation with its migrations and tests.
- **The hub's grant keys come from settings.** Rejected for now: the hub's key certificates, which need a client for the directory endpoint and a cache, and change what every provider does.
- **The identity key's table belongs to this binary.** Rejected: `ws-storage`, where the hosted provider, whose id comes from settings, would carry a table it ignores.
- **The served accounts too, and the node asks on every request.** `ws-storage` asks through a trait, and the hub's own provider, which serves every account, sets none. Rejected: a table in `ws-storage`, which the hub would carry and ignore, and a set read at start, which needs a restart for each account.
- **An upgraded node keeps serving the accounts it holds something for.** Rejected: an empty table, with which the node would refuse their renewals and delete their media.
- **The rule for the address comes from `ws-fetch`,** where the hub applies it. Rejected: a second copy, which could accept an address the hub refuses.
- **Not in `HOSTILE_CRATES`.** The binary hands each byte from a stranger to `ws-storage-http`, which is in the list. Rejected: adding it, which would put the panic lints on code that reads only settings.

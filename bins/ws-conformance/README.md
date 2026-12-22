# ws-conformance

Checks a storage provider against the [HTTP binding of the storage protocol](../../docs/protocol/storage-http.md), over HTTP only, and names the section behind each result. It speaks plain HTTP, not HTTPS: the provider under test is on a local address or behind a tunnel.

## Running it

The suite signs with a hub grant key (ML-DSA-65) of its own, which the provider must trust for the run. `WS_CONFORMANCE_SEED`, 64 hex digits, makes the key repeatable. Without it the suite makes a random key and prints the verification key.

```sh
# Set the seed for a repeatable key.
export WS_CONFORMANCE_SEED=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef

# Print the verification key to configure in the provider.
cargo run -p ws-conformance -- --print-key

# Run the suite against a local provider.
cargo run -p ws-conformance -- http://127.0.0.1:3010
```

Every grant and lease names the account `01010101010101010101010101010101`, which belongs to nobody. A provider that serves only chosen accounts must serve it for the run.

Never run it against a provider that serves real accounts: whoever holds the suite's key can upload and lease there. Remove the key from the provider's configuration after the run.

### Against a ws-node

A `ws-node` takes grant keys only from the hub it is connected to, for good. So the suite plays that hub, for a node with an empty database and an empty directory that you throw away after the run. A node that is connected to a real hub cannot be tested this way, and cannot be made to trust the suite's key.

```sh
# 1. The suite's hub, on 127.0.0.1. It needs the seed and prints its root key id.
cargo run -p ws-conformance -- --hub 8081

# 2. The node, with its own DATABASE_URL and WS_NODE_DIR.
WS_NODE_HUB_BASE=http://127.0.0.1:8081 cargo run -p ws-node

# 3. Beside it, with the same DATABASE_URL. The node logs "learned hub key certificates".
cargo run -p ws-node -- --connect <hub root key id> 01010101010101010101010101010101 https://node.example.org

# 4. The run, with the same seed.
cargo run -p ws-conformance -- http://127.0.0.1:8070
```

The suite's hub has no delist list, so the node also logs failed delist polls. Its certificate holds for one day.

## What a run leaves behind

One object of 5,000 bytes under the six-hour upload hold, a lease of one hour on it and on an absent content id, and a record of each grant for about 20 minutes. The provider's sweep removes them.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | every check passed |
| 1 | at least one check failed |
| 2 | the suite could not run (bad arguments, unreachable provider, bad seed) |

## Checks

| Check | Section |
|---|---|
| provider description | 3.2, 3.3 |
| upload under a valid grant | 5 |
| second upload of the same bytes converges | 5 |
| upload refused: wrong signer | 5.3, 9 |
| upload refused: expired grant | 5.3, 9 |
| upload refused: body longer than grant size | 5.4, 9 |
| upload refused: body shorter than grant size | 5.4, 9 |
| upload refused: hash mismatch | 5.4, 9 |
| upload refused: wrong provider | 5.3, 9 |
| download returns the uploaded bytes | 8 |
| download headers | 8.3 |
| HEAD gives the headers of the GET | 8.1 |
| range: bytes=first-last | 8.2, 8.3 |
| range: bytes=first- | 8.2, 8.3 |
| range: suffix bytes=-N | 8.2, 8.3 |
| range: unsatisfiable | 8.2 |
| conditional: If-None-Match | 8, 8.1, 3.4 |
| conditional: If-Match | 8, 9 |
| not found: never uploaded | 8.4 |
| malformed content id in path | 8.1, 9 |
| lease batch for uploaded object | 6, 6.3 |
| lease batch for absent object | 6, 6.3 |
| CORS preflight on upload | 3.4 |
| CORS preflight on object | 3.4 |
| CORS headers on answers | 3.4 |
| unknown path | 9 |
| unknown protocol version | 3.3, 9 |

## A failure line

```
upload refused: wrong signer (5.3, 9): FAILED -- expected 403, got 204 No Content
```

## Not checked

Lease and story expiry, the sweep and delisting need control over the provider's clock or its delist list. The abuse limits of section 10 need many connections, and the size limit needs an object of 4 GiB.

## Decisions

- **The seed comes from an environment variable.** Whoever reads the seed can upload while the provider trusts the key. Rejected: an argument, which stands in the shell history and the process list, and a key file, which needs a format and a step that makes it.
- **The suite plays the hub of a `ws-node`.** The node learns the suite's key the way it learns a real hub's. Rejected: a setting of the node for a second trusted key, which a real node could be left with.
- **One fixed account, which the operator connects.** Rejected: an argument, with which the suite could upload and lease in the name of a real account.
- **The suite reads the provider id from the description.** Rejected: an argument, which the operator would have to look up and could get wrong.

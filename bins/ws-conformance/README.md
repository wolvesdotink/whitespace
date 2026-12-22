# ws-conformance

Conformance suite for the Whitespace storage protocol HTTP binding (`docs/protocol/storage-http.md`). It runs a list of checks against a storage provider's base URL and reports each as passed or failed with the section of the binding it holds to. The plan names it in phase 5: "`ws-conformance` tests any implementation of the protocol, ours included. It runs in CI."

The suite touches the provider only over HTTP. It speaks plain HTTP only, not HTTPS, for a provider under test on a local address or behind a tunnel.

## Running it

The suite holds its own hub grant signing key (ML-DSA-65). Set the environment variable `WS_CONFORMANCE_SEED` to 64 hex digits for a repeatable key; without it, the suite generates a random key and prints the verification key first. The provider under test must trust the suite's verification key for the run. The key is for a provider under test, and the operator removes it from the provider's configuration after the run.

```sh
# Set the seed for a repeatable key.
export WS_CONFORMANCE_SEED=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef

# Print the verification key to configure in the provider.
cargo run -p ws-conformance -- --print-key

# Run the suite against a local provider.
cargo run -p ws-conformance -- http://127.0.0.1:3010
```

A provider under test must not be one that serves real accounts while it trusts the suite's key. The suite uploads objects, sends leases and reads back what it uploaded; a production provider that trusts the suite's key would accept those uploads and leases as legitimate.

## What a run leaves behind

A run leaves at the provider: one object of 5,000 bytes under the upload hold, the grant records of each upload, and a lease on an absent content id. The upload hold is 21,600 seconds, six hours (storage protocol sections 10.3 and 10.4); the object stops being served 300 seconds of clock skew after that. The lease on the absent content id keeps a retain until for one hour (3,600 seconds, the suite's lease lifetime) plus 300 seconds of clock skew. A grant record stays until the provider clock reaches the grant's expires at plus 300 seconds; the suite's grants last 900 seconds, so a record persists for about 20 minutes after a run. The provider's sweep then removes it.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | every check passed |
| 1 | at least one check failed |
| 2 | the suite could not run (bad arguments, unreachable provider, bad seed) |

## Checks

Each check is a small function. Its name and the binding section it holds to appear in the output.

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

## Later checks

These need control over the provider's clock or the delist list, or many connections, and are not in this step:

- Lease and story expiry, deletion of bytes, the sweep (storage protocol section 10.4).
- Delisting and what a download in flight does when its object is delisted (section 7, 8.3).
- Abuse limits of section 10 (they would need many connections).
- Uploads at the size limits (the provider's max object size, 4 GiB).

## Decisions

- **The seed comes from an environment variable, not an argument.** `WS_CONFORMANCE_SEED` avoids the shell history and the process list, where a seed on the command line would appear. The seed signs uploads the provider accepts; anyone who reads it can upload under the suite's key while the provider trusts it. Rejected: a seed on the command line (`--seed`), which stands in the shell history and the process list. Rejected: a key file on disk, which needs a path argument and a file format, and generating the file in a separate step.
- **The suite reads the provider id from the description.** The binary fetches the provider description before it runs the checks, to learn which provider id the provider claims. A check then verifies that the description is well formed (section 3.2). Rejected: a command-line flag for the provider id, which the operator would have to look up and could get wrong.

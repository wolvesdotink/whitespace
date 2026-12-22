# ws-conformance

Conformance suite for the Whitespace storage protocol HTTP binding (`docs/protocol/storage-http.md`). It runs a list of checks against a storage provider's base URL and reports each as passed or failed with the section of the binding it holds to. The plan names it in phase 5: "`ws-conformance` tests any implementation of the protocol, ours included. It runs in CI."

## Running it

The suite holds its own hub grant signing key. Pass a 64-character hex seed with `--seed` to get a repeatable key; without one, a random key is generated for the run. The provider under test must trust the suite's verification key for the run.

```sh
# Print the verification key to configure in the provider.
cargo run -p ws-conformance -- --seed 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef --print-key

# Run the suite against a local provider.
cargo run -p ws-conformance -- http://127.0.0.1:3010 --seed 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
```

A provider under test must not be one that serves real accounts while it trusts the suite's key. The suite uploads objects, sends leases and reads back what it uploaded; a production provider that trusts the suite's key would accept those uploads and leases as legitimate.

## Checks

Each check is a small function. Its name and the binding section it holds to appear in the output.

| Check | Section |
|---|---|
| provider description | 3.2 |
| description versions ascending | 3.3 |
| upload under a valid grant | 5 |
| second upload of the same bytes converges | 5 |
| upload refused: wrong signer | 5.3, 9 |
| upload refused: expired grant | 5.3, 9 |
| upload refused: body longer than grant size | 5.4, 9 |
| upload refused: body shorter than grant size | 5.4, 9 |
| upload refused: hash mismatch | 5.4, 9 |
| upload refused: content id in path differs from grant | 5.3, 9 |
| download returns the uploaded bytes | 8 |
| download headers | 8.3 |
| HEAD gives the headers of the GET | 8.1 |
| range: bytes=first-last | 8.2 |
| range: bytes=first- | 8.2 |
| range: suffix bytes=-N | 8.2 |
| range: unsatisfiable | 8.2 |
| conditional: If-None-Match | 8 |
| conditional: If-Match | 8, 9 |
| not found: never uploaded | 8.4 |
| not found: malformed content id | 8.4 |
| lease batch for uploaded object | 6 |
| lease batch for absent object | 6 |
| CORS preflight on upload | 3.4 |
| CORS preflight on object (Range) | 3.4 |
| CORS headers on object read | 3.4 |
| unknown path | 9 |
| unknown protocol version | 3.3, 9 |

## A failure line

```
upload refused: wrong signer (5.3, 9): FAILED -- expected: 403, got: 200
```

## Later checks

These need control over the provider's clock or the delist list, or many connections, and are not in this step:

- Lease and story expiry, deletion of bytes, the sweep (sections 7, 17 of the storage protocol).
- Delisting and what a download in flight does when its object is delisted (section 7, 8.3).
- Abuse limits of section 10 (they would need many connections).
- Uploads at the size limits (the provider's max object size, 4 GiB).

## Decisions

- **The suite holds its own key from a seed.** The operator passes a 64-character hex seed to `--seed`, and the same seed always gives the same key pair. Without `--seed`, a random key is generated. `--print-key` prints the verification key in hex. Rejected: a key file on disk, which needs a path argument and a file format, and generating the file in a separate step, which is two commands instead of one flag.
- **The suite reads the provider id from the description.** The binary fetches the provider description before it runs the checks, to learn which provider id the provider claims. A check then verifies that the description is well formed (section 3.2). Rejected: a command-line flag for the provider id, which the operator would have to look up and could get wrong.
- **Not in HOSTILE_CRATES.** The crate reads HTTP answers from the provider under test. It does not use those answers for any security decision: a wrong answer makes a check fail, not an action on data. The crate does not run as a service, does not hold secrets beyond the grant key seed the operator passed, and does not write to the provider's storage. The hostile-input lints are for crates that protect data from bytes a stranger sends, and this crate protects nothing. Rejected: adding it to HOSTILE_CRATES, which would require the lint block and the restrictions of `clippy.toml` on a crate that is a test tool.

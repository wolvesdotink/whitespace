# Fuzzing

[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets for the parsers that read bytes from strangers:

| Target | What it reads |
| --- | --- |
| `avif` | Photos that come as AVIF, and what the AV1 encoder in its own process answers, by `ws-imaging`. A double stands for the AV1 decoder |
| `backup` | The key, the index and the parts of a message backup, and the messages in it, by `ws-protocol` |
| `directory` | Hub key certificates, key standings, root key statements, provider entries, stored revocations and sealed exports, by `ws-protocol` |
| `identity` | Device and MLS key certificates, revocations, sign-outs, deletions, receiving keys, root key changes, key shares, openers and the requests for them, approval codes, the sign-in with an opener at a dishonest hub, signed requests and query strings, by `ws-protocol` |
| `image` | Photos, by `ws-imaging` |
| `mls` | Key packages, the start of a group, commits, leaves and messages, as the hub reads them with `ws-mls` |
| `post` | Posts, stories and comments, by `ws-protocol` |
| `qr` | Pictures of a camera with a QR code, by `ws-qr` |
| `storage` | Manifests and upload grants, by `ws-protocol` |
| `video` | MP4 and QuickTime files, by `ws-video` |

The first inputs come from the vectors and fixtures of the tests (`src/seeds.rs`), and the MLS messages are made anew. `run.sh` writes them, builds the targets with the versions of the root `Cargo.lock` and runs them. The CI workflow `fuzz.yml` does this once a week.

```sh
fuzz/run.sh 300        # each target for 300 seconds
fuzz/run.sh 300 post   # one target
RUSTC_BOOTSTRAP=1 cargo fuzz run --target x86_64-unknown-linux-gnu post fuzz/artifacts/post/<file>   # a finding again
```

A finding is a security problem until somebody knows better: [SECURITY.md](../SECURITY.md) says how to report it. Its input stays out of the public log, issues and pull requests until the fix is out. The fix comes with a test that holds the input.

## Decisions

- **`storage`, `identity`, `directory` and `backup` sign each input,** because the parser runs behind the signature. That costs most of its speed. Rejected: a build of `ws-crypto` that skips the check, one wrong flag away from a hub that accepts everything.
- **An `mls` message is refused at its signature,** since no input can hold a right one. So what follows the signature is not covered; the tests of `ws-mls` cover it with real messages.
- **The inputs a run found are not kept for the next.** Rejected: a cache of them, in which a finding would lie open.

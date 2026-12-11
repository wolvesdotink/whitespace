# Storage protocol test vectors

`storage-v1.json` holds the test vectors for version 1 of the storage protocol. Section 18 of [docs/protocol/storage.md](../../../../docs/protocol/storage.md) explains the file and how an independent implementation uses it.

The file is generated from fixed key seeds with deterministic ML-DSA signing, so generating it again gives the same bytes. The test `tests/vectors.rs` fails when the committed file differs from what the generator produces. After a deliberate format change, regenerate it with:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test vectors
```

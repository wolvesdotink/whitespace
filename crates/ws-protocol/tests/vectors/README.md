# Protocol test vectors

`storage-v1.json` holds the test vectors for version 1 of the storage protocol. Section 19 of [docs/protocol/storage.md](../../../../docs/protocol/storage.md) explains the file and how an independent implementation uses it.

`identity-v1.json` holds the test vectors for version 1 of the identity protocol. Section 17 of [docs/protocol/identity.md](../../../../docs/protocol/identity.md) explains it.

`posts-v1.json` holds the test vectors for version 1 of the posts protocol: posts, the hub's publication records, and texts for the two text rules. Section 19 of [docs/protocol/posts.md](../../../../docs/protocol/posts.md) explains it.

All three files are generated from fixed key seeds with deterministic ML-DSA signing, so generating them again gives the same bytes. The tests `tests/vectors.rs`, `tests/identity_vectors.rs` and `tests/post_vectors.rs` fail when a committed file differs from what its generator produces. After a deliberate format change, regenerate them with:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test vectors --test identity_vectors --test post_vectors
```

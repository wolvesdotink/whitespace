# Protocol test vectors

`storage-v1.json` holds the test vectors for version 1 of the storage protocol. Section 19 of [docs/protocol/storage.md](../../../../docs/protocol/storage.md) explains the file and how an independent implementation uses it.

`identity-v1.json` holds the test vectors for version 1 of the identity protocol. Section 17 of [docs/protocol/identity.md](../../../../docs/protocol/identity.md) explains it.

`identity-export-v1.json` holds a stored sealed account export with the test-only keys that open it, for an independent implementation of the opener of section 10.9 of the identity protocol. Section 17 of the identity protocol explains it. Sealing draws a fresh encapsulation and fresh nonces, so its sealed bytes are stored rather than regenerated: `tests/identity_export_vectors.rs` keeps them while they still open as the file's cases say, and writes new ones only when its fixed inputs changed.

`identity-key-sharing-v1.json` holds the test vectors for section 20 of the identity protocol: receiving keys, and shares of an organisation's keys. Sealing a share is randomized too, so `tests/key_sharing_vectors.rs` keeps the stored shares while they give the outcomes it intends.

`identity-openers-v1.json` holds the test vectors for section 21 of the identity protocol: what the secret of an opener gives, lists of openers, the requests for them, and what a device that signs in accepts and refuses from a hub that may lie. `tests/opener_vectors.rs` keeps the stored shares in the same way.

`identity-approval-v1.json` holds the test vectors for section 22 of the identity protocol: the codes, the sealed messages and the six digits of an approval in each direction. `tests/approval_vectors.rs` keeps the stored messages in the same way.

`identity-earlier-backups-v1.json` holds the test vectors for section 21.8 of the identity protocol: the backup keys of earlier root keys, sealed for the current one. `tests/earlier_backup_vectors.rs` keeps the stored bytes in the same way.

`identity-phrase-v1.json` holds the test vectors for the recovery phrase of section 6.1 of the identity protocol. Section 17 there explains it. It is written by hand from published BIP-39 vectors, and the unit tests of `ws-ffi` check it.

`posts-v1.json` holds the test vectors for version 1 of the posts protocol: posts, the hub's publication records, and texts for the two text rules. Section 19 of [docs/protocol/posts.md](../../../../docs/protocol/posts.md) explains it.

`comments-v1.json` holds the test vectors for version 1 of the comments protocol: comments as the hub receives them, and comment records as a viewer verifies them. Section 15 of [docs/protocol/comments.md](../../../../docs/protocol/comments.md) explains it.

`collaborations-v1.json` holds the test vectors for version 1 of the collaborations protocol: signatures under the terms of a collaboration as the other side verifies them, and the figures of a part as the hub signs them. Section 14 of [docs/protocol/collaborations.md](../../../../docs/protocol/collaborations.md) explains it.

`stories-v1.json` holds the test vectors for version 1 of the stories protocol: stories and their publication records as a viewer verifies them, before and after their end. Section 13 of [docs/protocol/stories.md](../../../../docs/protocol/stories.md) explains it.

`storage-http-v1.json` holds the test vectors for the bodies and headers of the HTTP binding of the storage protocol, and for the signed delist page of section 16 of the storage protocol, whose cases need the cursor of a request. Section 12 of [docs/protocol/storage-http.md](../../../../docs/protocol/storage-http.md) explains it.

`directory-v1.json` holds the test vectors for version 1 of the key directory: hub key certificates and the keyring, key standing answers, root key statements, root key changes and pinning, provider entries, and the signer standing that post verification resolves from them. Section 17 of [docs/protocol/directory.md](../../../../docs/protocol/directory.md) explains it.

`messaging-v1.json` holds the test vectors for version 1 of the messaging protocol: the MLS key certificate, the plaintext of each type of message, the commitment with the hub's tag, and the seal of an attachment. Section 16 of [docs/protocol/messaging.md](../../../../docs/protocol/messaging.md) explains it. The test `tests/messaging_vectors.rs` checks it.

`messaging-backup-v1.json` holds the test vectors for the backup key of section 11.2 of the messaging protocol: the root key and the backup key that one phrase gives, and the statement that names the backup key. The test `tests/backup_key_vectors.rs` checks it.

`messaging-backup-contents-v1.json` holds the test vectors for sections 11.3 and 11.4 of the messaging protocol: the signed and the sealed index of a backup, and its parts. The test `tests/backup_vectors.rs` checks it. Its seals hold randomness, and the generator keeps those it finds.

The files other than `identity-export-v1.json`, `identity-key-sharing-v1.json`, `identity-openers-v1.json`, `identity-approval-v1.json`, `identity-earlier-backups-v1.json`, `messaging-backup-contents-v1.json` and `identity-phrase-v1.json` are generated from fixed key seeds with deterministic ML-DSA signing, so generating them again gives the same bytes. The tests `tests/vectors.rs`, `tests/identity_vectors.rs`, `tests/post_vectors.rs`, `tests/comment_vectors.rs`, `tests/terms_vectors.rs`, `tests/story_vectors.rs`, `tests/http_vectors.rs`, `tests/directory_vectors.rs`, `tests/messaging_vectors.rs`, `tests/backup_key_vectors.rs` and `tests/backup_vectors.rs` fail when a committed file differs from what its generator produces. After a deliberate format change, regenerate them with:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test vectors --test identity_vectors --test identity_export_vectors --test key_sharing_vectors --test opener_vectors --test earlier_backup_vectors --test approval_vectors --test post_vectors --test comment_vectors --test terms_vectors --test story_vectors --test http_vectors --test directory_vectors --test messaging_vectors --test backup_key_vectors --test backup_vectors
```

# Test vectors

`hpke-mlkem1024-hkdfsha384-aes256gcm.json` is one HPKE test vector for the KEM, KDF and AEAD of our MLS suite: ML-KEM-1024 (`0x0042`), HKDF-SHA384 (`0x0002`) and AES-256-GCM (`0x0002`).

Source: `test-vectors.json` in https://github.com/hpkewg/hpke-pq at commit `11b5b9541e9976fc9ce25902011d20dacc089066` (2026-07-06), the entry with those three identifiers. The same vector is printed in section A.3 of draft-ietf-hpke-pq-05: https://datatracker.ietf.org/doc/html/draft-ietf-hpke-pq-05. The repository holds contributions to the IETF and falls under the IETF Trust Legal Provisions. Code components in them are under the Revised BSD License.

What we kept: `mode`, the three identifiers, `info`, `ikmR`, `skRm`, `pkRm`, `enc`, the first of the ten entries in `encryptions` and all five `exports`. What we dropped: `ikmE`, `shared_secret`, `suite_id`, `key`, `base_nonce`, `exporter_secret` and the other nine encryptions. The provider API that OpenMLS uses exposes neither the intermediate values nor the HPKE context, so the test cannot check them.

To rebuild the file:

```sh
python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
v = [x for x in d if (x["kem_id"], x["kdf_id"], x["aead_id"]) == (0x42, 2, 2)][0]
keep = ["mode", "kem_id", "kdf_id", "aead_id", "info", "ikmR", "skRm", "pkRm", "enc", "encryptions", "exports"]
out = {k: v[k] for k in keep}
out["encryptions"] = v["encryptions"][:1]
json.dump(out, open(sys.argv[2], "w"), indent=2)
open(sys.argv[2], "a").write("\n")
' test-vectors.json hpke-mlkem1024-hkdfsha384-aes256gcm.json
```

`passive-client-mlkem1024-mldsa87.json` is a group in our MLS suite `0x0022` as one member, `bob`, reads it. It has the content of the "passive client" vectors of the MLS working group (https://github.com/mlswg/mls-implementations), which have none for this suite: the key package and its two private keys, the welcome and the tree, then for each epoch the commit, the `epoch_authenticator`, the members and the messages. The five epochs are an add, an update, a second add, an update by another member and a removal. The leaves carry the certificate of section 5.2 of [docs/protocol/messaging.md](../../../../docs/protocol/messaging.md), so `devices` holds the device keys. We made it with OpenMLS, and the test `tests/passive_client.rs` reads it with OpenMLS and our checks of certificates. The keys in it are for this file only.

`passive_client.py` reads the same file without OpenMLS, libcrux or any code of ours. We wrote it from RFC 9420 and draft-ietf-hpke-pq. OpenSSL does ML-KEM-1024 and ML-DSA-87, and the Python package `cryptography` AES-256-GCM. It checks each signature, the tree hash, the parent hashes, the keys of each path, the confirmation and membership tags and the authenticator of each epoch, and decrypts each message. It does not check our certificates. Nothing runs it in CI, since the file does not change. Run it after making a new file. It needs OpenSSL 3.5 or later:

```sh
WS_MLS_WRITE_VECTORS=1 cargo test -p ws-mls passive_client   # only after a deliberate change of the format
python3 crates/ws-mls/tests/vectors/passive_client.py
```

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

# Whitespace staff requests, version 1

The people who run the platform are staff, not accounts (see "Administration and moderation" in [docs/PLAN.md](../PLAN.md)). A staff member signs every request to the hub with a staff key. This document says how, so that a client can be written from it. It builds on section 10 of [the identity protocol](identity.md) and changes only what is listed here. The key words MUST and MAY are used as in that document.

## 1. Staff ids and keys

A staff id is 16 bytes that the hub draws from a secure random source when it enrols a staff member. On the wire it is 32 lowercase hex digits.

A staff key is an ML-DSA-65 key pair. The hub records its verifying key in the encoding of identity section 7.5: the tag byte `0x31` followed by the 1952-byte FIPS 204 public key. In a setting or a JSON body the encoded key is base64url without padding. Its key id is the BLAKE3 hash of the encoded key, as for every key.

## 2. Signing a request

A staff request is signed exactly as identity section 10 says for an account's request, with two differences:

- The account field of the canonical form (identity section 10.3) and of the signature header block (identity section 10.5) holds the staff id.
- The signature is ML-DSA-65 over the canonical form with the context `whitespace/staff/v1/api-request`, not `whitespace/identity/v1/api-request`.

The audience, the time, the nonce, the method, the path, the canonical query, the body hash and the `Whitespace-Signature` header are those of identity section 10. The client follows identity section 10.7.

The context keeps the two kinds of request apart at the signature level. A signature over a request made for an account never verifies as a staff request, and the reverse, also when one key is both an account's device key and a staff key, and also when the two canonical forms are the same bytes.

## 3. Verifying a request

The hub:

1. Parses the signature header (identity section 10.5).
2. Looks up the staff key by the key id the block names. It uses only a key whose record and whose staff member are not revoked.
3. Performs steps 1 to 7 of identity section 10.6 with that key, for that key's staff id, under the staff context.
4. Performs the atomic step of identity section 11 against its replay records and replay clock for staff keys, which are its own and not those of account keys. Step 3 of section 11 checks that the key and its staff member are still not revoked. In the same atomic step the hub checks that the staff member holds the permission the route requires, if it requires one.

A revocation of a key or of a staff member is ordered against step 4 as identity section 11 orders a device revocation: every request is accepted before the revocation is recorded, or not at all.

## 4. Refusals

The hub answers with a problem whose `code` is one of these:

| Code | Status | When |
|---|---|---|
| `not_staff` | 401 | Any failure of steps 1 to 3 other than the time window: no or a malformed header, an unknown or revoked key, a revoked staff member, the wrong staff id, a signature that does not verify |
| `not_yet_valid` | 401 | Step 6 of identity section 10.6 |
| `expired` | 401 | Step 7 of identity section 10.6, or step 2 of identity section 11 |
| `replayed` | 401 | Step 4 of identity section 11 |
| `missing_permission` | 403 | The staff member holds no role with the permission the route requires |

`not_staff` is one answer for every reason, so the answer does not tell whether a key or a staff id belongs to staff. Only a request whose signature verified with a current staff key gets one of the other codes.

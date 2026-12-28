# ws-shield

Asks Shield whether it knows a picture. Shield is the list of known pictures of child abuse that Project Arachnid of the Canadian Centre for Child Protection keeps. Why this list, and what a match does: [decision 0010](../../docs/decisions/0010-known-images.md).

`Shield` is a `ModerationScanner` (`crates/ws-core/src/known_images.rs`). `ws-api` makes one if `WS_SHIELD_USER` and `WS_SHIELD_PASSWORD` are set, and nothing asks Shield without them. The [media module](../modules/media/README.md#known-pictures) decides when it asks, and asks again when it got no answer.

## What goes out

One request for each fingerprint, and a picture has one to four, a second one if it has [plain edges](../ws-imaging/README.md#fingerprints) and twice as many if parts of it are transparent: `POST https://shield.projectarachnid.com/v1/pdq/` with the operator's access as HTTP Basic and the body `{"hashes": ["<the 32 bytes in base64>"]}`. No picture, no content id, no account and no address. Shield sees the hub's own address and when it asks.

## What an answer means

Status 200 with `{"scanned_hashes": {"<the same base64>": <what it says>}}`:

| It says | Means |
|---|---|
| `null`, or a `classification` of `no-known-match` | Shield does not know the picture |
| Any other `classification` that is a word | A match, with this word as its category. Shield says that more categories may come. `match_type` says whether it is `exact` |
| Anything else: another status, another form, no word about the fingerprint, more than 16 KiB, nothing within ten seconds | No answer. The picture waits, and the media module asks again. A warning in the hub's log says why, without the fingerprint and without Shield's words |

## Decisions

- **What we do not understand is no answer.** The picture waits, and after an hour the operator hears of it (`deploy/watch.sh`). Rejected: to take it as "not known", which would switch the check off without a word on the day Shield changes its form.
- **One fingerprint a request.** Then an error is about this picture alone. Rejected: many at once, which saves requests that a small hub does not have.
- **The host is a constant.** Rejected: a setting, with which a typing error sends fingerprints and the password somewhere else.
- **Half of the access stops the start**, and so does the access on a hub without hosted storage. Rejected: a warning, which leaves the operator in the belief that somebody looks.
- **Written here, on the client of `ws-fetch`.** Rejected: Shield's own kit for Rust. It brings a second HTTP client, and refuses a whole answer that holds a category it does not know.

## Not verified

No test sends anything to Shield. The form is the one of its public kits for [Python](https://github.com/CdnCentreForChildProtection/arachnid-shield-sdk-python) and [Rust](https://github.com/CdnCentreForChildProtection/arachnid-shield-sdk-rust), read on 23 December 2026. They differ in one point: only the kit for Python says that a picture without a match can be `null`, so both forms count. Nobody has confirmed that Shield speaks TLS 1.3, which the hub asks for. An operator who switches it on sees both in the hub's log: a warning for each picture that waits.

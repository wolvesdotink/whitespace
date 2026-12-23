# ws-s3

A client for one S3-compatible bucket, for the bucket backend of [ws-storage](../ws-storage/README.md). It holds the operations that the backend needs and no other: write, read a range, delete and list objects, multipart uploads, and the question whether the bucket keeps versions.

## Use

`Bucket::new(url, region, credentials)` takes the URL of the bucket itself, so it does not matter whether a service puts the bucket's name into the host or into the path. The URL comes from the operator's settings: `https`, or `http` to a loopback address. It may lead into a private network, see `OperatorClient` in [ws-fetch](../ws-fetch/README.md). `Credentials` are never printed, and no error holds a setting, a header or a text of the service beyond its error code.

## What a caller can rely on

- `Error::NoSuchKey` means that the bucket answered and has no such object. A missing bucket, a status 404 without the code and every other failure is another error. The backend forgets objects that are missing, so it must never take an outage for one.
- A list is whole or an error.
- A call that is safe to repeat is tried up to three times. `begin` and `put_new` are tried once: a second try could leave a second upload, or find the object of the first.
- `complete` looks for the object before it fails, because the service may have made it without saying so.
- Every request carries the SHA-256 of its body, so the bucket refuses bytes that changed on the way.

A service may ignore `If-None-Match` and write over an object. `put_new` cannot tell; its caller must try it out.

## Tests

The feature `testing` holds `Double`, a bucket in memory behind a real connection. It computes each signature again from the bytes of the request and fails on demand. Only tests turn the feature on (`crates/ws-app/tests/module_boundaries.rs`). The signatures are also compared with the examples of the S3 API reference.

## Decisions

| Chosen | Rejected, and why |
| --- | --- |
| Hand-written requests and signatures | `object_store`: it brings `reqwest`, a second HTTP client, and its own retries hide the unclear answers that `complete` must settle. `aws-sdk-s3`: about a dozen more crates and a runtime of its own |
| A reader for elements and text, with a limit on depth | `quick-xml`: one more crate that reads bytes from outside, for four kinds of answers |
| The length of an object from the answer to a range | `HEAD`: its answer has no body, so a missing object and a missing bucket look the same |
| Buckets that offer TLS 1.3 | TLS 1.2 beside it: the bucket holds people's photos, and only 1.3 has the key exchange that docs/PLAN.md asks for |

## Not verified

The double is our reading of the S3 API. No test has asked a real service.

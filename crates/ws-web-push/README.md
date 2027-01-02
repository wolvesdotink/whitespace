# ws-web-push

The sender of web pushes: a `PushProvider` (`crates/ws-core/src/push.rs`) that wakes a browser through its maker's push service, and an Android phone through the server of a UnifiedPush distributor ([decision 0020](../../docs/decisions/0020-android-push-without-google.md)). `ws-worker` sends with it and `ws-api` checks endpoints with it when `WS_WEB_PUSH_KEY` is set (see the settings table of the [root README](../../README.md#run-the-api-and-the-worker)); without it, the hub refuses registrations. The [notifications module](../modules/notifications/README.md) decides whom to wake and when, and says what the push services learn.

Each push is one `POST` (RFC 8030), to a browser without a body, through `Fetcher::push` of [`ws-fetch`](../ws-fetch/README.md) and its rules. The headers are the same for every push, apart from the signature: the service keeps the wake-up for 14 days, delivers it to a phone that sleeps, and lets it replace one that still waits.

## The key

`WS_WEB_PUSH_KEY` is the private key of an ES256 key pair, the application server key of RFC 8292. A browser gives the hub an endpoint bound to its public half, and the push service refuses a push signed by another key. The algorithm is classical because the standard fixes it, which [the plan](../../docs/PLAN.md#cryptography) allows for push services. A distributor gets the same public half with its registration. The key signs nothing but this: a person who breaks it can wake a browser whose endpoint they also know, and nothing more.

A new key ends every subscription made under the old one: the services answer 403, which looks like any failed push. A client therefore compares the key of its subscription with the `application_server_key` of `GET /notifications/push` when it opens, and subscribes anew when they differ.

## Which endpoints

The endpoint comes from a client and the hub calls it, so for a browser only named services are taken: `fcm.googleapis.com` (Chrome and the browsers built on it), `updates.push.services.mozilla.com` (Firefox), `web.push.apple.com` (Safari, and web apps on an iPhone) and the regional hosts of one label under `notify.windows.com` (Edge). A browser with another service cannot register until its host is added here.

## Distributors

`WebPush::for_distributors` is the second sender, for the kind `unified_push`. A distributor can have any server, also one at somebody's home, so three things differ:

- **Any host**, under the address rules of `ws-fetch`, and through its process (`WS_FETCH_SOCKET`): nothing of a stranger's server reaches the process that holds the keys, and the firewall keeps the other one off the private network.
- **Limits of its own:** 10 seconds for a push, 32 at once (`DISTRIBUTOR_FETCHES`) and 16 to one host. The notifications module sends them in a task of their own and starts fewer than 16 to one host, so a server that does not answer holds up no browser and no phone of another kind.
- **A body of 103 bytes**, because UnifiedPush wants one of 1 to 4096 bytes in the form of RFC 8291. It holds nothing: the salt and the sealed part are random, and nobody can open it. `Content-Encoding: aes128gcm` tells the server that it is no text.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which hosts | A list of the services by name | Any `https` host under the address rules of `ws-fetch`: a stranger could make the hub send requests to any site, under the hub's signature. For a distributor there is no other way, and its limits are tighter |
| The body for a distributor | Random bytes in the form of RFC 8291 | A real encryption of nothing: two more keys for each phone at the hub, and code to open it in the app, see the decision |
| ES256 | `aws-lc-rs`, which rustls already uses here | A crate for web push or for JSON Web Tokens: more dependencies for one signature over two short texts |
| A 404 | The target is gone, as a 410, however the answer is encoded | Trying again: RFC 8030 answers 404 for a subscription that expired |
| Any other refusal, a 403 too | Tried again later | Dropping the target: a wrong clock or key at the hub would delete the targets of everybody |

## Not verified

No test sends to a real push service or a real distributor. By hand, `ntfy.sh` took these pushes. Whether each of them takes TLS 1.3, which is all `ws-fetch` speaks, HTTP/1.1 and these headers shows only with a real browser.

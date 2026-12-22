# ws-phone-push

The sender of pushes to phones. So far it has `ApplePush` for iPhones, a `PushProvider` (`crates/ws-core/src/push.rs`): `ws-worker` sends with it, and `ws-api` checks device tokens with it. It is on when the `WS_APPLE_PUSH` settings are there, independently of web push; without them the hub refuses to register an iPhone. The [notifications module](../modules/notifications/README.md) decides whom to wake and when.

Nothing about the account goes out. A closed app cannot show anything by itself, so the push asks the phone to show a text. The hub sends the names of two texts of the app, `push_title` and `push_body`, always the same, and the phone puts in the app's words in its own language. So the app must have both in its `Localizable.strings`. The texts stand on locked screens: they must name neither an account nor a reason.

Apple keeps a push for 14 days for a phone that is offline, delivers it at once, and lets it replace the one before.

## Set up Apple

You need the Apple Developer Program, as Account Holder or Admin, and the app's id with the capability "Push Notifications".

1. In [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources), open "Keys" and add one. Tick "Apple Push Notifications service (APNs)" and choose "Configure". Take the environment the app needs, see step 5, and "Team Scoped", or "Topic Specific" for this app alone. [Apple's page](https://developer.apple.com/help/account/keys/create-a-private-key/) shows the steps.
2. Download the key, a file `AuthKey_<key id>.p8`. Apple gives it out once: keep a copy outside the hub. `base64 -w0 AuthKey_<key id>.p8`, on macOS `base64 -i`, prints the value of `WS_APPLE_PUSH_KEY`.
3. The key's id, 10 characters, goes into `WS_APPLE_PUSH_KEY_ID`.
4. The team id, 10 characters, stands under "Membership details" of the [account](https://developer.apple.com/account) and goes into `WS_APPLE_PUSH_TEAM_ID`. The app's bundle id goes into `WS_APPLE_PUSH_TOPIC`.
5. `WS_APPLE_PUSH_ENVIRONMENT` is `production` for an app from the App Store or TestFlight, which is the default, and `sandbox` for one that Xcode installed. A hub serves one of them.

Put the same values into `ws-api` and `ws-worker`.

## What an answer means

| Answer | The target | What to do |
|---|---|---|
| 200 | was woken | |
| 410 | goes | The app registers again when it opens |
| 403, or 400 with `BadTopic` or `TopicDisallowed` | stays | The settings are wrong, the key was revoked, or the hub's clock is off by an hour. The worker logs an error with Apple's word for it |
| 400 with `BadDeviceToken` or `DeviceTokenNotForTopic` | stays | One such error can be a bad token. If every push gives it, the environment or the topic is not the app's |
| 429 with `TooManyProviderTokenUpdates` | stays | New tokens come too often, see "The key". The worker logs an error |
| Another 429, 5xx, no answer | stays | Nothing: the notifications module tries again on its schedule |

## The key

The key signs a token (ES256) that the sender uses for 40 minutes: Apple refuses one older than an hour, and a new one within 20 minutes "on the same connection". `ws-worker` alone sends, and each worker process makes its own token and holds its own connection. So a restart or a second worker does not break the rule as Apple states it there; its table of errors names no connection. If the worker logs `TooManyProviderTokenUpdates`, run one worker, stop what restarts it, and use the key in no other program; Apple takes a new token after 20 minutes. Apple fixes the algorithm, which [the plan](../../docs/PLAN.md#cryptography) allows for push services. No key, token or address of a phone stands in a log line or an error.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The push type | `alert`, priority 10 | `background`: Apple may hold it back, and it shows nothing, so an owner would not learn of a stranger in time |
| The words | Names of texts in the app | Texts from the hub: it would have to know each phone's language, and Apple would read them |
| What ends a target | A 410 alone | Also `BadDeviceToken` and `DeviceTokenNotForTopic`, which Apple says not to retry: a wrong environment or topic at the hub gives the same answers and would delete everybody's target. The 30 tries bound what a bad token costs |
| The form of a token | Lowercase hex of whole bytes, of any length | A fixed length: Apple says not to rely on one. Capital digits: one phone could then stand under two accounts |
| The key file | Whole, in base64, in one setting | A path to a file: the web key comes in a setting too. The bare text: a file for environment variables takes one line |
| The environment | One per hub | A field per device: only developers' builds use the sandbox |
| Libraries | `aws-lc-rs`, which rustls already uses here, and `Http2Client` of [`ws-fetch`](../ws-fetch/README.md) | A client library for Apple's service or for JSON Web Tokens: more dependencies for one request and one signature |

## Sources

Read in December 2026, in Apple's documentation: [token based connection](https://developer.apple.com/documentation/usernotifications/establishing-a-token-based-connection-to-apns), [sending requests](https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns), [responses](https://developer.apple.com/documentation/usernotifications/handling-notification-responses-from-apns) and [payload](https://developer.apple.com/documentation/usernotifications/generating-a-remote-notification).

## Not verified

No test sends to Apple. Whether Apple takes these requests, and what an iPhone shows, only a real key and a real app can tell. Apple's pages do not say what a phone shows when the app lacks a text.

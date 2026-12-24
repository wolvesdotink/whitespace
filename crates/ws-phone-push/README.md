# ws-phone-push

The senders of pushes to phones: `ApplePush` for iPhones and `GooglePush` for Android phones, each a `PushProvider` (`crates/ws-core/src/push.rs`). `ws-worker` sends with them, and `ws-api` checks with them where a phone registers. Each is on when its settings are there, independently of the other and of web push; without them the hub refuses to register a phone of that kind. The [notifications module](../modules/notifications/README.md) decides whom to wake and when.

Nothing about the account goes out. A closed app cannot show anything by itself, so the push asks the phone to show a text. The hub sends the names of two texts of the app, and the phone puts in the app's words in its own language: `push_title` and `push_body` for an account that is only told of its keys, `push_news_title` and `push_news_body` for one that chose to be told of news or messages too, whatever the push is for. So the app must have all four, in `Localizable.strings` on an iPhone and in the string resources on Android. The texts stand on locked screens: they must name neither an account nor a reason.

The service keeps a push for 14 days for a phone that is offline, is asked to deliver it at once, and lets it replace the one before.

On servers set up with `deploy`, the key files go into a folder and `keys.sh pack` does the rest: [docs/deploy.md](../../docs/deploy.md#pushes-and-the-comment-reviewer).

## Set up Apple

You need the Apple Developer Program, as Account Holder or Admin, and the app's id with the capability "Push Notifications".

1. In [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources), open "Keys" and add one. Tick "Apple Push Notifications service (APNs)" and choose "Configure". Take the environment the app needs, see step 5, and "Team Scoped", or "Topic Specific" for this app alone. [Apple's page](https://developer.apple.com/help/account/keys/create-a-private-key/) shows the steps.
2. Download the key, a file `AuthKey_<key id>.p8`. Apple gives it out once: keep a copy outside the hub. `base64 -w0 AuthKey_<key id>.p8`, on macOS `base64 -i`, prints the value of `WS_APPLE_PUSH_KEY`.
3. The key's id, 10 characters, goes into `WS_APPLE_PUSH_KEY_ID`.
4. The team id, 10 characters, stands under "Membership details" of the [account](https://developer.apple.com/account) and goes into `WS_APPLE_PUSH_TEAM_ID`. The app's bundle id goes into `WS_APPLE_PUSH_TOPIC`.
5. `WS_APPLE_PUSH_ENVIRONMENT` is `production` for an app from the App Store or TestFlight, which is the default, and `sandbox` for one that Xcode installed. A hub serves one of them.

Put the same values into `ws-api` and `ws-worker`.

## Set up Google

You need a Google account that may create a project.

1. In the [Firebase console](https://console.firebase.google.com), create a project. Analytics and Gemini are optional, and the hub needs neither.
2. On the project's overview, choose "Add app" and the Android icon, enter the app's package name and choose "Register app". The file `google-services.json` that the console then offers belongs into the app's build, not into the hub. The app and the hub must use the same project.
3. Under "Settings", tab "Cloud Messaging", check that the "Firebase Cloud Messaging API" is enabled.
4. In the Google Cloud console, open ["Create service account"](https://console.cloud.google.com/iam-admin/serviceaccounts/create) and select the same project. Enter a name, choose "Create and continue", take the role "Firebase Cloud Messaging API Admin" and no other, then "Continue" and "Done".
5. Click the new account's email address, then the tab "Keys", "Add key", "Create new key", "JSON" and "Create". The browser downloads the file, and Google gives it out once: keep a copy outside the hub. If an organisation's policy forbids keys, its administrator has to [exempt the project](https://cloud.google.com/iam/docs/keys-create-delete).
6. `base64 -w0 <file>.json`, on macOS `base64 -i`, prints the value of `WS_GOOGLE_PUSH_SERVICE_ACCOUNT`. The file names the project and the account, so there is no other setting. Put it into `ws-api` and `ws-worker`.

The console also offers a key under "Settings", "Service accounts", "Generate New Private Key". The hub takes it, but that account may do far more in the project than send.

## What an answer of Apple means

| Answer | The target | What to do |
|---|---|---|
| 200 | was woken | |
| 410 | goes | The app registers again when it opens |
| 403, or 400 with `BadTopic` or `TopicDisallowed` | stays | The settings are wrong, the key was revoked, or the hub's clock is off by an hour. The worker logs an error with Apple's word for it |
| 400 with `BadDeviceToken` or `DeviceTokenNotForTopic` | stays | One such error can be a bad token. If every push gives it, the environment or the topic is not the app's |
| 429 with `TooManyProviderTokenUpdates` | stays | New tokens come too often, see "The keys". The worker logs an error |
| Another 429, 5xx, no answer | stays | Nothing: the notifications module tries again on its schedule |

## What an answer of Google means

| Answer | The target | What to do |
|---|---|---|
| 200 | was woken | |
| 404 with `UNREGISTERED` | goes | The app registers again when it opens |
| Any answer but 200 to the request for an access token | stays | A 4xx is logged as an error. With `invalid_grant`, the key was deleted or the hub's clock is wrong. After a 5xx the notifications module tries again |
| 401, 403, 404 without that word | stays | The project or the account's role is wrong, or the messaging API is off. A 401 also ends the access token, and the next push asks for another |
| 403 with `SENDER_ID_MISMATCH` | stays | The app was built for another project than the key's |
| 400 with `INVALID_ARGUMENT` | stays | One such error can be a bad id. If every push gives it, the hub and Google disagree on the form of a push |
| 429, 5xx, no answer | stays | Nothing: the notifications module tries again on its schedule |

## What the app needs for Google

The hub takes a Firebase installation id, which the app gets from `com.google.firebase:firebase-messaging` 25.1.0 or later, and Google recommends 25.1.2 or later. The manifest sets `firebase_messaging_installation_id_enabled` to `true`, the app calls `register()`, and the callback `onRegistered` hands it the id each time to send to the hub. A token from `getToken()` is a registration token: the hub refuses it. `getDevicePushTokenAsync` of `expo-notifications` gives such a token, and its version for Expo SDK 58 brings `firebase-messaging` 25.0.1, which knows no installation ids.

## The keys

Apple's key signs a token (ES256) that the sender uses for 40 minutes: Apple refuses one older than an hour, and a new one within 20 minutes "on the same connection". `ws-worker` alone sends, and each worker process makes its own token and holds its own connection. So a restart or a second worker does not break the rule as Apple states it there; its table of errors names no connection. If the worker logs `TooManyProviderTokenUpdates`, run one worker, stop what restarts it, and use the key in no other program; Apple takes a new token after 20 minutes.

Google's key signs a request (RS256) for an access token that can only send messages. Each worker process keeps its own until 5 minutes before its end. The services fix the algorithms, which [the plan](../../docs/PLAN.md#cryptography) allows. No key, token or address of a phone stands in a log line or an error.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The push type at Apple | `alert`, priority 10 | `background`: Apple may hold it back, and it shows nothing, so an owner would not learn of a stranger in time |
| The words | Names of texts in the app | Texts from the hub: it would have to know each phone's language, and Apple and Google would read them |
| What ends a target at Apple | A 410 alone | Also `BadDeviceToken` and `DeviceTokenNotForTopic`, which Apple says not to retry: a wrong environment or topic at the hub gives the same answers and would delete everybody's target. The 30 tries bound what a bad token costs |
| What ends a target at Google | A 404 with `UNREGISTERED` | Also `INVALID_ARGUMENT`, which Google counts as an invalid id if the push is valid: a mistake in the push gives it too, for every phone. A 404 alone: a wrong project gives it |
| The target at Google | The field `fid`, an installation id | The field `token`, which would also take the registration tokens that `expo-notifications` gives today: Google says of it that it will be removed, see "Sources" |
| The form of an installation id | The characters of base64url, of any length | Any text: a registration token would be stored, and every push to it would fail with nobody told. Google asks to treat an id as opaque; its library makes ids of these characters only |
| The form of a push at Google | `android` | `android_v2`, which Google recommends for timely pushes but offers as a preview "as is" |
| The way to Google | HTTP/1.1 with `HubClient` of [`ws-fetch`](../ws-fetch/README.md), a connection per request | `Http2Client`: Google's pages show HTTP/1.1 and promise no HTTP/2. The guarded fetcher: its rules are for hosts that strangers name |
| The form of a token at Apple | Lowercase hex of whole bytes, of any length | A fixed length: Apple says not to rely on one. Capital digits: one phone could then stand under two accounts |
| The key files | Whole, in base64, in one setting each | A path to a file: the web key comes in a setting too. The bare text: a file for environment variables takes one line |
| The environment at Apple | One per hub | A field per device: only developers' builds use the sandbox |
| Libraries | `aws-lc-rs`, which rustls already uses here, and the clients of `ws-fetch` | A client library for either service or for JSON Web Tokens: more dependencies for three requests and two signatures |

## Sources

Read in December 2026, in Apple's documentation: [token based connection](https://developer.apple.com/documentation/usernotifications/establishing-a-token-based-connection-to-apns), [sending requests](https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns), [responses](https://developer.apple.com/documentation/usernotifications/handling-notification-responses-from-apns) and [payload](https://developer.apple.com/documentation/usernotifications/generating-a-remote-notification).

In Google's documentation: [messages](https://firebase.google.com/docs/reference/fcm/rest/v1/projects.messages) (updated 2026-10-28), [error codes](https://firebase.google.com/docs/reference/fcm/rest/v1/ErrorCode) (2026-11-09), [managing registrations](https://firebase.google.com/docs/cloud-messaging/manage-tokens) (2026-12-18), [`AndroidConfigV2`](https://firebase.google.com/docs/cloud-messaging/send/v2-api) (2026-12-18), [access tokens](https://developers.google.com/identity/protocols/oauth2/service-account) (2026-11-19), and [the move from registration tokens to installation ids](https://firebase.google.com/docs/cloud-messaging/migrate/tokens-to-fids) (2026-12-18), which says:

> Because the `fid` (and `fids`) field only accepts FIDs and returns an error for legacy tokens, pass FIDs in `fid` / `fids` and legacy tokens in `token` / `tokens` [...]. However, because `token` and `tokens` are deprecated and will be removed in the future, you should make a follow-up backend update to switch to `fid` or `fids` once your clients have migrated.

It names no date for the removal.

## Not verified

No test sends to Apple or Google. Whether they take these requests, and what a phone shows, only a real key and a real app can tell. Apple's pages do not say what a phone shows when the app lacks a text. Google's do not say what a push to an installation of another project gets: if it were `UNREGISTERED`, a key of the wrong project would end the targets it is used on, until each app opens again. Nor do they say that its hosts speak TLS 1.3, which the hub asks for, as it already does of the same host for web push.

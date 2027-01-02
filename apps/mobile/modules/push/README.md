# The phones' side of a push

The native module `WhitespacePush`, which `src/push/nativePush.ts` calls: the permission, the address at Apple, at Google or from a distributor, and that a notification was pressed. The rules (one offer, one choice, when the hub's target starts and ends) are those of the browser, in `src/push/push.ts`; see "Being told of a sign-in" in [the app's README](../../README.md). What the hub sends stands in [ws-phone-push](../../../../crates/ws-phone-push/README.md).

The phone shows the notification itself while the app is closed, with the two texts that the hub names: `push_title` and `push_body`, or `push_news_title` and `push_news_body` for an account that chose to be told of news or messages. `app.config.js` writes them into the generated projects from the message catalogues, in English and German. An iPhone takes the phone's language, also where the person gave the app another one; Android takes the app's. A phone in a third language shows the English ones.

## Without Google

An Android phone can also be told of something through a distributor, an app that the person installs and picks ([decision 0020](../../../../docs/decisions/0020-android-push-without-google.md)). `UnifiedPush.kt` speaks [UnifiedPush for Android 3.1.0](https://codeberg.org/UnifiedPush/specifications/src/branch/main/specifications/android.md) without a library:

- `ways` lists the installed distributors and, where the phone and the build have it, Google's way. `pick` notes the chosen one and opens its link activity for a moment, so that Android lets it start its connection. Nothing registers before a press.
- `registerAtDistributor` sends a secret token and the hub's key to that app alone. The address comes back to `UnifiedPushReceiver`. Any app can call the receiver, so it takes only what names the token.
- On a push, the app shows the two sentences that it noted when it registered, in the person's language, and does not read what the push holds. Nothing of our code runs between two pushes.
- A distributor that ends the registration, or is no longer installed, leaves no address. `src/push/push.ts` ends the hub's target and the control says so, until the person picks again.

To try it on a phone: install a distributor from a shop without Google, open it once, then open "Turn on notifications". The hub needs `WS_WEB_PUSH_KEY` and reaches the distributor's server on port 443 of a public address alone.

## The builds

- **iPhone.** The entitlement `aps-environment` is `development` in the Debug configuration and `production` in Release (`ios/WhitespacePush.podspec`). A hub serves one of the two (`WS_APPLE_PUSH_ENVIRONMENT`).
- **Android.** `WS_FIREBASE_CONFIG` in the environment of the Gradle build holds the Firebase project's `google-services.json` in base64. Without it the app builds and runs, and a distributor is the only way it offers. A file for another package name fails the build. Of Firebase the app has `firebase-messaging` and what that needs, no analytics and no crash reports, and Firebase does not start before the person turned notifications on, also not on a new phone that took over the old one's data: the app is in no backup, and the note that it registered stays out of a transfer. While they are on, it notes on which days the app was opened, up to 30, and sends that to Google when it registers.

## What the owner sets up, once

Values for the hub go to both `ws-api` and `ws-worker`. Keep the two key files outside the hub: Apple and Google give each out once.

At Apple, with the Apple Developer Program:

1. [Identifiers](https://developer.apple.com/account/resources/identifiers/list), "+", "App IDs", "App": the explicit bundle id `ink.wolves.whitespace`, tick "Push Notifications", register.
2. Make the key and set `WS_APPLE_PUSH_KEY`, `WS_APPLE_PUSH_KEY_ID`, `WS_APPLE_PUSH_TEAM_ID` and `WS_APPLE_PUSH_TOPIC`: steps 1 to 4 of "Set up Apple" in [ws-phone-push](../../../../crates/ws-phone-push/README.md). Under "Configure" the environment has to be the one of the next step, or both: with another one Apple refuses every push (`BadEnvironmentKeyIdInToken`). The topic is `ink.wolves.whitespace`.
3. `WS_APPLE_PUSH_ENVIRONMENT` is `production` for TestFlight and the App Store, and `sandbox` for a Debug build from Xcode.
4. In Xcode, choose the team under "Signing & Capabilities" of the generated project. The repository names none. A free account cannot sign an app that takes pushes.

At Google:

1. [Firebase console](https://console.firebase.google.com): create a project, without Analytics.
2. "Add app", Android, package name `ink.wolves.whitespace`. Download `google-services.json` and skip the other steps the console shows. `base64 -w0 google-services.json`, on macOS `base64 -i google-services.json`, prints the value of `WS_FIREBASE_CONFIG` where the app is built.
3. Check that the "Firebase Cloud Messaging API" is on, create the service account and its key, and put it into `WS_GOOGLE_PUSH_SERVICE_ACCOUNT`: steps 3 to 6 of "Set up Google" in [ws-phone-push](../../../../crates/ws-phone-push/README.md).

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The code | A module of our own | `expo-notifications`: on Android it gives a registration token, which the hub refuses, and brings a `firebase-messaging` without installation ids. For the iPhone alone it would be a second way beside ours, with scheduling, badges and a receiver that starts with the phone, which nobody needs here |
| Where Firebase's values come from | One variable with the whole file | Four variables: four chances of a mistake. The Google Services plugin: it wants the file in the project |
| When Android starts Firebase and registers | On a press, and at each start while the person wants it | Firebase's own start (`FirebaseInitProvider`, `firebase_messaging_auto_init_enabled`): Google would learn of every phone that opens the app, and on which days before the press |
| UnifiedPush | Our own receiver and four broadcasts | The project's library `connector`: it brings Google's cryptography library Tink and a database, for a body that holds nothing |
| Who shows the notification on Android | The app | Google's services in the app's name (`firebase_messaging_notification_delegation_enabled`), the library's default |
| How Android's module hears of a press | From the activity (`PushPackage`), which runs before the JavaScript | The module's own `OnNewIntent`: Android ends an app in the background and starts it again with its old intent and then the press, before a module exists, so the press led to the feed |
| An app in front | Shows the notification too | Silence: the notice in the app comes only when the app reads the devices again |

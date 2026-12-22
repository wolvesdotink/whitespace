# The phones' side of a push

The native module `WhitespacePush`, which `src/push/nativePush.ts` calls: the permission, the address at Apple or Google, and that a notification was pressed. The rules (one offer, one choice, when the hub's target starts and ends) are those of the browser, in `src/push/push.ts`; see "Being told of a sign-in" in [the app's README](../../README.md). What the hub sends stands in [ws-phone-push](../../../../crates/ws-phone-push/README.md).

The phone shows the notification itself while the app is closed, with the texts `push_title` and `push_body`. `app.config.js` writes them into the generated projects from the message catalogues, in English and German. An iPhone takes the phone's language, also where the person gave the app another one; Android takes the app's. A phone in a third language shows the English ones.

## The builds

- **iPhone.** The entitlement `aps-environment` is `development` in the Debug configuration and `production` in Release (`ios/WhitespacePush.podspec`). A hub serves one of the two (`WS_APPLE_PUSH_ENVIRONMENT`).
- **Android.** `WS_FIREBASE_CONFIG` in the environment of the Gradle build holds the Firebase project's `google-services.json` in base64. Without it the app builds, runs, and says on the account screen that this version cannot be notified. A file for another package name fails the build. Of Firebase the app has `firebase-messaging` and what that needs, no analytics and no crash reports, and it registers nothing before the person turned notifications on.

## What the owner sets up, once

Values for the hub go to both `ws-api` and `ws-worker`. Keep the two key files outside the hub: Apple and Google give each out once.

At Apple, with the Apple Developer Program:

1. [Identifiers](https://developer.apple.com/account/resources/identifiers/list), "+", "App IDs", "App": the explicit bundle id `ink.wolves.whitespace`, tick "Push Notifications", register.
2. "Keys", "+": tick "Apple Push Notifications service (APNs)", download the `.p8` file. `base64 -i AuthKey_<key id>.p8` goes into `WS_APPLE_PUSH_KEY`, the key id into `WS_APPLE_PUSH_KEY_ID`.
3. "Membership details": the team id goes into `WS_APPLE_PUSH_TEAM_ID`. `WS_APPLE_PUSH_TOPIC` is `ink.wolves.whitespace`.
4. `WS_APPLE_PUSH_ENVIRONMENT` is `production` for TestFlight and the App Store, and `sandbox` for a Debug build from Xcode.
5. In Xcode, choose the team under "Signing & Capabilities" of the generated project. The repository names none. A free account cannot sign an app that takes pushes.

At Google:

1. [Firebase console](https://console.firebase.google.com): create a project, without Analytics.
2. "Add app", Android, package name `ink.wolves.whitespace`. Download `google-services.json` and skip the other steps the console shows. `base64 -i google-services.json` goes into `WS_FIREBASE_CONFIG` where the app is built.
3. Check that the "Firebase Cloud Messaging API" is on, create the service account and its key, and put it into `WS_GOOGLE_PUSH_SERVICE_ACCOUNT`: steps 3 to 6 of "Set up Google" in [ws-phone-push](../../../../crates/ws-phone-push/README.md).

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The code | A module of our own | `expo-notifications`: on Android it gives a registration token, which the hub refuses, and brings a `firebase-messaging` without installation ids. For the iPhone alone it would be a second way beside ours, with scheduling, badges and a receiver that starts with the phone, which nobody needs here |
| Where Firebase's values come from | One variable with the whole file | Four variables: four chances of a mistake. The Google Services plugin: it wants the file in the project |
| When Android registers | On a press, and at each start while the person wants it | Firebase's own start (`firebase_messaging_auto_init_enabled`): Google would learn of every phone that opens the app |
| Who shows the notification on Android | The app | Google's services in the app's name (`firebase_messaging_notification_delegation_enabled`), the library's default |
| How Android's module hears of a press | From the activity (`PushPackage`), which runs before the JavaScript | The module's own `OnNewIntent`: Android ends an app in the background and starts it again with its old intent and then the press, before a module exists, so the press led to the feed |
| An app in front | Shows the notification too | Silence: the notice in the app comes only when the app reads the devices again |

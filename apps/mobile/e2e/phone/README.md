# The flows on a phone

These flows drive the Android app on an emulator and the iOS app in a simulator, each against a real test hub. They show what neither [the browser suite](../README.md) nor Jest can: that the native client core loads in the app that ships, that the keys open again after the app ended, and what the keyboard of a phone is told about the 24 words.

| Flow | What it shows |
| --- | --- |
| `sign-up` | Somebody makes an account and keeps the 24 words. The app ends and starts, and the account is still there. |
| `sign-in` | The 24 words sign in on a phone that was wiped. The keyboard hears of their field as a shown password and that it may learn nothing from it: as the field opens, after an error, which gives the cursor back, with larger text and when the field is shown again. |
| `typed-words` | Somebody writes a post and makes the text of the phone larger. The post stands on the same screen, which has the new size once the keyboard came. Android ends the app behind others, and the post is still there. |
| `play-video` | Somebody finds a person and plays the video of their post to its end, in the player of the system. |
| `post-video` | Somebody picks a video of the phone's gallery with the system's choice of files and posts it. It then plays on their own page. They publish it as a story too, which plays to its end with motion turned off. A video in HEVC with a place in it is published in H.264 without the place. |
| `leave-form` | The back button and the back gesture both ask before a form with unsent text closes. Somebody stays and keeps the text, then leaves. |
| `pick-photo` | On an iPhone: somebody picks a photo with the system's picker and posts it. The app asks for no permission. The photo goes up as an AVIF, upright, and without the place and the names that the camera wrote into it. |
| `camera` | Somebody refuses the camera, then allows it and posts a photo. Android ends the app while the camera is open, and the photo still arrives. It goes up as an AVIF, which the hub takes only with nothing beside the picture. |
| `shared-link` | A link opens its page in the app, both when the app starts for it and when it is open already. |
| `message` | Two people write to each other. The app is stopped, and the words of before and a new message are there. |
| `sign-out` | Somebody signs out. The phone starts at the first screen, and the app has nothing left in its store but the key that locks it, which an iPhone has in its Keychain. |

An Android does all but `pick-photo`. An iPhone does `sign-up`, `sign-in`, `sign-out`, `pick-photo` and `message`, see [What an iPhone does not show](#what-an-iphone-does-not-show).

After each step on an Android, the app holds exactly the permissions that a person gave it in the flow. One that nobody was asked for fails the step.

## How a flow is made

A flow is a Playwright test in `flows/`, without a browser. It runs steps from `steps/`, which are files of [Maestro](https://docs.maestro.dev), and checks what Maestro cannot see. A step names the app's own sentence by its id, with `_` for the dot: `${welcome_create}` is `welcome.create`. A name in capitals is a value that the flow gives.

## Run them

`.github/workflows/phone-flows.yml` runs them each night and by hand, on both phones or one, with all flows or only those you name:

```sh
gh workflow run phone-flows.yml -f system=ios -f flows="sign-up sign-in"
```

A run that finds its app in the cache, because only flows changed, builds none. The report, with films of the steps and the phone's log for a flow that failed, is in the files `phone-flows-android-0` and `phone-flows-android-1` of the run for 7 days. On Android, all flows run on two phones, half of them on each, and flows that you name run on one. The report of the iPhone is in `phone-flows-ios`. GitHub drops a job that waited 15 minutes for a Mac: start the run again.

Here you need Rust, Postgres with `DATABASE_URL`, `aomdec` of the package `aom-tools`, Maestro, the Android SDK with an x86_64 emulator that runs, and the NDK that `scripts/build-native.sh` names. Then, from the root of the repository:

```sh
cargo build --locked -p ws-api --example test_hub
export WS_TEST_HUB_BIN=$PWD/target/debug/examples/test_hub
apps/mobile/e2e/phone/build.sh android .        # makes app.apk, and apps/mobile/android anew
adb install app.apk
pnpm --filter @whitespace/mobile test:phone sign-up
```

On a Mac with Apple silicon you need Rust, Postgres 19, `aomdec` of Homebrew's `aom`, Maestro, and Xcode with CocoaPods. Build the test hub in the same way, start one simulator, and then:

```sh
apps/mobile/e2e/phone/build.sh ios .            # makes Whitespace.app, and apps/mobile/ios anew
xcrun simctl install booted Whitespace.app
WS_PHONE=ios pnpm --filter @whitespace/mobile test:phone sign-up
```

The app is a release build for the hub at port 20080 of the phone itself, which `adb reverse` leads to the test hub. A simulator shares the address of its Mac. An Android app may use `http:` only to 127.0.0.1. The iOS app may use it only to addresses of the local network, as every build of ours from Expo's template (`NSAllowsLocalNetworking`): nothing was opened for the flows.

## Decisions

- **Maestro taps, Playwright runs.** Rejected: Detox, which needs its own code in the app it tests; Appium, a server and a driver more to pin; `adb` alone, which knows no element of the screen; and Maestro's own runner, which starts no hub and reads no property of Android.
- **No second try.** A flow that passes only on the second is a failure to look into. Only the build of the app runs again when it fails, for a download that a server refused. Nothing waits for this workflow until it has been steady for two weeks.
- **Two phones for a night.** All flows on one phone and the build of the app would take more than the 45 minutes that a night may. Rejected: one flow after another in one app without wiping it, so that a flow that fails would hide those behind it.
- **Nightly, not on a pull request.** Building the app alone takes about ten minutes, and an emulator fails for reasons of its own.
- **The image of the phone is not pinned by checksum.** `sdkmanager` compares it with the SHA-1 in Google's index, as Gradle does with the SDK in `android.yml`. Its name fixes the version of Android and not the revision.

## What they do not show

- `adb` tells Android that the app may open the links of the web address. On a phone, Android asks the web server for that (`assetlinks.json`), and no flow checks the answer.
- No flow makes or uses a passkey. The phone has Google's keeper of passkeys and no Google account, so Android only offers to use another device, and no web server at the address of the build names the app. The flows close what Android shows and go on to the 24 words.
- The camera is the emulator's, with a drawn scene.
- Maestro and `adb` put text into a field without the keys of the keyboard. So a flow checks what the keyboard is told of the field, and not what a keyboard does with it.
- The flows cannot say what happens on a phone where the app's own view for the words fails.
- An emulator has no secure hardware. The key store is Android's software one.
- The build is signed with a key that everybody has, and it is not the one from the store.

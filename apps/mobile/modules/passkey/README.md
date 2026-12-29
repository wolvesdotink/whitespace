# Passkeys on phones

The native module `WhitespacePasskey`. It shows the system's sheet for a passkey and gives the 32 bytes that the passkey's PRF makes. [Decision 0016](../../../../docs/decisions/0016-sign-in.md) says what they are for. `src/session/environment.native.ts` hands it to the session.

## Using it

Do not call the module from a screen. `nativePasskeys` of `@whitespace/crypto/passkey` wraps it, and gives the same `Passkeys` as `browserPasskeys` does in a browser, so a screen does not ask which of the two it has:

```ts
// environment.native.ts
const passkeys = nativePasskeys(
  requireNativeModule<PasskeyModule>("WhitespacePasskey"),
  passkeyHost(process.env.EXPO_PUBLIC_WEB_APP_URL),
);
```

What `create` and `open` take, give and refuse stands in ["Passkeys" of the package](../../../../packages/crypto/README.md#passkeys), and `memoryPasskeys()` takes their place in tests. Of the phones a caller has to know:

- **The secret may come late.** `create` can give `secret: null`. Then call `open` with the new id, which shows a second sheet.
- **One sheet at a time.** A second call while one is open answers `failed` on an iPhone.
- **Android can ask in a bar.** Somebody without a passkey for the app sees a small bar at the bottom of the screen, not a sheet. It stays until it is closed and lies over what is there, so a page keeps its other ways above it.
- **`close` ends the open question.** On an iPhone it is `ASAuthorizationController.cancel()`, on Android 14 and later the cancelled call takes the sheet or bar away. Below Android 14 Google's part may leave its sheet open. `nativePasskeys` answers at once in each case and drops what comes later.
- **`dismissed` has more than one cause.** An iPhone says on its sheet that no passkey fits, and tells the app only that the person closed it.
- **`unsupported`** is an iPhone before iOS 18, an Android before 9, or a phone without any password manager that takes passkeys.

## The host has to know the app

A phone gives an app the passkeys of a host only if that host names the app in a file. `deploy/setup.sh` writes both files, for links and for passkeys, from the settings in "Links that open the app" of [the store guide](../../../../docs/app-stores.md):

| Phone | File on the host | Entry |
|---|---|---|
| iPhone | `/.well-known/apple-app-site-association` | `webcredentials`, and `webcredentials:<host>` among the app's associated domains (`app.config.js`) |
| Android | `/.well-known/assetlinks.json` | `delegate_permission/common.get_login_creds` |

So on `localhost`, which a build without another address asks for, no phone gives a passkey. A test on a phone needs a host with these files.

## Google's part, on Android 13 and below

There the system has no part for passkeys, so `credentials-play-services-auth` asks Google Play services, and Google learns that this app asks for a passkey. From Android 14 on the system asks the password manager that the person chose, and this part is not used.

- **A phone without Google's services** below Android 14 gives `unsupported`, by the library's own answer that it has no provider. The screen then offers an address or a key file, as on a phone without passkeys.
- **Figures about use.** The base of Google's libraries can note each call: which it was, when, how long it took and how it ended. It hands that to Play services when they ask for it. `reportNothing` in `PasskeyModule.kt` turns this off before each use. It rests on a function whose name Google shortens, in a version that `build.gradle` fixes, so look at it with every update: a new name fails the build. One gap stays, and nobody has seen it: if Play services answered first without a configuration and then with one within the same use, that use would be noted.
- **No other sender.** The code of the new libraries holds none of Firebase, `datatransport`, analytics or an address of Google for figures. Somebody has to look again when they are updated.

## What nobody has seen yet

The module compiles. It has run on no phone, since each needs a host of our own. By hand, before anybody signs up:

- One passkey gives the same secret in the app and in the browser, on an iPhone and on Android, at creation and later. The input is the same, and each system has to turn it into the PRF's salt as WebAuthn says. No document I found promises that.
- On Android 14 and later with each password manager that we name, that the PRF comes through at all.
- That a closed sheet, a phone without passkeys and a second passkey for one account give the reasons above.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The code | A module of our own | `react-native-passkeys`: the root of every account would hang on a package of one author |
| Android's way | `androidx.credentials`, with Google's part for Android 13 and below | Google's own `play-services-fido`: it knows no other password manager |
| What Google's part brings along | The app takes its two entries for signing in with a Google account out of the manifest. The permission to ask for face or finger stays, which the library declares | Leaving the entries: nothing here uses them, and one is a service that Google's apps can start |
| Security keys on an iPhone | Not offered: the module asks for the passkeys that the phone or its password managers hold | `ASAuthorizationSecurityKeyPublicKeyCredentialProvider`: a second request beside the first, whose PRF nobody has measured. It can come with the key file's step |
| The challenge | Made here, random and thrown away | A challenge of the hub: nobody checks the signature |

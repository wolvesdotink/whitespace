# 0016: Sign-in without the 24 words

Status: accepted, 28 December 2026. The owner decided that day that the 24 words go, and that sign-in is by email, passkey and other secure forms. This record says how, and holds the owner's answers. On 29 December 2026 step 9 of section 10 is not built. It answers questions 2 to 4 of [identity, section 18](../protocol/identity.md#18-open-questions).

Marks: **[R]** read on 28 December 2026 in the platform's own documentation, source or bug tracker, **[S]** read in a secondary source only, **[code]** read in this repository at `da62907995`, or at `26aa9621d1` for what the review changed, **[?]** not checked. Nothing was tried on a device.

## Decision

An account keeps its root key and its device keys. What changes is where the root key's secret, the **root secret** of 32 bytes, lies when no device needs it. Today it is on paper. From now on the hub keeps sealed copies that it cannot open, one for each **opener** of the account.

| Way in | What it is | What it can do |
|---|---|---|
| **Passkey** | The main way. The passkey computes a secret that only its holder can get (the WebAuthn extension PRF). It opens the sealed copy | Everything the 24 words can do |
| **A device that is signed in** | It scans or shows a QR code. A passkey on it approves | Adds one device |
| **Email** | A confirmed address. It opens nothing | Brings notices. Starts the way back, which takes 14 days and gives the account a new root key |
| **Key file** | An opener for people who trust no passkey provider. Only in the settings | The same as a passkey |

Four choices differ from the order I got, or go beyond it:

1. **The hub does not check the passkey's signature at all.** The order had it decide whether the hub hands out the sealed copy. It is not needed: the secret of the PRF gives a key pair for ML-KEM-1024, and the copy is sealed to it. Whoever cannot compute the secret has 32 random bytes to guess. So no classical signature decides anything, and the hub needs no WebAuthn code, which would read bytes from strangers.
2. **A copy is sealed to a public key.** A device can then give a new root secret to all passkeys that stay, without asking for each of them. Rejected: a symmetric key from the PRF, with which every change of the root key would need every passkey at hand, also the one in a drawer.
3. **14 days for the way back by mail, not 7.** Identity section 6.4 argues for 14 days with a holiday of two weeks. The same owner has to notice the same kind of theft here. The owner confirmed it.
4. **An account allows the way back by a statement that its root key signs.** Without it, no app takes a new root key that the old one did not sign. A hub cannot invent the way back for an account that never allowed it.

## 1. What a person sees

### Signing up

| Step | Screen |
|---|---|
| 1 | "Create account", with the terms, and the invitation code if the hub asks for one, as today |
| 2 | Name and handle. The passkey carries the handle, so that the person finds it in their list of passkeys |
| 3 | The system's own sheet: face, finger or screen code. The account exists |
| 4 | "Add an email address?" with the reason: "If you lose all your devices and passkeys, it is the only way back." It can be skipped, and the settings keep a hint |

That is the shortest way: two screens, one touch, nothing to write down. An invited person types their code besides.

**May an account exist without an address?** Yes. A passkey is enough, and a person who gives no address leaves nothing at the hub that names them.

**Without a passkey?** Yes, with a confirmed address or a key file. With an address alone, the device that made the account keeps the root secret, as it does today until the words are confirmed [code]. The app says what is missing, and offers the passkey again when the device can make one.

- **On a phone** the app asks for face, finger or screen code before each act with the root secret that the phone still holds itself: showing the 24 words, turning on the backup, bringing messages back, sealing old backups anew, blocking a device, changing the address, letting in a new device, agreeing to its passkey, a new root key, deleting the account. The vault reads the storage key of that secret only as the secret is sealed or opened, and forgets it with that use. A phone without a screen lock cannot ask: the act goes on, and its page says so. A question that was cancelled, that failed or that is locked out does nothing.
- **The app asks, and the storage key is not tied to the screen lock.** For the owner to confirm. This stops somebody who holds the unlocked phone and does not know its code. It does not stop somebody who has the phone and knows its code, nor code that runs inside the app's own process, which can read the key without a question. Rejected: a key that the Android Keystore or the iOS Keychain gives out only after the question. Android makes such a key useless for good once the screen lock is turned off or reset ([KeyGenParameterSpec.Builder](https://developer.android.com/reference/android/security/keystore/KeyGenParameterSpec.Builder)) [R], and an item of the Keychain that needs a passcode goes with the passcode ([Keychain data protection](https://support.apple.com/guide/security/keychain-data-protection-secb0694df1a/web)) [R]. The phone holds the secret only as long as nothing else does, so turning off the lock would lose exactly the accounts that have no other copy.
- **In a browser** nothing protects it. The screen of such a sign-up says: "This browser keeps the key to your account without protection. Whoever uses this computer can take the account."
- **The held secret counts only while nothing else opens the account,** except for the words, a new root key and the question for an address that follows the passkey of a sign-up at once. After a reload that question asks for the passkey too. Once the hub's list has a passkey or a key file, each act asks for one of them, on a phone and in a browser, although the device still holds the secret. Rejected: for as long as the device holds it, which after some sign-ups lasts until the next start and would let an open browser act without the new passkey.
- **Blocking with it, also in a browser.** Chosen on 29 December 2026, in the owner's place. Otherwise an account with an address alone could not block a stolen phone without the words. The question names the device and says that whoever uses the browser can do this. Rejected: on phones with a screen lock only, which leaves such an account without a way to block from a browser once the words are gone.

**With none of the three?** The app does not finish the sign-up. The hub sees that there is no opener and no address, and refuses nothing: whether a person kept the file or still has the passkey, it cannot know.

### Signing in

| Situation | iPhone, Android app | Browser |
|---|---|---|
| The passkey is on this device or synced to it | "Sign in", the system's sheet, one touch | The same |
| The passkey is on a phone | Not needed | The browser's own sheet shows a QR code, the phone scans it with its camera. Needs Bluetooth on both |
| A security key | Plug in or hold to the phone, then its PIN | The same |
| No passkey here, but a phone or computer that is signed in | "Use another device" (section 3) | The same |
| A key file | "I have a key file" | The same |
| Nothing of this | "I cannot get in" (section 4) | The same |

No field asks for an address or a handle, so the screen gives away nothing about who has an account. A passkey that opens no account here gets this sentence: "This passkey belongs to no account. If you deleted the account, delete the passkey too." The passkey also carries the account id. If that account exists, the sentence is: "This passkey does not open your account any more", with the day of the last new root key if there was one. With the touch of a passkey the device also restores the messages from the backup.

### Later

Blocking a device, deleting the account, a new root key, adding or removing a passkey and changing the address each ask for one touch where the app asks for 24 typed words today. The device holds the root secret for that one statement and forgets it. One secret opens it all, and the sheet of the system does not say what for. So the app names the act on the button that opens the sheet.

### Losing a device

**"Somebody signed in to your account"** names the day and the way: with which passkey, or approved by which device. "It was somebody else" leads today to new words only, and not to that device. Afterwards it leads to one page and one touch: the device is blocked, and the root key is new, without the passkey that opened it. If the person's own device is still new, the block pauses the other one at once, and the page names the day on which the new root key is possible. A device that was approved got no root secret, so there the block is enough if it has no passkey since, and the page says so.

**What that device did.** Nothing shows this today, and the person looks through every page. Posts, comments and stories carry the key of the device that signed them, and the hub stores its key id [code]. So the page of a blocked device lists them from the day it signed in, or from a day the person picks for a device of their own that was stolen, with a way to delete each. Messages sent from it are in the conversations of the other devices. The page also links the payments since that day: whether they can be told apart by device is [?].

**Messages on a second device.** "No messages yet" is wrong where another device has some. The page then says: "Your conversations are on your other devices." With the backup on, a touch brings them. With the backup off, it says how to turn it on there first. If the only device with the messages is lost and there was no backup, it says that they are gone.

**The only owner of an organisation who lost every device.** A passkey changes nothing here. The organisation's keys are sealed to the owners' devices, not to the person's root key. The new device can block the old one, and the hub takes nothing from it any more. But it can neither post for the organisation nor end the organisation's old key without the website (identity section 20.6). The app says this today to an owner who is alone, on the page of the organisation's devices [code]. The new device has to say it too, after the sign-in, with the way over the website. Rejected: a copy of the organisation's root key sealed under a key from the owner's root secret. It would bring the organisation back, and every passkey of one owner would then open the organisation as well.

## 2. Passkeys

### How a copy is sealed

1. The device creates the passkey with the web app's host as RP ID, the account id as user id, a user verification that is required, and a PRF input that is always the same: `whitespace/identity/v1/opener`. It lists the passkeys of the account as excluded, since a provider overwrites the one it has for the same user id.
2. The 32 bytes of the PRF give an ML-KEM-1024 key pair, by `derive_key` with a label of its own, as the backup key comes from the root secret (messaging section 11.2).
3. The device seals the root secret to it in the format of a key share (identity section 20.4), with kind 3.
4. The device computes a **tag** with a second secret that it derives from the same 32 bytes: a keyed BLAKE3 hash of the hub's audience, the account id and the key id of the root key. The second secret never leaves the device.
5. The root key signs the **list of openers**: a number, and for each opener the kind, the public key, the credential id, the day, a name such as "iCloud Keychain", the tag, and the key id of the root key in the tag. An entry never changes. The hub stores the list with one share for each entry, 16 at most.

The key file holds 32 random bytes in place of those of the PRF. All of this section holds for it too. Its format is in [identity, section 21.9](../protocol/identity.md#219-the-key-file).

### How a device knows that the copy is genuine

Whoever typed the 24 words brought the root key along. Whoever touches a passkey brings only the means to open a copy, and the hub knows the public key to which copies are sealed. So it could make a root secret of its own, seal it to that key and sign a statement that this is the account's root key. The person would sign in to a false account, and seal the backup of their messages to a key of the hub. The tag prevents this, because the hub cannot compute it.

To sign in, the device asks for any passkey of this RP ID, derives the key pair and the second secret, and asks the hub for what belongs to the hash of the public key. It gets the account id, the share, the list, and the account's root key statement with the changes, as the directory shows them. Then, in this order:

1. It opens the share and derives the root key.
2. It verifies the list with that root key and finds the entry of its own public key.
3. It computes the tag over the root key that the entry names, and compares.
4. It verifies the statement and the changes as the directory protocol says. The changes have to lead from the root key in the tag to the one from the share, and the statement has to name that one. Only a root key change (type 20) counts as a step here, which the old root key signed. The way back by mail (type 29) does not: it ends every opener, so no genuine entry has a tag from before it.

**A passkey in a drawer** keeps its tag when the root key changes, since only its holder could make a new one. The changes prove the rest. A passkey made after the way back by mail names the new root key from the start.

**If one of these steps fails, the device stops.** It has sent nothing but the hash. The sentence is: "What the server sent does not fit this passkey. This device was not signed in." It offers to try again and to use another device, and no way to go on anyway.

A device that is signed in has the account's root key and compares the opened secret with that. The tag matters only where nothing is pinned yet.

What a hub that lies can still do to a device that signs in:

- Refuse, or say that there is no account.
- Hide a new root key and hand out the copy of the old one, if it kept that. The device then acts with a replaced root key, and everybody who knows of the change refuses what it signs. The hub learns no secret from this.
- Work together with somebody who once had an older root secret of the account, such as the thief of a passkey. Both can make a false change from there, which deceives every passkey whose tag names that root key or an earlier one. This is what they can do today to an app that has not seen the change (directory section 8.6). **A new root key does not end this risk.** Only a new passkey in place of the old one does, because it brings a new second secret and names the new root key. The key transparency of directory section 8.5 would end it too.

Rejected: the hub's statement alone, as the first version of this record had it. Rejected: the key id of the root key in the passkey's user id. No app can change that after a new root key, so the passkey would fit no more. Rejected: a new tag for an old passkey whenever it is touched, as the second version had it. A hub that kept the old tag can go on using it. And a device would sign lists that nobody asked it to change, also an old one that the hub handed it.

### Keeping the last way in

- **The device deletes its own root secret only after a passkey has opened the copy once.** Providers had errors in which PRF gave another value at sign-in than at creation [S]. If creation already gave the value, no second touch follows at once; the app asks for it at its next start, or whenever the passkey is needed first. Until then the secret on the device is protected as in section 1.
- **That proves one device on one day.** A later fault of the provider, or another value in another app, shows only when it happens. So the settings say so when an account has a single way in, and the list shows which passkeys never opened anything. The hub keeps that as a note of its own, with the day, from a request of the device. Rejected: a field in the signed list, for which a device would sign a list when nobody changed it.
- **No removal takes the last way in.** The app removes the last opener that has opened its copy only if there is another such opener, or a confirmed address with the way back on. In the second case, which comes with step 9 (section 10), the device keeps the root secret, as after a sign-up without a passkey. If somebody else may have the only passkey, the app first makes a new one and lets it open its copy, and then replaces the root key.
- **A new root secret never replaces the old one before the hub confirmed it.** The passkey that is touched for the change opens its new copy on the device before anything is sent. If no opener has done so, the device keeps both secrets, reads the directory (identity section 6.5, step 7), and deletes the one that lost.

**Removing one.** "I deleted it" takes the entry off the list. "Somebody else may have it" replaces the root key, because whoever held the passkey may have opened the secret before.

**A device signs a list only when the person changes something in it.** It reads the list first, verifies it, and takes none with a lower number than the highest it has seen. The number counts for one root key, as that of the backup key does (messaging section 11.2), so a thief who uses up the numbers has used them up for the old root key alone.

A new device, or one that was offline, cannot know the newest number. The hub can hand it an old list with a passkey that was removed since, or without one that was added. The device would then sign that list with the change, or seal the next root secret to the removed passkey. Three things help:

- The screen that changes the list shows every entry of it, with its name and day.
- Before a new root key the app shows what will stay, as it does with the devices (identity section 6.5, step 3), and nothing is selected.
- Every device compares a new list with the last one it saw, and its notice names each passkey that came and each that went.

**A new device** (identity section 9.7) may add an opener. It may remove none, and may not change the address or switch the way back off. The hub takes a list from it only if every entry of the list before is still there, byte for byte, and only shares for the entries that are new. Otherwise a thief with a stolen passkey account locks the owner out on the first day: by a removal, by a false tag, or by a share that does not open. The person sees until which day a device counts as new, on the page of the devices and in each sentence that says what it cannot do yet.

**What others learn.** The hub sees when each opener was made and the name of its provider. The provider stores the handle and the host with the passkey. Whether it can read them is [?].

### What a quantum computer gets

The platforms use classical cryptography around the passkey. So the rule "post-quantum only in what we build" holds, and one thing it was to protect now also hangs on others.

| Where | What is classical | What the attacker gets |
|---|---|---|
| The WebAuthn signature | ECDSA | Nothing. Nobody relies on it |
| The sealed copy at the hub, also a stolen database | Nothing. ML-KEM-1024, XChaCha20-Poly1305 | Nothing |
| Approval by QR code (section 3) | Nothing. A secret of 32 bytes in the code | Nothing |
| A passkey synced by Apple | The devices' identities in the keychain are keys on P-384, one derived from the password is on P-256 ([Apple](https://support.apple.com/guide/security/secure-keychain-syncing-sec0a319b35f/web)) [R] | **The account, also from data recorded years before,** if they have what Apple stores: Apple itself, a thief at Apple, or an authority there |
| A passkey synced by Google or a password manager | Google says "end-to-end encrypted" and names no algorithm ([Google](https://security.googleblog.com/2022/10/SecurityofPasskeysintheGooglePasswordManager.html)) [R] | Assume the same |
| A phone's passkey used by QR code | P-256, but mixed with a secret of 128 bits from the QR code ([Chromium](https://github.com/chromium/chromium/blob/main/device/fido/cable/v2_handshake.cc)) [R] | Nothing from the recorded connection alone. The account, if they saw the code too |
| A security key at USB or NFC | ECDH on P-256 between browser and key [?] | The account, if they recorded the cable or stood beside it |
| The web app's TLS certificate | Classical | Can serve a false web app, as today ([the plan](../PLAN.md#cryptography)) |

Paper had none of this. A person for whom it matters uses a security key or the key file, and no synced passkey. The plan must say so plainly (section 8).

### Who supports PRF

The provider that stores the passkey decides, more than the browser.

| Where | Value at sign-in | Value already at creation | Source |
|---|---|---|---|
| Safari | From 18, and with security keys from 26.4 | By the provider | [Safari 18](https://developer.apple.com/documentation/safari-release-notes/safari-18-release-notes), [26.4](https://developer.apple.com/documentation/safari-release-notes/safari-26_4-release-notes) [R]. Two bugs with security keys are still open in WebKit's tracker ([311099](https://bugs.webkit.org/show_bug.cgi?id=311099), [314934](https://bugs.webkit.org/show_bug.cgi?id=314934)) [R] |
| iOS app | From iOS 18, macOS 15 | The request has the field | [AuthenticationServices](https://developer.apple.com/documentation/authenticationservices/asauthorizationpublickeycredentialprfassertioninput-swift.struct) [R]. Security keys have a `prf` field too, since which version is [?] |
| iCloud Keychain | From iOS 18, macOS 15. As the phone behind a QR code it gave wrong values from 18.0 to 18.3 [S] | Yes [S] | [Corbado's measurements](https://www.corbado.com/blog/passkeys-prf-webauthn) |
| Chrome, Edge | From 116, not in a web view | By the provider | [MDN's data](https://github.com/mdn/browser-compat-data/blob/main/api/CredentialsContainer.json) [R] |
| Firefox | From 135, on macOS from 139, on Android from 149 | By the provider | Bugs [1935277](https://bugzilla.mozilla.org/show_bug.cgi?id=1935277), [1935280](https://bugzilla.mozilla.org/show_bug.cgi?id=1935280), [1958716](https://bugzilla.mozilla.org/show_bug.cgi?id=1958716) [R] |
| Android app | Credential Manager passes the request on as WebAuthn JSON. The [release notes](https://developer.android.com/jetpack/androidx/releases/credentials) name PRF for Android 13 and below only, the guide to passkeys does not name it [R] | By the provider | On Android 14 and later only by [S]. **Try this first on a phone** |
| Google Password Manager | Yes | Yes | Corbado [S] |
| Windows Hello | Windows 11 24H2 and 25H2 since February 2026. The interface has it from [version 8](https://github.com/microsoft/webauthn/blob/master/webauthn.h) [S] | Chrome and Edge 147, Firefox 148 | Corbado [S] |
| 1Password, Proton Pass, Keeper, Enpass, KeePassDX | Yes | Yes | Corbado [S] |
| Samsung Pass | Mostly | No | Corbado [S] |
| Bitwarden | On some platforms | On some | Corbado [S] |
| Dashlane, NordPass, Chrome's own store on a Mac | **No** | No | Corbado [S] |
| Security keys | With the CTAP extension `hmac-secret` | Rarely, so a second touch | [WebAuthn, 10.1.4](https://www.w3.org/TR/webauthn-3/#prf-extension) [R] |
| A phone's passkey by QR code | Chromium says yes ([blink-dev](https://groups.google.com/a/chromium.org/g/blink-dev/c/iTNOgLwD2bI)) [R], Safari's reports disagree [S] | By the phone | |

WebAuthn asks for a verified person whenever it computes the PRF, whatever the site asks for [R]. So a found security key without its PIN gives nothing.

**Where it is missing.** The app does not trust what the browser says beforehand, since that is wrong for some managers [S]. It creates the passkey, asks once more if no value came, and if none comes says: "This password manager cannot keep the key to your account. Choose another place for the passkey, use your phone or a security key, or go on with an email address." An iPhone before iOS 18 goes on the same way. Expo's modules run from iOS 16.4 [code].

### Domain and native module

- **The RP ID is the host of the web app, exactly, and it is for good.** A passkey works for its RP ID alone. If the web app moves to another host, every passkey is lost, unless the old host stays and names the new one, which helps in browsers ([related origins](https://passkeys.dev/docs/advanced/related-origins/)) [R]. The host and not the domain above it, because any other subdomain, the admin app's too, could then ask for these passkeys. The owner chose `app.whitespace.ink`. **It never changes.** In the code it is a setting of the build, `localhost` without it. A host below it, such as `admin.app.whitespace.ink`, could ask for the passkeys as well, so nothing may stand there. `docs/deploy.md` says both.
- **The phones need two files on that host.** `deploy/setup.sh` writes both already, for links [code]. New are `webcredentials` in Apple's, and `delegate_permission/common.get_login_creds` in Google's ([Android](https://developer.android.com/identity/credential-manager/prerequisites)) [R].
- **A module of our own, `apps/mobile/modules/passkey`,** beside `vault` and `push`: AuthenticationServices in Swift, `androidx.credentials` in Kotlin. Android 13 and below also needs Google's `credentials-play-services-auth` [R]. Expo has none of its own that I found [?]. Rejected: `react-native-passkeys` (MIT, 0.4.2), which can do PRF. The root of every account would hang on a package of one author, for about 250 lines.

| What runs without a domain | How |
|---|---|
| Web app on a developer's machine, browser suite in CI | RP ID `localhost`. Chromium's virtual authenticator has PRF (`hasPrf` in [the protocol](https://chromedevtools.github.io/devtools-protocol/tot/WebAuthn/)) [R] |
| Tests in Node, Jest | A double that computes the PRF from a random secret. A test proves that no build of the app holds it, as `no_binary_can_install_the_payment_double` does |
| The app in the emulator and simulator | The double in a test build. The real sheet needs a Google account or an associated domain [?], so no flow shows it |
| The real sheet on a phone | A test domain with its two files, and testers whose passkeys go when the real one comes. Apple's developer mode takes an untrusted certificate ([Apple](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.associated-domains)) [R] |

By hand on real phones, before anybody signs up: one passkey gives the same value in the app and in the browser, on iOS and on Android, at creation and later. No document I read promises this between app and browser.

## 3. Approval by a device that is signed in

It serves people whose passkey does not reach the new device: another manufacturer, a browser without PRF, no Bluetooth.

1. The new device makes its device key, and an ML-KEM-1024 key to receive the answer. It puts both into a box at the hub, sealed under a key from 32 random bytes. Then it shows a QR code with these 32 bytes and the hash of what it put there. The box is named by a hash of the bytes, takes each message once and lasts 10 minutes.
2. A signed-in phone, or a computer with a camera, scans the code, opens the box and compares the hash.
3. It says: "Sign in a new device? It can read and write everything as you." Then it asks for a passkey, opens the root secret and signs the certificate of the new key.
4. The certificate, the account id and the root key come back, sealed to the new device's ML-KEM key and under the 32 bytes. The new device compares the root key with the key directory and enrols as today. Then it shows the handle that the hub gives for the account, asks whether this is the person's, and signs out on a no. The root secret never travels. Rejected: the handle in the answer. Whoever photographed the code can write the answer, and would name the handle that the person expects.

The hub knows neither the code nor what goes through the box. It cannot put another key or another account in between. Somebody who photographs the code cannot put their own device in the place of the new one, because the hash would not fit. They can answer in place of the signed-in device, which leads to an account of theirs: the handle shows it, and the signed-in device finds the box used and says so.

**The other direction, for a computer without a camera.** The signed-in computer shows the code, and the new phone scans it. Here the code cannot hold the hash of the phone's message, so whoever photographs it could be faster than the phone. Two things stand against that. The box takes one device, and the later one hears that the code was used. And the phone shows six digits, which the person types on the computer before the touch. They come from the 32 bytes, the phone's message and a random number of the computer. The code holds the hash of that number, and the computer gives it out only once it has the phone's message. The app offers this direction only behind "This computer has no camera". Every message in each direction has a label of its own in its key, so none counts in place of another.

Decision: keep it. Somebody who signed up on a desktop computer without a camera, with a passkey that stays on it, would otherwise get no phone signed in, and that is a common way to start. Rejected: digits from the 32 bytes and the phone's message alone. Somebody who photographs the code **and** works with the hub would find a key with the same six digits in seconds. With the number of the computer they have one try in a million, for one message more.

**A passkey for the new device.** A device that was approved has no passkey that it can reach, so alone it cannot block, delete or restore messages. The app offers to make one there, at once or later. This does not go through the box:

1. The new device is enrolled, so it reads and verifies the list like any device of the account. It creates the passkey, with those of the list as excluded, and computes the key pair and the tag.
2. It signs an **opener request** (type 30) with its device key: the entry as it would stand in the list, tag and key id of the current root key included. The hub keeps one for each device, for 7 days.
3. Every signed-in device that is not paused shows: "Your device of 28 December wants a passkey. It can do everything with your account." The app verifies the request with the certificate of that device, and that it names the current root key. After a touch it seals the share, adds the entry and signs the list.
4. The new device lets the passkey open its copy once.

So neither the hub nor somebody who photographed the code can put a passkey of their own there: they have no device key of the account. This is a question of its own, because it gives more than the approval did. If nobody answers in 7 days, the device asks again with the same passkey. Rejected: a second exchange in the box. Its key would have to come from the answer of step 4, since whoever photographed the code knows the 32 bytes, both devices would have to wait for each other within the 10 minutes, and nobody could do it later.

**The approving device needs a touch.** So a thief with an unlocked phone still adds no device, as today (identity sections 6.2 and 6.4). Rejected: approval by the device's own power, as messengers do it. A minute with somebody's phone would then give a second device that reads along. An account without a passkey or key file approves with the root secret on the device, see section 1.

**What gets worse:** somebody can send a person a picture of their own code and ask them to scan it. A passkey used by QR code needs Bluetooth nearby and does not have this problem. Three things help: the code is no web address, so the phone's camera does nothing with it and only "Add a device" in our app reads it; the sentence of step 3; and the new device counts as new for 14 days. Rejected: a short code in place of the 32 bytes. The hub could try out all short codes in time, and what prevents this is either classical or a protocol of our own. The six digits above come after the 32 bytes and replace nothing.

**Reading the code** needs a decoder without telemetry. `expo-camera` uses Google's ML Kit on Android, which sends Google figures about its use ([Google's terms](https://developers.google.com/ml-kit/terms)) [R]. So the client core decodes the pictures. `crates/ws-qr` does it, a reader of our own for the one shape of code that we draw. Rejected: `rqrr`, `quircs` and the other crates that read any QR code, see [its README](../../crates/ws-qr/README.md).

## 4. The way back by mail

For somebody who lost every passkey and every device.

| When | What happens |
|---|---|
| Start | "I cannot get in", address, code from the mail. The app shows the accounts of this address by handle, and the person picks one. The device makes its device key, and the hub notes the attempt with this key |
| At once | A mail to the address and a push to every device: "Somebody asked to take over your account. If it was not you, stop it." |
| Days 1 to 14 | The account goes on as it is. Every signed-in device that is not paused, also a new one, and a page linked in each mail, can stop it. More mails and pushes on days 7 and 13, and on day 14: "You can go on now, on the device where you began." It has the link too, as one more warning for somebody who is being robbed |
| From day 14 | The person asks for a new code by mail and types it on the same device. Only now the device makes the new root secret, stores it with what it signed, and sends the last step. All old devices and openers end, so no passkey or key file from before opens the account. The device keeps the root secret as after a sign-up without a passkey (section 1), and every start leads to the step that makes one, until the person has a way in of their own. The device is new for 14 days, as every one. After 30 more days without this step the attempt lapses |

The hub takes the last step only with both: the code, and a request signed with the device key from the start. So whoever had the mailbox for one day has nothing on day 14. Whoever loses the device in between starts again. No secret of the account exists before day 14.

**A browser can lose the device key in these 14 days.** Safari deletes what a site stored if nobody opens the site for 7 days, and a private window keeps nothing. The app says so before the start and during the wait: open Whitespace once a week, in the same browser. Whoever does not has to start again. The next step would be a passkey made at the start, whose secret seals the device key, with the sealed key beside the attempt at the hub. Then the attempt hangs on something that survives the browser. It is not built: it needs a column, a route and a screen of its own, and it does not help whoever can make no passkey.

**The last step comes before the new passkey.** Between the two only this device opens the account. That is safe, because the new root key signs for the same address with the way back on: whoever loses the device in between asks again. The device stores the new root secret before it sends anything, since a hub that took the step knows no other root key, and its answer can get lost. The page of the way back then asks the hub, and finishes what the hub took. Rejected: the passkey first. The hub can still refuse the last step, and the passkey would stay in the password manager and open nothing.

**One attempt at a time.** While one runs, a second start gets a mail that says so and links the page that stops it. A thief and an owner who both have the mailbox can stop each other for ever, and this record has no answer to that.

**The page behind the link comes before the first address.** It works signed out and in any browser. On a phone the link opens the browser too, so neither Apple's file nor Android's filters name `/stop`. Rejected: opening it in the app, where the part behind the `#` passes through the system and the router, and where an app from before this page would show nothing. No hub may take addresses before its web app has this page.

**What ends an attempt:** a stop, a new root key, another address, switching the way back off, and the end of the account. The hub looks again in the step that records the new root key (identity section 9.6).

**The consent goes along.** It counts only if the current root key signed it. So each new root key signs a new one, with the same address and the same choice, in the request that brings the change. After the way back the new root key does it too, and the way back stays on. An old consent is worth nothing to anybody who knows of the new root key, also not to a hub that kept it.

**A suspended account** can do everything in this record: sign in, stop an attempt, take the way back, change passkeys, address and root key, as it can block a device and delete the account today [code]. A closed one can sign in, stop an attempt and take the way back, to read the decision and contest it. A suspension or a closing stays with the account.

**What comes back:** the handle, the profile, posts, followers, memberships. **What does not:** private messages. Their backup is sealed to the old root key, and the hub deletes it. Old posts still verify, because the statement lists the old devices as ended, as a replacement for an organisation does (identity section 20.6). As there, the hub refuses a planned change of the root key once the account has 24 changes, so that a thief cannot use up all 32. Eight stay for the way back. A new device cannot open or correct the payout account for its first 14 days, so nobody who took an account this way sends the money elsewhere before that. An organisation whose only owner this was needs its website, see "Losing a device".

**What others see:**

- On the profile for 90 days: "This account got a new key by email on 3 March. Whitespace cannot prove that it is the same person."
- In a conversation, a question before the new device gets in: "Ask them in another way whether it is them." Between two people it reads nothing before a yes. In a group the yes of one member brings the person in. Where somebody already let them in, they read what the others write, and what you write waits on your device for your own yes. Rejected: nothing readable in a group before everybody said yes. Messages are sealed for all members at once, so whoever has not answered could write nothing more there.
- For this the app has to keep the root keys of people one writes with. Today it keeps those of other persons only until it closes (directory section 8.6).

**What somebody with the mailbox can do:** wait 14 days and have the account, if nobody stops it, and speak as this person. They cannot read what was written before.

**What the hub's operator can do:** the same without mail, without waiting and without a notice, for every account that allowed the way back. The 14 days are a promise of the hub, and nothing in the signatures shows whether it kept it. What makes it visible: the old devices end, the mark on the profile and the question in conversations, for everybody whose app the hub does not lie to. An account that never allowed it is safe from this before everybody who holds its root key. One that switched it off is not safe from a hub that hides this. A person who sees the account for the first time believes the hub today too (directory section 8.4). The key transparency of directory section 8.5 would close this, and it becomes more important with this record.

**Cases that stay lost:**

- Somebody has the person's only device, unlocked, and the person has no opener: the thief stops every attempt. The other way round, a thief with the mailbox would win over an owner who objects. That one is more frequent, since a synced passkey survives a lost phone.
- **The mailbox lies open on the same stolen phone.** The thief starts the way back there and reads the notices alone. The owner has 14 days to stop it, by signing in anywhere with a passkey.

The settings can switch the way back off, with a touch, on a device that is not new, once an opener has opened its copy. The touch is the proof, since it opens the copy at that moment. A device that still holds the root key itself needs no touch, so it can neither switch the way back off nor remove the address: until then the address is the only way in that is proven. The address gets a last mail that says so, and then serves for notices only.

Switching it on sends that address a mail too, and every change of the address or of its use shows on the other devices, as a passkey that came does. The threat is somebody who has the root key for a moment: they name their own address, or switch the way back on for a mailbox that they read, and take the account 14 days later. The page for a new root key names the address that stays and says whether it opens the way back, since the new one signs for the same. Rejected: a notice only when the way back begins, as before. By then the thief's address gets the mails, and only the devices can still stop it.

## 5. Every power of the words, and who has it afterwards

"Touch" means a passkey or the key file, on a device that is signed in.

| Power | Today | Afterwards |
|---|---|---|
| Add a device | The words, typed on it | A passkey on it, or a touch on another one (section 3) |
| Block a device | The words | Touch. A new device pauses first, as in identity section 9.7 |
| Delete the account | The words, on a device that is not new | Touch, on the same terms. A device keeps no root secret, before as after, and the touch takes the place of the words. An approved device without a passkey first needs one (section 3). After the way back 28 days pass if the person finishes on day 14, which is within the month of article 12(3) of the GDPR |
| New root key | Old and new words, two papers | Touch. The person sees the devices and openers and selects what stays. The device seals the new secret to each of these openers, and sends the change, the list, the shares, the backup key and the consent in one request. The states with two valid papers are gone |
| The 14 days of a new device, and the pause | Stand against stolen words | Stay word for word, with "passkey" for "words" |
| Turn the backup of messages on | The words, once, to sign the backup key | Touch, once |
| Bring messages back | The words, at sign-in or later | The touch of the sign-in, or one later in the settings. A device that was approved by another one first needs a passkey it can reach (section 3). A device without the earlier messages says "Your conversations are on your other devices" and how to bring them, in place of "No messages yet" (section 1) |
| Seal the backups anew after a new root key | Old and new words | The device that changes the root key does it at once. In case it stops halfway, the hub also gets the secrets of the earlier backup keys, sealed under a key from the new root secret. It hands them to the account's devices only, and deletes them when no backup is sealed to an earlier key any more. A later touch can finish. Rejected: keeping the shares of the old root secret, one for each opener, which would need a route, an end and a mark of their own |
| Message identity | Device key and MLS key | Unchanged |
| Sealed export | Device key | Unchanged |
| Organisation's main key and its shares | On owners' devices, sealed to their device keys | Unchanged, also for an owner who lost every device: see "Losing a device". The code to compare (identity section 20.5) comes from the person's root key, so after the way back it is another one and others compare again |
| Staff keys in the admin app | No words: a key in the browser, enrolled by an owner | Unchanged. A lost one is enrolled anew. The PRF could seal it one day, in a record of its own |

**What only the words could still do on 29 December 2026** [code], read at `d48f3399aa`. Step 9 needs an answer to each:

- **Keep an account that was made without passkeys.** The app leads such a sign-up straight to the words. It hides the key file as long as the device holds the root secret and nothing else opens the account. Whether a sign-up may offer one is open: the owner's answer below is "only in the settings".
- **Remove the last opener.** The app asks for the words, because another opener is not there and nothing puts the root secret back on the device.
- **Sign in again on a device that signed out with the only copy of the root secret.** The device keeps the secret, and can only show it as words.
- **Make a new root key with a secret that the device holds itself.** The app hands it to the core as words.
- **Leave the only passkey behind.** New words take its place, and it signs once more. Without them another opener has to be there first. A password manager keeps one passkey for each account, so that one lies in another manager, on a security key or in a key file.
- **Win the account back on a paused device.** Whoever took the only passkey signs in with it and pauses the other devices at once. A paused device may still make a new root key, but add no opener first. With new words it leaves the taken passkey behind.
- **Act on a device that is signed in when every opener is gone,** for example deleted in the password manager. The page of the way back opens only on a device without an account.
- **Block a device, bring messages back and seal the backups anew on a device that holds the root secret itself.** These pages never use that secret. Without an opener they ask for the words.
- **Open the root secret without the hub.** The words are the secret itself. An opener opens a copy that only the hub hands out.

## 6. Thieves, before and after

| Who | Today | Afterwards | |
|---|---|---|---|
| Finds the paper with the words | Everything | There is none | Better |
| A false web page, or a false helper who asks for the secret | Everything, once the words are typed | A passkey answers only its own host. What remains is the QR code of section 3 and the code from a mail, which starts 14 days | Better |
| Phone, locked | Nothing | Nothing | |
| Phone, unlocked, code not known | Acts as the person until blocked. Adds, blocks, deletes nothing | The same, and can start the way back if the mailbox is on it | **Worse** |
| Phone and its screen code: a thief who watched, or a partner at home | As the row above | **Everything, at once,** because the code opens the passkeys, and answers the question before an act with the root secret that the phone still holds (section 1). An iPhone with Stolen Device Protection asks for the face away from familiar places ([Apple](https://support.apple.com/en-us/120340)) [R] | **Much worse** |
| Mailbox | Nothing | The account after 14 days, if nobody objects. No old messages | **Worse** |
| Apple or Google account | Nothing | Nothing without a screen code or PIN of one of the devices ([Apple](https://support.apple.com/en-us/102195), Google) [R]. With it, what stolen words give today: a new device, and the rest after 14 days | **Worse** |
| Somebody with whom the person shares an Apple or Google account | Nothing | **Reads and writes everything, at once.** The passkey syncs to their phone too, and opens with their own screen code. What a new device may not do, such as deleting the account or a new root key, after 14 days | **Much worse** |
| A family computer with one login for all | Acts as the person while the app is signed in there | Everything, if a passkey is stored there: its question is the login that all know. Also without a passkey, if the account was made there (section 1) | **Much worse** |
| Parents, a school or an employer who manage the device or the mailbox | What they see on the screen | Everything, if they can set a new screen code. With the mailbox, the account after 14 days. They can also delete passkeys, and block an account that way | **Worse** |
| Finds a security key | There was none | Nothing without its PIN. With it, what stolen words give today | |
| The hub | No root secret, no message. Can lie to a first contact | The same, thanks to the tag of section 2, and section 4 for accounts that allowed the way back. It can read the address of everybody who gave one. It keeps sealed copies, also those it should have deleted: a passkey that leaks later opens old backups with them | **Worse** |
| A false build of the web app | Takes the words when somebody types them | Takes the root secret at the next touch, and people touch more often than they type 24 words. Without any touch, if the browser still holds the secret: before the passkey opened its copy once, or for an account without a passkey | **Worse** |

Against the rows with a screen code, a shared account and a managed device, only an opener that is not on the phone helps: a security key or the key file as the only one. The settings say this in one sentence, and a page leads there (step 17). The screen for the address asks for one that no school or employer manages.

## 7. The email address

| Question | Answer |
|---|---|
| Where | In the identity module, one row for each account, at most one address. Sealed under a key of the hub that lies beside its other keys, not in the database. For the search, a keyed hash beside it. So a stolen database or backup shows no address |
| Who reads it | The hub, to send. The mail provider. The person, also on a new device, but not on one that somebody blocked: the address names the mailbox to break into next. No screen for staff and no log shows it, nor the hash for the search |
| When the way back goes on or off, or the address goes | The address gets a notice, and the other devices show one. If somebody then asks for a way back, the mail says that the address opens none |
| Several accounts with one address | Allowed. So the hub never has to say "already in use" |
| Change | Touch, on a device that is not new, then a code to the new address. The root key signs the change (type 28, section 8), and the hub checks that before it stores the address. The old one gets a notice, without a way to undo it, and the other devices show one |
| Does the hub tell strangers who has an account | No. "I cannot get in" always answers "If an account has this address, a mail is on its way", after the same work. If there is none, for example because it was deleted, a mail goes out too: "No account has this address. If you had one, it was deleted or has another address." So only the mailbox learns it. It goes out once a day for an address at most, and the hub keeps the keyed hash of the address for that day. These mails have a ceiling of their own, so that nobody uses up the one for the real codes with invented addresses |
| Mails | Code, no account with this address, this address opens no way back, new device, new root key, way back, its last step open, way back taken, stopped or over, way back switched on or off, address changed, address removed, account deleted, new bank account for the money. Plain text in the language the person had, no picture, no tracking. Only the page that stops the way back is linked, and it stops nothing without a press |
| Limits | Codes have 8 digits, hold 10 minutes and 5 tries. A code for one purpose never counts for another. Somebody who did not sign in gets 3 an hour and 10 a day for each address, an account 3 an hour and 5 a day, whatever the address. The two counts are apart, so nobody can use up the codes that a person asks for on their own device. A ceiling for the whole hub, which `check.sh` reports. Notices are not under it, or a flood of codes would keep the one about a thief from its owner. An account gets at most 20 of them a day about devices and keys, and 10 about its way back going on or off. Another address and a removed one have no number, since each needs a code before: a thief who makes noise first must not hide them |
| What a stranger can still do | Ask 10 times a day for somebody's address. The person gets up to 10 mails, and cannot begin a way back before a day has passed since the first. An attempt that has begun gets a count of its own, for its device key, so nobody can hold up its last step |
| Deletion | At once with the account. The last notice keeps it for up to an hour |
| What the texts say | None names an account, because the provider and whoever holds the mailbox read them. A code says what it is for, and that nobody from Whitespace ever asks for it |
| Export | In the person's own file, with the day it was confirmed |
| An order of an authority | **Gets the address.** 0009 says "nothing" there today. § 22 [TDDDG](https://www.gesetze-im-internet.de/ttdsg/__22.html) governs it [R]. For the lawyer: whether anything else follows from holding it |
| Texts to change | `0009` section 6, `deploy.md` ("The hub holds no ... email address"), `legal-texts.md`, `data-export-and-deletion.md`, and `app-stores.md`, where the email address becomes linked data |

**How the mails go out.** `ws-worker` hands them to one provider over SMTP, on a port other than 25 and 465, which Hetzner blocks on new cloud servers ([FAQ](https://docs.hetzner.com/cloud/servers/faq/)) [R], and never without TLS ([`ws-mail`](../../crates/ws-mail/README.md)). They wait in Postgres until the provider took them: a code for its 10 minutes, a notice for three days, the last one for an hour. The provider learns the addresses and needs a contract (article 28 GDPR). SMTP is classical: whoever breaks it live reads a code and can start 14 days. Without the setting for a provider, a hub offers no addresses, and passkeys work as before.

**What the hub counts by.** It counts the requests of an account for that account, not for the address. Rejected: a count for the address that all accounts share. Somebody with an account of their own could use it up for a stranger's address, and that person would get no code. The price is that many accounts can send many mails to one address, up to the ceiling.

**A code somebody else asked for ends none.** The next code that an account asks for ends its last one. The next one for an address that nobody signed for does not, because a stranger could otherwise end the code that a person is just typing.

## 8. What changes in the protocol

| Document | Change |
|---|---|
| Identity 6.1 | The BIP-39 format goes. The root secret is the seed of the root key, and never shown |
| Identity 6.2 to 6.5 | Written anew: openers, sign-in, the table of who wins, a new root key without paper |
| Type code 27, **openers** | Signed by the root key, ML-DSA-87, context `whitespace/identity/v1/openers`. The audience, the account, a number that counts for one root key, and the entries of section 2 with their tags. The number keeps a device from going back behind a list it has seen, and no more |
| Key share, kind 3 | A person's root secret, sealed to an opener. An organisation's share is checked against a root key that the recipient knows. At a sign-in nothing is known, so the checks of section 2 come after opening |
| Type code 28, **recovery consent** | Signed by the root key, context `whitespace/identity/v1/recovery-consent`: the audience, the account, a number, and one of three states: no address, an address for notices only, an address with the way back. The last two hold a hash of the address, over exactly the bytes that the person sent, with a salt of 32 random bytes. The number goes up over all three, so an old way back never beats a later "no address". It counts only under the account's current root key. The salt lies in the sealed row of the address and never in the statement, because the directory shows the statement after a way back, and people could otherwise guess addresses against it. So the hash ties the consent to the address for the hub that checks it, and for the person's own devices, which read both. It proves nothing to others, and stops no hub that lies |
| Type code 29, **root key recovery** | Signed by the new root key, context `whitespace/identity/v1/root-key-recovery`. The payload of type 24 and the consent. One rule is turned round: type 24 asks that at least one listed key goes on, and here none may. All that no earlier change ended are listed, as ended, and the new device gets its certificate from the new root key in the same request. A type of its own, so that nothing for organisations counts for a person |
| Type code 30, **opener request** | Signed by a device key, ML-DSA-65, context `whitespace/identity/v1/opener-request`: the audience, the account, one entry of the list, signed at. It adds nothing by itself: only the list counts |
| Root key change, type 20 | Its bytes stay. The request also carries the backup key statement, the new openers and their shares, the consent if there is an address, and the sealed secrets of earlier backup keys |
| Derivations | `whitespace/identity/v1/opener-key` from the PRF to ML-KEM, `.../opener-tag` from the PRF to the key of the tag, `.../approval-box` and one `.../approval-key` for each message and direction from the QR code, `.../approval-digits` for the six digits, `.../earlier-backups` from the root secret |
| Identity 9.7 | New devices: remove no opener, change no address, leave the way back on. A list from one has to hold every entry of the list before, byte for byte, and brings shares for the new entries only |
| Directory 8.6, 8.7 | "A person. Never a question." becomes: only with a consent of the root key before it, and never silently |
| Messaging 11.2 to 11.5 | "The phrase" becomes "the root secret". Not a byte changes |
| Vectors | `identity-phrase-v1.json` goes. `identity-v1.json`, `identity-key-sharing-v1.json` and `directory-v1.json` grow. A new file holds PRF outputs with their key pairs and tags, and the cases a sign-in has to refuse: a share with a root secret of the hub's own, with a true list, a false one and none; changes that lead elsewhere; a way back among them; an entry with a changed tag. The false change that a hub makes together with somebody who holds an older root secret passes, and a vector says so, so that nobody takes it for prevented |

What holds as before: the hub never gets the root secret, each request is signed by the device key, the core stays free of telemetry, and no property depends on TLS except in a browser.

The plan needs new sentences in "Cryptography" (what is ruled out, the row for Argon2id, which nothing uses), in "Messaging", in "Staff and roles", where it calls passkeys "not post-quantum", and in "What nobody has built yet".

## 9. What goes

Nobody has an account. So there is no second path and no migration. 119 files name the words in one of their forms [code]: 54 in `apps/mobile`, 20 in `packages/crypto`, 25 in `crates` and `bins`, and mostly documents for the rest.

| Goes | In its place |
|---|---|
| `crates/ws-ffi/src/phrase.rs`, `third_party/bip39`, its licence notice, the functions in `ws-native` | Openers, key shares of kind 3 |
| Of `packages/crypto/src/phrase.ts` and `backupPhrase.ts` the parts with words, about a quarter | `openers.ts`, `passkey.ts`. The rest stays under other names: the change of the root key, blocking a device, the list of devices and sealing the backups anew |
| `onboarding/KeepPhrase`, `PhraseField`, `SignIn`, `heldWords` and their pages, and of `devices/ReplaceWords` the parts with paper | The screens of sections 1 to 4. The page for a new root key by a passkey or a key file stays |
| `POST /identity/account-lookups`, which only the words use | Nothing |
| About 100 sentences about the words in each language | Fewer new ones. No "PRF", "WebAuthn" or "root key" in any of them |
| Phone flows `sign-up`, `sign-in` and the steps that type words | The same with the double, and later sign-in by approval |
| Part 4 and question 4 of `docs/crypto-review.md` | Openers and the way back. This is the part to review most carefully |

What stays, although it looks like a part of the words [code]: `onboarding/Confirm`, the confirmation of some forty screens, and `PhraseKeyboardModule.kt` with `SecretKeyboard`, which also stands around the code of a report without an account and the connect code of a photo computer. Both get names without "phrase" or "onboarding". `SwitcherModule` and `useHiddenInSwitcher` had only the words to hide. They now hide the QR code of section 3 and the code from a mail.

## 10. The order of building

Two authors: **C** for core and hub, **S** for the screens and native code. Each step passes alone, and the app works after each: the words stay until step 9. The numbers are names, and "Needs" gives the order. Lines are source without tests, estimated.

| Step | Who | What | Lines | Needs |
|---|---|---|---|---|
| 1 | C | Openers with their tags, key share of kind 3 and the checks of a sign-in, in `ws-protocol` and `ws-ffi`. The opener request. Vectors, the forged share and the changed entry among them | 700 | |
| 2 | S | `passkey.ts` for browsers, the double, its guard test | 400 | |
| 3 | S | Native module `passkey`, the two files on the host. `setup.sh` refuses a host below the app's | 500 | |
| 4 | C | Hub: list, shares, opener requests and the note of the first opening, stored, handed out, exported, deleted. What a new device may not change, with a test for a removed entry, a changed one and a replaced share. The root key change takes them along, with the earlier backup secrets | 700 | 1 |
| 5 | S | Sign-up and sign-in with a passkey, beside the words. On phones once step 3 is there | 700 | 2, 4 |
| 6 | S | Touch for blocking, deleting and a new root key, with the choice of what stays. "It was somebody else" on one page. The list of passkeys, and the last way in | 700 | 5 |
| 6a | S | Touch for the backups: turning on, bringing back, sealing anew. The sentence on a second device without messages. The vault reads the key of the root secret only when needed, behind the phone's lock | 500 | 3, 6 |
| 6b | C, S | What a device did: a read of the account's own posts, comments and stories by the key that signed them, and the list on the page of a blocked device | 400 | 6 |
| 10 | C | Consent and recovery in protocol and directory | 600 | 1 |
| 7 | C | Hub: mail sender, queue, address with codes, limits and the consent | 750 | 4, 10 |
| 8 | S | Address, in three parts. First the core, where the consent goes into the root key change of step 6. Then the page in the settings with its texts. Then the question after the sign-up and the notice after a change of the root key. Until step 12 the app signs for notices only | 1,230 | 6, 7 |
| 9 | S | **The words go,** with core, screens, texts and flows. Identity 6 anew. Not before a passkey has opened an account on a real iPhone and a real Android phone. The last passkey may then go in exchange for an address with the way back on, see below. **To decide here:** what an open browser does unasked while it still holds the root secret and the account has no passkey and no key file. Until this step whoever sits there can read the words. Afterwards they still can block the other devices, bring messages back, let in a device, agree to its passkey, make the first passkey their own, change the address, and delete the account by typing its handle. So blocking gives them nothing that the rest does not give already, and a rule for blocking alone would not help | 200, minus 3,000 | 3, 6, 6a, 8, 12, 15b |
| 11 | C | Hub: the 14 days. 11a: beginning, stopping, the notices. 11b: finishing. It takes the certificate of the new device in the same transaction as the recovery, or an account could stand without a device and never come back again | 650 | 7 |
| 12 | S | First the page behind the link of the mails. Then the way back, the mark on the profile and in short beside each post, comment and story, the question in conversations and on the page of an organisation's members, where a member who came back gets no key before a yes. What an old device of the account says after a way back. The switch for the way back, on for a new address and off only once an opener has opened its copy. The page of the address says what it is for, and before somebody switches the way back off or removes the address, what still opens the account | 850 | 8, 11 |
| 13 | C | Approval: box at the hub, core, decoder for QR codes | 650 | 1 |
| 14 | S | Approval: screens on both sides, the opener request and its question | 600 | 6, 13 |
| 15 | S | Key file, as identity section 21.9 defines it: settings, sign-in and each question that blocks, deletes, adds or removes | 300 | 6 |
| 15b | S | The key file on the page for a new root key, beside the passkey. Without it somebody whose only way in is a key file could never replace a stolen key | 50 | 15 |
| 16 | C | Plan, crypto review, 0009, texts for law, stores and operation | texts | 12, 14, 15 |
| 17 | S | The page "Keep your key off your phone", see below. Before the opening | 250 | 15b |

Side by side: 1 with 2 and 3, 4 with 3, 10 and 7 with 5 to 6a, 11 with 8, 13 with 12.

**Why step 9 waits for step 12.** Without the words, a person without a passkey has an address, and it brings them back only once the way back is there. Until 29 December 2026 the table had it the other way round. Rejected: step 9 first. A sign-up could then end with an account that only one device opens.

**Why the switch waits for step 12.** While the way back does not exist, a switch for it would promise something that is not there. Rejected: to sign for the way back from step 8 on and to say so later. The statement would then allow something that the person never read about. Nobody is asked about an address from before: no hub took one while the way back was missing. Rejected: a question to everybody whose address is for notices only. It would also reach those who switched the way back off, and again on each of their devices.

**Why the exchange waits for step 9.** The last passkey may go if a confirmed address opens the way back. For this the device takes the root key back into its record, because no opener holds it then. The hub has to check it, or a changed app could leave an account with nothing. While accounts can live on 24 words alone, the hub cannot: it does not know who has the words, so it has to take an empty list. Without the words it needs two rules, and has what they ask for: the last opener goes only while the way back is on, and the way back or its address goes only while the list holds an opener that has opened its copy. Until then the person removes the last passkey with the words, or adds another passkey or key file first. Rejected: a field in the request that says it relies on the way back. A changed app would leave it out.

**Step 17** answers the row with the screen code in section 6, for those who want it: a page that leads to an account which nothing on the phone opens. It says first what that costs. Then it asks for two key files or security keys that the phone cannot get at, each of which has opened the account once, and last for a new root key that only these two open. Removing the passkey instead is not enough: somebody may have used it already, and a hub that lies could have kept its sealed copy. The person ticks which openers lie elsewhere, because neither the app nor the hub can know it. The tick is stored nowhere. If the account has the way back on, or the app cannot look that up, the page also asks whether the phone opens the mailbox: a thief with the phone could then begin the way back and wait it out. The page never says that the phone is safe: whoever has it unlocked still reads and writes.

Until step 9 the 24 words end with that new root key too, and the page says so. Where the way back is off, the page says that nobody can bring the account back.

This was a second passkey for important changes. The page was chosen on 29 December 2026, in the owner's place. "A second key for important changes", below, says why, and when it would be worth its price.

## What the owner decided

On 28 December 2026:

| Question | Answer |
|---|---|
| How long is the way back by mail? | 14 days. Rejected: 7, which are kinder to somebody who lost everything, and take the account from somebody whose mailbox was stolen while they were away for a week |
| Which host does the web app have, for good? | `app.whitespace.ink` |
| Is a synced passkey good enough, which is only as strong as Apple's or Google's encryption and not post-quantum? | Yes, said openly, with the security key and the key file for those who want more |
| Is the way back on for everybody who gives an address? | Yes, and it can be switched off. Off by default would leave out exactly the people who need it |
| Sign in with Apple and Google? | No. They tell both companies who uses Whitespace and when, are not post-quantum, and cannot open the root secret. A passkey is as easy |
| Is there a key file? | Yes, only in the settings. It is the one way in without another company |

**The two losses the owner knows of.** The owner was told that a phone together with its screen code opens everything, and that somebody with the mailbox can take the account after the wait. The answers above came after that.

Open: **which mail provider?** One in the EU that takes SMTP and signs the contract on processing data.

## Rejected

- **The root secret at the hub, opened after a check.** The hub, a thief there or an order could open every account and every backup.
- **A password.** Argon2id slows guessing, but the hub, or whoever steals its database, could try passwords against the sealed copy without limit. People choose passwords that do not stand this, and type them into false pages. OPAQUE stops part of it and is not post-quantum.
- **The root key straight from the PRF.** Then an account has one passkey, and nobody can lock out a stolen one.
- **The hub checks the WebAuthn signature as well.** It keeps out nobody who could open the copy, and brings a parser for strangers' bytes and three classical algorithms.
- **Each phone keeps the root secret behind its lock, always.** No passkey would be needed to approve. But every lost phone would then make a new root key necessary.
- **A trusted person who helps.** The hub would learn who trusts whom, and at home the trusted person is often the one to fear. It can come later as one more opener, without a change to the rest.
- **Codes by SMS.** A phone number names a person more surely than an address, and is easier to steal.
- **A code from a mail signs in at once.** The mail provider, and everybody who gets into the mailbox, would have the account the same minute.
- **An address for every account.** The hub would know something of everybody that names them, for a loss that few have.
- **A delay of 14 days for a new address and for switching the way back off, with a mail that can undo it.** It was meant against a thief with the phone and its screen code. The hub sees the same picture in two cases: a device and a passkey on one side, the mailbox on the other. In one the owner has the mailbox and a thief the phone. In the other the owner has the phone and a thief the mailbox. A rule that lets the mailbox win helps the second thief as much as it stops the first, and lets them keep the owner from ever changing the address. The first thief loses nothing either, since they can replace the root key or delete the account at once. A mail tells of both changes, and undoes neither.
- **A second key for important changes** (step 17 until 29 December 2026): blocking a device, a new root key, another address and deleting the account need two openers, one of them not on the phone. Whoever has one opener has the root key, so no signature shows whether there were two. That left these ways:
  - The app asks for two touches. One changed line of code skips it.
  - A second signing key, which another opener gives and the hub asks for. It needs a statement of its own, a door for the owner who lost that key, which has to take 14 days and is the thief's door too, and a rule for each act. So "at once" becomes "after 14 days" and no more. Adding devices and reading old messages stay open at once. The page takes both from the thief, with a tenth of the code. The second key would be worth it if people who use the page lose both keys, or if many want the passkey on the phone for signing in alone. It can come later without a change to what exists. **Type code 31 of the identity protocol stays free for it.**
  - A delay that any other opener stops. A thief stops the owner's new root key with it as well.
  - A root key in two halves. Signing in needs the root key too, so it would take both openers.
- **Staff decide who gets an account back.** They cannot know it, and could be deceived or forced.
- **Keeping the words as an option.** The owner decided against it, and two ways cost twice the screens and tests.

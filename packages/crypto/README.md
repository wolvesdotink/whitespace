# @whitespace/crypto

The client core of the app: account keys, signed requests, posts and post verification, and the HTTP code that publishes posts with images and downloads them (see "Images"). The cryptography is `crates/ws-ffi`, built to WebAssembly for the web and Node and to a native library for iOS and Android, with a typed TypeScript API over it; the media requests are TypeScript over `fetch` and `@whitespace/api-client`. The client and hub share protocol and signature primitives from `ws-protocol` and `ws-crypto`.

The package is TypeScript source with no build step, like `@whitespace/api-client`, and its WebAssembly module is in `src/generated`. The committed WebAssembly module lets the app and JavaScript unit tests run without Rust.

React Native's engine, Hermes, has no WebAssembly. On iOS and Android `loadCrypto()` wraps the native library in the same classes (see "The native binding" below).

## Use it

On a device that holds no account record yet, or one whose creation has not been finalized:

```ts
import { createAccount, finalizeAccount, loadCrypto, resumeAccount } from "@whitespace/crypto";

const crypto = await loadCrypto();
const options = { baseUrl: "https://hub.example", hubRootKey, store };

// A creation that ended without a known outcome comes first.
const created = (await resumeAccount(crypto, options)) ?? (await createAccount(crypto, options));
if (!created.ok) {
  // Step "reservation": nothing was kept, start again.
  // Outcome "not_sent" or "unknown": the record keeps the keys, and
  // created.error says what went wrong or what the hub answered. Call
  // resumeAccount later, or read the current record with
  // readAccountRecord(store), ask the person, and discard that version
  // with discardPendingAccount(store, record).
  throw new Error(created.step);
}

// The hub acknowledged the account. Once the app decides the account is
// established, it finalizes the record.
const finalized = await finalizeAccount(crypto, store, hubRootKey, created.record);
if (finalized === null) {
  // Another call changed the record since this one read it. Read it again
  // before deciding.
  throw new Error("the account record changed");
}

// created.client signs with the new device key.
await created.client.put("/profiles/me", {
  body: { handle: "someone", display_name: "Someone" },
});
```

On a device that is new to an existing account, with the recovery phrase the person typed:

```ts
const signedIn = await signInWithPhrase(crypto, { ...options, phrase });
```

Everything after that call is as above: `resumeAccount` at the next start if the answer was lost, `finalizeAccount` once the result is `ok`. The phrase itself comes from the root key, which the device that created the account holds until the person confirmed that they kept the phrase:

```ts
const rootKey = await loadRootKey(crypto, store);
const phrase = rootKey?.phrase();
rootKey?.dispose();
// Once the person confirmed it:
await forgetRootKey(crypto, store, record);
```

`hubRootKey` is the hub's encoded ML-DSA-87 root key. Its key id is the audience of every signed request, so a session signs for one hub only. The app gets the key from a source it trusts, such as its build configuration, never from the hub's own answer at run time.

### Creating an account safely

The hub can create the account even when its answer never arrives: a timeout, a dropped connection or an unreadable body can all come after the commit. The keys of a new account exist only on this device. Before the creation request is sent, the account helpers store both keys together under `account`. Once the record exists, only the app's own call to `discardPendingAccount` or `discardDamagedAccountRecord` removes it, but for the cases under "Where the root key is" and "Signing in with the recovery phrase". After `signInAgain`, `discardPendingAccount` puts the `signed_out` record back instead.

1. `createAccount` reserves an account, then makes the device key, the certificate and the enrolment body.
2. It creates the account record in the `pending` state with no recorded attempts, with `replace("account", null, record)`. If another call claims the slot first, `createAccount` throws `StoreOccupiedError` before sending an enrolment request. If saving the record rejects, no enrolment request has been sent. A store that wrote the record before reporting failure leaves it available for `resumeAccount`.
3. After the client has built and signed the request, and before it sends it, the call records its attempt: it replaces the version it holds with one whose `revision` and `attempts` are one higher. If the comparison loses to a write on the same sendable record with the same keys and enrolment body, the call retries on the newer bytes, up to 32 writes total. If the record disappears, is replaced, becomes unsendable, or the call exhausts those writes, it throws `AccountRecordChangedError` before invoking the transport.
4. Success requires status 200 or 201 and a body naming this account, its root key ID and its device key ID, with a nonnegative safe integer `recorded_at`. A matching acknowledgement moves a pending record to `acknowledged`, or returns the same record if another call already acknowledged or finalized it. The result is `ok: true`. A matching acknowledgement is an unsigned HTTP answer (identity protocol section 18). While the record is `acknowledged`, it retains the enrolment body and `resumeAccount` can resend it. Call `finalizeAccount` once the app decides the account is established. A later branch can make that decision from a hub-signed directory answer that lists the account's keys.
5. If the client could not build or sign the request, this call sent none and recorded no attempt: the outcome is `not_sent`.
6. If the transport or response cannot confirm creation, the outcome is `unknown` and this call makes no acknowledgement write. That covers no answer, an unusable answer, an answer that does not match (an `AcknowledgementError`), a server error, a redirect, and every refusal, because a refusal describes only the copy of the request that received it. The result carries the error so the app can explain the failure, retry, or ask the person whether to discard the record.

A failure result carries the record as the call last read it, and a later write can change it. Read the current record before asking the app to finalize or discard it.

`resumeAccount` sends the stored body of a `pending` or `acknowledged` record again under a new signature. It records its attempt first in the same way and finishes as `createAccount` does. A resume that cannot build or sign its request returns `unknown` because an earlier copy may have reached the hub. A fresh retry of the same certificate can return 200 if it passes the enrolment checks and the device key has no recorded revocation (identity protocol section 10.8), so a lost or replaced answer is recoverable.

Creation compares against an empty slot, and later writes compare against the bytes read by the caller. The initial write sets `revision` to zero, and each replacement that updates the record increments it. Concurrent creates can claim the same empty slot only once before a successful discard makes it available again. A losing create call may have sent a reservation, and it sends no enrolment request.

The helpers that change a record take the `AccountRecord` the app read. `finalizeAccount` and `discardPendingAccount` require its ID and revision. `markSignedOut` and `forgetRootKey` require only its ID and try again after another write, up to 32 writes, because no other write changes what they mean. All but discard return the current same-ID record if it is already in their target state. A resume that records its attempt makes an earlier read stale.

Discarding a version with zero attempts prevents any helper from sending its enrolment. With a recorded attempt, a sender may still invoke the transport after discard, or its request may already have reached the hub. A call whose result processing observes the missing or replaced record throws `AccountRecordChangedError` without writing an acknowledgement. Concurrent resumes can both succeed if they obtain send permission and observe a compatible record while processing their responses.

A write must leave enough revision increments through `2^32 - 1` for the remaining transitions. That is three after an attempt on a pending record that holds the root key (acknowledge, finalize, and sign out or forget the root key), two after acknowledgement and one after finalization, one less in each state without the root key, and one more while a root key change or a list without the last opener is stored. A write that would break this throws a `RangeError`, and an attempt write throws it before sending.

The device key and the root key, or its public half, share one record. The record ends in a CRC-32 checksum of its bytes, which finds accidental damage such as a changed seed byte. Helpers that parse stored bytes check the structure and checksum, and `createAccount` treats any occupied slot as occupied without parsing it. `loadRootKey` and `loadRootPublicKey` read any record that is not pending, and `loadSession` checks the keys only of a finalized record. `resumeAccount` and a finalization that advances a pending or acknowledged record also reconstruct the enrolment body from the verified certificate. `finalizeAccount` returns an already finalized record only after the same check of the keys. All three check the public half of the root key, restore the session and compare its account, and leave the root key closed. Only `loadRootKey` opens it, and compares it with the public half. A session restoration for another hub fails with `wrong_hub`.

A failed structure, checksum or key check throws `AccountRecordDamagedError`. The structure check counts invalid UTF-8 from the decoder and invalid JSON from the parser. The key checks count only the module's codes for stored bytes that fail deterministically, listed in `src/account.ts`, and `not_yet_valid` only when the stored certificate is checked against the latest time. Other failures, such as `unexpected` or `expired` from the module, or a `RangeError`, pass through. An invalid `hubRootKey` fails with its own `CryptoError` code.

No helper deletes a damaged record on its own. A record that does not read still occupies the slot, so `createAccount` throws `StoreOccupiedError`. To remove it, the app reads the bytes with `store.get("account")`, keeps any it wants, and passes them to `discardDamagedAccountRecord`. It deletes only the bytes it validated, only after a deterministic damage check fails, and only if they are still the stored value.

`Session.signOut` signs the statement and immediately drops this handle's device key. After the hub accepts the statement, `markSignedOut` ends the stored record as the next section says. Other in-memory handles require their own disposal.

### Where the root key is

`AccountRecord.rootKey` says it (identity protocol section 6.2):

- `held`: in the record of the device that created the account, until the app calls `forgetRootKey`, and in that of the device that took the last opener off. `loadRootKey` returns it.
- `phrase_only`: only in the person's phrase. The record holds the public half. A device that signed in with the phrase starts here, and `forgetRootKey` leads here.

`loadRootPublicKey` works in both, and is what pins the own account in a viewer. To delete the account or block a device in `phrase_only`, the app asks for the phrase and calls `openRootKey`, which refuses a phrase of another account.

- `forgetRootKey` refuses a `pending` record. A creation can be discarded and made again with another root key, and a phrase kept for the first one would open nothing.
- A sign-out removes a `phrase_only` record, so the next `signInWithPhrase` finds a free slot. Rejected: a `signed_out` record without keys, which holds nothing and stands in the way.
- A sign-out of a `held` record keeps the root key in a `signed_out` record, because it can be the only copy. It still occupies the slot: the app lets the person confirm the phrase, and `forgetRootKey` then removes the record, or it calls `signInAgain`. Rejected: removing it with the device key, which would lose the account of a person who never saw the phrase.
- A record of an earlier format version reads as damaged. Nothing is deployed, so no record needs converting. Rejected: reading both formats, code that no stored record would use.

### Signing in again with the kept root key

`signInAgain` enrols a new device with the root key of a `signed_out` record, for an account that nothing else opens. It first checks that the hub's directory states this root key. Then one compare-and-write puts a `pending` record with the root key, a new device key and the enrolment body in the place of the `signed_out` one, and only then the request goes out. `resumeAccount` and `finalizeAccount` go on from there, with the same body and device key.

| What ends it | The store holds afterwards |
|---|---|
| The hub states another root key, or gives no statement (`replaced`, `recovered`, `unverified`, `lookup`) | The `signed_out` record as it was |
| No answer, or a refusal that is not one of the next two | The `pending` record, for `resumeAccount` |
| `account_deleted` (`deleted`) | A `signed_out` record with the root key |
| The hub refuses the certificate, and its signed statement names another root key (`outcome: "ended"`, with `why`) | A `signed_out` record with the root key |
| `discardPendingAccount` | A `signed_out` record with the root key |

- No answer of the hub deletes the root key, only `forgetRootKey` does. Rejected: deleting it at `account_deleted`, as the sign-in with the phrase does. Nobody signed that answer, and here the key can be the only copy.
- The `pending` record has a new id. A tab that still shows the signed-out device therefore ends nothing, and a second `signInAgain` throws `AccountRecordChangedError` before it sends anything. Rejected: the old id with the next revision, because `forgetRootKey` goes by the id alone.

### Signing in with the recovery phrase

`signInWithPhrase` follows identity protocol section 6.3. It takes the options of `createAccount` with `phrase`, finds the account by the public half of the phrase's root key, and the record it writes goes through the same states with the same helpers. A second try is `resumeAccount`, which sends the stored device key again, so one sign-in adds one device. The root key is in memory only until the device key is certified, and is wiped before the enrolment is sent. It throws `StoreOccupiedError` while the store holds any record, a signed-out one that still holds a root key included.

| Result (`step`) | Meaning |
|---|---|
| `ok: true` | The hub enrolled this device. Call `finalizeAccount`. |
| `phrase` | The text is no recovery phrase. `fault` is `wrong_word` with its `position` from 1, `wrong_count` or `wrong_checksum`. No request was sent. |
| `no_account` | No account of this hub has the phrase's root key: a word is wrong, or the phrase is of an account at another hub or of a wallet. A deleted account looks the same. |
| `replaced` | Newer words replaced these ones, as the change says that both signed. `at` is when they signed it, not when the hub recorded it: up to a day later, if the first try was cut off. |
| `recovered` | Somebody who reads the mail of the account's address opened it again with a new root key, and these words no longer open it. The holder of the words signed nothing of it. `at` is when it was, in the words of whoever did it. |
| `unverified` | The hub's signed statement does not confirm the account it named: another hub answers at `baseUrl`, the device clock is wrong, or the statement names another root key. `code` says what failed. |
| `lookup` | The hub did not answer one of the three reads. |
| `account` | As for `createAccount`: the record stays `pending`, for `resumeAccount`. |
| `deleted` | The hub answered the enrolment with `account_deleted`, also in `resumeAccount`. The record is gone. |

After every result from `phrase` to `lookup` the device has enrolled nothing and stores nothing.

- The body in the record says which route takes it: a creation's names the account, a sign-in's does not. Rejected: a field for the route, a second statement of what the body already says.
- `account_deleted` removes the record of a sign-in, although the answer is unsigned: the person has the phrase, so nothing is lost if it was forged. Rejected: keeping the record as after a creation, which would leave the device between signed in and signed out until the person discards it.
- The words alone find the account. Rejected: asking for the handle too, which locks out a person without a public profile.

### A new root key

`src/phrase.ts` follows identity protocol section 6.5, on a signed-in device that is not new:

1. `prepareReplacement` reads the root key changes and every page of the device list. It says why the root key cannot be replaced now, or gives the devices and the openers to show.
2. The app lets the person pick the devices and openers to keep. For a new phrase it makes one with `crypto.generateRootKey().phrase()` and lets them confirm it.
3. `replaceRootKey` takes what opens the old root key, a phrase, or a passkey or key file as `Passkeys.open` or `openKeyFile` gave it, or that key itself where the device holds it, the new phrase or `null`, and those devices and openers as shown. With `add` the change brings a new passkey or key file. It checks each device against the hub's signed answer, seals the new root key to each opener that stays, stores the signed change in the account record and sends it with the list, the copies and the backup key in one request.

With a new phrase any passkey or key file on the list can open the old root key, also one that goes. With `newPhrase: null` nobody sees the new root key. What comes in `add`, or without it the passkey or key file that opened the old root key, opens its copy of the new one before anything is stored or sent. Without `add` it has to be one of those that stay, or the answer is `opener_ends`. The hub notes that it opened the account, in the same request. The account record holds the change and the sealed copies, and nothing that opens the new root key. After a refusal the same call takes the new root key from the copy, because the hub may have taken the first change after all. So only what that change is sealed to can go on: what comes in `add`, which has to be the one that the change brought, or without `add` a passkey or key file that the change kept. For another one the answer is `not_chosen`, although it may still open the account. If the change brought a new one and the call has no `add`, the answer is `opener_left_out`. Rejected: going on without it, since the person counts on it. `only_openers` in a result says that there is no new phrase to speak of.

While `AccountRecord.replacing` is true either phrase can hold, and the app says to keep both papers and calls `resumeReplacement` at each start. Only `ok: true` means that the new one holds, and its `at` says when the change was signed that the hub recorded, so the app tells its own change from another device's. Only `expired` means that the old one does. `new_phrase_used` comes before anything is signed, and the person needs other new words. `replaced_elsewhere` means that neither does. After a refusal, such as `revoked`, the same two phrases go into `replaceRootKey` again.

- The functions take phrases, a passkey or a key file, so one call opens, uses and wipes both keys, and a second try after a restart has the same form as the first. A `RootKey` that the device holds is the exception, because the app asks who holds the phone before it loads it. Rejected: passing the new `RootKey`, which the app would have to keep and dispose.
- `add` is for an account whose only opener somebody took, or that has none. It comes with the change, because the hub refuses every list from a paused device, and because its entry then names the new root key. The device holds no second root key at any moment: the new one is only in the sealed copies, and one it held goes once the directory shows the change. An opener that is on the list already gives `opener_known`, and nothing is signed: a password manager can hand out the very passkey that was taken. Rejected: adding it first, which a paused device cannot do.
- An opener that stays or comes has to open the new root key once before the old one goes, because no device keeps either. Rejected: sending the change after a check of the bytes alone, which would lock the person out if the sealing were wrong.
- With `ok: true` comes `backups`, what is not sealed to the new phrase of the backups of messages. `replaceRootKey` seals them to it, also those of devices that are gone. The app calls `resealBackups` with the opened root key while some are `behind`, as after a stop in between or when the change was recorded only at a later start. A restore opens those too. Any that no device of the account wrote as they are, or that no key opens, count as `unverified` and stay. Known limit: a backup that a device seals anew while another one changes the root key can stay sealed to an earlier key after the hub dropped what opens it, because the hub compares when a backup was written and not the key it was sealed to.
- The change brings the keys of all backups so far, sealed for the new root key, and the hub keeps them until no backup needs them (identity protocol section 21.8). So a later change also seals what an earlier one left behind. If what the hub keeps does not open, the answer is `earlier_backups_closed` and nothing was signed: say that older backups may be lost, and call it again with `loseEarlierBackups` if the person goes on.
- The answer to the change decides nothing, because it is not signed. The directory does, read past the browser's cache.
- A device that another one kept finds the new root key in `prepareReplacement`, and its record takes it over.
- After a way back by mail no device from before takes the new root key over: `prepareReplacement` answers `unverified` with `root_key_recovered`, and `readReplacements` says in `recoveredAt` when it was, by the clock of whoever did it. Rejected: following it as the change of another device, which would let whoever reads the mail write to the devices of the person as their own account. `endedByWayBack` is there if the way back itself ended this device. The signed key standing answer says so, which holds whatever ended the key first. It is missing after a block, also one that still waited when the account got its new key, and while nobody knows. An app that lets a person go on with what the device holds asks for it, because a device that somebody blocked may be stolen.
- All of them write what they learned to the viewer state, also when they end without a new root key, so that a hub cannot show an older answer later. An app that holds a state in memory loads it again after them.
- Two tabs can run them at once. One that lost the race throws `AccountRecordChangedError` or gives the result of the other.

`blockDevice` revokes another device with the root key that `openRootKeyFrom` opened, at once from a device that is not new, and else at `dueAt`.

A session after a restart:

```ts
const session = await loadSession(crypto, store, hubRootKey);
if (session === null) throw new Error("No stored session");
const hub = createApiClient({ baseUrl, signer: session.signer() });
```

## The API

Calls to `loadCrypto()` share the pending or successful load promise, and a subsequent call retries after a failure. It returns a `WhitespaceCrypto`:

| Method | What it does |
|---|---|
| `generateRootKey()` | A new root key from the platform's secure random source. |
| `restoreRootKey(stored)` | A root key from `RootKey.exportForDeviceStorage()`. |
| `readPhrase(phrase)` | The root key of a recovery phrase, in any case and with any white space, or the first `PhraseFault`. It does not say whether the key is an account's. |
| `opener(secret)` | The `Opener` with the 32 bytes of a passkey or a key file, see "Openers" and "Key files". |
| `noOpeners(account, hubRootKey)` | The empty list from which the first one follows. |
| `newDevice(hubRootKey)`, `scannedApproval(code, hubRootKey)` | A `NewDevice` that wants in, which shows the code itself or scanned it. See "Approving a new device". |
| `offeredDevice(code, offer, hubRootKey)`, `showApproval(hubRootKey, clock?)` | On a device that is signed in: the `OfferedDevice` that shows `code`, or a `ShownApproval` that shows one itself. |
| `readApprovalCode(text)` | Whose code it is and the name of its box, or `malformed`. |
| `drawCode(text)`, `readCode(luma, width, height)` | The QR code as 41 rows of 41 modules, 1 for a dark one, and the text of one in a camera's picture or `null`. |
| `generateSession(account, hubRootKey)` | A new device key for an account on one hub. |
| `restoreSession(stored, hubRootKey)` | A session from `Session.exportForDeviceStorage()`. `wrong_hub` if it was made for another hub. |
| `createViewerState(hubRootKey, clock?)` | An empty directory state for verifying posts. `clock` defaults to `systemClock`. |
| `restoreViewerState(hubRootKey, stored, clock?)` | A stored viewer state. Only pass bytes from storage this device trusts (directory protocol section 10.4). A stored floor past `maxUnixSeconds` fails with `invalid_input`. |
| `contentId(data)`, `contentIdText(data)` | The content id of bytes. |
| `sha256Text(data)` | The SHA-256 of bytes, which is how the hub names a text of its terms. |
| `postIdText(envelope)` | The post id of a post envelope. |
| `readTerms(terms)` | One version of the terms of a collaboration (collaborations protocol section 5), from its exact bytes. An app shows these fields and passes the same bytes to `signTerms` and `verifyTerms`. |
| `hubAudience(hubRootKey)` | The audience of a hub. |
| `storyWordsFault(words)` | Why no story can carry these words, or `null`, for before anything is uploaded. |
| `checkPostDraft(draft)` | The first fault of a `PostDraft` with its block, or `null`: every check of `signManifest` and `signPost` that needs no key, so the app learns them before it uploads. |
| `hubImageTypes()` | The MIME types the hub accepts for an original: JPEG, PNG, WebP and AVIF. A hub without a decoder for AVIF answers `media_type_not_supported` to one. |
| `objectCheck(contentId, size)` | An `ObjectCheck` for bytes that arrive in pieces: `update(piece)`, then `finish()`, which fails with `size_mismatch` or `hash_mismatch`. `update` fails as soon as more bytes arrived than `size`. |
| `createExportRequest(account, hubRootKey)` | A new ML-KEM-1024 key pair for one account export (identity protocol section 10.9): `body()` is the body of `POST /identity/accounts/{account}/export`, and `open(signature, sealed, verificationTime)` checks and decrypts the hub's whole answer with the header and certificates of section 10.9 and returns the bundle. `signature` is the `Whitespace-Signature` header the request carried, whose hash is the request id. The first `open` drops the private key, so the device accepts at most one result per request; a second call fails with `invalid_input`. The bundle comes back as a new array. Rust wipes the answer it received and every buffer that held plaintext before it frees them, also when the opening fails, so after the caller wipes `sealed` and the bundle no copy of the records stays in WebAssembly memory. The bundle's own end line and count are the caller's to check. |

`RootKey`:

| Member | What it does |
|---|---|
| `verifyingKey`, `keyId` | The public key and its id. |
| `reservationBody()` | The body of `POST /identity/reservations`. |
| `certifyDevice(account, deviceKey, issuedAt)` | A device certificate for a session's `deviceKey`. |
| `revokeDevice(account, deviceKeyId, signedAt)` | The envelope and the body of `POST /identity/accounts/{account}/revocations`. |
| `change({ account, hubRootKey, newRootKey, previous, keep, end, signedAt })` | The envelope of a root key change (identity protocol section 9.6), signed by this root key and by `newRootKey`. It checks no device: the caller fills `keep` and `end` as that section says. `replacePhrase` sends it with `POST /identity/accounts/{account}/root-key-changes`. |
| `signOpeners({ before, keep, add, signedAt })` | The next list of the account's openers, with the sealed copies that the hub does not have yet. See "Openers". |
| `deleteAccount(account, hubRootKey, signedAt)` | The envelope and the body of `POST /identity/accounts/{account}/deletion`: the deletion of identity protocol section 9.5, which names the hub. The hub takes it within 300 seconds of `signedAt`, so a retry signs again. |
| `exportForDeviceStorage()` | The secret key in its stored form. |
| `phrase()` | The recovery phrase, 24 words (identity protocol section 6.1). |
| `dispose()` | Frees the key. |

`Session`:

| Member | What it does |
|---|---|
| `account`, `accountText`, `audience`, `deviceKey`, `deviceKeyId`, `isSignedOut` | What the session is for. |
| `signer(clock?)` | A `Signer` for `createApiClient`. When the API client invokes the signer, it reads the clock once. |
| `signRequest(input, deviceTime)` | The `Whitespace-Signature` header for one request. |
| `createAccountBody(certificate, rootKey, deviceTime)` | The body of `POST /identity/accounts`. It checks the certificate first. |
| `addDeviceBody(certificate, rootKey, deviceTime)` | The body of `POST /identity/accounts/{account}/certificates`. |
| `signManifest(draft, provider, createdAt)` | The media manifest of the draft's originals at `provider` (the hosted provider of a grant), with its id and the body of `PUT /media/manifests/{manifest_id}`. |
| `signPost(draft, { manifest?, createdAt })` | The post of a draft, with its id and the body of `PUT /posts/{post_id}`. The one way to sign a post. A draft with originals takes the manifest envelope `signManifest` returned; one of text alone takes none. It applies the draft's checks, the manifest's and the publish rules first. |
| `signComment(postId, text, { language?, createdAt })` | A comment on a post, with its id and the body of `PUT /comments/{comment_id}`. The publish rule of comments protocol section 8 runs first. |
| `signTerms(terms, side, { signedAt })` | The envelope with the signature of `"first"` or `"second"` under the terms of a collaboration. Terms that break a rule of collaborations protocol section 6 fail with its code. |
| `signStory(text, { language?, paidPartnership?, mention?, createdAt })` | A text story, with its id and the body of `PUT /stories/{story_id}`. The hub's publish rule runs first. |
| `signStoryManifest(draft, provider, createdAt)` | The media manifest of one original for an image story at `provider`, expiring at `createdAt` plus 86400 seconds. Pass the result to `signImageStory`. |
| `signImageStory(draft, manifest, { language?, paidPartnership?, words?, mention?, createdAt })` | An image story that names the manifest `signStoryManifest` returned. The manifest must have an expiry time and list the draft's one original. With `forApproval` the story is the draft of a part of a collaboration, and the manifest is one that `signManifest` returned, without an expiry time. |
| `signVideoStoryManifest(video, provider, createdAt)`, `signVideoStory(video, manifest, { language?, paidPartnership?, words?, mention?, createdAt })` | The same for a video story: the manifest lists the clean copy and its poster. |
| `requestOpener(entry, signedAt)` | The envelope with which this device asks the others to add its opener. |
| `signOut(deviceTime)` | The body of `POST /identity/accounts/{account}/sign-outs`. It drops this handle's device key; `markSignedOut` handles the stored copy (see "Creating an account safely"). |
| `exportForDeviceStorage()` | The secret key with its account and hub, in its stored form. |
| `dispose()` | Frees the key. |
| `receivingKey(issuedAt)` | The envelope of the key to which others encrypt an organisation's keys for this device (identity protocol section 20.3), for `PUT /identity/receiving-key`. It comes from the device key, so it is the same on every call. |
| `openShare(organisation, expected, share)` | An `OrganisationKey` out of a share sealed to this device. `expected` is the root key pinned for the organisation, or a voice key that this root key certified. |

`OrganisationKey`, the root key or the voice key of an organisation, made by `generateOrganisationRootKey(organisation)` and `generateVoiceKey(organisation)` of `WhitespaceCrypto` or by `openShare`:

| Member | What it does |
|---|---|
| `verifyingKey`, `keyId` | The public key and its id. |
| `rootKey()`, `session(device)` | The `RootKey` that certifies and revokes voice keys, or the `Session` that acts for the organisation. The other kind of key fails with `wrong_key_kind`. Both are ordinary handles, whose `exportForDeviceStorage()` and `phrase()` give out the organisation's key. An app must neither store nor show those. |
| `shareWithSelf(device)` | The key as a share that only this device opens: the one form in which an app may store it. |
| `shareWith({ viewer, account, standing, receivingKey })` | The key as a share for the device of `standing`. It fails unless the root key that `viewer` pinned for the account certified the device, nothing revoked it, and it signed `receivingKey`. Whose account it is, a person must have confirmed. |
| `dispose()` | Frees the key. |

`new OrganisationKeys({ crypto, store, clientOf, session, hubRootKey, viewer, clock? })` does the whole exchange with a hub for one device, and keeps the keys in `store` under the name `organisation-keys`, sealed to the device key. `clientOf` makes a client that signs with a session, since a voice key signs its own enrolment. `viewer` makes a viewer state that has pinned the own root key. Every call can be repeated and throws the `ApiError` that kept it from its end:

| Member | What it does |
|---|---|
| `ownCode()` | The code of the own account that others compare (identity protocol section 20.5). `compareCode(crypto, rootKey)` gives that of any root key. |
| `read(organisation)` | What the device holds, what came and did not open, whether a set-up or a change of a key is unfinished, and in `asked` the code of a root key that took the place of a lost one, with the time that its maker wrote into it, until the person agrees. It asks nobody. |
| `holdsRootKey(organisation?)` | Whether the device holds the root key of the organisation, or without one that of any. A sign-out takes it from the device. It asks nobody. |
| `setUp(organisation)` | Makes the keys as an owner. The device stores them before it asks the hub, so a repeated call goes on with the same identity. `other_owner` says that another owner was first: the keys made here are gone, and what the device got from others stays. |
| `receive(organisation, viewer?)` | Names the device's receiving key while the hub has nothing for it, and takes what was shared. A share that does not open goes from the hub, so that somebody sees the device needs it again. A voice key for which the hub keeps no share any more goes from the device; the root key stays. |
| `rootKeys()` | The root key that counts for each organisation this device keeps one of, by account id. A viewer state pins them with `pinOwnRootKey` before it reads a statement of the hub. It asks nobody. |
| `keep(organisations, why, viewer?)`, `forget(organisation, why, viewer?)` | Keeps the root key of each organisation that the person follows (`"follow"`) or belongs to (`"member"`), in one write, and answers which of them have one. `forget` forgets it after the last reason ended. After `"member"` the keys go too. An app never forgets on the word of the hub, which could then show another root key as if for the first time. No call takes the own account for an organisation. |
| `refresh(organisation, viewer?)` | Asks the directory which root key the organisation has now. A planned change counts at once, and the old root key goes from the device. A replacement of a lost one waits in `asked`, and the old one counts until then. `receive` does this by itself when it meets a share that the kept root key does not explain, or while a change made here is not through. `viewer` answers a viewer state in use, which then pins the root key that counts, here as in each member with that argument. |
| `refreshKept(organisations, viewer?)` | `refresh` for those of them of which this device keeps a root key, and answers all it keeps one of. A directory answer that does not follow from the root key of one skips that one alone. A failing store or no answer from the hub ends it. |
| `replaced(organisation, viewer?)`, `open()` | For the page of an organisation: the code of its root key and the time its maker wrote into the last replacement, or `null` if the directory shows none. `open` names the organisations about whose root key the person has not answered yet, and asks nobody. |
| `agree(organisation, code, viewer?)`, `decline(organisation)` | The person's answer about the root key with that code. After a no the device asks only about another one, and an owner can replace the one that the directory shows with `changeRootKey`. |
| `nextCode(organisation)`, `changeRootKey(organisation, how, code, viewer?)` | For an owner: makes the next root key and keeps it, so that the website can show its code, and then gives it to the organisation. `"planned"` needs the old root key on this device, `"lost"` the website. `code` is that of the key the person means: a repeated call goes on with it, and changes nothing once it counts. After it was replaced, `nextCode` makes another. `asked` says that the person has to answer about a replacement first. `other_owner` says that this device lacks the root key that counts now. Nobody else gets the new root key by itself: the owner shares it with `share`. |
| `members(organisation)` | For an owner or admin: the members with their code, for which key the person confirmed them, and their devices. Whom the hub lists no more, the device forgets. |
| `confirm(organisation, account, code, kind)` | Remembers, on this device only, that the person compared the code, and for `root` also that they know the member to be an owner. |
| `dueSince(organisation)` | For an owner: since which day the voice key should be replaced, as the hub knows it, or `null`. |
| `replace(organisation)` | For an owner whose device holds the root key: puts a new voice key in the place of the current one. The hub gets the share for this device first, since otherwise it could not count this device among those that had the key. Then those of everybody the person confirmed here follow, and the old key ends last. A repeated call goes on with the same key. `other_owner` says that another owner replaced it meanwhile. |
| `voice(organisation, viewer?)` | For one post: does what `receive` does, and answers a `Voice`, a session of the voice key with the hub's time rounded down to the minute, or `null` if the device has none. Who gets it disposes of the session. |
| `share(organisation, kind, devices)` | Shares a key it holds. `unconfirmed` stops it at an account whose root key has another code than the one confirmed, or that was confirmed for `voice` only and would get `root`. |

Every string that is signed (the text, the language, the method, path and query of a request) must be well-formed UTF-16. A lone surrogate fails with `invalid_input` before the module sees the string, because encoding it would replace it with U+FFFD and sign another text.

`ViewerState` adds hub key certificates, pins root keys, checks key standing answers and verifies posts (posts protocol section 11). A pin follows the root key changes that the hub serves with a statement (directory protocol section 8.6): `pinAccounts` passes both on. `pinRootKey` takes the changes as an argument of its own, so that no caller leaves them out by accident; `rootKeyReplacedAt` then says whether, and since when, a root key is an older one. A lost root key that an organisation replaced fails with `root_key_replaced` until the person agrees: `statedRootKey` gives the root key to show, and `pinReplacedRootKey` takes exactly the one the person agreed to, so the app keeps it from the question on and does not read it from the statement again. `lostKeyReplacedAt` gives the time that the maker of the replacement wrote into it, which proves nothing (directory protocol section 8.7). A person's way back by mail fails with `root_key_recovered` (section 8.8). `servedRecovery` then gives it, with the root key and the time that its maker wrote into it, and pins nothing. `takeRecovery` takes exactly that one, once the person was told. `pinAccounts` takes every account for a person's and never asks: it pins such a root key too, which then counts only for a caller that shows the mark, as "The mail address and the way back by mail" says. `pinFirstContact` pins the root key of an account that the hub calls an organisation, also a replaced one, and only while nothing is pinned for it; the caller checks that the device keeps no root key of it either. `verifyPost` returns a frozen `VerifiedPost` with the author, the times and the blocks. An image block carries what the verified manifest says of its original: `imageSize`, `imageMediaType` and `imageLocations`, the provider ids to fetch it from. `verifyComment` checks a published comment by comments protocol section 9 and returns a frozen `VerifiedComment`. `verifyOwnComment` checks a comment of the viewer's own account, which has no record, by section 9.1; pin the account's root key with `pinOwnRootKey` first. `verifyTerms` checks a side's signature under the terms of a collaboration by collaborations protocol section 8. Its result says whether the person who signed is the side; if not, the app refuses it for a side that is a person; if so, it refuses it for an organisation, whose own account never signs. For an organisation it also shows who signed, because only the hub says that they may. `verifyFigures(record, draft, account)` checks the likes and views of a part of a collaboration that the hub signed, by its section 11.1. `verifyStory` checks one story of an account's list by stories protocol section 9, including that it has not ended by the viewer's floor, and returns a frozen `VerifiedStory` whose `content` is a `VerifiedTextContent` or a `VerifiedImageContent`. An image story's content carries the same fields as a post's image block: `imageOriginal`, `imageSize`, `imageMediaType` and `imageLocations`. `verifyProviderEntry(provider, envelope)` checks a provider entry from `GET /directory/providers/{provider_id}` with the hub directory key and returns the provider's base URLs.

The account helpers:

| Function | What it does |
|---|---|
| `createAccount(crypto, options)` | Creates an account and its record, see "Creating an account safely". `terms`, the hub's parsed answer to `GET /legal/terms/{language}` as the person saw it and the age they confirmed, goes into the signed request as its SHA-256. A hub that publishes terms refuses the request without it. `invitation` is the code as the person typed it, for a hub that asks for one; it goes into the reservation. |
| `resumeAccount(crypto, options)` | Sends the enrolment of a `pending` or `acknowledged` record again. `null` without such a record. |
| `signInWithPhrase(crypto, options)` | Signs in to an existing account, see "Signing in with the recovery phrase". |
| `finalizeAccount(crypto, store, hubRootKey, record)` | Checks the keys, marks a `pending` or `acknowledged` record `finalized` and drops the enrolment body. Returns the finalized record, including an already finalized record with the same ID, or `null` if the requested version is unavailable. |
| `signInAgain(crypto, options)` | Enrols a new device with the root key of the `signed_out` record (see "Signing in again with the kept root key"). `not_signed_out` if the store holds no such record. |
| `discardPendingAccount(store, record)` | Returns `true` if the supplied unfinalized version was deleted, or went back to `signed_out` after `signInAgain`, and `false` otherwise. |
| `markSignedOut(store, record)` | Ends a `finalized` record: removes a `phrase_only` one and returns `"removed"`, or takes the device key out of a `held` one and returns the `signed_out` record, also when it was signed out before. `null` if there is no such record. |
| `forgetRootKey(crypto, store, record)` | Replaces the root key by its public half and returns the `phrase_only` record, also when it was gone before. Removes a `signed_out` record and returns `"removed"`. `null` for a `pending` record, while a list of `removeLastOpener` waits, or if there is no such record. |
| `discardDamagedAccountRecord(crypto, store, hubRootKey, snapshot)` | Deletes the stored bytes `snapshot` if they fail the record checks. Returns whether it deleted. |
| `readAccountRecord(store)` | Returns the record's ID, revision, attempts, state, `rootKey` and account, or `null` if the slot is empty. |
| `loadRootKey(crypto, store)` | The root key while the record holds it, otherwise `null`, also for a `pending` record. |
| `loadRootPublicKey(crypto, store)` | The public half of the root key of any record that is not `pending`, otherwise `null`. |
| `openRootKey(crypto, store, phrase)` | The root key of the signed-in account from its phrase, for one action, or the step that refused: `phrase` with its `fault`, `other_root_key` or `not_signed_in`. Stores nothing. |
| `loadSession(crypto, store, hubRootKey)` | The session of a `finalized` record, otherwise `null`. Fails with `wrong_hub` for another hub. |

Bodies come back as the types of the API spec (`components["schemas"]["NewAccount"]` and so on), so TypeScript checks that they fit the route.

### Errors

The cryptographic wrappers report `CryptoError` with a code from `ErrorCode`. Account helpers can also return API errors and `AcknowledgementError`. The errors they throw include `StoreOccupiedError`, `AccountRecordChangedError`, `AccountRecordDamagedError`, a `CryptoError` for an invalid argument, a session of another hub or a failure of the module, and a `RangeError` if a write would leave too few revisions for the record's later writes. Store errors and clock exceptions during local certificate or body construction propagate. A clock exception when the API client invokes the signer becomes a `signer_failed` result.

`ErrorCode` is one closed set. The codes of the protocol documents keep their names and meanings; the rest are listed in `crates/ws-ffi/src/error.rs`. The message of a `CryptoError` is the code and nothing else, and it has no `cause`, so a log of it shows no input. A test checks the list in `src/errors.ts` against the Rust source and against the loaded module.

### Times

Every time is a `UnixSeconds`: whole seconds since the Unix epoch, from 0 to `maxUnixSeconds` (9999-12-31T23:59:59Z). It is a branded number, so a plain number does not type-check where one is asked for. Make one with `unixSeconds(value)`, which checks it, or `unixSecondsFromMillis(Date.now())`. Values outside that range and values that are not numbers fail with `invalid_input`. A `Clock` returns one, and `systemClock` reads the device clock. The cryptographic TypeScript API takes and returns branded `UnixSeconds`; the typed HTTP client exposes response fields such as `recorded_at` as numbers. On the TypeScript signing methods, nonnumeric or out-of-range time arguments fail before entering WebAssembly. The adapter checks again, so a value cast past the type, such as `"1700000000"`, `1.5` or a reading of `Date.now()` in milliseconds, is not signed.

Times that come out are checked against the same range before they get the brand. A signed answer can carry a time up to the allowed clock skew past the viewer's reading, and a post's creation time is its author's claim. If such a time is past `maxUnixSeconds`, `verifyPost` fails with `invalid_input`. A stored floor past it fails `restoreViewerState` the same way.

- `deviceTime`, `issuedAt`, `signedAt`, `createdAt`: the device clock. Request signatures have a two-sided clock-skew window, while certificate, revocation and sign-out times are checked for being too far in the future. `signer(clock)` takes the clock as a function, so an app that corrects its clock against the hub's `Date` header (identity protocol section 13) passes the corrected one.
- The viewer state takes no time per call. The viewer reads its configured clock once per time-dependent operation. Restore reads it once to load the stored state, and reading `clockFloor` or exporting the state leaves the floor unchanged. The state uses the greater of each reading and its floor, so the floor never goes back, and a clock set back cannot make an old answer look fresh.

### Storage

`SecretStore` is the interface for storing the account record and the viewer state on the device, under the names `account`, `viewer-state-2`, `openers`, `recovery-consent`, `way-back` and `organisation-keys`: `get`, `set` and `delete` of bytes, and `replace(name, expected, next)`, which writes `next` only if the current value is byte for byte `expected` (`null` for no value) and resolves whether it did. The account helpers use only `get` and `replace`, and `forgetRootKey` where a store has it (see "Storage on a phone"). An implementation must guarantee:

- Atomicity: each call acts on one name in one step, also across tabs or processes that share the storage. Each `replace` compares against the value present at its own atomic write point.
- Durability: a persistent implementation must retain a completed change across restart and return it on a later read unless another operation has changed the value.
- Failure: a call that rejects changed nothing or made its whole change, never part of one. Callers read again before they rely on either.
- Copies: `get` returns a new array. The store must finish using caller-owned buffers before the operation settles, including on rejection.

`viewer-state` is the name of the form before root key changes. `loadViewerState` reads it while there is no newer one, `saveViewerState` removes it after it stored the new one, and `deleteViewerState` removes both. A new version of the form gets a new name, because a tab that still runs the code from before an update takes a state it cannot read for damaged and writes an empty one in its place. Rejected: one name and only the version inside the bytes, which loses the pins, the clock floor and the known revocations to such a tab; and a new version of the browser's database, which that tab would block or fail on for the account record too. A form whose pins can hold a replacement of a lost root key is a new version by this rule. No app stores one: it pins only the own account in the state it stores, and `OrganisationKeys` keeps the root keys of organisations.

The account helpers and viewer-state storage helpers wipe their temporary storage buffers when they finish using them. The caller retains responsibility for wiping its damaged-record snapshot.

`MemorySecretStore` keeps copies of the bytes in JavaScript memory, also of a Node `Buffer`, whose `slice` would share memory. Each call completes in one step of the event loop, which makes it atomic within one realm only. It is for tests and for sessions that should end with the page, and it protects nothing.

`deviceStore(vault)` of `@whitespace/crypto/device-store` is the store of the phone builds (see "Storage on a phone").

## Images

This package holds the client side of media below the app's screens: signing manifests and posts with images, uploading over the storage HTTP binding, registering and publishing, and the verified download. Each step uses `fetch` and nothing else, so the same code runs on the web and in React Native.

| Function | What it does |
|---|---|
| `preparePost(crypto, draft)` | Checks a `PostDraft` with `checkPostDraft` and returns a `PendingPost`, or the first fault with its block. `pages` beside the draft say where the post shows; without them, on the author's profile alone. `organisation` makes it a post by that one, see "A post by an organisation". |
| `revisePost(crypto, pending, draft)` | A changed draft as a new `PendingPost`. A change of text keeps the manifest; a change of images gives it up, and a change of the author the uploads too. Refused while a signed post may be at the hub, and after an abandon. |
| `publishPost(options)` | Advances a `PendingPost` from wherever it stopped. Returns `published`, `retry` with a reason and the seconds to wait, `refused` with a code, its objects and its block, `aborted`, `superseded` when another run or an abandon took the value, or `abandoned`. |
| `abandonPost({ client, clock, pending, save })` | Takes the value, asks the hub for a signed post, for one with `pages` or by an organisation also in the author's own list, since the public read serves no post that only some may read, and gives up the manifests of the pending post. Says `published` if the hub has the post or keeps a manifest for it, `in_flight` while a copy sent before may still arrive, and `device_not_accepted` once the device was signed out. |
| `imagesOf(post, displayHints)` | The image blocks of a `VerifiedPost` with what the signed manifest says of each, and the hub's hints as `hub`. |
| `pictureOf(block, displayHints)` | The same of one block: an image, the poster of a video or the cover of a recording. |
| `ViewerState.verifyDerivation(input, original, derivation)` | The playlists and segments a player may load for a video or a recording, from the derivation the hub signed for its original and no other. `verifyDraftDerivation` does the same for a draft of a collaboration, and `verifySharedDerivation` for one that the members of an organisation share. Nobody signed that one, so it verifies the organisation's upload list alone, and which file of that list the draft shows is the hub's word. |
| `ViewerState.verifyImageVersions(input, derivations)` | The smaller versions of the images of a post, each with the original it stands for, its media type and its pixels, from the derivations the hub signed for them. One that does not verify gives none, so the original shows. |
| `readPlayback(objects, load, which?)` | What to play of them: the versions, the smallest picture first and the original last, each with its codecs, its size, where playing starts, and the segments with their times. `"original"` as `which` gives the original's version alone, the one a moderator judges. |
| `hintsFit(hints, width, height)` | Whether the hub's hints agree with the decoded image. |
| `directoryAddresses(client, viewer)` | The base URLs of a provider from `GET /directory/providers/{provider_id}`, verified with the hub directory key. |
| `MemoryPendingStore` | Holds one `PendingPost` in memory: `put` and `clear` set it, `value` reads it, and `save` is the compare and set `publishPost` and `abandonPost` take. For one tab. |
| `downloadImage({ crypto, image, addresses })` | The bytes of an original, only after their size and content id match, or every attempt and how it failed. A size above what the hub accepts for an image is refused before anything is fetched. Each attempt has time limits (`downloadLimits` in `src/download.ts`). An optional `gate` (`ProviderGate`) is waited for before each provider is asked, and can refuse one. |
| `headerSize(bytes, mediaType)`, `withinScanLimit(size)` | The pixel size the header of verified bytes states, read as the signed type and nothing else, and whether the hub's scan accepts it. An AVIF is read only in the form that the hub takes and writes, and only if its AV1 stream states the same size. That nothing stands beside the picture, the hub has checked for what it scanned, and `openPhoto` for the photo of a message. The decoder gets nothing else. From `@whitespace/crypto/image-header`. |
| `ratioOf(code)` | Width over height of a signed aspect ratio code, for the frame. From `@whitespace/crypto/image-ratio`. |
| `webDecoder` | Verified bytes in a `Blob` of the signed type, an object address and `HTMLImageElement.decode`; `release` revokes the address. From `@whitespace/crypto/web-decoder`. |
| `attach(element, open, from, begins, failed, quality)` | Plays what `readPlayback` answered in a media element of the browser, each segment downloaded and checked before the element gets it. Of several versions it plays what `quality` asks for (`choiceOf` in `src/choice.ts`) and changes by itself. It answers a `Feed`: `detach` ends it, and `choose` goes on in another quality. `recordingRead` makes the answer that `open` gives, with the peaks of a sound if the hub has them, which `attach` leaves to the app. From `@whitespace/crypto/feed`, which both web apps play with. |

The last three come from subpaths that import nothing of the client core, so the app people post with, which loads the core after it starts, can import them at once; its test `core-import.test.ts` holds them to that.

### Signing

The client core signs. `Session.signManifest` signs a manifest of the draft's originals at the provider of the grant, and `Session.signPost` signs the post that names it. `signPost` verifies the manifest with the session's own device key, so a manifest of another key or account is refused, and checks that it lists exactly the post's originals (`manifest_mismatch`). `checkPostDraft` runs every check of both that needs no key, so the composer shows a fault, such as an aspect ratio that does not fit the pixels, a type the hub does not scan, or an image the hub's scan would find too large (over 64 MiB or 2^26 pixels: `over_limit`), before anything is uploaded. The size and pixel count are the ones the app gives; a file whose own header says more is still refused by the hub, with `image_over_limit`. The content id comes from the core too (`contentId`), so the hash that names an upload is the one the manifest signs.

Decision: the manifest and the post are signed in Rust, and TypeScript holds no rule of either. Rejected: building the manifest in TypeScript and passing bytes to a generic signer, which would put a second copy of the format and its limits where it can drift from `ws-protocol`.

Decision: the list of types the hub scans (`hubImageTypes`) lives in `ws-ffi`, tied to the hub's scanner by the test `the_client_core_knows_which_media_types_the_hub_scans`. Rejected: moving it into `ws-protocol`, which states what the protocol allows, not what one hub scans.

### Verifying and display hints

`ViewerState.verifyPost` verifies the manifest with the post (posts protocol section 11, step 11). An image block then carries the size, type and locations of the verified manifest. `imagesOf` joins the hub's display hints by original and puts them under `hub`, checked for their form and nothing more: the creator did not sign them. The app may draw a placeholder from them, and drops them when `hintsFit` says the decoded image disagrees.

Decision: the hints stay apart from the signed facts, named as the hub's. Rejected: merging them into the block, which would let the hub's word pass for the creator's.

### Upload and download

`publishPost` uploads each original under a grant of `POST /media/grants` to the base URL the grant names, with the headers `Whitespace-Grant` and `Content-Type: application/octet-stream`. The bytes come from the app through `bytes(contentId)` and are hashed again before they go, so a file changed on disk ends in `bytes_changed`, not in a manifest that names other bytes.

The clean copy of a video or of a file of sound can be 1 GiB, so it goes to `fetch` as the `Blob` it is and is never whole in memory. A phone reads it from its disk as `FileInParts`, one part at a time. Its content id was made while it was written, and the provider checks what arrives. A phone also checks each part before it goes, so a copy that changed or that is gone ends in `file_unreadable`, before anything is signed or published. If the grant says `parts`, it goes in parts of 4 MiB (binding section 5.8): after a cut the upload asks how far it came and goes on from there under the same grant, at once while bytes arrive and otherwise in the next run. Without `parts`, or once the provider let go of what it had, it starts again from its first byte, so it gets a new grant with all its time. Only an older hub does not say `parts`, and a phone sends it no recording (`upload_without_parts`): its `fetch` takes a whole body from memory alone. Photos, attachments and backups go in one request: a second try of them costs little. `dropUpload` gives up what the provider holds of an unfinished upload, for a file that the person took out of the draft; without it the bytes go ten minutes after the last one.

Each answer and the result it gives. "Fake" names a test of `test/publish.test.ts` against the fake hub of `test/world.ts`, "real" one of `test/limits.hub.test.ts` or `test/media.hub.test.ts` against `ws-api`'s test hub and its hosted provider. Codes the hub answers come back typed: `mediaProblemCodes` and `postProblemCodes` of `@whitespace/api-client`.

| Request | Answer | Result | Tests |
|---|---|---|---|
| any hub request | 401 or 403 `wrong_signer`: the request's key, or the key that signed the manifest or post | `refused`, `device_not_accepted`: the device was signed out or revoked. A 403 for a post by an organisation is about its voice key, see "A post by an organisation" | fake |
| any hub request but a read and a deletion | 403 `account_suspended` | `refused`, `account_suspended`: a moderator suspended the account for a time | fake |
| any hub request of this package but a deletion | 403 `account_closed` | `refused`, `account_closed`: a moderator closed the account | fake |
| any hub request of this package | 403 `device_paused` | `refused`, `device_paused`: another device of the account blocked this one | fake |
| any hub request | 401 `expired` or `not_yet_valid`, 422 `not_yet_valid`: a time outside the hub's window of 300 seconds | `refused`, `device_clock` | fake |
| any hub request | 429 `rate_limited` | `retry`, `rate_limited`, with the `Retry-After` seconds | fake |
| any hub request | 5xx, `unavailable`, `busy`, `hub_key_unusable` | `retry`, `unavailable` | fake |
| any hub request | no answer | `retry`, `network` (the upload asks first, below) | fake |
| `POST /media/grants` | 200 with an `https:` base URL, or `http:` on loopback | upload | fake; real |
| `POST /media/grants` | 200 with any other base URL | `refused`, `unsafe_address` | fake |
| `POST /media/grants` | 409 `storage_full` | `refused`, no objects | fake; real |
| `POST /media/grants` | 503 `hosted_storage_off` | `retry`, `unavailable` | fake |
| `POST /media/grants` | a grant that has already expired by the device clock | `refused`, `device_clock`, naming the original. At most one more grant per original and run, so a clock far ahead of the hub's never loops | fake |
| upload | 204 | held | fake; real |
| upload | no answer | `HEAD`: 200 is held, otherwise `retry`, `network` (binding section 5.5) | fake; real (a body cut in half) |
| a part of an upload | 202 with the offset reached | the next part from there | fake |
| a part of an upload | no answer | `HEAD /v1/uploads`: more bytes than before go on from there; a 429 or 503 is `retry` with its `Retry-After`; otherwise the object is asked for as above | fake; real (from a page in Chromium) |
| a part of an upload | 409 `offset_mismatch` | with another offset than 0 on from there, or `retry`, `unexpected` if that is no further; with 0 `HEAD` of the object: 200 is held, 404 a new grant | fake |
| upload | 409 `grant_in_use` | `HEAD`: 200 is held; 404 counts a round and gives `retry`, `upload_running`; the third round asks for a new grant | fake; real (a grant used twice) |
| upload | 429 `rate_limited`, 503 `unavailable` | `retry` with `Retry-After`, at most until the grant expires and at most 300 | fake; real (from a page in Chromium) |
| upload | 409 `reservation_lost`, 408 `request_timeout`, 500 `provider_failure`, other 5xx | `retry`, `unavailable` | fake |
| upload to Whitespace of a video or a sound for the person's own storage node (`location_id` of the grant is not its `provider_id`) | as in the rows above | as in the rows above, and never a `node_` reason: the manifest names the node, and the hub sends the file there | fake |
| upload to the person's own storage node (`own_node` of the grant) | as in the rows above, except: a 5xx without a code, and a 503 to `HEAD` without `Retry-After`, are the proxy's before a node that is off (`network`); a lost upload for which `HEAD` gives 404 or 500 shows that the node is on (`unavailable`) | `retry`, `node_off` in place of `network`, `node_full` of `rate_limited`, `node_slow` of `unavailable` | fake; real (`node_off`) |
| upload to the person's own storage node | 403 `account_not_served` | `refused`, `node_refused`, naming the original: the code the hub gives when the node refuses it | fake; real |
| upload | 422 `size_mismatch`, `hash_mismatch` | `retry`, `unexpected`: the bytes matched here, so the way changed them. Counted per original across grants and runs (`altered`); the third gives `refused`, `bytes_altered` | fake |
| upload | 403 `delisted`, 403 `account_not_served`, 413 `too_large`, 400 `unknown_media_type` | `refused` with the code, naming the original | fake |
| upload | 400 format codes, 403 `wrong_provider`, `wrong_signer`, `bad_signature`, `not_yet_valid`, `expired`, any other | a new grant, once per original and run, then `refused`, `unexpected` | fake |
| upload of a video or a file of sound | the grant expired before the file was there | `refused`, `upload_too_slow`: another try would take as long | fake |
| `PUT /media/manifests/{manifest_id}` | 200 or 201 | registered | fake; real |
| `PUT /media/manifests/{manifest_id}` | 422 `objects_missing`, `size_mismatch`, `hash_mismatch` with `objects` | those originals again under new grants, once per run, then the same manifest | fake |
| `PUT /media/manifests/{manifest_id}` | 422 `unsupported_location`: the account uploads to another provider now | all originals again under new grants, once per run, then a new manifest | fake |
| `PUT /media/manifests/{manifest_id}` | 422 scan refusals (`image_location_metadata` and the others of the media module) | `refused` with the code, naming the images | fake; real, one test per code |
| `PUT /media/manifests/{manifest_id}` | 503 `scan_failed` | `refused`, `scan_failed`, if `hasOther` says that the caller has one of its `objects` in another file too, such as a photo as AVIF and as JPEG, and no post is signed. Else the `retry` of every other 503 | fake |
| `PUT /media/manifests/{manifest_id}` | 409 `manifest_deleted` | `abandoned`; nothing new is signed | fake |
| `PUT /media/manifests/{manifest_id}` | 409 `storage_full`, 422 `media_type_not_supported` and every other code | `refused` with the code and its `objects` | fake |
| `PUT /media/manifests/{manifest_id}` | 409 `scan_pending` | `retry`, `scan_pending`, with the `Retry-After` seconds: the hub checks a video or a file of sound, or the photos on the person's own node. The next run sends the same manifest and uploads nothing again | fake |
| `PUT /posts/{post_id}` | 200 or 201 | `published` | fake; real |
| `PUT /posts/{post_id}` | 409 `manifest_mismatch`, 422 `media_not_scanned` | the same manifest registered again, at most twice per run, and the same post | fake |
| `PUT /posts/{post_id}` | any other refusal | `refused` with the code; the post is kept or cleared by "Convergence" below | fake, one test per row |
| `PUT /media/manifests/{manifest_id}`, giving up a manifest a registration may still reach (below) | 200 or 201 | registered, then deleted | fake; real |
| the same | 409 `manifest_deleted`; 400, 403 and 413 with any code; 410 `account_deleted`; 422 `expired`, `media_type_not_supported` and the scan refusals: the hub refuses every copy of this envelope, now and later | gone, no deletion needed | fake, one test per code |
| the same | 503 `scan_failed`: the hub kept nothing, and no post will name a late copy that it takes | gone | fake |
| the same | 409 `objects_missing`, `storage_full`; 422 `size_mismatch`, `hash_mismatch`, `not_yet_valid`, `unsupported_location`; a code this client does not know: the hub may take a later copy | a run: `retry`, `in_flight`; `abandonPost`: `in_flight`; both with the seconds until no copy can arrive | fake |
| the same | 401 `wrong_signer` | a run: `refused`, `device_not_accepted`; `abandonPost`: `device_not_accepted` | fake |
| the same | 429, 5xx, another 401, no answer | `retry` | fake |
| `DELETE /media/manifests/{manifest_id}` | 204 | gone | fake; real |
| `DELETE /media/manifests/{manifest_id}` | 404 `manifest_not_found` | gone: the manifest was registered, so the account's rows were erased, or no registration of it can still arrive | fake; real |
| `DELETE /media/manifests/{manifest_id}` | 409 `manifest_in_use`, by `abandonPost` | `published` | fake |
| `DELETE /media/scans/{media_type}/{content_id}`, by `abandonPost`, for each uploaded video or file of sound | 204 | the hub holds nothing of it any more | fake |
| `DELETE /media/manifests/{manifest_id}` | 401 `wrong_signer`, by `abandonPost` | `device_not_accepted`, with the value | fake |
| `GET /posts/{post_id}`, by `abandonPost` | 200 | `published` | fake; real |
| `GET /posts/{post_id}`, by `abandonPost` | 404 `post_not_found` | a text post that may still arrive by the answer's `Date`: `in_flight`; no `Date` to read: `retry`; otherwise the manifests are given up | fake; real |
| `GET /posts/{post_id}`, by `abandonPost` | anything else | `retry` | fake |
| `GET /posts/own`, by `abandonPost` after the 404 of a post with `pages` or by an organisation | the post is in the list; or no list | `published`; or `retry` | fake |

The real hub reaches no answer the fake covers alone without a wait or a fault the test cannot cause: an expired grant at the provider needs 15 minutes, and `reservation_lost` and `provider_failure` need a failing store.

`signal` aborts any step and ends the run with `aborted` and the value where it stopped. `onProgress` reports the stage and how many originals and bytes the provider holds.

`downloadImage` fetches `{base}/v1/objects/{content id}` from each address of each location in order. It streams the body into an `ObjectCheck`, stops reading as soon as more bytes arrive than the manifest states, and hands out bytes only after `finish` passed. A provider whose directory entry does not verify gets no request and an attempt of its own (`unverified_entry`, named by the provider id), so the app can tell it from a provider it could not reach. An unsafe address, no answer, another status, a wrong size or hash, or an attempt past its time limit moves on to the next address; the result lists every attempt. Once the browser leaves the page, nothing more is asked: its requests then fail through no fault of the provider, and going on would tell the next one of the reader for nothing.

Before it fetches anything, `downloadImage` refuses a signed size above `hubImageMaxBytes` (64 MiB, the constant `HUB_IMAGE_MAX_BYTES` of `ws-ffi` that the draft check uses too) with `too_large`: the protocol allows 4 GiB, and a hostile account can sign any size, but no post the hub published names a larger image. Each attempt reads into one buffer of the signed size, allocated once the status is 200, and `ObjectCheck.update` refuses a part past that size before it is copied in. So a download of the largest image holds at most 64 MiB plus the part the stream hands over and its copy in WebAssembly memory for hashing.

Each attempt ends after 30 seconds without a byte (the status and headers count), and in any case after 30 seconds plus the object's size at 8 KiB/s (`downloadLimits`). 8 KiB/s is 64 kbit/s: eight downloads at once on a link of 1 Mbit/s get about 15.6 KiB/s each, nearly twice that. The arithmetic:

| Image | Size at 8 KiB/s | Limit of one attempt |
|---|---|---|
| a photo of 4 MiB | 4,194,304 / 8,192 = 512 s | 542 s, about 9 minutes |
| the largest the hub accepts, 64 MiB | 67,108,864 / 8,192 = 8,192 s | 8,222 s, about 2 hours 17 minutes |

A provider that sends a byte every 29 seconds holds one attempt that long at most. A manifest entry names at most 4 locations and a provider entry at most 4 addresses (directory protocol section 9.1), so one download makes at most 16 attempts: a hostile creator who names 4 providers that all drip holds it for at most 16 times 8,222 seconds, about 36.5 hours. The caller's `signal` ends it at once, while it waits for a provider's addresses too, and the app aborts a download whose image left the screen. `directoryAddresses` asks the directory once per provider and keeps the answer; a lookup whose callers all aborted is stopped and dropped, as a failed one is, so the next download asks again. An attempt that fails part way starts the next one from the first byte; resuming with `Range` is not here yet (see "Next steps for the app"). A minimum rate, rather than one fixed limit for every size, keeps a small image from waiting as long as the largest. The timers are injected (`timers`), so the tests read no clock.

`gate`, when the caller passes one, is how the caller bounds the downloads one provider holds at once, and refuses a provider it may not ask. Before its first request to a provider's addresses, `downloadImage` calls `gate(providerId, addresses, signal)` and waits. `null` refuses: the download sends nothing there and goes on to the next location. Otherwise the gate resolves with a function that gives the leave back, which the download calls once, when it moves on to the next location or ends, by success, failure or abort. It says how the provider did (`ProviderHeard`): `answered` for the image or a refusal such as 404, `failed` for no answer in time, a server error, 429 or other bytes, `stopped` for an abort. A provider with no address it may ask (an entry that does not verify, or only unsafe addresses) takes no leave. When the signal aborts while the download waits at the gate, it ends with `aborted` at once, and a leave granted after that is given back at once. A signal that aborts after the gate granted the leave and before the request ends the download the same way, asks nothing and gives the leave back. The app's image store passes a gate that allows 2 downloads per provider and 6 in all (`apps/mobile/README.md`, "How many downloads at once"). Without a gate, a provider is asked as soon as its addresses are known.

`downloadImage` needs a `fetch` whose responses have a readable `body`; without one it fetches nothing and returns `unsupported_platform`. A body read whole could be as large as a hostile provider likes, which binding section 8.6 forbids. The web build and Node have response streams. Expo's runtime installs a streaming `fetch` as the global one, which `downloadImage` needs. React Native's own `fetch` (`EXPO_PUBLIC_USE_RN_FETCH`) reads the whole body before it resolves, so the size cannot be held to the signed one, and the app must not use it for downloads.

Decision: this package owns the HTTP code of media: the grant, the upload, the registration, the publication, the abandon and the download. Each request is a step of `PendingPost` or of a download check, and the envelopes, content ids and checks it sends and verifies are this package's. Rejected: a package of its own over `@whitespace/crypto` and `@whitespace/api-client`, which would split one state machine and its tests across two packages and export the internals each step needs.

Decision: progress counts what a provider said it has: whole originals, and the parts of a video or a sound. Rejected: byte progress of the upload body, which `fetch` does not report.

Decision: the manifest of a post is its own report of a video or a file of sound: the hub starts the check at the first registration. Rejected: `PUT` and `GET /media/scans`, two more requests and a state of their own, which only a story needs, because its manifest may not be older than 300 seconds.

Decision: a run never sleeps. `retry` says how long to wait and the app schedules the next run. Rejected: waiting inside `publishPost`, which would hold a promise across app suspension and hide the wait from the screen.

Decision: this module sends to `https:` addresses only, and `http:` only on loopback (`isSafeAddress`). Rejected: trusting whatever base URL the hub or the directory names, which could send a grant or what a viewer looks at across a network in clear text.

### Convergence

`PendingPost` holds everything a retry needs and is plain JSON: its revision, whether it was abandoned, the blocks, the language, the advertising label, whether it is a highlight, the provider of the grants, each upload's state, the signed manifest with whether the hub accepted it and when its registration was last sent, the signed post with when it was last sent, and the manifests it gave up. The app's draft store owns it. `publishPost` stores each new value before any request that value describes, so a run that stops anywhere, a crash included, finds the manifest and post it may have sent and sends the same ones again. The manifest and the post are signed once; a second run sends the same envelopes and the hub answers 200. An object the provider holds is never uploaded again.

A draft with `heldAt` names a provider that holds its files already, as that of a live story holds the photo of a highlight made from it. The run registers a second manifest there without an upload, and uploads the files only if the hub answers `objects_missing` or `unsupported_location`. Rejected: always uploading, which sends a photo again that the provider stores once by its content id, and needs a copy of it on the device.

#### One run at a time

Each value is one revision past the value it was made from, and `save` is a compare and set: the store keeps a value only if it still holds the revision before it, and answers whether it did (`SavePending`). `publishPost` and `abandonPost` take the value by storing it one revision on before their first request. A run or an abandon whose `save` answers false sends nothing more and ends with `superseded`. So of two runs on one value, the second stops at once; a run that read a newer value takes over, and the older stops at its next save. A run stores a value before every request (a grant used, a manifest or a post sent), so a request the older run still has in flight is one the newer value knows of: an upload or a registration of the same bytes, which the provider and the hub take as one, or a request whose subject the newer value gives up, which "Requests still in flight" below settles.

What the contract asks of a store:

- One tab: the check and the write happen with no `await` between them, so two calls at once are ordered. The app's draft store lives in memory per tab, and this is all it needs. The tests prove this case: two runs at once, a run that takes over from a running one, and an abandon during a run, all on one `MemoryPendingStore`, which the package exports for that case: it holds one value and its `save` compares and writes in one step.
- A store shared between tabs, should one come: the compare and the write must be one transaction of the shared storage, such as one IndexedDB `readwrite` transaction, which the browser runs alone against every other tab. No test here proves that; the tests of that store must. A conformance test that any store could run is not here yet.

Decision: the claim is a revision in the value and a compare and set in the store. Rejected: a Web Lock per draft, which React Native and Node do not have, and which says nothing to a run in a tab that never asked for it.

#### Requests still in flight

A request that left the device can reach the hub after the run that sent it stopped, after an abandon, and after a revision. The rule: once a request may have left the device, giving up its subject is final only when the hub's own state makes a late copy harmless, or when a late copy can no longer arrive.

So the manifest and the post carry `sentAt`, the device time stored before each registration or post request, and put back to the time before it once an answer below 500, or `scan_failed`, shows that this copy is settled. While `sentAt` is null, no copy is at the hub or on its way.

How long a copy can still change the hub, by the hub's clock:

- The signer reads the clock right after the save of `sentAt` answers. `publishPost` and `abandonPost` store `sentAt` again until a save answers within 9 seconds of its reading, so the signed time is at most 10 seconds after `sentAt`. A store slower than that three times in a row stops the request: `retry`.
- The hub checks a request's signed time when its handler verifies it, and refuses it with `expired` once the hub clock, in whole seconds, reads more than 300 seconds after that time (identity protocol sections 10.6 and 11, `check_fresh` in `crates/modules/identity/src/store.rs`): so it takes a request until 301 seconds after its signed time. The hub clock never goes back.
- A request it accepted can still commit until `WS_API_REQUEST_TIMEOUT_SECS` after the handler started, when the timeout layer drops it (`middleware::timeout` in `bins/ws-api/src/middleware.rs`; 30 seconds by default). The client cannot read the operator's setting and assumes the default (`HUB_REQUEST_TIMEOUT_SECS`). A commit already sent to the database when the handler is dropped can land a moment later. A registration that waits for a scan slot waits inside its request, so the timeout ends that wait too; the scan task that goes on after it keeps a verdict, never a manifest (media module README, "Where the work runs and what it costs").

So no copy commits later than 10 + 300 + 1 + 30 = 341 seconds after `sentAt` by the hub's clock, while the hub runs with the default timeout, apart from a commit the database had already received when the timeout dropped the handler. The offset between the device clock and the hub's when the request was signed cancels out: the hub compares the signed time with its own clock. Two rules use the bound:

- A text post: `abandonPost` asks with the public `GET /posts/{post_id}`, and a 404 is final only when the `Date` of that answer is at least `sentAt` + 371 (`POST_SETTLED_SECS`): the 341 seconds, and 30 more, because the handler of the read may have looked for the post up to the request timeout before the answer got its `Date`. Before then the abandon answers `in_flight` with the seconds left by the hub's clock. A 404 without a `Date` in the form HTTP sends answers `retry`, since nothing then shows the hub's time. The device clock decides nothing for a text post. The hub sends `Date` on every answer and lets a page of another origin read it (root README, "Cross-origin requests"); `test/cors.hub.test.ts` and the Chromium spec `apps/mobile/e2e/specs/media.e2e.ts` check both.
- A manifest: `giveUp` counts by the device clock, which may run up to 300 seconds ahead of the hub's, so it waits 341 + 300 = 641 seconds after `sentAt` (`LATE_REQUEST_SECS`) before a deletion alone settles a registration. A device clock further ahead makes that answer late, not wrong: the deletion is signed, and the hub refuses it with `not_yet_valid` until its own clock is within 300 seconds of the signed time.

The rule for a text post takes `Date` for the clock of the hub process that checked the request. A reverse proxy that writes its own `Date`, as nginx does unless `proxy_pass_header Date` is set, or hub processes whose clocks differ, move the decision by the difference between the clocks; the 30 seconds of the read absorb that only while the read itself is fast.

A hub, or a network, that lies about `Date` can make the abandon of a text post answer `abandoned` while a copy may still be published, or `in_flight` for as long as it likes. That is no more than it can do without `Date`: the 404 is the hub's unsigned word either way, and whoever can change `Date` can answer 404 for a post the hub serves. The same holds for a hub whose clock jumps forward.

What each subject needs:

| Subject | A late copy | What makes giving it up final |
|---|---|---|
| A manifest never sent (`sentAt` null, not registered) | none | nothing: it is dropped |
| A registered manifest | a repeat of the registration answers `manifest_deleted` once the manifest is deleted | its deletion, 204 |
| A manifest sent and not known to be registered | registers it, if it arrives before a deletion: a deletion of an id the hub never registered answers 404 `manifest_not_found` and leaves no record | registering it with the same envelope, then deleting it, so the hub keeps the deleted id and refuses the late copy with `manifest_deleted`; or a refusal of that registration that the hub gives every copy while it runs the same scanner version and body limit; or, from `sentAt` + 641 on, the deletion alone |
| A post with images | is refused once its manifest is deleted: the hub publishes a post under the manifest's lock and deletes the manifest under the same lock, so either the deletion sees the post (`manifest_in_use`) or the publication finds no manifest | the deletion of its manifest |
| A text post | is published, as nothing else at the hub refers to it | `GET /posts/{post_id}` answering 404 with a `Date` of `sentAt` + 371 or later |

`giveUp` in `src/publish.ts` does the third row for the abandon and for a run that meets a retired manifest. A post the hub took but withholds, because the key that signed it was revoked at its receipt time, is not served either, so `abandonPost` finds it absent; for a post with images the manifest's `manifest_in_use` still says `published`.

Decision: a manifest that may be in flight is registered and then deleted. Rejected: a deletion of an id the hub has not seen that leaves a record refusing a later registration. That is a change to the media module and the storage protocol, and every such deletion would keep a row for good, made by any request of the account. The cost of the choice here: the registration applies a lease, so the objects stay charged until it ends (`WS_MEDIA_LEASE_DAYS`, 7 days by default) although the manifest is deleted. Also rejected: waiting 641 seconds after `sentAt` and deleting then, which applies no lease but makes every abandon or revision of a value whose registration got no answer wait up to that long.

Decision: the client assumes that the hub runs with the default request timeout, 30 seconds (`HUB_REQUEST_TIMEOUT_SECS`), and a test fails when that default changes in the settings table of the root README, which a test of `ws-api` ties to the code. An operator who raises `WS_API_REQUEST_TIMEOUT_SECS` lets a copy commit after the client gave its subject up; the settings table says so. Rejected: the hub refusing a value above 30, which would take away an operator's room for slow registrations on a busy hub. Also rejected: the hub telling clients its timeout, a header or a route that every client would read and trust before it gives anything up; worth building if operators need longer timeouts.

#### The state machine

Each original: `needs_grant`, `granted` (with `sent` once an upload under it may have reached the provider, the rounds of `grant_in_use`, and for an upload in parts the bytes `reached`), `held`; before `held`, `altered` counts the uploads the provider found changed. The manifest: none, signed (with `sentAt`), registered. The post: none, signed (with `sentAt`). Beside them, the retired manifests, each with its envelope, `registered` and `sentAt`, and `abandoned`.

| Request | Sent when | Answer | Lost answer |
|---|---|---|---|
| `PUT /media/manifests/{manifest_id}` | at the start, for each retired manifest sent and not registered, until `sentAt` + 641, after `sentAt` is stored | 200 or 201: registered, then the deletion below. A refusal the hub gives every copy: removed from `retired`. A refusal a later copy may not get: `retry`, `in_flight` | `retry`, `sentAt` kept |
| `DELETE /media/manifests/{manifest_id}` | then, for each retired manifest registered, or sent 641 seconds or more before | 204 or `manifest_not_found`: removed from `retired` | `retry`, the manifest stays retired |
| `POST /media/grants` | an original is `needs_grant` | `granted`, `sent` false. A grant that has already expired by the device clock: `device_clock` | `retry`; the next run asks again, and an unused grant expires |
| `POST {base}/v1/uploads` | `granted`, after `sent` is stored | 204: `held`. See "Upload and download" for the other codes | `HEAD` at once: 200 is `held`, otherwise `retry` with `sent` kept |
| `HEAD {base}/v1/uploads` | `granted` with `sent` and `parts`, for a video or a sound | more than 0: the next part from there, `reached` stored. 0: the object is asked for, below | `retry` |
| `HEAD {base}/v1/objects/{id}` | `granted` with `sent` | 200: `held`. 404: upload, and for a video or a sound `needs_grant`. 429 and 503: `retry` with the `Retry-After` seconds | `retry` |
| `PUT /media/manifests/{manifest_id}` | all `held`, the manifest signed and stored, after `sentAt` is stored | 200 or 201: registered, `sentAt` null. `manifest_deleted`: `abandoned`, nothing new is signed. Any answer below 500: `sentAt` put back | `retry`, `sentAt` kept; the next run sends the same manifest |
| `PUT /posts/{post_id}` | registered (or no images), the post signed and stored, after `sentAt` is stored | 200 or 201: `published`. A refusal: by `postAnswers`, below; any answer below 500 puts `sentAt` back | `retry`, `sentAt` kept; the next run sends the same post |
| `GET /posts/{post_id}` | by `abandonPost`, if a post is signed | 200: `published`. 404 `post_not_found`: a text post sent without an answer is `in_flight` while the answer's `Date` is before `sentAt` + 371, and `retry` if the answer has no `Date` to read; otherwise go on | `retry` |

A refusal of the post clears it only when the answer proves that the hub holds no copy and will take none. The first copy of a post, refused with a readable answer below 500 other than 429, proves that, as no other copy went out or may arrive (`sentAt` was null before it); `post_deleted` is the exception, as below. For a later copy, `postAnswers` in `src/publish.ts` holds the meaning of each code of the posts module, by the order of the hub's checks (posts module README, "Publishing"):

| Code | A later copy refused with it means |
|---|---|
| `malformed`, `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type`, `post_id_mismatch`, `bad_signature`, `expiring_manifest`, `unknown_source`, `media_mismatch` | not published: the check reads only the bytes, so every copy got the same answer |
| `not_yet_valid` | not published: the hub clock never goes back |
| `unsupported_block`, `invalid_characters`, `not_normalized`, `invalid_format`, `cluster_too_long`, `too_long`, `unused_media`, `aspect_mismatch`, `media_not_scanned`, `media_refused`, `duration_mismatch`, `unsupported_ratio`, `poster_missing` | not published: step 7 comes after step 6, where a published post gets 200 |
| `project_public` | not published: a published post gets 200, and a project that went public stays so |
| `post_deleted` | published, and deleted since: the id never publishes again |
| `wrong_signer`, `wrong_account`, `page_not_public`, `manifest_mismatch`, `expired`, `draft_not_approved`, `project_opens_later` | unknown: they depend on records that change after the first copy (a key revoked or signed out, a role in an organisation ended, its page removed, a manifest deleted, an expiry passed, a draft approved, a project public) |
| `post_not_found`, `page_not_found`, `invalid_cursor`, `invalid_limit`, `account_deleted` | unknown: the route does not send them |
| 401 with any code, 429, 5xx, a code this client does not know, no answer | unknown |
| 413 | not published: the body limit reads only the bytes |

While the post is kept, `revisePost` refuses with `post_signed`, and a `refused` result says so by its `pending.post`. `manifest_mismatch` and `media_not_scanned` register the same manifest again, at most twice per run, and send the same post.

What may change after which step:

- Before a manifest is signed, anything.
- After the manifest is signed, the text and the language (`revisePost` keeps the manifest). A change of images gives the manifest up: one never sent is dropped, any other goes to `retired`, and the next run gives it up at the hub, as "Requests still in flight" says, before it sends anything else. Uploads the provider holds stay `held`.
- While a signed post is kept, nothing: the hub may have published it.
- After an abandon, nothing: `publishPost` answers `abandoned` and sends nothing, and `revisePost` refuses with `abandoned`.

#### Abandoning

`abandonPost` takes the value (`abandoned`, one revision on), so no run publishes it from then on. If a post is signed, it asks the hub for it with the public `GET /posts/{post_id}`, which a device that was signed out can still send: a post the hub serves answers `published`, and only 404 `post_not_found` lets it go on. A post the hub deleted is not served, so the abandon goes on too. A text post that may still arrive answers `in_flight` with the seconds to wait, and the next call asks the hub again. Then it gives up the manifest and every retired one, as "Requests still in flight" says. The provider drops the bytes when their leases end. Uploads that no manifest names need nothing: their upload hold ends after six hours (storage protocol section 10.3). If the hub refuses a deletion with `manifest_in_use`, a post names the manifest, and `abandonPost` answers `published`. If it refuses a request with `wrong_signer`, the device was signed out or revoked: `device_not_accepted`, with the value. Any other failure answers `retry` with the value to abandon again.

Every row follows from the rule of "Requests still in flight":

| State when abandoned | What `abandonPost` does |
|---|---|
| Nothing signed | gives up the retired manifests: `abandoned` |
| Manifest signed, never sent | drops it, gives up the retired ones: `abandoned` |
| Manifest sent, not known to be registered | registers it, then deletes it, so a registration still in flight gets `manifest_deleted`; from `sentAt` + 641 on, deletes it only: `abandoned`. A refusal of the registration that a later copy may not get: `in_flight` |
| Manifest registered, no post | deletes it and gives up the retired ones: `abandoned` |
| Text post signed, never sent or every copy answered | `GET /posts/{post_id}`: 200 is `published`; 404 is `abandoned` |
| Text post sent, an answer missing | `GET /posts/{post_id}`: 200 is `published`; 404 with a `Date` before `sentAt` + 371 is `in_flight`, from then on `abandoned`; 404 without a `Date` to read is `retry` |
| Post with images signed (sent or not) | `GET /posts/{post_id}`: 200 is `published`; 404 goes on to delete the manifest, where `manifest_in_use` is `published`. A copy that arrives after the deletion is refused, so no wait |
| A run in flight | the run's next save fails, and it ends with `superseded`. What it has in flight: the rows above, by the `sentAt` it stored before it sent |
| Already abandoned | the same steps again; deleted manifests count as gone |
| Device signed out or revoked | `device_not_accepted` at the first deletion or registration the hub refuses with `wrong_signer` |

After a sign-out or a revocation, the hub keeps what the device registered: a manifest deleted by nobody stays live, and its lease is renewed, because a revocation after its receipt time does not end it. No route lists an account's manifests, but the value names them, and the hub lets any device of the account delete them: this device after it signs in again to the same account, or another device of the account, which can also find them in the account export (media module README, "Account export"). The account's deletion removes them all. So the app abandons every pending post before it signs a device out.

Decision: the abandon asks the hub before it gives anything up, as the app's "Edit the post" does for a text post. Rejected: answering from the value alone, which called a published text post abandoned.

Decision: the app's draft store owns `PendingPost`, and the bytes stay with the app, read through `bytes(contentId)`. Rejected: a store of this package, which would be a second owner of the draft, and keeping the bytes in the value, which would copy every image into the draft store. `MemoryPendingStore` is a store the app can hold, not one this package keeps.

Decision: once the composer sends through `publishPost`, `PendingPost` replaces the send states of the app's `Draft` (`sending`, `unknown`, `resending` and `checking` in `apps/mobile/README.md`) for the signed post, and "Edit the post" becomes `abandonPost`. So one owner holds the signed post and whether it may be at the hub. Rejected: keeping both, two copies of one signed post that can drift, such as a `Draft` that says `idle` while `PendingPost` holds a post sent without an answer.

Decision: abandoning deletes the manifest. Rejected: leaving it, which keeps the objects leased and charged to the account until someone deletes it.

#### A post by an organisation

`organisation` in a `PendingPost` is its author. The organisation's voice signs the manifest and the post, the person's device signs every request, and the media requests name the organisation in their query, so the uploads count for its account (docs/decisions/0007-organisation-voice.md). A run asks `PublishOptions.voice` for the key when it has something to sign, and once more after a 403 `wrong_signer`: a key that ended then costs the person nothing.

| Hub answer | Result |
|---|---|
| 403 `wrong_signer` for the manifest, or for the first copy of a post | signed again with the key that `voice` answers then, a post with files also with a new manifest, since only the key of its manifest signs it; the old one is given up. A second one: `refused`, `voice_key_ended` |
| 403 `wrong_signer` for a later copy | `refused`, `voice_key_ended`, and the post is kept, since an earlier copy may be published |
| `voice` answers `null` | `refused`, `voice_key_ended` |
| 404 `organisation_not_found` for a media request or from `voice`, 403 `wrong_account` for the post | `refused`, `wrong_account`: the person may not publish for it any more |
| 404 `organisation_not_found`, by a run or an abandon that gives a manifest up | gone: only somebody who may still act for the organisation can delete it |

Decision: `voice` asks the hub each time. Rejected: the key as the device has it, which signs with an old one until the hub refuses it, so that every rotation would cost each editor a second registration.

### What an observer sees

- The hub sees what it already must: the grant request (content id, size, type, role), the manifest and the post, each signed by the device key. A reader's `GET /directory/providers/{provider_id}` names a provider, not an image, and is sent like every read of a viewer: unsigned and without credentials (a test fails if it carries a signature), so the hub cannot tell which account asks.
- The provider sees the upload with its grant, which names the account's device key, and the bytes. It never sees the account's request signature.
- A download is a plain `GET` of a content id with `credentials: "omit"`, `referrerPolicy: "no-referrer"`, `cache: "no-store"` and `redirect: "error"` (`providerRequest`). It carries no account, no signature, no cookie and no referrer. What the platform adds stays: in Chromium, measured by `apps/mobile/e2e/specs/media.e2e.ts`, the page's `Origin` (the web app's origin, the same for every viewer of that app), `User-Agent`, `Accept-Language`, the client hints `Sec-CH-UA`, `Sec-CH-UA-Mobile` and `Sec-CH-UA-Platform`, `Sec-Fetch-*`, and `Cache-Control: no-cache` and `Pragma: no-cache` for `no-store`. So the provider learns that some address, with some browser and language, fetched an object from a page of some app, and nothing that names a reader or an account. The `Origin` cannot be left out: a browser puts it on every `fetch` to another origin in `cors` mode, and the one mode that might leave it out, `no-cors`, hands the page an opaque answer whose bytes it cannot read, so they could not be checked against the content id. The hub does not see downloads at all. A cookie the page's host holds is not sent, and the spec checks that too.
- Nothing relies on TLS for integrity: the bytes are checked against the signed content id, and the provider entry against the hub directory key.

## Video and sound

A recording holds where and with what it was taken. The device uploads a copy that `crates/ws-video` writes from what its parser knows, and never the file a person picked. `@whitespace/crypto/clean-copy` makes it in the browser:

| Function | What it does |
|---|---|
| `copyVideo(crypto, source, maxDurationSecs, options?)` | The clean copy of a video in a `Blob`. The limit is 600 seconds for a post and 60 for a story. |
| `copySound(crypto, source, options?)` | The clean copy of a file of sound, or of the sound of a video. |
| `convertVideo(crypto, source, maxDurationSecs, fits, options?)` | The clean copy of a video that `copyVideo` refuses for its picture, after the browser turned it into H.264 of at most 1080p. `fits(width, height)` hears the size it shows at before the work begins. |
| `removeLeftovers()` | Deletes the copies that closed tabs left on the disk. |

All answer one of three results:

- `copied`, with `copy.file`, a `Blob` that the browser reads from the disk; `contentId` and `size`, taken while the copy was written, so an upload can state them without reading the file; `durationMillis`; and for a video `width` and `height` after its rotation, `hasSound`, and `hiddenStart`: whether up to a second of pictures from before the start of a trim is still in it. Call `copy.release()` once the upload is done or given up: it deletes the file.
- `refused`, with one code of `copyRefusals`. `CopyRefusal` in `crates/ws-ffi/src/clean.rs` says what each means. `unreadable`, `not_written` and `changed` are about this device, `unexpected` is a bug, and the rest are about the file. A browser without room or without an origin private file system, as in some private windows, gives `not_written`.
- `aborted`, once `options.signal` fires.

`options.onProgress` gets the share of the work done, from 0 to 1. Only `copied` carries a file: after a refusal or an abort the part of a copy is deleted.

The browser needs module workers, Web Locks and the origin private file system with `createSyncAccessHandle`. The app may import the subpath without loading the core. It is not in the package entry, because CommonJS tools such as Jest cannot read its `import.meta`.

`convertVideo` knows two more results. `misfit`: `fits` said no. `unable`: this browser has no WebCodecs or no decoder for the file, changes its colours, or its encoder broke; the file itself may be good. It writes the new pictures to a file beside the copies, which is gone once the copy is there, refused or stopped. At most eight pictures wait for the decoder and eight for the encoder. [Decision 0018](../../docs/decisions/0018-video-quality.md#what-a-browser-converts) says what it cost and what was rejected.

On a phone, `@whitespace/crypto/phone-copy` has the same functions but `convertVideo`, for which the app has code of its own. They take the paths of the source and of a folder in the place of a `Blob`, and `copy.file` is a `FileInParts` with a `path`, see "The clean copy on a phone".

Decision: the core asks its host for blocks of the source and hands out the copy piece by piece, in calls that block (`CopyHost`). The browser runs it in a worker with `FileReaderSync`, a phone on a background thread. Rejected: fetching ahead what the parser will ask for, which only the parser knows; and a parser that yields, which would make `ws-video` asynchronous for the hub too and still share the page's thread.

Decision: the core hashes each block of the source and refuses a source whose block differs when it is read again (`changed`). The parser reads the samples twice, and the second time trusts the first. A block that lies wholly within one slice of a picture is read once, so a change in it alone passes and is a part of that picture. Rejected: running `inspect` on the finished copy, which cannot tell a changed picture either and needs a host that reads the copy back.

Decision: the copy is a file of the origin private file system. Rejected: a `Blob` of the pieces, which a browser may keep in memory; and a `Blob` of slices of the source, which is a view of the original that changes with it.

Decision: the worker holds a Web Lock on its copy for as long as the page wants it, and each new copy first deletes those without a lock, which closed tabs left. Rejected: deleting by age, which would take the file from a slow upload in another tab. So a copy that a closed tab left stays on the disk until the next copy, or until the app calls `removeLeftovers()`, as it does when a session ends.

Decision: the worker runs the module the page has compiled, in an instance of its own. So nothing is downloaded twice, and the parser of a stranger's file does not share its memory with the account's keys. Rejected: a second WebAssembly module for videos, because the parser adds 67 KB with gzip to what the app loads, less than a second build is worth.

To play one, verify its derivation, hand the objects to `readPlayback` with a `load` that goes through `downloadImage`, and load the segments it answers the same way. No player gets a playlist or an address: only bytes whose size and content id match. `readPlayback` answers `rejected` for a playlist that names anything but an entry of the derivation.

Decision: a version that is bad is left out while another remains: one whose playlist breaks a rule, does not arrive or states other times, and from then on one with a piece that providers refuse, as with 404, or answer with other bytes. Each version is checked by itself, so a bad one says nothing against the others. A bad list of the versions ends the video, and so does a provider that does not answer, or answers 429 or 503: the next version lies there too. Rejected: asking a busy provider for each version, whose failures then keep the person from it for ten minutes; and ending the video at the first bad version, after which one lost object takes away a video that three others could show.

Decision: `attach` goes up to the best version that takes at most 0.7 of the measured line and fills the video's box, at two pixels for each CSS pixel at most. It goes down when the line proves too slow and little is held ahead, and does not take that version or a larger one again. A piece that is late with two seconds left gives way to the one of the smallest version. What is held stays, so entering full screen sharpens the picture only after what is loaded. Rejected: loading held seconds again in a better version, which the person pays for twice; going up to the same version again after a slow stretch, which shows as back and forth; staying at the smallest after one late piece, on a line that carries the next best; and three pixels for each CSS pixel, with which a phone held upright loads 720p of a wide video, about 16 MB a minute in place of 9.

Decision: that is the quality `automatic`. `sparing` goes up only to the smallest version with three quarters of the box's pixels on each side, of 480 lines at most, and holds one piece ahead in place of 30 seconds. `best` begins with the original, whatever the box or the phone, and goes down only on a line that is too slow. A number of lines stays with that version, and takes the place of what was loaded of another one. Why: [decision 0018](../../docs/decisions/0018-video-quality.md#5-what-a-person-sees). The app says which one holds, also where the system spares data.

Decision: by itself, on a phone no version above 720 lines plays, counted on the shorter side of the video, also in full screen. So on a fast line a phone held upright loads an upright video, the usual one from a phone, in 720p, about 16 MB a minute, and a wide one in 480p, 9 MB. A larger original plays only if nothing else is left. A phone is a coarse main pointer on a screen whose shorter side is below 600 CSS pixels, Android's own border to a tablet. A tablet counts as a desk, since its screen shows the difference. Rejected: the original on a phone, 75 MB a minute, which people with a data plan pay; the name of the browser, which lies and changes; the size of the screen alone, since an enlarged page makes that of a desk small; and the pointer alone, which holds tablets and desks with a touch screen.

Decision: a browser that cannot change versions plays on with the one it began with. After a failure at a change the player attaches again at the same position, with that version alone, which shows as a short pause. Rejected: a list of the browsers that can, which goes out of date.

Decision: `readPlayback` refuses more than section 9.3 of the storage protocol does. Byte ranges, discontinuities, gaps and `EXT-X-MEDIA` are allowed there, and `ws-video` writes none of them. Rejected: accepting them unread, after which a wrong part of a file would play. The reader has to learn them before the hub writes them.

## Comments

`src/comments.ts` moves comments over the hub's API (`crates/modules/comments/README.md`) with the generated client:

- `sendComment` sends a comment from `Session.signComment`, with `replaces` for one the reviewer sent back or the hub could not review. Sending the same signed comment again names the same comment, so keep it until the hub answers.
- `deleteComment` deletes one of the caller's comments. The hub answers a second deletion as the first, so a retry converges.
- `readOwnComments` reads the caller's comments that are not published, with the hub's state and reason, and verifies each with `verifyOwnComments`, whichever device of the account signed it. With `device`, the key id of one of them, it reads all that this device signed, the published ones too, and one that another key signed fails.
- `readPostComments` reads a post's published comments, pins each writer's root key from the hub's signed statement if the viewer has none, and verifies each comment with the directory answers served beside the page. Pass a viewer that already holds the account's own root key, as the feed's does: the read pins every writer the page names that the viewer has not met, the caller included.

Both reads return the comments that passed in the hub's order and count the others in `failed`, as the app does with posts it cannot verify, so one bad comment never hides a page. `readPostComments` keeps the first entry of each comment id on a page and counts a repeat as failed, and fails an entry whose comment id is not the id of the comment it carries, so no comment passes twice. An abort while it fetches root keys is the answer `{ ok: false }` with the abort, not comments that failed.

Decisions:

- Own comments are checked with the key standings the hub serves beside the writer's list, against the root key this device holds. `verifyOwnComments` never asks the hub for that root key. Rejected: pinning it from the hub's statement as for other writers, with which the hub could pass its own words off as the person's.
- `pinAccounts` in `src/directory.ts` reads every root key a page needs in one request, or one for each 32 accounts, one after the other, and again after a pause, a bounded number of times, for what the hub answers `busy`. An account that the answer leaves out counts as one that does not exist, so that terms somebody signed are not called false for want of a key. Rejected: a request for each key, which takes a page of 20 writers seven rounds; lists side by side, which fill the few places of the hub's directory with one reader; and a pause for each key, which would hold a page up longer the more writers it has.
- The signed body leaves out `replaces`, and `sendComment` adds it. Rejected: signing with `replaces` in the core's body, which would tie one signed comment to one send.

## Terms of a collaboration

`src/terms.ts` reads the terms of an accepted request (`crates/modules/collaborations/README.md`, collaborations protocol section 8). `readTermsOf` answers the versions the hub serves, newest first, each with what its exact bytes say and with the state of each side's signature: `missing`, `verified`, `failed`, or `gone` once the hub deleted the account that signed. `holds` is the highest version that both signed, not the one the hub names: the signature of the reader's own side verified, and that of the other side did too or is `gone`. It is `failed` and not `gone` if the hub calls the reader's own account deleted, or names a signer who cannot sign for that side. A version whose bytes do not parse, or that belongs to another request, number or pair of accounts, has `terms: null`, and no signature under it counts. `organisations` says which sides are organisations, by what the hub says of the other side and by what the caller passed for its own. A signature for such a side counts only from somebody else than the side, and one for a person only from that person. `signers` names who signed, for the app to show. `signTermsOf` signs the exact bytes of a version that `readTermsOf` answered and sends the signature with the number of that version. It throws for a version without `terms`.

Decisions:

- A missing answer, of the hub or its directory, fails the whole read. Rejected: showing the versions with those signatures as `failed`, which would call a true signature false for want of a connection.

## Stories

`src/stories.ts` moves stories over the hub's API (`crates/modules/stories/README.md`):

- `publishStory` publishes a story from `Session.signStory`. Sending the same signed story again converges. The hub publishes a story only while its clock is less than 300 seconds past the story's created at, so sign it when it is sent, and sign anew after an `expired` refusal. With `part` it submits the story as a draft of that part of a collaboration, and nobody publishes it. `publishImageStory` and `publishVideoStory` take the same option and then sign over a manifest that lasts. With `project` each of them sends the story into that project, where it shows instead of on its account's page. `membersOnly` tells the hub that the author read that only its members will see it, and the hub then refuses a project that is public with `project_public`.
- `publishApprovedStory` publishes what the other side of a collaboration approved. It takes the draft that `verifyStoryDraft` returned and signs a story that shows the same, over a manifest that expires. It sends no file, because the provider holds them since the draft came. If the provider lost one, or the account uploads elsewhere now, it refuses with `objects_missing` or `unsupported_location`, and only another draft helps. Rejected: asking for the files again, since the device that publishes may never have had them.
- `deleteStory` deletes one of the caller's stories. A second deletion gets the answer of the first.
- `endStoryMention` takes the caller's name out of a story that mentions them, for good. It succeeds for every story id, since the hub does not say whether a story mentions them.
- `readAccountStories` reads an account's live stories, pins its root key from the hub's signed statement if the viewer has none, and verifies each story with the directory answers served beside the list. `refused` hears of each account whose root key does not vouch for a story, with the one that was pinned then. It returns the stories that passed as `ShownStory` (a verified story with the hub's checked display hints, the delisted list and, for a video, `playback`: what a player may load, for `readPlayback`) and counts the others in `failed`, as `readPostComments` does, with a repeated id or an entry whose id is not its story's counted as failed. An image or a video story of which the hub delisted an original, or a piece of the video, is withheld and counted in `delisted`, not in `failed`, so the caller can tell "taken down" from "could not be checked". A video story whose derivation is missing or does not verify is counted in `failed`. A story whose block this version cannot show is counted in `unsupported`, not in `failed`. Like `readPostComments`, it pins whatever root key the hub serves for an account the viewer has no pin for, the reader's own account included: the app pins its own root key from the device at sign-in, before any read.
- `readProjectStories` reads the live stories in a project. They are of several accounts, so each is verified against the account that its own envelope names, and one that fails leaves the others. That a story is in the project is the hub's word alone, since no signature holds it. With `member` it reads in a signed request also what was sent for the project's members, and the caller's own that were taken off it, with `takenOff`.
- `readDeviceStories` reads the live stories that one device of the caller signed, also those in projects, and verifies them as `readAccountStories` does. One that another key signed, or whose id is not its own, is counted in `failed`, also where this version cannot show it. An app that reads the caller's posts by device compares the signer with `namesSigner`.
- `readFollowedStories` reads which accounts the caller follows have a live story, with each one's newest story id, in the hub's order: newest story first (stories protocol section 15). `isProject` says that the id is a project's, whose stories `readProjectStories` reads. The request is signed. The answer is a hint: it holds no story and nothing signed, so the app shows an account's stories only after `readAccountStories` verified them.

A story ends 86400 seconds after the publication time the hub signed (stories protocol section 8). The hub lists it until then by its clock, a story with media no longer than until its manifest expires; the viewer stops 300 seconds before then by its own, so that a viewer whose clock is behind by up to the skew never shows an ended story. A story the hub served shortly before its end therefore often fails with `expired` on the device. That is the clocks differing within the skew, not a fault of the hub, so `readAccountStories` leaves such a story out without counting it in `failed`. `VerifiedStory.expiresAt` lets the app stop showing a story it holds without asking again: stop once the greater of the clock and the viewer's `clockFloor`, plus 300 seconds, reaches it. The floor matters: with the clock alone, a device whose clock was set back would show an ended story again.

The client core signs text, image and video stories. `signStoryManifest` signs the expiring manifest for one image, `signImageStory` signs the story that names it, and `verifyStory` verifies each kind with the manifest the hub serves beside the story. `signVideoStoryManifest` and `signVideoStory` do the same for a video with its poster. They take a `DraftImage` or a `DraftVideo`, the types a post draft uses for its blocks, so a story with two blocks, a text block beside the image, or two languages is not expressible. `signStoryManifest` and both story methods refuse an aspect ratio other than 9:16 with `malformed` (stories section 7.2). The two methods for a video refuse a shape that no post may show either with `aspect_mismatch`. The manifest methods compute the expiry with checked arithmetic and refuse a `createdAt` for which it overflows. The story methods run the manifest's publishable check at the story's `createdAt` and refuse a manifest too old. Display hints go through `checkedHints` from `download.ts`, the same check the post reader uses; malformed or absent hints give `displayHints: null`. A `delisted` value that is not an array of strings makes the story unreadable (counted in `failed`).

An image or a video story can carry `words` at the top, in the middle or at the bottom of the picture (stories section 7.5), and every story can `mention` one account by its id (section 7.6). The signed story does not name the account: the core draws a key for this one mention, and the body for the hub holds the key and the account beside the story. `VerifiedStory.mentioned` is the account when the hub gave it and it matches what the story was signed with, and `null` otherwise. `hasMention` tells a moderator that a name was there; an app shows a reader nothing for it.

`publishImageStory` brings one image story to published, or says why not. It checks the draft, the image header and the 9:16 ratio before any request. Then it uploads the original as a post does ("Upload and download", with the same code, `OriginalUpload`), signs the expiring manifest, registers it, which waits for the hub's scan, signs the story and publishes it. The bytes must be upright: a JPEG whose orientation tag turns it by a quarter is refused with `aspect_mismatch`.

`publishVideoStory` does the same for a clean copy and its poster. The registration of the manifest starts the hub's check of the video, so the first call usually ends with `retry` and `scan_pending`. The hub refuses a video of more than 60 seconds there, with `video_too_long`.

| Result | Means |
|---|---|
| `published` | The story id and the publication record the hub signed |
| `retry` | Nothing to change: call again with `resumable`, after `after` seconds if that is set. The reasons are those of `publishPost` |
| `refused` | The person or the app must change something. `refusal.code` is a fault of the draft, or a code of the upload, the registration or the publication, by the rules of `publishPost`: `aspect_mismatch` for a picture that is not 9:16, `image_malformed` for one that is no image, `device_not_accepted`, `device_clock`, `delisted`, `account_not_served`, `expired` and the other codes of `MediaStoryRefusalCode` |
| `aborted` | The signal ended the call, between steps or inside a request |

Every result but `published` carries `resumable`, what a next call needs to go on, or the next draft after a `submitted` one: the uploads of the files that stay count for it. The app's story composer owns it, holds it in memory and passes it back with the same files and options, one call at a time; it does not outlive a reload. It names what the provider holds, the signed manifest and the signed story. So a retry sends the same bytes of the same story, whose id is the content id of its envelope, and the hub answers one it published with its first record. A retry uploads nothing the provider holds. Only an answer that proves that the hub did not publish the story lets the next call sign another. Until then `resumable.story` is set, and the story goes out as it was signed: a changed alt text, language or paid partnership label no longer counts, and a call without `resumable` can publish a second story. So a composer lets the person change the draft only while `resumable.story` is null. A story whose answer was lost may have been published and have ended. From 86400 seconds after its created at on, less twice the clock skew of 300 seconds, the call therefore answers `expired` and keeps the story: no later call with this `resumable` publishes another. `resumable` belongs to the files of one story and one device key or organisation; a value of others is ignored. For a changed story of the same files the composer may keep `uploads` and `provider`, with `manifest` and `story` null.

`onProgress` reports as for `publishPost`. `publishing` comes before the request that carries the signed story: until then an abort leaves nothing at the hub that could be published, unless `resumable.story` was already set: that story may be there from an earlier call.

The time window. The hub takes a manifest and a story less than 300 seconds old. When either is too old, the call signs both anew, once, and once more after it had to upload a file again. Signing anew uploads nothing. If that comes too late as well, it ends with `expired`, and the next call signs anew. A person on a slow connection therefore waits for the upload without a deadline, and only the registration, the scan and the publication must fit into the window.

An abandoned publication needs no request. The provider keeps an uploaded original without a manifest for its upload hold of six hours. The lease of a registered manifest ends 86400 seconds after the manifest's created at and is never renewed. The provider deletes the object once its leases and holds have ended ("Expiry of the media" in `crates/modules/stories/README.md`). The same holds for a manifest the call replaced.

Decisions:

- With `organisation`, a story is signed by its voice as a post is ("A post by an organisation"). A 403 `wrong_signer` also for a later copy means that the hub never published it, since it checks a published one at the time of its publication, so the run signs anew, once. Rejected: keeping it as a post is kept, which would hold the person up for a story that cannot be there.
- `publishImageStory` signs the manifest after the upload. Rejected: signing it before, which would spend the 300 seconds on a slow connection's upload.
- It signs anew once per call. Rejected: once per publication, which would leave a retry an hour later without a way to publish, and no limit, which could loop.
- `resumable` is a value in memory without a store. Rejected: the compare and set store of a pending post, which a value that ends with the tab does not need.
- Every `expired` from `verifyStory` counts as ended, not failed. The protocol uses the same code for a record published 300 seconds or more after the story's created at, so a hub that signs such a record is not counted either; its story is still left out. Rejected: a code of the core's own for a story that ended, which would split a code of the protocol and differ from the vectors.
- `VerifiedStory` carries the end, not the moment to stop showing. Rejected: a second time 300 seconds earlier, which states the rule of section 8 twice.
- A separate method for story manifests, not an expiry parameter on `signManifest`. `signStoryManifest` always sets the expiry to `createdAt` plus 86400 seconds. Rejected: an optional expiry parameter on `signManifest`, which would let a caller set any expiry on a post's manifest and would not enforce the protocol's 86400 bound.
- A content union, not optional fields. `VerifiedStory.content` is a discriminated union on `kind` ("text", "image" or "video"); a video's is the block a post's video has, so what reads one reads the other. Rejected: keeping `text` and adding optional image fields, which would let a caller read the wrong set.
- The key of a mention is drawn inside the core and leaves it only in the body for the hub. Rejected: a key the app passes in, which could be used for two stories and would then show that both mention the same account.
- A `DraftImage` or a `DraftVideo` instead of a `PostDraft`. Rejected: accepting a `PostDraft` and checking its shape at run time, which leaves four ways to pass a draft the method must refuse.
- The wrapper withholds a delisted story and counts it in `delisted` apart from `failed`. Rejected: counting it as failed (the app's sentence for failed stories says they could not be checked, which is false for a story that was taken down) and returning it with the list for the app to withhold (a story is nothing but its picture or video, so every caller would have to repeat the check).
- Only `unsupported_block` counts as `unsupported`: the core gives that code after the author's signature verified. `unknown_critical_extension` stays in `failed`, since the hub's record can cause it too. Rejected: counting both, which would tell a person to update the app for a story nobody proved to be the author's.

## Conversations

`Messages` in `src/messages.ts` holds the conversations of this device ([docs/protocol/messaging.md](../../docs/protocol/messaging.md)). The app's pages open them with the first look at messages (`apps/mobile/README.md`).

- `Messages.open` takes the session, its client, a viewer state and a `MessageStore`. A device that opens for the first time makes its MLS identity. On the web the first call loads the messenger, a script of 5.5 MB, 1.7 MB with gzip. It fails if that does not arrive, and the next call tries again.
- `sync()` reads the queue to its end, sends what waits, and gives the first error, or `null`. A refusal of the hub for one conversation does not stop the others. Call it after `open`, `start` and `send`, and every so often. Once an hour, and at the first call, it also publishes key packages where they run short and compares the devices of each conversation with the directory. A hub that refuses the key packages does not stop it; the device tries again a day later.
- `start(account)` gives the newest conversation with an account that is not over, and makes one if there is none. `not_reachable` gives no reason, because the hub gives none.
- `startGroup(accounts, name)` starts a group with two other accounts or more. `invite`, `expel` and `rename` change it, and work for the account that started it alone (`group.founder`). `rename` writes the name down as `send` does a message, and the next `sync` sends it. `invite` and `expel` come back when the hub took the change, and make it again if a commit of another member came first. If the hub did not confirm the start or the change, the result is `waiting`: the next `sync` sends it again, and `members(id)` shows later whether it counted, as a commit of another member or a refusal can still void it. Rejected: an error, after which the change happens anyway. Any other `GroupResult` that is not `ok` says why nothing changed, and names the accounts as far as that is known. `members(id)` says who is in it, and `group.full` that a device of a member did not fit in.
- `openThread(request)` opens the thread of an accepted request to work together (protocol section 7.9). It gives the group that carries it, or starts one if the hub knows none. `thread_exists` says that the group is there and this device is not in it yet: a device in it brings it in, and a later `sync` reads the welcome. `thread_closed` says that nobody writes there now. `group.thread` names the request and `group.founder` is `null`. Each device in it compares the group with the hub's list once an hour, and at once after `openThread`, and brings in who is missing. The hub hands out two key packages of a device a day, so that can take a day. Whoever is no longer on the list reads `ended`. A thread in which nobody else is stays `open` with no `members(id)`, and its messages wait for whoever comes next. Rejected: a call for the app to bring somebody in, which would work only while a page is open.
- `replace(id)` starts a conversation in the place of one that is over on this device, `behind`, `stuck` or `restored` (protocol section 8.10). Only a person starts one, so the app offers it and never calls it by itself. It first reads the queue, since a member may have added the device again: then it gives `id` itself. It takes everybody who was in the old one by what this device knows, or the people of a thread by the hub's list, and leaves out the account whose commit this device refused. The new conversation has the old name and `replaces`. `missing(id)` names whom the hub gave no key package of; each comes with a commit of its own, by the hourly comparison. `before(id)` names the conversations that are over here and go on in `id`: the app shows their lines in front, as one conversation, and lists `id` alone. The device then tells the hub that it went on (`followed`), again with each `sync` until the hub took it, and asks no more to be added to the old one. `already_replaced` says that another device was first and its welcome comes. The hub refuses a start as a whole if somebody left meanwhile, and names them in `accounts`. Then the device starts once more without them. Rejected: a try for each account alone, as the hub takes ten creations an hour. A conversation that waits for the hub takes no messages, because the hub can still refuse it for that of another device.
- **A replacement that another device started.** The device goes on in it at once if it can check with its own state that everything fits (`#follows`, protocol section 8.10): the old conversation is over here, nobody is there who was not in the old one, the founder is the same, and an account is left out only if this device refused its commit itself. Then `before(id)` names the old one. In any other case the conversation is `asking`: its lines show, `send` gives `null`, and the device brings nobody in. `question(id)` says what the app has to tell the person: who added this device, whether the old one still works here, who is missing and who is unknown. `goOn(id)` answers yes. `end(id, "group")` declines and leaves this group alone, `end(id)` leaves the whole conversation, all that `together(id)` names, and nobody brings the account back. A direct chat in whose place another device began a new one is `moved(id)`: `send` gives `null` for it, and `start` passes it over, also if it still works here. A conversation with others `before` it is always left as a whole. A device that restored the conversations knows from the backup which one took the place of which and who founded a group. It goes on in the newest without a question, and the older one stays over, whichever of them a member adds it to first. A device that does not know the old conversation joins as in any group. An account that left the old one leaves the new one too. `leftOut` of a conversation says when the hub told that others go on without this account.
- **Somebody who came back by mail** (protocol section 7.10). `cameBack(account)` says when, and whether it `asks`: this device knew the account before, and its person has not said yet that it is them. `asksAbout(id)` names those about whom a conversation asks, and `isThem(account)` is the yes, for every conversation on this device. Another own device asks for itself. Until then no device of theirs comes in from here, a start or an invitation that needs one gives `came_back`, and what the person writes to them waits. `isInside(id, account)` says that they are in the group already, so the others there may write to them: they brought this device in, or another own device did while they were there. Whether it asks is one field with the account in the index, `back.asks`. `#meet` sets it for an account that this device knew, and `knownBefore` once a backup names somebody. Only `isThem` ends it. Rejected: working it out from the conversations, whose state changes while the question stands. For each account the index also keeps the id of the last root key change that needs no answer. Rejected: the root key itself, 2.6 KB for each account in a row that every message writes anew.
- `send(id, text, replyTo, words)` writes the message down, and the next `sync` sends it. `replyTo` names a message of the conversation, or a story by its id, of which the hub learns nothing: whoever shows a line with one looks for the story themselves, and must not ask the hub for it by its id. Its line is `waiting` until the hub took it, then `sent`; `refused` if the hub refused it, such as for a block; `late` if the conversation ended before the hub confirmed it, also when the device comes back into the group: others may be in there by then. The other account can have a `refused` or a `late` one: the hub took it, its answer was lost, and the block or the end came before the next try. `conversations` lists them, and `lines(id, from, to)` reads their lines, among which are changes of the devices. With `words` it takes the unsent words of that name away in the write that has the line, and calls `onWritten`.
- `keepUnsent(words)` keeps what stands in the fields of the app and is not sent, by names that the app gives, and `unsent()` reads it. An empty text drops a name. It waits for no `sync`, since a phone can end the app while one waits for the hub, and asks for the words only when it writes. A row of them that does not open counts as empty and goes with the next write, so it keeps no message from going. A tab leaves alone what another one keeps under other names. No backup has these words. Rejected: a call that waits its turn as `send` does, which would write them too late; and a row for each name, whose number would show.
- `sendPhoto(id, { bytes, mediaType }, caption, words)` seals a photo under a key of its own and writes it down with its line, whose `photo` says where it lies and how to open it. The photo has to be prepared as one of a post is: nothing here takes a place or a camera out of it. `uploadPhotos()` brings what waits to the hub's storage and says for each that did not get there why; the next `sync` sends the messages. A photo that waits holds up no text, and a new start of the app still finds it. One that the hub or the storage refused is a `refused` line, and the device keeps nothing of it. Neither says how much of a photo went, since `fetch` does not. `words` are the unsent ones, as for `send`.
- `openPhoto(photo, { addresses, gate })` gives the photo of a line once its bytes, its key and its size fit. The sender chose the providers it names, so the caller asks the person first where one can be somebody's own computer, as `gate` allows. The photo is only in the answer: nothing here writes an opened one down, and the caller must not either.
- A line shows a photo in the types of `hubImageTypes()`. Of an AVIF `openPhoto` gives only a file in the form that our apps write, and calls any other `damaged`, since no hub has read it before the decoder does. `sendPhoto` refuses such a one with `media_type_not_supported`. A file of another type is a message that this version cannot show. A video or a sound needs more: a download in pieces, since one is opened whole here, a player, and a limit other than that of a photo.
- A received message carries `evidence`: the sender's device, the epoch, the hub's tag and the opening key, with which the hub can check who wrote it once somebody reports it. The device checks all of it as the message arrives but the tag, which the hub alone can. It lies in the row of the message and goes with it. Without it nobody can report the message: one of this device, one that this version cannot show, or one that came before devices kept it.
- `reported(lines)` gives the lines that a person chose in the form in which `POST /moderation/reports` takes them, and `null` if one of them has no evidence. A message with a photo hands over the key of that photo, so the hub can open it for a moderator while it still stores it. The conversation's id is the `group_id` of the report.
- `seen(id, lines)` says that the person saw a conversation up to a line, and `unread` whether the other account wrote since. It is a yes or a no: nobody needs the number.
- In a group the line of an account that this one blocks says that it wrote, and not what (`hidden`). A name that a blocked founder gives the group counts as a message: the old name stays. The text is not kept, so it does not show after an unblock either. Rejected: keeping it and leaving it out on each page, where every list, notice and announcement would have to ask for the blocks. A device that is brought into a group with a blocked account leaves it at once, and the group has no lines (protocol section 7.2).
- `end(id)` leaves an open conversation, with all that it replaces and all that replaces it, with every device of the account, which is `left` at once. The next `sync` tells the hub, and asks again if a commit came first. The other account's next `sync` makes it `gone`, and its commit takes the devices out.
- Any call can fail or end with the page. Open again over the same store and call `sync`: nothing is lost and nothing shows twice. A request goes out only after the state it came from is stored, an entry of the queue is acknowledged only after what it led to is stored, and a message sent again keeps its id, by which the other device drops the second copy.
- `backup` writes the backup of this device (protocol section 11). `backup.start(rootKey)` turns it on while the person makes the account or types the phrase, and signs the key that the devices seal to if the hub has none of this phrase. Without the root key it takes the key that the account has, or answers `needs_key`. `backup.run()` belongs after each `sync`: it writes at most once an hour and only if something is new, a message or which conversation took the place of which, and before a sign-out `run({ now: true })` writes at once. Between two tries it answers what the last one came to, so an app that calls it often still knows why a backup is missing. `backup.decline()` notes that the person wants none. `backup.list()` names the backups of the account and says which is `own` and which are `behind`, so that an earlier key still opens them, and `backup.delete(device)` deletes one, by default that of this device, which then writes none any more. `backup.state` says whether the person `answered` on this device, whether it is on and when the hub got the last one.
- `backup.restore(rootKey, { addresses })` brings back what the other devices of the account backed up, also those that are signed out. It says for each backup what became of it: `whole`, `partly` if a part did not come, `other_key` if it names an earlier key and does not open, or `unverified`. It goes by the key that the backup itself names, not by the hub's list. Known limit: of a backup that names an earlier key, the library does not say whether no key fits or somebody changed it, so both are `other_key`; telling them apart needs a code of its own from `BackupKeys.open`. With `signal`, as at a sign-out, a restore stops: it asks for nothing more and puts no line on the device. What came stays, no message comes twice, and another call brings the rest. A conversation that this device is not in is `restored`: its lines show, `send` gives `null` and `sync` leaves it alone, because the device has no keys of the group. Any device that is in it, of any account, adds this one within an hour of being online, and then it is `open` with the lines it had. `start` begins a new direct chat meanwhile.

A `MessageStore` keeps rows of bytes under names and writes several of them in one step (`src/messageStore.ts` states what one must do). A row holds a record of the MLS state, the list of the conversations, one line of one, a photo that waits for its upload, or the words that are not sent. Each is sealed with XChaCha20-Poly1305 and bound to its name, except `head`, random bytes that change with every write. Each device key has rows of its own. A line is stored under a keyed hash of its place. Without the key a store shows how many records and lines there are in all, their sizes and when they change (`crates/ws-mls/src/state.rs`, "What the store shows and does not show"). That tells how many conversations there are, since each has the same kinds of record, but not whose they are or which lines belong together.

| | Key | Rows |
|---|---|---|
| Phone | Comes from the device key, which is sealed under the storage key of the phone. It never reaches JavaScript. | A file for each, in the folder that no backup takes (see "Storage on a phone"). |
| Web | Comes from the device key, which is in the account record. It stays in WebAssembly memory. | `IndexedDbMessageStore` of `apps/mobile`, a database of its own beside the one of the account record. |

- **A device that cannot go on.** After 30 days away the hub drops what waited for the device, and the conversation is `behind`; after a broken commit or welcome it is `stuck`. The hub names each group in which the device fell behind at every read of the queue, however long ago the entries went. For each such group the device asks to be added again (`POST /messaging/groups/{group}/lost`), once a day, and in at most 10 groups with one `sync`. A device of any member that can go on reads that it waits, pauses for up to a minute, and adds it with its next commit if it still waits. Then the conversation is `open` again, with a gap where the lost messages were, and no line says that devices came or went. Known limits: with nobody else online it stays as it is until a person calls `replace`; the devices of one account can add a device to two groups a day, as that is how many packages the hub gives the account of it. A message to a device that is behind shows as `sent`, which says that the hub took it, not that a device got it.
- **Two tabs.** Every tab can read and send. A write counts only if `head` is still the one the tab last saw, so of two operations on one state the first counts, and the other tab reads again and repeats its own. No key is used for two messages.
- **Sign-out and account deletion.** The app calls `erase()` of the store once the session is gone, and at each start without one. A tab that is still open then fails with `signed_out` and writes nothing. If the erasing was interrupted, the next `erase()` removes the rows that are left. Erased is what the store no longer hands out: a browser can keep the deleted bytes in its files for a while, those of the device key in the account record too, so until it writes over them somebody who reads the disk could open the rows. At a sign-out the hub deletes the device's queue and hands out none of its key packages any more; it deletes those at the account's next publish. With an account it deletes both.
- **A backup that is gone.** A device whose backup the hub does not have any more writes none and says `gone`, until the person asks for one again on that device: another device of the account deleted it. Known limit: the device learns it only when it would write the next one.
- **A restore gives lines other numbers.** The messages of a backup go among those that the device has, by time. A send, an upload or a backup that runs beside it, also in another tab, sees that the numbers changed and starts over.

Decisions:

- Each device key has rows of its own. Rejected: one set of rows that a new session clears, with which a tab of the old session and one of the new erase each other's.
- The keys that seal the rows come from the device key. Rejected: a random key beside it in the secret store, a second secret that could outlive the sign-out or be lost without it.
- The first write counts. Rejected: one tab that holds a lock and works for the others, which stops every tab while the browser has that one asleep.
- A sealed photo waits for its upload in a row of its own, which goes with the upload. Rejected: the photo as it is, sealed once more with each try, whose other content id would leave a copy at the storage after a lost answer.
- The upload runs beside the other calls. Rejected: as a part of `sync`, which would hold up every text for as long as a photo takes.
- A backup reads and seals between the other calls and uploads beside them, as a photo does. A full part is noted as soon as it is uploaded, so a stop brings it no second time. Rejected: noting all of them with the index, after which a long history on a poor line would start over with each try.
- If the hub has lost a part, the device uploads all of them again, once in a run. Rejected: only the lost one, whose lines the device would have to find again among parts that it does not keep.
- The parts of a backup load from the last one on, and the restore keeps what came before the network went. Rejected: all or nothing, with which a long history on a poor line would never come.
- The first backup of a device that restored others brings all messages in parts of its own. Rejected: naming the full parts of the old one again. Its lines have other numbers here, several backups can hold the same message, and the hub keeps a part only as long as an index names it. The price is one upload of the history.
- A device deletes a backup that it took over once its own holds the messages, the device that wrote the old one is signed out, and nothing was written into it since. Rejected: also that of a device that is still signed in, which would find its backup gone and write none any more.
- A line is a row of its own and is read when it shows. Rejected: a row for each conversation, which every message would write again as a whole.
- Each member's device waits a random time of up to a minute before it adds one that lost its place. Rejected: adding it at once, with which every member that is online takes one of its key packages for a commit of which one counts; and one member that the hub picks, which can be offline.
- A device that lost its place asks again after a day, and after an hour if the hub gave an error. Rejected: asking once, after which a lost answer or a commit that took nothing would leave it out for good.
- A device that the directory lists and for which the hub gave no key package is asked for once a day, and at once when it begins to wait to be added again. The hub does not say which it left out, or why. Each account waits for itself, also the person's own, whose packages an answer uses up as well. An account of which the hub gave none at all, as during a block, is asked again after an hour, then after two, four and so on up to a day: that uses up no package, but it counts against the 50 requests an hour of the account. A new device then has its messages at the latest a day after an unblock. Rejected: asking at each comparison always, which uses up the two packages a day that it gives of a device; and every hour for as long as a block stands, with which some dozens of blocks would leave no request for anybody new.
- On the web the messenger is a WebAssembly module of its own, which loads with the first `Messages.open`: nobody loads it who writes no message. Rejected: one module, which every visit would load at three times the size. Both come from `ws-ffi`, the second with the feature `messenger`. Rejected: a crate of its own, since the phone's library needs the types of both, and UniFFI would then split its bindings in two.
- The device key never leaves the first module. `Session.messengerKeys` makes there what the messenger needs of it: the two keys that seal the rows, and for a new store an MLS key with its certificate. The second module copies them from the memory of the first straight into its own, and both wipe their copy of the buffer. What changes is that these keys, which open the conversations and write in them as this device, but sign no request to the hub, are now in the memory of two modules. A script on the page could read either before. Rejected: opening the session in the second module too, which would hold the device key in both; and a JavaScript array between them, which nothing wipes for certain.
- The first module verifies the directory's answers, since it has the viewer state, and the second takes its word. Rejected: a second viewer state, whose pins could differ from the first.

## Passkeys

`@whitespace/crypto/passkey` gets one secret of 32 bytes from each passkey, by the PRF extension of WebAuthn. [Decision 0016](../../docs/decisions/0016-sign-in.md) says what it is for, and ["Openers"](#openers) what becomes of the secret.

```ts
const passkeys = browserPasskeys(passkeyHost(process.env.EXPO_PUBLIC_WEB_APP_URL));
const made = await passkeys.create({ account, name: handle, existing: [] });
// `made.secret` is null if the provider gives it only to a passkey in use.
const used = await passkeys.open([made.id]);
```

- `used.account` is the account id that the passkey was made with, or `null`. It says whose passkey it is when the hub knows no copy for it, and proves nothing.
- Each call shows the system's sheet once. An app calls it from a press, or a browser may refuse.
- `passkeys.question` says whether the system asks right now, and `close()` ends that. The caller hears `dismissed` at once, and what the system still answers is wiped. Android shows somebody without a passkey a small bar that stays until it is closed, and a browser can keep its sheet behind the page, so offer the other ways while the question is open, and close it when the person takes one or leaves the page.
- A failure is a value with a `reason`. `dismissed` covers a closed sheet and a person without a passkey, because a browser and an iPhone do not tell them apart.
- Passkeys belong to the host for good. Another host reaches none of them. Without `EXPO_PUBLIC_WEB_APP_URL` it is `localhost`, which only the development server allows: every other build of the app fails without the setting, and `deploy/setup.sh` refuses a release that was built for another host than its own. A browser takes no address in numbers, so a page on `127.0.0.1` has no passkeys.
- In the phone apps `nativePasskeys(module, host)` gives the same `Passkeys`, from the module [passkey](../../apps/mobile/modules/passkey/README.md), which says what is different there. It asks for the same PRF input, so a passkey that syncs from a phone to a computer should give the same secret in both. Nobody has seen that yet.
- `memoryPasskeys()` of `@whitespace/crypto/test-passkeys` is a password manager in memory for tests. It can refuse, leave the question open, keep the secret back at creation, have no PRF and lose everything. No source that ships may import it, which `apps/mobile/src/__tests__/no-test-code.test.ts` checks.
- The challenge is random and thrown away. Rejected: checking the signature, which protects nothing here, as the decision says.

## Openers

An opener is a passkey or a key file that opens the account (identity protocol section 21). The 32 bytes that `passkeys.create` and `passkeys.open` give, or those of the file, make an `Opener`. The hub keeps a copy of the root key sealed to each opener, and a list of the openers that the root key signs.

**What an app calls.** `openers.ts` does the steps below against the hub, for passkeys:

| Call | What it does |
|---|---|
| `signInWithPasskey` | Finds the account of a used passkey, checks what the hub sent, and enrols this device. From there on it is as after `signInWithPhrase` |
| `readOpeners` | The account's openers, verified with the root key that this device holds, whether each ever opened the account, and which day the hub took it and from which device (`takenOn`, `takenBy`, by the word of the hub). The device keeps the newest list that it has seen, also over a restart and for all tabs, and refuses an older one or none (`unverified`). `requests` holds what devices ask for, each verified with what the directory says of its device and with what this device learned before, so a hub cannot bring back a device that this one saw revoked. One that does not verify, or whose device the directory did not show, is left out |
| `openRootKeyFrom` | Opens the account's root key for one act, by a used passkey, whose secret it wipes, or by the typed words. The caller disposes it. `opener` says which passkey it was. `closed` and `other_account` say why a passkey does not |
| `signPasskey` | Signs the list with a new passkey. It asks the hub nothing, so whoever is offline after the touch keeps what it gave |
| `signOpeners` | Signs the list that follows `before` on a device without the root key, which the caller opened: with another passkey, without one, or both. `openedBy` is the `opener` of that key, and a list without it is refused as `opener_ends`. For a passkey that a device asks for, `add` is that entry of `requests`, and it is verified again with a fresh answer of the directory |
| `sendOpeners` | Sends a signed list, as often as it takes. Do not sign another one for a lost answer |
| `requestPasskey` | Asks the other devices of the account to put a new passkey of this one on the list, for 7 days. Asking again takes the place of the last request, so after a lost answer do that |
| `endPasskeyRequest` | Ends the request of a device: a no, or the device takes back its own. A new device gets `device_too_new` for that of another one |
| `provePasskey` | Runs a whole sign-in with a used passkey, up to the enrolment, from what the hub answers now. If it ends at the root key of this device, and the hub confirms the list, the device forgets its root key |
| `removeLastOpener` | Takes off the last opener that opens the account, for an account with another way back. The device stores the root key first, see below |
| `resumeLastOpener` | Sends that list again, at a start of the app, if its answer never came |

- The device that made the account keeps its root key until `provePasskey` succeeded. Each step before can fail or be cut off, and `readOpeners` says at the next start how far it got.
- `closed` is the answer for a passkey whose account is there and does not have it, and `no_account` for one whose account is not there. Both follow from what the hub says, unsigned.

**Taking the last opener off.** The person opens the root key with that opener, and `removeLastOpener` gets it. One write puts the root key and the signed list into the account record, and only then the list goes out.

| The app ends | What opens the account |
|---|---|
| Before the write | The opener. Nothing was sent |
| After it, or without an answer | The device. If the list did not arrive, the opener too. `resumeLastOpener` sends the same list |
| After the hub took the list | The device |
| After the hub refused it | The device and the opener. The person proves the opener again (`provePasskey`), or tries again |

- While the list is in the record, `provePasskey` and `forgetRootKey` leave the root key, and `replaceRootKey` throws `AccountRecordChangedError`. `provePasskey` also leaves it if anything wrote the record since it began. Else another tab, which saw the opener on the hub's list a moment ago, could delete the root key while the list without the opener is on its way. Rejected: storing the root key alone, which leaves that gap.
- The record holds either such a list or a root key change. A new root key drops the list, because the old one signed it.
- The caller asks whether the account may be without an opener. These calls do not.

The rest of this section is what these calls do, for an opener of another kind.

**A new account, with its first passkey**

```ts
const opener = crypto.opener(secret);
secret.fill(0);
const add = opener.entry({ account, hubRootKey, rootKey: rootKey.verifyingKey, credentialId: made.id, name, madeAt });
const before = crypto.noOpeners(account, hubRootKey);
const { envelope, shares } = rootKey.signOpeners({ before, keep: [], add, signedAt });
```

`secret` is `made.secret`, or that of a `passkeys.open([made.id])` if the provider gave none yet. `envelope` and `shares` go to the hub.

**Proving that a passkey opens its copy.** Do this before the person gives up the last other way in, such as the 24 words:

```ts
const used = await passkeys.open([made.id]); // another press, and the system's sheet again
if (!used.ok) return; // the other way in stays
const fresh = crypto.opener(used.secret);
used.secret.fill(0);
fresh.openShare(account, rootKey.verifyingKey, share).dispose();
fresh.dispose();
```

- If any of it fails, the other way in stays. Take the copy that the hub gives back, so that the proof covers what the hub kept.
- The secret that came with the creation proves nothing here, because a provider can compute another one the next time. An opener made of it makes an entry, but its `openShare` and a `signIn` with it throw `invalid_input`. The mark is on the array itself, so nothing refuses a copy of it: hand on the array you got.
- `openShare` returns a root key that can sign. Dispose of it at once.
- For a key file, read the file again that the person saved, and make `fresh` from it. `newKeyFile` gives no secret, so an entry can only come from a file that was read.

**Signing in on a device that knows nothing.** The device asks the hub with `opener.id` and nothing else, and gives the whole answer to `viewer.signIn({ opener, share, openers, statement, changes })`. That checks everything in one call, pins the root key, and gives the account, the root key to certify the device with, and the list. If it throws, the device stops: it sends nothing more, and offers no way to go on anyway.

**Changing the list.** `viewer.verifyOpeners(account, envelope, newest)` reads the hub's list. `newest` is the `envelope` of the last list this device saw, which the app stores, so that no older one takes its place. `rootKey.signOpeners({ before, keep, add, signedAt })` then signs the list that follows. `keep` names those that stay:

| The person | Call |
|---|---|
| adds a passkey | `keep` with all ids, `add` with the new entry |
| removes one | `keep` without its id, `add: null`. For the last one see "Taking the last opener off" |
| replaces the root key | The same call on the **new** root key, with the list of the old one as `before`. `shares` then holds a copy for every opener in the new list. An `add` has to be made for the new root key |

- Show the person every opener of `before` first, and sign only because they changed something. A hub can hand out an old list, so what they do not recognise is for them to see.
- `keep` has no default. Before a new root key the person chooses what stays, and nothing is chosen for them.
- The name and the day of an opener are what its maker wrote. Refuse a name that nobody can see when you make an entry, and show such a name as "without a name".

**A device without an opener at hand** calls `requestPasskey`, and the others read `requests` and call `signOpeners` or `endPasskeyRequest`. Below these, it makes an entry and sends `session.requestOpener(entry, signedAt)`. Another device of the account checks it with `viewer.verifyOpenerRequest(account, standing, request)`, shows it, and after the person's consent passes the result to `signOpeners` as `add`. A request ends after 7 days.

**Key files.** `newKeyFile(crypto, notice)` makes a secret and gives the file as `bytes`, its `name` and the id of its `opener`. Save the bytes, wipe them, and let the person choose the file again. `openKeyFile(crypto, bytes)` gives the same `opener` and `name` with the `secret`, or `null` for any other or damaged file. What it gives goes where the answer of `passkeys.open` goes: into `signInWithPasskey`, `openRootKeyFrom` and `replaceRootKey`, which wipe the secret. In `signOpeners` it is a passkey whose `id` is `null`, and `name` is what the list calls it, so the person finds the file that an entry means.

The format is read here and not in the Rust core. It is one line of fixed length in at most 4096 bytes, read digit by digit in memory-safe code, and the core checks it by computing the opener. Rejected: a parser in `ws-protocol`, which would add an entry to both generated bindings and a new WebAssembly module for these few lines. Rejected: a regular expression over the text, because nobody can wipe a string that held the secret.

`Opener` has no stored form. Make one for the act that needs it, and `dispose()` of it and of the root key afterwards. `crypto.opener(secret)` wipes only its own copies: overwrite yours with `secret.fill(0)`.

| Code | Meaning |
|---|---|
| `bad_signature` | The copy is for another opener, or somebody changed it |
| `opener_mismatch` | The hub's list does not have this opener as it was made, or an entry was made for another root key |
| `root_key_changed`, `root_key_replaced` | The root key changes do not lead from this opener to the root key of the copy |
| `wrong_account`, `wrong_audience` | An entry was made for another account, or for another hub, where it would open nothing |
| `broken_chain` | The list is older than `newest`, or the changes do not fit together |

Rejected: one call for each act, "add", "remove" and "replace". A new root key can do all three at once, and each call would have to say what happens to the rest. Rejected: `signIn` as separate steps, of which an app could leave one out.

### The mail address and the way back by mail

The root key signs which mail address the account has, and whether somebody who reads its mail may give the account a new root key (identity protocol section 23). `verifyRecoveryConsent` reads the last such statement, and `consent.address` says `none`, `notices` or `way-back`. `rootKey.signRecoveryConsent` makes the next one. It takes the one before as a value that was verified, or `noRecoveryConsent` for an account that never said anything, so it counts the number itself. A new root key counts from 1 again and gets the old one's statement as `before`.

Each statement has a new salt for the hash of the address. The caller sends the salt to the hub beside the statement and the address, and to nobody else: with the salt, whoever reads the statement can try addresses against it. The caller wipes the salt with `fill(0)` once the hub has it. Only a change of the root key that waits for its answer keeps the salt, in the sealed account record, because the same body has to go again. `consent.isFor(address, salt)` checks what the hub gives out later.

`newRootKey.recover` signs the way back itself, with the statement of the lost root key inside. It fails here and not at the hub if that statement does not allow it.

Others meet the way back in one of three ways.

**What the person published.** A read pins the new root key, but it counts only for a caller that says it shows the mark: `cameBack: "shown"` for `readPost`, `verifyComments` and the reads of stories, and the same word as the second argument of `verifyPost` and the other checks of `ViewerState`. For everybody else what the account signed fails with `root_key_recovered`, `pinnedRootKey` answers `null`, and `keyStandings` and `verifySharedDerivation` fail, also where another read pinned the root key in the same viewer state. A new caller that knows nothing of this therefore shows nothing of the account. Every `VerifiedPost`, `VerifiedComment`, `VerifiedStory` and `VerifiedTermsSignature` has `cameBackAt`, the date to show beside it, or `null`. `readCameBack` gives the same date for the person's page, also where they published nothing. The app shows it wherever it shows the content or a draft of it, and the admin app beside a reported post, comment or story and a post that a curator reads. `TermsVersion` has it for each side whose signature verified, also for a signature from before the way back: the hub alone says when it received one. Rejected: a mark only for signatures received later, which a hub could leave out with an earlier time that it never signs.

- It counts 90 days from the later of two times: the one in the statement, and when this viewer state learned that a root key it had pinned gave way. A state that only just met the account has the first alone (directory protocol section 8.8).
- It stands on all that the account published, also on what the lost root key's devices signed. Rejected: only on what a new device signed. The statement itself says which devices those are, and whoever came back wrote it.
- A viewer state never does this for an account that it `keeps`: the own one, an organisation whose root key the device holds, and any pin from storage. There `root_key_recovered` stays, and what the new root key vouches for does not verify.
- Rejected: `pinAccounts` answers the dates beside the pins. The next caller drops them, and nothing fails. Also rejected: a caller of `pinAccounts` says whether it shows the mark. All reads of a session share the pins, so one that says so would let in all the others.

**The members of an organisation.** `OrganisationKeys.members` shows somebody who came back with their new code. Their `confirmed` is `other_code` where this account confirmed another code of theirs before, and `no` otherwise. `cameBackAt` is there for the 90 days alone. `share` gives their devices nothing before `confirm` has the new code.

**A conversation.** `accountStandings` fails with `root_key_recovered` for every account with a way back among the changes of its root key: also after a post took it, after a later planned change, and however long ago it was. `Messages` alone says `cameBack: "asked"` and gets the devices all the same, because a commit by which another member brought one in has to verify. Instead it asks `rootKeyPast` whether a way back came after the root key change that it knew, and brings no new device in before a yes: see `cameBack` there.

Everything else goes one step at a time. `servedRecovery` finds the way back and pins nothing, and only what it returned can go into `viewer.takeRecovery`. Rejected: a call that takes any root key by its bytes. With it, a screen takes the new key without anybody having seen a word about it.

`recoveredAt` is the word of whoever signed the way back, without the 90 days.

The client calls all of this for the address:

- `readAddress` reads the address and checks it with the root key that the device pinned. The store keeps the newest statement, so an older one fails with `broken_chain`. A hub that takes no addresses answers `email_unavailable`.
- `signAddress` signs the next statement with an opened root key. It asks the hub nothing.
- `sendAddress` sends it, with the code from the mail for a new address. After a lost answer or a wrong code the same statement goes again, without a second touch.
- `replaceRootKey` reads the address first and signs the same one, for the same use, with the new root key.

**A change of the root key does not wait for the address,** since it may be about a thief. After five seconds without an answer, after a failure or an answer that does not hold, and on a blocked device, it goes without a statement. The hub takes it like that if the account has no address, if the device is blocked or if the hub cannot open the address. The result then has `address_unread`, and an address gets notices alone until the new root key signs for it.

In every other case the hub refuses a change without a statement (`email_consent_missing`). The new root key then reads the address once more, for up to 15 seconds, and signs without a second touch. If that fails too, the result is `waiting`, and the person starts the change again with the same new phrase, or with a passkey that stays. No other device can bring this about by asking a lot: the read counts for each device alone, as the change itself does. Rejected: to wait for the address before anything is signed. Then whoever keeps that one answer away also keeps the old root key in force.

Somebody who has nothing left begins a way back with this:

- `beginWayBack` makes a device key for the account and stores it, then starts with the code from the mail. A repeat after a lost answer goes with the same key, which the hub takes as the same start. A refusal deletes the key again, unless another tab brought it to the hub meanwhile.
- `waysBack` lists what this device began, and asks nobody. The store holds the key, the handle and the times, and neither the address nor the code.
- `readWayBack` asks the hub. `times` is `null` if none runs. The key stays then, and goes with `forgetWayBack`. Rejected: deleting it at that answer, since a hub that is wrong once would then end the wait. From day 14 on `address` says where the code of the last step goes.
- `askWayBackCode` has that code sent.
- `finishWayBack` takes the account: it makes the new root key, signs what the hub gives out, and sends that with the code. The root key and the signed step are stored first, since a hub that took them knows no other root key. They stand in the record of the way back itself, so one write ends all of it. Rejected: a name of its own, where a second tab could leave a root key behind that no screen removes. After a wrong code or a lost answer the same step goes again. If a device came or went meanwhile, the same root key signs anew. It signs only for the `address` that the person saw. If another tab took the account first, both `finishWayBack` and `readWayBack` answer with its record.

After it the account record holds the new root key, as after a sign-up. If the answer got lost for good, the next `readWayBack` finds that out and gives the `record`. The step brings no openers and no backup key: the app makes the first ones as for a new account. `forgetRootKey` also deletes the copy that stays if the app ended between the account record and the end of this call.

The record of a way back belongs to no account of the device, so a sign-in to another account in the 14 days leaves it.

### What a screen calls, in which order

"Reads the openers" is `GET /identity/openers`, then `verifyOpeners` with the newest list this device knows of. "Touch" is `passkeys.open`, then the lookup of the opener and its `openShare`, which gives the root key. As long as an account can have 24 words, `crypto.readPhrase` of them is another way to the root key wherever this page says touch. "Wipes" means `dispose()` of every key and `fill(0)` of every secret.

| The person | The calls, in this order |
|---|---|
| gives the account its first passkey | Reads the openers. `passkeys.create`, `entry`, `signOpeners` with all ids and the new entry, `PUT /identity/openers`. Then a second touch with the new passkey, on the copy that the hub gives out now, and `PUT /identity/openers/opened`. Only after that the last other way in may go. Wipes |
| signs in | Touch without `openShare`: `POST /identity/opener-lookups`, `GET /directory/accounts/{account}/root-key`, `signIn`. Then it certifies and enrols the device, `PUT /identity/openers/opened`. Wipes |
| adds another passkey | Reads the openers and shows them all. `passkeys.create`, then a touch with one that is on the list, `entry`, `signOpeners` with all ids and the new entry, `PUT /identity/openers`. Wipes. In this order nothing holds the root key between two presses. No other way in goes, so the new one needs no second touch: the list shows that no device has seen it open the account |
| removes an opener | Reads the openers and shows them all. Asks whether somebody else may have it: then they may hold the root key too, and only a new one helps. Otherwise a touch with one that stays, `signOpeners` without the id, `PUT /identity/openers`. Wipes. The last one takes a touch with itself and `removeLastOpener`, see "Taking the last opener off", and only for an account with another way back |
| wants a passkey on a device that was let in without one | `passkeys.create`, `entry`, `session.requestOpener`, `PUT /identity/opener-request`. It shows that another device has to agree within 7 days |
| answers such a request | Reads the openers with their `requests`. `verifyOpenerRequest` with the standing of the device that asks, from the directory. Shows which device asks and the opener's name. Yes: touch, `signOpeners` with all ids and the entry, `PUT /identity/openers`, which ends the request. No: `DELETE /identity/opener-requests/{device}`. Wipes |
| replaces the root key | Reads the openers and the devices. The person picks which of both stay. Touch, which gives the old root key. `old.backupKeys(account, earlier)`, `crypto.generateRootKey()`, then on the new one `signOpeners` with those that stay, `signBackupKey` with number 1 and, if the account has an address, `signRecoveryConsent` with the consent of the old one as `before`, the same address and the same `wayBack`, `keys.sealFor(new)`, and `old.change`. It stores the whole body, sends it as `POST /identity/accounts/{account}/root-key-changes`, and sends the same bytes again until the directory shows the change. Then it seals the backups anew, as in the next row. Wipes |
| comes back to backups that were not sealed anew | Touch, `root.backupKeys(account, earlier)`. For each entry of `GET /media/backups` whose `recipient` is not the hash of `root.backupKey`: read it, `keys.reseal`, `PUT` it back. Once a new list names no other recipient, `DELETE /identity/earlier-backups/{key id of the root key}`. Wipes |
| gives an address, changes it, or switches the way back on or off | `readAddress`, and shows what holds now. After the choice a touch or the 24 words, `signAddress` with the `consent` that was read as `before`, the address as the person typed it and `wayBack`. For a new address `POST /identity/email/codes`, and the person types the code. `sendAddress`. Switching off keeps the address for notices. Wipes |
| removes the address | The same with `address: null`. There is no salt to send |
| asks for the account by mail | `POST /identity/email-requests`, and the person types the code. `POST /identity/recovery-accounts`, and the person picks the account. `beginWayBack`. After each start of the app `readWayBack` |
| comes back by mail | `readWayBack` until it gives an `address`, 14 days after the start. `askWayBackCode`, and the person types the code. `finishWayBack`. Then the first passkey, as in the first row |
| looks at somebody who came back | The reads of what they published with `cameBack: "shown"`, which carry `cameBackAt`, and `readCameBack` on their page. In a conversation `Messages.cameBack`: a question while it `asks`, and `isThem` after a yes. Without one the new device reads nothing |

The body of the change is `{ change, openers: { openers, shares }, backup_key, earlier_backups }`. `openers` is needed if the account has a list, also when none of them stays. Every change brings `backup_key` and `earlier_backups`, also the first one, and also from a device that keeps no backup: that is a state of one device, and it does not know what the others keep. `backup_key` turns no backup on. Without `earlier_backups`, what is still sealed to the old root key opens with nothing any more if the sealing stops halfway. The hub cannot see that, and refuses with `earlier_backups_missing` only where it holds a copy already. An account with an address also sends `email_consent` and `email_salt`.

**What a screen must never do**

- **Sign a list by itself.** It signs only because the person changed something, after they saw every opener, and only over a list whose number is the newest this device can know. It never "repairs" a list that looks wrong, and signs nothing at a start or in the background.
- **Count up after `broken_chain`.** Another device was first. It reads the openers again, shows them, and asks the person again.
- **Sign a second time for a lost answer.** It sends the same bytes again. The hub takes a repeat, and a second list with the same number is another list.
- **Go on after `signIn` or `openShare` threw.** It tells the hub nothing more, and offers no "continue anyway".
- **Give up a way in before the proof.** The secret that comes with a new passkey proves nothing, and neither does a 204.
- **Answer a request without the person,** or show the name in it as if it were proven. Whoever asks chose it. What is certain is which device signed it.
- **Keep a secret.** The 32 bytes, the opener, the root key and the backup keys live for one act. None goes into the store, a log, a message or an address. The hash of an opener goes into the body of the lookup and of `opened`, and nowhere else.
- **Take the notes for proof.** `taken_on`, `taken_by` and `first_opened_on` are what the hub says. They help a person to recognise an opener.
- **Take a way back that nobody was shown.** `takeRecovery` follows a mark that the person can see, and in a conversation a yes. A read pins such a root key by itself, and the checks then refuse whoever does not show the mark. No other code calls it in a `catch` or in a loop over many accounts.
- **Switch the way back on by itself.** `wayBack: true` only after the person chose it and read that whoever reads their mail can take the account over after 14 days.
- **Show an address for which `isFor` is false** as if it were theirs. The person signed for another one. The screen says so, and signs only after they typed the address again.
- **Keep the address or its salt.** Neither goes into a log or a message, and a statement that the person did not finish goes with its page. The store holds a salt only beside a change of the root key that waits.
- **Drop earlier backup keys in silence.** If `backupKeys` throws for what the hub keeps, the screen says that older backups may be lost, and only then goes on with `null`. It deletes them at the hub only after a list of the backups that names no other recipient, or once the person gave up the rest.

A device in its first 14 days gets `device_too_new` for a removal, a new root key, the end of another device's request and of the earlier backup keys. A screen says so before the touch, not after it.

## Approving a new device

A device that is signed in lets a new one in (identity protocol section 22). One of the two shows a QR code, the other scans it, and their messages lie in a box at the hub. The screens are in `apps/mobile/src/approval`.

```ts
// The new device. It shows a code, or gets the one it scanned.
const result = await signInByApproval(crypto, {
  baseUrl, hubRootKey, store, signal,
  code: null,
  showCode: ({ text, until }) => show(crypto.drawCode(text), until),
  showDigits: (digits) => show(digits),              // only if it scanned the code
  confirm: ({ account, handle }) => ask(handle),     // "Is this your account?"
});

// The device that is signed in, with what crypto.readCode found in the camera's picture.
const result = await approveDevice(crypto, {
  baseUrl, hubRootKey, account, signal,
  code: scanned,
  showCode, askDigits: (again) => typed(again),      // only with `code: null`
  openRootKey: () => askAndTouch(),                  // a RootKey, or null on a no
});
```

- **Both calls wait for the other device:** they ask the hub every two seconds, up to every 30 while it cannot be reached, and never sooner than its `Retry-After` says. `onTrouble` says when a request did not get through, and `null` once one did. Abort `signal` when the person leaves the page.
- **`confirm` decides.** Whoever photographed the code can answer with an account of their own, so the person has to see whose it is. Until their yes the new device keeps its keys in memory alone. On a no, or if the call ends any other way after the enrolment, it signs out.
- **`openRootKey` asks first.** "Sign in a new device? It can read and write everything as you." The call disposes of the key.
- **The code is a secret** as long as it counts. It goes on the screen and in no log, clipboard or address.
- `crypto.readCode` reads our code alone, so anything else a camera sees is `null`. `crypto.drawCode` gives the modules without the light border of four, which the screen has to leave.

| Result (`step`) | Meaning |
|---|---|
| `ok: true` | The new device is signed in, with a `finalized` record. For `approveDevice`: the answer is in the box, and the new device asks its person. |
| `code` | The text is not for this side. `fault` is `not_a_code`, `newer` for one of a later version of the app, or `same_side` if both devices want the same. |
| `refused` | The person said no on this device. |
| `ended` | The other device gave up, or ten minutes passed. A new code is needed. |
| `used` | Another device was faster with this code. |
| `digits` | Three times other digits. |
| `unverified` | What the other device or the hub sent does not hold. `code` is what failed, `root_key_replaced` or `root_key_recovered` if the device that approved has an old root key. |
| `read` | The hub refused a request, or answered with a redirect or something unreadable. |
| `stopped` | `signal` was aborted. |

### Decisions

- The record is written after the person's yes and not before the enrolment, as for the other sign-ins. A stored one is finished at the next start, which would skip the question. If the app ends in between, the account's list of devices shows one whose key nobody has. Rejected: a state "unconfirmed" in the record, which every reader of it would have to know.
- The handle comes from a signed read after the enrolment. Rejected: the public read before it, which refuses accounts that show themselves only to people who are signed in.
- After `used` the device that comes second leaves the box as it is. It holds the answer of the first one.

## Staff

A staff key is what a staff member of the hub signs staff requests with (`docs/protocol/staff.md`). It is an ML-DSA-65 key like a device key, but a type of its own: `crypto.generateStaffKey()` makes one on the member's device, `verifyingKeyText` is the public key an owner sends to `POST /staff/members` or puts into `WS_STAFF_FIRST_OWNER_KEY`, and `exportForDeviceStorage` and `crypto.restoreStaffKey` store and load it in a stored form with its own kind tag, so it never loads as a session or a root key. The key names no staff id: the hub assigns one at enrolment, and the owner hands it to the member. `crypto.staffKeyIdText(text)` gives the key id of a staff key's text, as `GET /staff/members` lists it.

`staffKey.staffSigner({ hubRootKey, staffId })` gives a `StaffSigner` for that member at that hub, and `new StaffClient({ baseUrl, signer })` gives one call per staff route: `me`, `members`, `enrol`, `setRoles`, `addKey`, `revokeMember`, `revokeKey`, `log`, and for the permission `moderate` the queue, `cases`, one case, `readCase`, which the hub records in the staff log, the post, the comment and the story a case names, `casePost`, `caseComment` and `caseStory`, each verified as the case's, the words of the case of a profile, an organisation or a project, `caseProfile`, `caseOrganisation` and `caseProject`, and of one side of a request, `caseRequest`, which nothing signs, its decision, `decide`, the open complaints, `complaints`, and a complaint's decision, `decideComplaint`. Each answers what the generated client answers. `new StaffOpsClient({ baseUrl, signer })`, with the operations service's address (`bins/ws-ops`), signs with the same `StaffSigner` for the hub's audience, which the service verifies, and has `servers` for `GET /ops/servers`.

`readPost` reads one post by its id through the public `GET /posts/{post_id}` and verifies it as the post of the account it names itself, pinning that account's root key from the hub's signed statement as `readPostComments` does. It answers `verified`, with the content ids the hub says it delisted, `not_found` (deleted, withheld or never published: the hub answers all three alike), `unverified` or `failed`. The admin app reads the post a reported comment stands under with it, unsigned, as anyone reads a post. `casePost` verifies the post a case is about the same way, but only as the post and the author the case names. Its `recordings` hold what a player may load of each video and recording of the post, checked against the hub's derivation records, and `caseImage` loads an image or such a piece through the case.

The types keep the two kinds of signer apart. A `StaffSigner` is an object with a private field, not a `Signer` function, so `createApiClient` does not take it, and no account call of this package can be made with it. `StaffClient` takes only a `StaffSigner`, which only a `StaffKey` makes, so `Session.signer()` does not reach it, and a `StaffClient` is no `ApiClient`, so it cannot be passed to an account call. One gap stays: an `ApiClient` with an account's signer can still name a `/staff/...` path, since the generated client lists every path. The hub refuses that request with `not_staff`, because the account context never verifies as the staff context.

Where the secret may live. The plan has the admin app keep the key in its origin's storage, in software unless the browser offers a store for ML-DSA keys that does not give the key out; this package uses none. The key is then only as safe as the browser and as the TLS that serves the admin app's code: script on that origin, or code served in its place, can read the key and sign as the member. Someone who reads the traffic cannot forge a request without the key, but whoever holds the key signs as the member until an owner revokes it, which an owner can do at once.

Not built here: any screen and where the key is stored, which `apps/admin` does; an invitation flow and helpers to rotate a key.

Decisions:

- A staff key names no hub. The member makes it before the hub's setting or an owner names it, and a test hub makes its root key only when it starts, so the hub root key is an argument of the signer. Each signature still names its hub's audience. Rejected: a key fixed to one hub at generation, as a session is.
- `verifyStoryForCase`, which `caseStory` uses, checks a story after its end with the publication time in its record in place of the clock (stories protocol section 9). Rejected: an option of `verifyStory`, which a reader's code could set and so show an ended story.
- `StaffClient` wraps the generated client instead of handing out a `Signer`. Rejected: a branded `Signer` function, which TypeScript would still accept wherever a plain `Signer` goes.

## Keys and what each platform protects

The secret keys live in Rust objects behind opaque handles. The TypeScript classes keep the module's object in a private field and show only the key id and the account in `toJSON` and Node's `inspect`. There are two ways out, which the caller takes on purpose: `exportForDeviceStorage()` to store the key, and `RootKey.phrase()` to show it to the person. A phrase is a JavaScript string, which cannot be wiped, so keep it only as long as the screen shows it. Dropping a signing key wipes its owned seed and expanded key; temporary copies can remain. The wrapper wipes its temporary JavaScript copy in `finally`. Rust wipes the temporary storage buffers it receives or exports when the call reaches cleanup. The restore glue copies the public hub key first, so a failure converting that argument occurs before the secret is copied into WebAssembly memory. Key derivation can leave seed copies on the WebAssembly stack, and a trap can bypass Rust cleanup.

What that protects, per platform:

| Platform | Where the key is | What it protects | What it does not protect |
|---|---|---|---|
| Web (this package) | WebAssembly memory while a handle lives; at rest wherever the app's `SecretStore` puts it. | The key handles omit secret bytes from their JSON, string and inspection output, and cryptographic errors omit the input. A request is signed only for one hub, at one time, for one method, path, query and body. | Script on the same origin. It can read WebAssembly memory and every JavaScript value, call the signer, and read any storage the page can read. A cross-site scripting bug is a stolen device key, and the account while the root key is `held` or the person types the phrase. This package uses WebAssembly signing keys and provides no non-extractable Web Crypto key option. Wiping in WebAssembly memory is best effort: the engine may keep old copies when memory grows. A crash report that captures process memory can contain live keys or residual key bytes. |
| iOS | Process memory while in use; at rest sealed in a file, under storage keys that are Keychain items with `WhenUnlockedThisDeviceOnly`. | Other apps, backups and moving the key to another device. Locked-device access. The stored form does not reach JavaScript: `exportForDeviceStorage` returns it sealed. | The app signs in software, so the key is in process memory when it signs. The Secure Enclave has ML-DSA-65 from iOS 26 on, and we do not use it yet. A compromised app process can use it, and so can a script in the app, see "What a script in the app reaches". |
| Android | Process memory while in use; at rest sealed in a file, under storage keys that AES keys in the Android Keystore wrap (StrongBox where the device has one). | Other apps, backups, and reading the stored bytes off the device without the Keystore. JavaScript as on iOS. | The app signs in software, so the key is in process memory when it signs. The Keystore has ML-DSA-65 from Android 17 on, but signs without a context string, and ours all have one. The rest as on iOS. |

Request signatures authenticate the device and bind the request to the configured hub audience without relying on TLS. A signature covers the hub's audience, the time, a nonce, the method, the path, the canonical query and the body hash, and only the device key can make it.

## Randomness on WebAssembly

Keys, nonces and hedged signatures draw from `ws-crypto`, which reads `getrandom`. On `wasm32-unknown-unknown` that is `getrandom`'s `wasm_js` backend, which calls `globalThis.crypto.getRandomValues`: Web Crypto in browsers and in Node. If the platform has no such source, generating a key or signing fails with `randomness` or `signing_failed` instead of using weaker bytes.

## The WebAssembly build

`scripts/build-wasm.sh` (also `pnpm --filter @whitespace/crypto build:wasm`) builds `ws-ffi` for `wasm32-unknown-unknown` in release mode and runs `wasm-bindgen` 0.2.130 with `--target web`. It writes:

- `src/generated/ws_ffi.wasm`, the module, with `ws_ffi.js` and `ws_ffi.d.ts`, the glue `wasm-bindgen` generates;
- `src/generated/messenger.wasm`, `messenger.js` and `messenger.d.ts`, the same of a second build with the feature `messenger`, which holds `Messenger` and nothing else.

`--omit-default-module-path` keeps `import.meta` out of the glue, so CommonJS tools load it too.

### How a module arrives

A browser fetches each module as a file of its own and compiles it while it arrives (`src/fetchModule.ts`, also for the encoder of photos). `src/modules.web.ts` names the files, and the app's bundler has to treat `.wasm` as an asset and give its address, as `metro.config.js` of both apps says. Node and the tests read the same files from the disk (`src/modules.ts`). The field `browser` of `package.json` puts the first in the place of the second. A module that does not arrive rejects `loadCrypto` or `Messages.open`, and the next call asks again.

- **A new module has a new name.** Metro puts a hash of the file into its address, and the script that names it gets a new name with it. So no cache can give an old script a new module. After a release that took the files of the last one away, an open page cannot fetch them any more: it says so, as for a script.
- **The module comes from the page's own origin.** It holds the checks of signatures. The address is a path in our script, and the request says `same-origin`, so the browser refuses an answer after a redirect to another origin. The content policy of the web app would not: its `connect-src` allows any HTTPS origin, for photos.
- **Who could swap it.** Whoever can change what our origin serves, as with a script, and with the same effect: the module runs with the keys. Two things differ. A browser checks a script against `script-src` and this file against `connect-src`. And somebody who could change files below `/assets` alone, and not the scripts, could not touch the core before and can now. We serve both folders from one release on one server, so nobody has such access. Code that already runs in the page could always put its own module in the place of ours.

Rejected: a hash of the module in the script (`integrity`), which helps only against a change below `/assets` alone, and for which a browser waits for the whole file before it compiles. Rejected: the module as text inside a script, as before, which is 32 KB more for the core and 53 for the messenger ([Performance](../../docs/performance.md)).

CI compares the generated files byte for byte using the pinned Rust toolchain and wasm-bindgen CLI. What the script controls:

- `cargo build --locked` fixes every dependency version.
- The script sets the release settings itself (`opt-level=3`, LTO, one codegen unit, `panic=abort`), so no profile elsewhere changes them.
- `--remap-path-prefix` replaces the paths of the repository, the cargo home and the target directory, which panic messages would carry.
- `wasm-bindgen` removes the name and producers sections, which hold symbol names and tool versions.
- The script selects the Rust toolchain from `rust-toolchain.toml` and checks that toolchain's `rustc` version and the version reported by `wasm-bindgen` on `PATH`. Local Cargo configuration can still override the compiler, wrappers and other build settings.
- It uses bash and POSIX tools, so it runs with GNU and BSD tools alike.

The `crypto-targets` job in CI runs the script and fails if `src/generated` differs from what is committed. It builds `wasm-bindgen-cli` from the crate archive on crates.io after checking the archive's SHA-256 against the digest pinned in the workflow, with the lock file the archive ships. To check by hand, build from a copy of the repository at another path and compare the output.

After changing `ws-ffi`, run the script and commit `src/generated`. It needs rustup, the pinned toolchain with the WebAssembly target, and the CLI:

```sh
rustup toolchain install 1.100.1 --target wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

`cargo install` from the registry checks the archive against the registry index. CI pins the digest itself, `c37f6904387d19a319525c74af274c73912f3871c35555aa49f3ea64ebb2fc7a` for 0.2.130.

The `wasm-bindgen` crate in `Cargo.toml` is pinned to exactly the same version, because the glue and the module must come from the same one.

`scripts/build-photo-wasm.sh` builds the encoder of photos to `src/generated/photo.wasm`, and the same job compares it. It needs no `wasm-bindgen`: it pins and fetches the WASI SDK, whose clang compiles libaom, and runs on Linux on x86_64 alone. Run it after a change of `crates/ws-photo-web`, `crates/ws-avif`, `crates/ws-native/libaom` or `crates/ws-native/src/libaom.rs`, and after a new Rust.

## Tests

`pnpm test` runs the unit tests in Node 24 with Jest:

- The playback tests use `test/fixtures/recordings.json`, a post with two videos and a recording, their derivations and every object a provider holds. The test that writes `viewer.json` writes it too.
- The viewer tests use `test/fixtures/viewer.json`, a post and the directory answers a viewer needs, signed deterministically from test seeds. `crates/ws-ffi/tests/viewer.rs` builds it and fails if the committed copy differs. Regenerate it with `WS_FFI_WRITE_FIXTURES=1 cargo test -p ws-ffi --test viewer`.
- The signer tests run the signer through `createApiClient` with a fake transport. They read the fields of the header at the clock's time, and check that a signed-out session sends nothing.
- The account tests run the account helpers against a fake transport and `MemorySecretStore`: matching and mismatched acknowledgements (negative, fractional and unsafe `recorded_at` included), finalizing, signing out, forgetting the root key and opening it from the phrase, lost answers and refusals that keep the record, a request that was never sent (also while a resume of the same record waits for the hub), discarding by record version, a discard that stops a create or a resume before it sends, concurrent creates, resumes, finalizes and discards ordered with promises, a store that rejects before or after the claim, attempt and acknowledgement writes, before finalize and discard writes, and before or after the sign-out and damaged-record removal writes, damaged records with and without a valid checksum, removing a damaged record (also against a store that compares late), module failures that leave an intact record in place (`expired`, and decoder or parser errors of another kind, included), a `not_yet_valid` error injected into the stored-certificate check that uses the latest time, a root key export that is wiped when the session export fails, finalizing an already finalized record with keys that fail their checks, the revision limit, the 32-write limit, and an invalid hub key.
- The key tests check that no secret shows in JSON, strings, Node's inspection (with and without the classes' own) or errors, in hex, base64, JSON number arrays or Buffer form, with a positive control for each form. They also check that a failed argument conversion copies no secret into WebAssembly memory.
- The publish tests run `publishPost`, `revisePost` and `abandonPost` against the fake hub and provider of `test/world.ts` on `MemoryPendingStore`, with a device clock the test moves: each answer of the tables under "Images" with its result, a lost answer at each step, a run that stopped before it saved an answer, an abort, two runs and an abandon at once, revising or abandoning while a registration or a post is still on its way, the bounds of 641 seconds by the device clock and 371 by the hub's `Date`, the verdict of every post problem code as a literal list, and a store too slow to save. `test/drafts.ts` wraps the store with a log of its saves.
- The download tests run `downloadImage` and `directoryAddresses` against fake providers with injected timers: every refusal of an attempt, a size above what the hub accepts refused before a fetch, a body that stops or drips past the time limits, a body larger or smaller than the signed size, and the gate: leave taken before the first request to a provider and given back before the next, none while the gate holds it, a late leave given back after an abort, nothing asked after an abort that follows the grant, given back when a request under way is aborted, and none for a provider with no address to ask.
- A test imports the package in a plain Node process without Jest or Babel.

`pnpm --filter @whitespace/crypto test:hub` runs the end-to-end tests. They start the hub of `bins/ws-api/examples/test_hub.rs`, which needs Rust and `DATABASE_URL` naming a Postgres server where it may create and drop a database. The launcher names the database and an owner token and starts the hub in its own process group. After the launcher observes the leader's exit and signals the process group, it attempts database cleanup and reports the database name if cleanup fails. The drop command waits for in-flight creation, removes the staging database named by the claim, and drops the final database only if its comment matches the owner token. The tests of `test_hub.rs` cover a creation whose hub was killed and a name that was already taken. `startHub(withHandlers)` starts the hub with `--handlers`: it then also delivers outbox events to every module's handlers, as `ws-worker` does in a deployment, and stops them when its stdin closes, so a killed test run leaves no process behind. The tests use real routes to create accounts, update a profile, publish and read a post, submit a sign-out statement, export an account and open the sealed answer with its own key pair, and find no copy of a record left in WebAssembly memory after the caller wiped its own, whether the opening succeeded or failed after its chunks opened, and delete an account with its root key, again with a newly signed deletion. They also restore a stored session and mark the account record signed out locally. They recover an account whose creation answer was lost or replaced with a 404 `unknown_account`, a 400 problem or a `null` body after the hub created it. They sign a percent-encoded query, an empty body and a JSON body, and check that changing the query, the body or the path after signing fails with `bad_signature`. The media tests (`test/media.hub.test.ts`) publish a PNG built in code, read it from a follower's feed, verify it, download it and compare the bytes; lose the answer to the grant, the upload, the registration and the publication in turn and check that the hub keeps one manifest and one post and the provider one object; get `image_location_metadata` for a PNG with a GPS directory; abandon a post; and revise or abandon a post while its manifest registration is held on its way, checking that the hub ends with no live manifest. The limit tests (`test/limits.hub.test.ts`) take each answer of the hub and its provider at their limits, to the typed result of the client. The stories test (`test/stories.hub.test.ts`) publishes a text story, reads it back verified with a viewer that pins the account from the hub, sees a copy with a changed signature fail and a story served twice show once, leaves it out without counting it for a viewer whose clock is a day ahead, deletes the story and no longer gets it. The comments tests (`test/comments.hub.test.ts`) start the hub with its stand-in reviewer (`WS_TEST_HUB_REVIEWER`): one account's comment is published and another reads it back verified, a copy with its text changed on the way fails, and a deleted comment leaves the list; a comment sent back shows to its writer with its reason, a rephrasing replaces it, and a comment of another device fails. The staff test (`test/staff.hub.test.ts`) starts the hub with a first owner (`WS_STAFF_FIRST_OWNER_KEY`, whose staff id the hub prints as `first_owner`): the owner reads `/staff/me` and enrols a restored key as a moderator, the moderator reads their roles and gets `missing_permission` on an owner's route, and the owner finds the enrolment in the log. The CORS tests send every request of publishing and downloading from another origin, with the preflights a browser sends. The test hub turns every rate limit off, since all its clients come from 127.0.0.1, except the `WS_API_RATE_LIMIT_<CLASS>` settings a test passes through the `env` option of `startHub`. The launcher drops every `WS_API_RATE_LIMIT_` variable of the shell, so a setting there cannot change a test. CI runs them in the `client-e2e` job.

`pnpm --filter @whitespace/crypto test:node` runs a person's storage node through its life against the test hub: the real `ws-node`, connected with the code it prints. The hub fetches only from a public name at a global address, so `test/storage-node.sh` puts everything into a container on a network of Docker's that leads nowhere. Rejected: a setting that lets the hub fetch from loopback, which would be the one switch an attacker wants. A script stands in for ffmpeg, so the smaller versions of the video in it are prepared ones. The run does not show a public name or certificate, the separate process that fetches (`deploy/prove/run.sh` does), or a lease that comes due by itself: the test hub makes each due every second.

The Rust side is tested in `crates/ws-ffi`: against the protocol's test vectors with the reference verifiers of `ws-protocol`, on the host and on `wasm32-wasip1`, and against the real hub routes in `bins/ws-api/tests/client_core.rs`.

## The interface of ws-ffi

`crates/ws-ffi` is written for binding generators. The binding interface uses byte slices, strings, integers, options, booleans, collections, handles and plain records; there is no async, no I/O and no global state. The Rust handles expose synchronous instance methods taking `&self`, with the platform's secure random source used by cryptographic operations. `RootKey`, `OrganisationKey`, `StaffKey`, `NewDevice`, `OfferedDevice`, `BackupKeys` and the types of openers are immutable, `Session`, `ViewerState`, `ObjectCheck`, `ExportRequest`, `ShownApproval` and `Messenger` protect mutable state with a `Mutex`, and all of them are `Send + Sync`. Rust exposes `ClientError`, which carries one `ErrorCode`. The callers do all I/O: the hub requests, the clock, the storage and, behind the trait `CopyHost`, the two files of a clean copy, whose refusals are a set of their own (`CopyRefusal`). So are the faults of a recovery phrase (`PhraseFault`), one of which carries a position.

`Messenger` runs `ws_mls::Messenger` for `src/messages.ts`. Its methods take and return strings, some of them JSON, so `wasm-bindgen` and UniFFI are on the same methods. Rejected: a type for each answer with an adapter for each binding, which would repeat the interface twice.

The crate refuses the unsafe-by-accident cases itself:

- A key has one purpose. A `RootKey` certifies, revokes and deletes the account; a `Session` signs requests and posts; a `StaffKey` signs staff requests; an `ExportRequest` opens one export. Stored forms carry their kind, so restoring a root key as a session fails with `wrong_key_kind`.
- Only an `OrganisationKey` goes to another device. A `RootKey` goes out sealed only to openers, which stand in a verified list or in an entry made or checked on this device: no call takes a bare public key. Rejected: the calls on `RootKey` and `Session` that share an organisation's key, which would hand out a person's own key by mistake.
- A session is fixed to one account and one hub. It takes the hub's root key, not an audience, and refuses an encoded key of the wrong kind.
- Every signature has its context: the request signature covers the audience and the time, and the envelopes carry their structure types and context strings.
- The enrolment body builders verify the certificate against the supplied root key, the account and the device key. The caller signs the HTTP request separately.
- Posts pass the publish rule before they are signed.
- The viewer state keeps a time floor and its pins, and stored state carries a checksum and the hub's key id.

`src/wasm.rs` is the `wasm-bindgen` adapter. It renames to JavaScript conventions, turns errors into an `Error` whose message is the code, and refuses to return a protocol time past `maxUnixSeconds`. The adapter checks JavaScript time inputs, marshals values, and wipes temporary Rust storage buffers on normal return.

## The native binding

`crates/ws-native` is the library the phone app loads. It carries the interface that [UniFFI](https://mozilla.github.io/uniffi-rs/) makes of `ws-ffi` under the feature `uniffi`, and the storage below. `src/generated/native` is the TypeScript that `uniffi-bindgen-react-native` generates from the built library, and `src/nativeModule.ts` gives it the shape of the WebAssembly module. `@ubjs/react-native`, which the app must list itself, opens the library on a phone. The bindings compare a checksum of each function with the library when they load, and throw if the two do not fit.

Metro takes `src/load.native.ts` for `src/load.ts` and `src/loadMessenger.native.ts` for `src/loadMessenger.ts` on iOS and Android, by the field `react-native` of `package.json`, so a phone's bundle has no WebAssembly in it. The phone builds have no staff key, so a staff call fails with `unexpected`. The clean copy of a video has calls of its own there, and the one of the web module answers `not_written`.

`apps/mobile/scripts/build-native.sh ios` or `android` builds the library, before `pod install` or Gradle. `pnpm --filter @whitespace/crypto test:native` builds it for this machine and runs the unit tests and the hub test of the conversations against it, with the bindings of the phone app over `@ubjs/node`. It needs `DATABASE_URL`, as the hub tests do.

After a change of the interface of `ws-ffi` or `ws-native`, generate the bindings again with the release of `uniffi-bindgen-react-native` that `package.json` names for `@ubjs/core`, built from the tag of its repository, whose lock file the npm package lacks:

```sh
cargo build --locked --release -p ws-native
uniffi-bindgen-react-native generate jsi2 bindings --library --lib-name ws_native --no-format \
  --ts-dir packages/crypto/src/generated/native target/release/libws_native.dylib
```

### Storage on a phone

Two storage keys live in the Keychain, or in the app's folder wrapped by the Android Keystore. One seals the root key, the other the device key and the files. The app's module `modules/vault` reads them and hands them to the library, and no JavaScript function returns them. The files are in a folder that no backup takes.

- The key of the files is read as the app starts, and again after a failure. The key of the root key is read for each sealing and each opening, and the library drops it with that one use. A start opens no root key: the account record has the public half beside the sealed one, and whatever opens the sealed one compares the two.
- Before an act with a root key that the phone still holds, the app asks who holds the phone (`apps/mobile/src/session/screenLock.ts`). This package does not ask: `loadRootKey` opens the key for whoever calls it.

- `forgetRootKey` of the account helpers also ends the storage key of the root key: once the record is written without the root key, it calls `forgetRootKey` of the store, which has `vault.forgetRootKey()` delete that storage key. The next sealing makes a new one. After it no copy of the sealed root key opens, also none that the flash still holds, and the device key works on. If the app ends between the two, `readAccountRecord`, which a start calls first, has the store do it then. A small file marks that it is due, so a start with nothing to do makes no key. The store acts only if the record is still the one that was read, so it never ends the root key of an account made meanwhile, and says if it did not, so the helper reads again. While `way-back` holds a new root key that waits for the answer to its last step, the storage key stays, and the deletion is due until that is gone: it may be the only copy of that root key. Rejected: deleting it for the sake of the other account, whose sealed copy the flash may still hold for that time. An empty slot is caught up in the same way before a new account is made. A store on the web has no such call.
- The iOS Keychain keeps items after the app is deleted. The files go with the app, so what stays are two random keys that open nothing, and the next installation replaces them. The next person on that phone finds no account.
- The conversations are files of their own in the folder `messages`, one inside it for each device key, sealed under keys that come from the device key. A write of several is one step: the new files go beside the old ones, then a list of them, whose rename makes the write count, and the next call carries out a list that is still there. `erase()` renames the folder before it deletes it, so a stop in between leaves no part of the rows to open. Rejected: one file to which each write appends, which keeps the old message keys; and a list that holds all bytes, which writes everything twice.
- A locked iPhone makes the store reject, and nothing is then taken for missing or damaged. On Android the store works on a locked phone too. Before Android 12 a Keystore whose service fails says that it has no key, so there a wrapped key without its Keystore key makes the store reject too, and nothing is deleted. Rejected: starting anew, which lost the account after one failure. If the key never comes, as after a tool copied the app's folder to another phone, each start says that the storage could not be read, until the person deletes the app or its data.

### The server for a phone's player

`AVPlayer` and `ExoPlayer` take an address and fetch by themselves. An address of a provider would give them bytes that nobody checked, and the provider the address of the viewer. So the app loads and checks each piece as on the web, and `PieceServer` gives the pieces to the player on 127.0.0.1. `feedPhone` of `@whitespace/crypto/phone-feed` does this for one recording: it chooses the version, brings what the player asks for, and gives the player a new address where it has to begin again.

- `address()` and the content id of a piece in hexadecimal are its address, so the hub's playlists are served as they are. The app asks `wanted()` while something plays and answers each content id with `put` or `fail`. A request waits until then. `put` computes the content id itself, so also a mistake in the app gives the player no other bytes.
- `wanted()` answers `undefined` once the server ended. iOS may end it while the app is in the background; the app then opens a new one.
- `close()` when nothing plays. The port is then gone, and the pieces are out of memory.
- It holds 64 MiB. Beyond them the piece that was read the longest ago goes, and is wanted again when the player goes back.
- The other apps of the phone can reach the port. The path holds 16 random bytes for each server, compared in constant time, and nothing here writes it to a log. iOS itself writes an address to the system's log when a server ended while its player still asked; it opens nothing by then, since each server has a path of its own. Every other request gets the same 404, and the app does not hear of it. Another app can take all 16 connections, each for two seconds at a time, and the player then waits.

Rejected: a loader of our own in `AVPlayer`, which takes playlists from it and no segments; files that the player opens, which would leave what was watched on the flash; a call into JavaScript for each request, which needs its thread at a time the player chooses, where `wanted()` costs a short question; and an answer to `Range`, which no player needs for a playlist without byte ranges.

### The clean copy on a phone

`CleanCopy` reads the file a person picked and writes the copy to a file in a folder of the app's cache, on a thread of its own, a block at a time. `phone-copy` asks every 100 ms how far it is.

- The app names a folder of its cache that holds nothing but these copies. Each has a random name and is readable for the app alone.
- A copy goes at once if it is refused, if the person stops it, and if the disk is full, also in the middle. A finished one goes with `release()`.
- `removeLeftovers(folder)` deletes what an app that was ended left there. It takes only names of the form it gives itself, and none that this run of the app made, so it may run while a copy is written or sent.
- Nothing here writes to the source or deletes it. It may be the only copy of a video. `removePickerCopy` deletes one file, and only if it really lies in a folder of the system's pickers, after every link is followed.
- Android names a picked file by an address that is no path. `PickedFileModule.kt` opens it there and hands the open file over, by its number. From then on Rust owns it, closes it on `closePicked`, and calls it by a name that `phone-copy` takes in place of a path.
- The upload reads from the file it wrote, which stays open, so another file at the same path is never sent. It keeps the hash of each piece as it was written, and gives out no byte of a piece that has another one by then.

Rejected: Android's picker of photos, which copies a whole video before the app learns its size; the address `/proc/self/fd/<number>`, which opens the file a second time, and Android may refuse that; a hash of the whole copy before the upload, which reads 1 GiB once more and says nothing about a change during the upload; and the upload by a session of the system in the background, which goes on when the app is gone, but sends one request, so a cut costs everything, and leaves the copy on the disk until somebody opens the app again.

### A photo as AVIF on a phone

`encodePhoto` of `@whitespace/crypto/phone-photo` takes the red, green and blue of each pixel, the two sides and an ICC profile, and gives the file that the hub takes, or the reason why not. [Decision 0017](../../docs/decisions/0017-modern-photo-formats.md#5-the-upload-as-avif) has the encoder, its settings and what follows.

- libaom encodes on threads of its own, at most four, at the priority of work in the background, and one photo at a time. JavaScript only hands the pixels over and asks every 100 ms whether it is done.
- It never rejects. Whatever fails, the app has the JPEG of the same photo. `media_type_not_supported` means a library without the encoder, as `cargo build` makes one on a developer's computer; no build for a phone comes without it.
- An `AbortSignal` ends the wait at once. A photo that waits for its turn is then never encoded. One inside libaom goes on to its end, a few seconds at most, since libaom has no way to break off a picture, and nobody gets it.

### A photo as AVIF in the browser

`loadPhotoEncoder` of `@whitespace/crypto/web-photo` fetches `photo.wasm` once and gives a function that takes an `ImageBitmap` without transparency and an `AbortSignal`, and answers with the file that the hub takes, or `null`. It rejects where the browser cannot run it, without a request, where the file does not arrive, and after a photo that took ten seconds.

- Each photo has a worker that ends with it. A fault, ten seconds and the signal give `null`, and the last two end the work at once.
- Its module arrives as the client core does, see "How a module arrives".

### What a script in the app reaches

A script that runs in the app, such as a hostile npm package, can sign and seal with a handle while the app runs, and can open the sealed forms again as handles. Of the secret keys it gets the bytes only of a root key that the device still holds or that the person just typed, as the words of `RootKey.phrase()`. But `@ubjs/react-native` gives JavaScript a way to call any C symbol of the library with arguments it chooses, and so to read the memory of the process, where a live key is. So against a script written for this app the seal is a hurdle and not a wall, as on the web.

### Decisions

- UniFFI with the player `@ubjs/react-native`, which works with React Native 0.88 and Expo SDK 58 on both platforms. Rejected: the C++ that the same generator writes for each library, which would close the way to the memory above, for over ten thousand generated lines to build in both apps; an Expo module over a C interface of our own, which would repeat the interface by hand.
- The attributes of UniFFI are in `ws-ffi`, behind the feature. What its macros expand to is unsafe code, to which rustc does not apply `unsafe_code = "forbid"`, so the rule stays as it is. The hand-written unsafe code is in the entries of `ws-native` and in its one call into libaom. That crate cannot inherit the workspace's lints and denies unsafe code outside it. Rejected: wrappers for each type in `ws-native`, which would repeat the interface.
- `exportForDeviceStorage` returns sealed bytes on a phone, so the account record is the same on the web and on a phone. Rejected: a store that keeps the keys apart from the record in native code, which would split one atomic write in two.
- One storage key for the root key and one for the rest, so the root key can go alone. Rejected: one key for all, under which a deleted root key could be restored from an old copy of the file.
- Files under a key of the Keychain. Rejected: the record itself in the Keychain, which outlives the app and would give the next person on the phone the last one's account.

## Next steps for the app

- Make the messenger's module smaller. About 1.4 of its 4.1 MB are curves and parameter sizes that our suite does not use. OpenMLS's provider has no feature that leaves them out. A provider that names our suite alone saves 0.6 MB, and one that also calls ML-KEM-1024 without `hpke-rs` about 0.8 MB more.
- In a debug build each reload of the JavaScript ends the phone app: `@ubjs/react-native` 0.31.0-8 asserts that its root is freed on the JavaScript thread, and Hermes frees it on another. A release build has no such assertion. Start the app again, until a release of the player drops the assertion.
- On the web, decide whether a session may outlive the page at all. Persisting a key in IndexedDB gives it to any script on the origin.
- The composer publishes every post, with or without photos, through `preparePost`, `publishPost` and `abandonPost`, and gives a pending post up before a sign-out (`apps/mobile/README.md`). Next: a `SavePending` store in IndexedDB if a draft is to outlive the tab, which needs the conformance test below. A manifest registered by a tab that then closed stays registered: a hub route that lists an account's manifests no post names would let the app find and delete it.
- Resume a download that failed part way with `Range` from the byte it reached, so a slow link does not fetch a large image again from the start. The provider serves ranges; `downloadImage` does not ask for them yet.
- A conformance test that any `SavePending` store can run, for a store shared between tabs (see "One run at a time").
- Correct the clock: read the hub's `Date` header after an `expired` problem and pass the corrected clock to `signer`.
- Decide when an account is established from authenticated evidence, such as a hub-signed directory answer that lists the account's root key and device key, and call `finalizeAccount` then. Today the app decides without such evidence.
- Remove the seed copies that key derivation in `ws-crypto` leaves on the WebAssembly stack (see "Keys and what each platform protects").
- Move the year-9999 time bound from the WebAssembly adapter and `src/nativeModule.ts` into the Rust core, so that one place checks it.
- Sign in the Secure Enclave on iOS 26 and later: a signing key in `ws-crypto` that has no seed, behind the interface of today's key. Rejected: one call that returns the bytes to sign and one that takes the signature, because every function that signs would then exist twice.

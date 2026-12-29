# ws-identity

The identity module: accounts, device keys, revocations, the verification of signed requests for every other module, account deletion and the account export. It is the hub's half of `docs/protocol/identity.md`.

The crate docs (`cargo doc -p ws-identity --open`) hold the full rules, the error codes and the lock order. This file covers account deletion and the export bundle, which other modules and other implementations need to know.

## Routes for deletion and export

<!-- check-allow(route-table): only the deletion and export routes; the root README lists the others. -->
| Route | Signed | Answers |
|---|---|---|
| `POST /identity/accounts/{account}/deletion` | yes, by a device key of this account that is not new; the body holds a deletion signed by the root key | 202 recorded, 400, 401, 403, 409, 410, 422 |
| `GET /identity/accounts/{account}/deletion` | no | 200 deleted, 400, 404 `not_deleted` |
| `POST /identity/accounts/{account}/export` | yes, by a device key of this account | 200 sealed export, 400, 401, 403, 404, 409, 410, 429, 503 |

Rate limit classes of `ws-api`: reservations and account creation are `account_creation`, limited per client only, since no account exists yet, and so is the request of somebody who cannot sign in. The lookups of an account by its root key and by an opener are `key_directory`, with the two reads of the directory that a sign-in makes after it. Certificates and sign-outs are `device_keys`; an enrolment spends the account budget once its own signature check passed, and only for a device key the account does not have yet, so a replayed enrolment costs nothing of it, and sign-outs, which the device key signs in the body, have only the client budget, so no budget can delay them. The deletion status is `account_deletion`, limited per client only; the export is `account_export`, and `GET /identity/accounts/{account}/keys`, `POST /identity/accounts/{account}/root-key-changes`, `POST /identity/accounts/{account}/revocations`, `POST /identity/accounts/{account}/deletion` the two routes of `/identity/backup-key`, the two that set the email address, the three of `/identity/openers` and the two for opener requests are `own_keys`, which counts each device key for itself, so a stranger who signed in with the recovery phrase cannot use up what the owner needs. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

The routes for certificates, revocations, sign-outs, root key changes and deletions answer 410 `account_deleted` for a deleted account. A request signed by a key of a deleted account gets 401 `wrong_signer`, like a key the hub never knew.

## The list of an account's device keys

`GET /identity/accounts/{account}/keys` answers with `devices`, at most 1024 of them, `changed_terms`, `email_mark` and `next_cursor`, which the next request names as `cursor`, or null on the last page (section 9.7 of the identity protocol). A key that a root key change ended is not in it, and still works as a cursor, so a change between two pages does not break the read.

- **Only the account's own devices read it.** Every other request is 403 `wrong_account`, whether or not the hub knows the account it names. It says when each device signed in and which one waits for its revocation, and no other client needs that. One exception: `GET /identity/receiving-keys` tells the owners and admins of an organisation when the devices that can receive its voice key were recorded. Rejected: 404 `unknown_account`, which for an account that exists would be untrue.
- **`new_until` is null once the key is not new.** The hub decides that with its own clock. Rejected: the end of the 14 days for every key, which the app would compare with a clock that can be wrong.
- **No certificate, revocation or root key.** They would take 30 MB for the most devices a thief can add. The key directory answers with them, signed, for one key or account at a time.

## A root key change

`POST /identity/accounts/{account}/root-key-changes` replaces the account's root key and ends every device key that the change does not keep (section 9.6 of the identity protocol). The body is `{"change": "<base64url>"}`, the answer `{"recorded_at": C}`: 201 when this request recorded the change, 200 when the hub had recorded it before. A device key of the account signs the request.

- **A repeat gets the first answer, also after a later change.** The hub looks for the envelope among all changes of the account before it checks anything else about it. Only the time is in the answer: the app reads the new root key from the key directory, signed.
- **An ended key has the change as its revocation.** `POST .../revocations` for such a key, signed by the new root key, and its sign-out answer 200 with kind `root_key_change` and C. A revocation that the old root key signed gets 403 `wrong_signer`, also a repeat of one that was recorded before the change; the list above no longer shows its key.
- **The locks.** The step holds the account row and every device key row of it, so each other step of the account comes before the change or after it. An export does not hold it up: it reads one snapshot, and its lock on the account row stops only a deletion. Rejected: a lock that stops both, with 409 `account_busy` for the change. Somebody who signed in with the recovery phrase could then hold up the owner with a slow export.
- **Events.** One `identity.device_revoked` for each key that the change revokes, which gets a last push, and one `identity.account_keys_changed` that names the device that asked, which gets none. A repeat publishes nothing.

## A revocation that waits

`POST /identity/accounts/{account}/revocations` with `{"revocation": "<base64url>"}`, signed by another device key of the account, answers 201 when this request revoked the key, 200 with the first record when it was revoked before, and 202 with `key_id` and `due_at` when the device that asks is new (section 9.7 of the identity protocol). Then the revocation waits in `waiting_revocations`, and the key is paused.

- **A paused key** gets 403 `device_paused` for every signed request, unless the route is wrapped in `ws_core::open_to_paused`: a root key change, the list above and the list of openers, which the change has to take along. A sign-out checks the key itself and stays open. Rejected: a rule by rate limit class, because the revocation shares its class with them.
- **Due is due without the worker.** Each step compares `due_at` with its own clock reading. The task `write_due_revocations` looks every 60 seconds, and only then the key has an R: the key directory goes on answering that it acts until then, and its messaging groups keep it. A revocation, a sign-out or a root key change that meets a due one writes it down itself, with R at that moment. Content is the exception: `KeyDirectory::lock_device_key` gives the due time as R once it has come, so no module takes content of the key afterwards, whichever device sends it. Before that it takes it: the device that sends it could sign the same itself. Rejected: refusing it from the pause on, which stops nobody.
- **Events.** `identity.account_keys_changed` when a key is paused, with the device that asked, which gets no push. `identity.device_revoked` when the revocation is written down, not before.

## Who can create an account

The operator's setting `WS_API_SIGN_UP` reaches the module as the extension `SignUp`: `everybody`, `invited` or `nobody`. `GET /identity/sign-up` tells the app. `POST /identity/reservations` applies it: with `invited` it takes `invitation`, the code as the person typed it, and refuses with 403 `invitation_unknown`, `invitation_over` or, with `nobody`, `sign_up_closed`. `ws-api --invite USES DAYS` makes a code for that many accounts and prints it.

- **Codes from a command, each with a number of uses and an end.** One code serves a group of friends, and 200 codes of one use serve a list. Rejected: one shared code in the settings, which stands there in clear, spreads without a limit and changes only with a restart; codes made in the admin app, see [deploy.md](../../../docs/deploy.md#decisions).
- **An invitation ends by its uses or its date, not by hand.** If a code gets around, it lets in at most the accounts it was made for, and `nobody` stops every code. Rejected for now: a command that ends one code, which the operator could name only by keeping the code.
- **`invited` is the default.** An operator who forgets the setting gets no crowd, and can let people in without a restart. Rejected: `everybody`, which opens a hub by an oversight; `nobody`, where the first person let in costs a restart; no default, which stops every start for a choice that has a safe answer.
- **The code comes with the reservation, not with the creation.** A person learns that a code is wrong before the app writes a key down, and the hub keeps the body of the creation as its proof of the accepted terms, where the code would stand in clear beside the account for good.
- **The account spends the use, in the transaction that creates it.** A retry finds the account and spends nothing. If others took the last use since the reservation, the creation gets 403 `invitation_over` and the reservation closes, as after a refusal of the terms. The app creates the account right after the reservation and shows the recovery phrase only after that, so nobody writes down 24 words for nothing. Rejected: holding a use for each open reservation, where a lost answer would block a code of one use for ten minutes.
- **An invitation goes 30 days after its date or its last use,** with a later reservation, as reservations that ended do. Until then its code gets `invitation_over`, so that whoever has an old code asks for a new one instead of looking for a mistake in what they typed. Rejected: deleting it with its last use, after which it reads as unknown; keeping it for good, which nothing needs.
- **Setting and end count at the reservation alone.** Who reserved before a change has ten minutes to finish.
- **The hub stores the SHA-256 of a code, and not which account came with it.** The reservation holds the hash and goes when the account comes, or, if none does, with a later reservation once it expired. Nobody needs the link, and it would tell who knows whom. A code has 60 random bits, so a plain hash is enough: guessing goes through the rate limit, and who steals the database gains nothing worth 2^60 hashes.
- **The hub reads a code generously:** in any case, without hyphens, with O for 0 and I or L for 1, or inside its link. The codes hold none of these letters.

## The accepted terms

When the operator publishes terms, the hub binary installs their texts as `CurrentTerms`. `POST /identity/accounts` then takes `terms`, `{"version": "<64 hex digits>", "minimum_age": 16}`, and refuses a new account without it, with a version it does not serve now or with another age: 409 `terms_not_current`. [What the operator must write](../../../docs/legal-texts.md#which-terms-a-person-accepted) defines the version. Without `CurrentTerms` the hub records nothing, and an acceptance is refused with the same code.

Each page of [the account's device keys](#the-list-of-an-accounts-device-keys) names in `changed_terms` the versions the hub serves now if the account accepted none of them, and else nothing. The app shows its notice of new terms by it.

- **The first copy of a creation decides, and its answer is final.** The hub checks the terms while it holds the reservation, after every other check, and a refusal closes the reservation. So a copy that comes after an account was made gets 200, also when the terms changed in between, and a copy that comes after a refusal gets 404 `unknown_account`. The client can then drop the keys. Rejected: leaving the reservation open, where an old copy on its way could still make an account whose keys are gone.
- **A creation takes no query and a body of at most 32 KiB.** The hub keeps the body and the signature as its proof, and the signature covers the query too. Rejected: a column for a query that no client sends.
- **One code for every mismatch.** The client does the same each time: it reads the terms again. Rejected: a code for each, with no reader.
- **The age is a constant, 16, here and in the app.** Rejected: a setting of the operator, for a number the plan fixes.
- **A table of its own, `identity.terms_acceptances`.** Rejected: columns on `identity.accounts`, which every lookup of a root key reads.

## The key for backups

`PUT /identity/backup-key` takes the statement of messaging section 11.2, `{"statement": "<base64url>"}`, which the root key signed, and answers 204. `GET` returns it, or null, to the account's own devices. The hub keeps one, the last.

- **A replaced root key leaves the statement in place.** The devices refuse it then, because the new root key did not sign it. Rejected: deleting it with the change. The change would lock and write one more table, and a device could not tell a replaced phrase from an account without backups.
- **A second statement with a number that is taken gets 409 `broken_chain`.** Two devices on which the person typed the phrase at the same time sign the same key and differ in the time only. The one that came second reads the first and is done.
- **The hub learns from it that the account wants backups.** Nothing else reads it, and no other account can ask.

## The openers

An opener is a passkey or a key file that opens the account's root key ([identity protocol](../../../docs/protocol/identity.md), section 21). The hub keeps the list that the root key signed, the root key sealed to each opener in it, and what it saw itself. It can open none of the copies. An organisation has no openers.

| Call | What it does |
|---|---|
| `PUT /identity/openers` with `{"openers", "shares"}` | Takes the next list, and a copy for each opener that is new in it. 204 |
| `GET /identity/openers` | `{"openers", "notes", "requests", "earlier_backups"}`: the last list, for each opener the day the hub took it, the device that sent it and the day it first opened its copy, what devices ask, each with its `device`, and the sealed backup keys of earlier root keys |
| `PUT /identity/openers/opened` with `{"opener"}` | Notes that day, once. 204 |
| `PUT /identity/opener-request` with `{"request"}` | A device without an opener at hand asks the others to take its own into the list. 204 |
| `DELETE /identity/opener-requests/{device}` | Deletes what that device asked: somebody said no, or it takes it back. 204 |
| `POST /identity/opener-lookups` with `{"opener"}` | For a sign-in, without a signature: `{"account", "share", "openers"}` |
| `POST /identity/accounts/{account}/root-key-changes` with `{"change", "openers": {"openers", "shares"}, "opened", "backup_key", "earlier_backups"}` | Takes the openers along: the first list of the new root key, and a copy for every opener in it. `opened` names one of them that opened its copy before the request, and the hub notes the day. Takes the backup key and the sealed ones of earlier root keys too, if they are there |
| `DELETE /identity/earlier-backups/{root_key}` | Deletes the sealed backup keys that were brought with this root key: no backup needs them any more. 204 |

`opener` is the hash of its public key, 64 hex digits. A device that signs in reads the root key statement and its changes from `GET /directory/accounts/{account}/root-key`, as with the recovery phrase.

- **Only the next number.** Two devices that change the list at the same time get 204 and 409 `broken_chain`. The second reads the list again and shows it to the person before it signs another. A repeat of the last list gets 204 and changes nothing, its shares included.
- **What a new device cannot do** is in section 21.6 of the protocol, and every breach gets 403 `device_too_new`. A share for an opener that stays is one: a thief could put a copy there that opens nothing.
- **An entry that stays keeps its notes,** also across a root key change. An entry that differs in one byte is another opener, taken today.
- **A root key change without a list gets 409 `openers_missing`** if the account has one. Otherwise an app that knows nothing of openers would lock out everybody who has no words, and nobody would notice until the next sign-in. An empty list says that none stays.
- **One account for each opener.** A key file that opens another account of this hub gets 409 `opener_in_use`. Rejected: taking it, where the file would open one of the two and nobody could say why. The answer tells somebody who has the file that it opens an account, which the lookup tells them too.
- **The hash stays out of addresses,** in the lookup, a `POST` as the one of a root key, and in the note of the first opening: it names a person's passkey, and addresses end up in logs.
- **Whoever knows the hash of one opener reads the whole list** with the lookup: the names, days and credential ids of all of them. The hash comes from the opener's secret, and the hub knows it. A device needs the list before it has a key of its own (section 21.5), so nothing can seal it.
- **The first opening is a device's word.** The app says so after the passkey, used anew, opened the copy that the lookup gave out. Rejected: noting a lookup, which anybody with the hash can make and which opens nothing; a field in the signed list, for which a device would sign a list nobody changed.
- **A new root key can bring its own opener,** also from a paused device, whose lists get 403 `device_paused` otherwise. Somebody who took the only passkey signs in with it and pauses the owner's devices at once. The owner then leaves that passkey behind with one request. Rejected: a new list from a paused device, which could then act without a new root key. The note comes with the change and not after it, so that no answer that gets lost leaves an account whose openers never opened anything.
- **An opener that comes or goes publishes `identity.account_keys_changed`,** which wakes the account's other devices.
- **A request changes nothing.** The hub keeps the last one of each device and gives it to the account's devices, until its opener is in a list, somebody deletes it, the device or the root key ends, or 7 days and 300 seconds have passed since it was signed. Rejected: several for each device, which a thief could fill the owner's screen with.
- **A new request wakes the other devices** with the same event as a new opener, because somebody has to answer it there. A repeat wakes nobody.
- **A paused device's request shows nowhere,** because somebody blocked that device. It stands again if a new root key keeps the device, and then it names the old one and is gone.
- **The backup key of the new root key comes with the change,** so that no device seals a backup to a key that nobody can open any more, and none has to bring it afterwards. It is not required: an account need not have backups. Rejected: a request of its own alone, which gets lost if the app ends in between.
- **The backup keys of earlier root keys lie here sealed,** for a device that finishes what the one that changed the root key began (section 21.8). A change without them gets 409 `earlier_backups_missing` if the hub keeps some, and one with more keys than it has root keys before it `over_limit`: a thief who filled the copy could otherwise keep the owner from the next root key. They come with the openers and not with `GET /identity/backup-key`, because a paused device reads these too, and it may replace the root key.
- **A device says when they can go,** and names the root key they are sealed for, so that a late one deletes none of a later change. Rejected: the hub looks whether a backup still needs them. The backups belong to the media module, and nobody would see a device that is about to write one.
- **The hub checks no copy.** It cannot open one, so a device proves its own (`packages/crypto/README.md`, "Openers").

## The email address

An account can have one email address, on a hub that keeps addresses ([decision 0016](../../../docs/decisions/0016-sign-in.md#7-the-email-address), section 7). The hub writes to it when something happened to the account. `GET /identity/sign-up` says with `email_addresses` whether a hub keeps them. Without `WS_HUB_EMAIL_KEY` it does not, and every call below answers 503 `email_unavailable`.

**The root key says which address counts and what for,** in a consent ([section 23.1](../../../docs/protocol/identity.md#231-the-consent) of the protocol): no address, one for notices only, or one that opens the way back. The hub takes nothing without it, so it cannot give an account an address by itself.

| Call | What it does |
|---|---|
| `GET /identity/email` | `{"email": {"address", "language", "confirmed_on", "salt"}, "consent", "consented_on"}`, each of the three or null. `consented_on` is the day the hub took the consent. A paused device gets 403 `device_paused` |
| `POST /identity/email/codes` with `{"address", "language"}` | Sends a code of 8 digits to the address, and ends the one before. 202. 400 `email_invalid`, 429 after 3 in an hour or 5 in a day |
| `PUT /identity/email` with `{"consent", "salt", "code"}` | Goes by this consent from now on. With `code` the account gets the address to which that code went. Without it the address stays, for what the consent says, or goes if it says "no address", then without `salt`. 204, also for the same consent again. 403 `email_code_wrong`, 409 `email_code_over` after 10 minutes or 5 wrong ones, `email_consent_wrong` for the hash of another address, `broken_chain` for a number the hub has seen |
| `POST /identity/email-requests` with `{"address", "language"}`, unsigned | Sends a code for the way back to the address if an account allows it one, and otherwise a mail that says that no account has it or that it opens no way back. Always 202, but 400 for what is no address. 3 in an hour and 10 in a day for each address |

`language` is `en` or `de`, the one of the mails. A new device gets 403 `device_too_new` for the second and the third: whoever stole a passkey could turn the notices away from the owner.

- **The hub looks at the consent before the code.** One that does not verify uses up no try. One for another address leaves the code as it is.
- **The last consent stays when the address goes,** in `recovery_consents`. An older "way back" has a lower number, and the hub refuses it.
- **A new root key brings a consent of its own** in the request that changes it, with the same address and the same choice. Without one the hub answers 409 `email_consent_missing`, with another choice `email_consent_wrong`. Rejected: to let the change go through and drop the way back. Its owner would learn of it only on the day they need it. If the hub cannot open the address, because the key is another or missing, the change goes through without a consent: a fault of the hub must not keep an owner from winning against a thief. The way back is off then until a device signs a new consent. The same holds for a paused device that brings none: it may not read the address, and the new root key is its owner's way out after a thief's new device paused it. Rejected: `GET /identity/email` for paused devices, which would name the mailbox to somebody with a stolen phone.
- **Sealed in the database.** `emails` holds the address under a key of the hub that no table holds, padded, and bound to its row and its account. Whoever writes to the database cannot put somebody's address into their own account and read it there. A keyed hash beside it finds it again. The address as typed goes out, and its case does not count for the search.
- **No row holds a code.** The hub computes it from its key, the id of the row and what the code is for. A stored hash of 8 digits is a list of 100 million tries.
- **The answer to a stranger is the same,** and so is the work behind it: the request writes a row, and the worker looks later whether an account has the address. Beyond the limit nothing is written, so a quick answer can say that somebody asked often.
- **Each change publishes `identity.account_keys_changed`,** also the first address, which nobody could get a mail about. The account's other devices are woken, and their app says what is different. A consent that says the same again publishes nothing. Rejected: a second event for it, because the device asks for everything after either.
- **`email_mark` in the list of the device keys** is a hash of the last consent. A device sees by it at its start whether it knows that consent, without another request. A paused device gets null, as it may not read the address either. Rejected: the consent itself, 5 KB at each start of each device. Rejected: its number, which begins again with a new root key.
- **The hub keeps when it took a consent,** in `taken_at`, for the day in that notice. Rejected: the time in the envelope, which whoever holds the root key can set to any day before.
- **The mails wait in `mails`,** written in the transaction of what they tell of. A task of the worker claims one for two minutes, commits, hands it over and deletes it. A mail that failed goes out again after 1 and 5 minutes, three times after 15, and then each hour, as the same one, until its end. One that this worker cannot write, for example with another key, waits the same way and holds up no other. If the worker dies after the handover, the person gets two.
- **Seven notices:** a new device, a new root key, another address (to the one before), an address that was removed, the way back that was switched on or off, and the end of the account. At most 20 in a day for an account, for the first two, and 10 for the way back that went on or off, which needs no code. The two numbers are apart, so that neither kind hides the other. A switch beyond the 10 counts and wakes the other devices, but sends no mail. Rejected: refusing it, because the person must always be able to switch the way back off. Rejected: one number for all: somebody signs in 20 times first, and the owner does not hear that the address is another one. The mails for another address and for one that was removed need no number: an address gets one when it goes, and the next one needs a code, of which a day has 5. Nobody can cause these mails without the root key. So these four tell a person who did not do it to make a new key first, on a device that is not new, and then to look at the address, which the new key keeps. Rejected: only “switch it off again”: whoever switched it on can do it again. The texts are in `src/mail_texts.rs`, in both languages, without a name and without a link. Five more tell of a [way back by mail](#the-way-back-by-mail), and two of a new bank account for the money of the person or of an organisation they own. Those two have the day on which the hub found it, the day before which no money goes there ([payments](../payments/README.md#a-new-bank-account)), and whom to write to.
- **The ceiling `WS_MAIL_PER_DAY`** counts the codes the worker begins on a day, by the hub clock. Above it a code is dropped, not kept: it would come when nobody waits for it. `mail_days` keeps the numbers for 30 days, without any address.
- **The limits count from rows** that stay for a day after a request: the hash, the time and the account, without the address once the code is over.

## The way back by mail

For a person who lost every passkey and every device ([decision 0016](../../../docs/decisions/0016-sign-in.md#4-the-way-back-by-mail), section 4). Whoever reads the mail of the account's address begins it, and has the account after 14 days unless somebody stops it.

**No hub may take addresses before its web app has the page behind the link** (`https://<the app>/stop#<token>`, `apps/mobile/src/stop`). Without it somebody who lost their device reads that they can stop it, and cannot.

| Call | What it does |
|---|---|
| `POST /identity/recovery-accounts` with `{"address", "code"}`, unsigned | `{"accounts": [{"account", "handle", "way_back", "running"}]}`, at most 100. The code comes from `POST /identity/email-requests` and still holds afterwards. With `"send_links": true` the address gets the link once more that stops each one that runs, and the code is used if one does. 403 `email_code_wrong`, 409 `email_code_over` |
| `PUT /identity/accounts/{account}/recovery` with `{"address", "code", "device_key"}`, signed by that new key | Begins it: 201, or 200 for a repeat. Uses the code. 409 `way_back_off` if the last consent of the root key does not allow it, or there is none, `recovery_running` if another device began one, `key_in_use`, `root_key_changes_over` after 32 root key changes |
| `GET /identity/accounts/{account}/recovery` | `{"started_at", "opens_at", "ends_at"}`, for a device of the account and for the one that began it. From `opens_at` on, that one also gets `to_sign`: `{"consent", "address", "previous_change", "devices"}`. 404 `recovery_over` |
| `DELETE /identity/accounts/{account}/recovery` | Stops it, from any device of the account that is not paused, also a new one. 204, also if none runs |
| `POST /identity/accounts/{account}/recovery/codes`, signed by the key that began it | Sends the code for the last step to the address. 202. 409 `recovery_not_ready` before day 14, 429 after 3 in an hour or 5 in a day |
| `POST /identity/accounts/{account}/recovery/finish` with `{"code", "recovery", "certificate", "email_consent", "email_salt", "backup_key", "openers"}`, signed by the same key | The last step: `{"recorded_at"}` with 201, or 200 for a repeat. The last two members can be missing. 409 `devices_changed` if the recovery does not end the devices that the account has now: read `to_sign` again and sign again |
| `POST /identity/recovery-links` with `{"token"}`, unsigned | `{"account", "handle", "recovery"}`. Programs open the links in mails, so this stops nothing |
| `POST /identity/recovery-links/stop` with `{"token"}`, unsigned | Stops it. 404 `recovery_over` if it is over |

- **One at a time,** by the primary key of `recoveries`. A second device gets `recovery_running`, and the address gets its mail again. Whoever only wants that mail asks with `send_links`, which begins nothing and takes no key. Rejected: a `PUT` for it, which begins one if the other ended in the meantime.
- **The device key of the start signs what it asks later.** It is no key of the account, and every other route refuses it. The hub keeps no nonces for it, because nothing that it signs counts twice.
- **The last step is one transaction:** the new root key, the end of every device and opener, the first device under it, the consent that keeps the way back open, and the end of the attempt. A step that is refused changes nothing but the tries of its code. A block that a new device asked for and that still waits is written down first, so the key directory names it, and not the way back, as the end of that device ([section 23.4](../../../docs/protocol/identity.md#234-the-14-days-at-the-hub) of the protocol). Rejected: the device in a request of its own. If that one never came, the account would stand without a device, and nobody could sign anything for it.
- **The codes of the last step have a count of their own,** and only the device that began can ask for one. So nobody who knows the address can use them up.
- **After it** `identity.account_recovered` (`ws_core::AccountRecovered`) goes out, on which the [media module](../media/README.md) deletes the backups of the devices before, and one `identity.device_revoked` for each device. The backup keys go in the step itself. The hub deletes nothing else: what the account published, who follows it, what it paid, its monthly support and the money it is owed stay. The test `whoever_comes_back_by_mail_has_their_name_and_money_and_no_old_backup` in `bins/ws-api/tests/way_back.rs` shows it for the handle, the money and the backups.
- **The handle is in both answers,** also where only signed-in people may read the profile. The code or the link proves that somebody reads the mail of the account, and a person with two such accounts could not tell them apart otherwise. It is `null` where the account has no profile or a moderator removed the handle.
- **What ends it:** a stop, a new root key, another address or none, an address that no longer opens the way back, the end of the account, and 44 days. Each holds the row of the account first, so a stop that was answered comes before every later step. A suspension, a sign-in and a new device do not end it.
- **Who hears of it:** the address by mail and every device by a push, when it begins, on days 7, 13 and 14 and when it is stopped. The mail of day 14 says that the person can go on now, on the device where they began, and has the link that stops it, as one more warning. If the worker stood still, a reminder comes late, only the last one that is due, and the last step waits for none. The address also hears when the time is over, and when a new device has the account. These mails do not count against the 20 of a day, or somebody could use those up first.
- **The link holds the id of the attempt and a keyed hash of it,** which no table holds. It stands behind the `#`, so no server log gets it. Whoever has it can stop this one attempt and do nothing else.
- **A code gives 5 tries,** wherever somebody gives it. If an address has several that hold, a wrong try counts for each, and each still counts as right: a stranger who asks for one more does not end the person's own. The refusal depends on the requests, the tries and the time alone, and is the same whether the code went out, was used, or never was one because no account has the address or the day's mails are over. Rejected: `email_code_over` as soon as no code holds, which tells a stranger whether an account has the address once the ceiling is reached. Five wrong tries end them all, so somebody who knows the address can hold up the start for as long as they go on, but not an attempt that runs.
- **No history.** The row goes with the attempt. Rejected: a list for the person, which would keep who was attacked and when.

## Who may read what an account publishes

An account shows what it publishes to everybody, or only to people who are signed in (`PUT /identity/readers`). The setting holds from the answer on, for everything published before and after: the profile, the posts and stories, the comments under the account's posts, and its comments under the posts of others. The module keeps it with the account and exports it as `signed_in_only`. Other modules ask through `ws_core::Reader`, which every unsigned read of an account's content takes.

The public reads stay unsigned, so the hub is not told who reads what. A reader who is signed in sends a reading pass in the header `Whitespace-Reading-Pass`:

- `GET /identity/reading-pass` answers `{"pass", "renew_in"}`. The pass is 32 random bytes, drawn once for each hour of the hub clock and the same for everybody who asks in that hour, staff included (`GET /staff/reading-pass`). It opens reads in its own hour and the next.
- The hub keeps the passes in its database and deletes one when it ends. So a restart changes nothing, all processes of a hub hand out and take the same pass, and there is no key to keep.
- Without a pass, a list leaves out what is only for signed-in people. A direct read of it answers 401 `sign_in_required`. A pass that ended or was never one answers 401 `reading_pass_refused`, and never a list with items missing.

What this does not do:

- A pass that leaks opens the reads for up to two hours, and nobody can withdraw it alone.
- Whoever has an account can hand the pass on, or copy what they read.
- A photo at a storage provider stays readable for whoever has its address, because the provider knows no accounts and no passes.
- Copies made while the account showed its content to everybody stay where they are.
- The hub sees that an account fetched a pass, about once an hour while its app is used. It records no more of that than of any signed request. A hub that wanted to could still compare addresses and times of that request with those of the reads, or hand each account another pass. The pass is there so that an honest hub need not learn it.

Decisions:

- **One pass for everybody.** Rejected: a pass for each person, whose bytes would tie that person's reads together; blind signatures, of which none in use withstands a quantum computer; signed reads, which tell the hub who reads what.
- **`sign_in_required` tells that the post or the account exists.** A person who opens a link learns that signing in helps. Rejected: the 404 of a missing post, which tells them that it is gone.
- **A read ends after about 1,000 rows, also if open ones follow:** a search, and one page of a post's comments, which has a cursor to go on. When nine of ten accounts are closed, a full page of 50 looks at about 750. Without the bound, one search over 100,000 matches of closed accounts took 2.4 seconds on a development build. The cost: a person whose name follows 1,000 hidden ones is found only with more of the name or the handle. Rejected for the search: a short page with a cursor, which would name a closed account. The cursor of comments holds a position and no name.
- **The lookup of an account by its root key answers for every account.** A new device asks it before it has a key to sign with (section 6.3 of the identity protocol). It names the account id alone, to somebody who has the root key.

## A new device

When the hub adds a device to an account that exists, it publishes `identity.account_keys_changed` (`ws_core::AccountKeysChanged`) in the same transaction, with the account and the new key id. The [notifications module](../notifications/README.md) wakes the account's other devices by it. The first device of an account publishes nothing, nor does an enrolment that is repeated. The event does not say what changed, so a root key change, a pause and another email address use it too. Rejected: an event per change, which every handler would treat alike.

## The box of an approval

A device that is signed in can let a new one in ([identity protocol](../../../docs/protocol/identity.md), section 22). The two exchange up to three messages through a box at the hub: `PUT /identity/approval-boxes/{name}/messages/{number}` takes `{"message": "<base64url>"}`, `GET /identity/approval-boxes/{name}` answers with `messages`, and `DELETE` empties the box. The hub deletes it 600 seconds after the first message.

- **No request is signed.** The hub learns that two addresses share a box, and sees a device enrol soon after. Rejected: a signature of the device that approves, which would allow a limit for each account and tell the hub which device let which one in.
- **A place takes one message, and a name one offer, also once the box is empty.** Whoever photographed the code knows the name. If a deleted box freed it, they could delete it and put their own device into the place of the new one. Rejected: deleting the row with the box.
- **The hub does not know which device showed the code.** The number of messages would tell it, and nothing reads it. Rejected: a column for it, with rules for who may write next, which the hub could not enforce on requests that nobody signed.

## The keys of an organisation

The members of an organisation share its keys ([identity protocol](../../../docs/protocol/identity.md), section 20). `PUT /identity/receiving-key` takes `{"receiving_key": "<base64url>"}`, an envelope that the device itself signed, and answers 204. The queries of the other routes name the `organisation`.

- `GET /identity/receiving-keys` answers an owner or admin with `devices`, each `{"account", "owner", "key_id", "recorded_at", "receiving_key", "shares"}`, 20 on a page, and `next_cursor`. It lists the devices of everybody who may publish in the voice at that moment. A paused device is not among them, nor is one of a suspended or closed account: whoever may not publish must not get the key. The key directory still says that such a device acts, so owners and admins can infer from the two that a member's device is paused or a member suspended. `recorded_at` says when the hub recorded the device key, so that an app can point out a new device before it shares a key with it. A device that ended has no receiving key any more. `shares` says which keys the hub keeps sealed to the device: `voice`, and for owners alone also `root`.
- `PUT /identity/key-shares/{device}` takes `{"share": "<base64url>"}` and answers 204. An owner or admin passes on the current voice key, to a device of an owner, admin or editor. An owner passes on the root key, to a device of an owner. 409 `voice_key_replaced` says that the share is of another voice key, and 409 `not_a_recipient` that the device may not have the key now or has another receiving key.
- `GET /identity/key-shares` answers the device that asks with the `shares` sealed to it, and nobody with those of another one.
- `DELETE /identity/key-shares` with the query `key_id`, the key id in the share, answers 204. A device says with it that the share it got did not open. From then on the list shows none for it. A share of another key stays.
- `GET /identity/voice-key` answers an owner with the `key_id` of the current voice key, which the next approval names, with `replace_since`, and with `open_keys`, every voice key that a change of the root key has to list.
- `GET /identity/root-key-changes` answers an owner or admin with the `changes` of the organisation's root key, the newest first, each `{"recorded_at", "replacement", "changed_by"}`. The envelopes are public in the key directory, which names nobody.

Whoever does not have the role gets 404 `organisation_not_found`, as for an organisation that does not exist. **While organisations have no voice, everybody gets it from all of these routes** (`ws_core::VoicesOpen`).

- **The last receiving key of a device counts.** Rejected: refusing one with an earlier `issued at` than the stored one, with which a device whose clock was set back could name no new key.
- **A share goes in the transaction that ends what it rests on**: the role, the device, its receiving key, the voice key, the account or the organisation. So the hub hands out none that outlives its reason. Encrypted backups hold a deleted share for at most 22 days more, or longer if backups fail. Closing an account deletes its shares, so a person whose closing is lifted needs them again. A suspension and a pause that end leave the share, and nobody reads it meanwhile. Rejected: the organisations module drops the shares when it hears that a device was revoked, as decision 0007 first said. An event arrives later, so a share could outlive the device until then.
- **Identity keeps the shares**, because it holds the device, the key and the account that end them. The organisations module tells it of the end of a role, through `OrganisationAccounts::end_shares`, before it commits. Rejected: a table in the organisations module, which would learn of four of the six ends by an event.
- **The owners and admins learn that a new device got a key.** The hub publishes `identity.key_shared` for each of them with the first share of a key for a device that is new (section 9.7), and the [notifications module](../notifications/README.md) tells them. Rejected: telling them of every device, which people learn to skip.
- **A share that did not open keeps its row, without the share**, until one of the ends above. So the next share for the device is not its first, and nobody is told of it a second time. The row says no more than the share did. Rejected: a mark that the device cannot open its share, which somebody would have to clear.
- **`replace_since` says since which day the voice key should be replaced**: a device that had a share of it was blocked, or its person lost the role or the account. It is one day for each organisation, without who it was, and goes with the next voice key. Null says only that the hub knows of none: it does not count a person suspended until a date, a device that signed out before its person left, or one that has the key without a share. So an app shares the key also with the device that made it. Rejected: the exact time, which would match that of a deleted account. Only owners read it, because only they can replace the key; an admin gets 404. A sign-out does not count, because the device removes its keys itself, unless a block of the device waits: then a thief can have signed it out. Rejected: counting it, which would ask for a new key each time somebody leaves a browser; and telling only by a notification, which is gone once it was read.
- **The hub does not keep who shared a key.** A share needs no signature, so the name would prove nothing, and the hub would know more about its members than it needs.
- **The hub cannot tell whether a share opens.** An admin can replace a good one with bytes that only carry the right ids, and the list still says `voice`. Only the recipient notices, so its app must say so (step 15 of [decision 0007](../../../docs/decisions/0007-organisation-voice.md)).
- **The list is for owners and admins alone.** It says who belongs to the organisation and which of their devices can receive a key, and nobody else shares one. Rejected: serving receiving keys from the key directory, which shows everybody the device keys of an account, but would then also show who uses the voice of an organisation.

### Another root key for an organisation

The [organisations module](../organisations/README.md#another-root-key) takes the request, and this module checks and records the change in the same transaction, through `OrganisationAccounts::change_root_key` (section 20.6 of the identity protocol). It uses the table and the writes of a person's root key change. What differs:

- The change lists voice keys. It keeps the current one and no other, and names each one that no change ended, or 409 `voice_key_replaced`. An id that is no voice key of the organisation gives 403 `wrong_account`.
- A planned change gets 409 `root_key_changes_over` once 24 changes are recorded, and a replacement once 32 are. An organisation with 1,024 voice keys that no change ended gets no further one approved.
- The approvals of a voice key and the shares of the old root key go with it. The shares of the voice key stay, since it goes on.
- **The hub keeps in whose request a change came**, in `changed_by`, and tells the owners and admins. After a theft they have to know which person's device it was. It becomes null when that person's account is deleted. Rejected: naming nobody, as for a share, which can leave the owners suspecting each other.

## Account deletion

**Who.** The account's root key signs an account deletion, structure type 21 (section 9.5 of the identity protocol). It names the account and this hub, and is valid for 300 seconds on each side of its signing time. A device key that is not new signs the request (section 9.7). So a stolen phone cannot end its owner's account, and somebody who only has the recovery phrase cannot end it before the owner had 14 days to notice. A person who lost every device signs in on a new one and can delete from the fifteenth day; until then that device can export the data, delete single posts and block the lost devices. Rejected: the root key alone, with which a thief of the phrase ends the account at once.

**When.** At once. There is no delay and no way to cancel. Only the root key can ask, a delay would keep data the person asked to remove, and a cancel would need another root-key statement for little gain.

**A retry.** The hub no longer knows the keys of an account it deleted, so it refuses the repeated request with 401 `wrong_signer`. A device that got this answer or none reads `GET /identity/accounts/{account}/deletion`, which gives `deleted_at` and whether the cleanup is `complete`.

**What happens.** The hub reads the root key and clock without taking row locks, then verifies the deletion. An invalid signature is refused before the hub attempts to lock the account. A correctly signed but expired deletion records the clock reading used to refuse it. Then one transaction, under a lock timeout of 5 seconds, or a shorter one the session inherits, locks the account, confirms that the root key is still the one it verified with and answers 403 `wrong_signer` if a root key change replaced it, locks the device keys, reads the hub clock, checks again that the asking device acts and is not new, and:

1. records the account in `deleted_accounts` with the clock reading;
2. copies the key ids into `retired_keys`, without the account;
3. deletes the account's replay records, suspensions, revocations, also those that wait, root key changes, the list of openers with its notes and the copies sealed to them, the backup key, the way back by mail that runs, the email address with its codes and mails, receiving keys, the keys of organisations that were sealed to its devices, device keys, accepted terms and account row, and clears when the id was handed out;
   One last mail stays, for an hour at most, with the sealed address and without the account;
4. publishes `identity.account_deleted` and records the erasure in `ws_core.erasures`.

The export reflects the snapshot of its successful export transaction. Once deletion commits, new origin reads of the account's profile, posts and follows withhold them. Reads already using an earlier snapshot and bytes already generated by an export can still finish delivery. Cached profiles from before the revalidation rule can remain fresh for their original lifetime. The worker resumes pending cleanup after restart. No request of its keys is accepted after the commit. The other modules remove their data in their handlers of the event: profiles, social, posts, directory, which removes the key standing answers and root key statements it stored about the account, and media, which removes the account's manifests, leases and grants and ends the account at the hub's storage provider. Each handler is idempotent. [`docs/data-export-and-deletion.md`](../../../docs/data-export-and-deletion.md) says what happens to the stored bytes. Once every handler is done with every event that names the account, the dispatcher deletes those events too, and the deletion is `complete`.

**What stays.**

| What | Where | Why | How long |
|---|---|---|---|
| The account id | `identity.account_ids`, `identity.deleted_accounts` | The hub must never hand the id out again (section 5.1), and answers 410 and the deletion status from it | For good |
| When the hub deleted it | `identity.deleted_accounts` | The deletion status | For good |
| The key ids of its device keys, without the account | `identity.retired_keys` | A key id is never certified again (section 6) | For good |
| The text of the terms it accepted, without the account | `identity.terms_texts` | It names no account, and other accounts may have accepted the same text | For good |
| The ids of its upload grants, without the account | `storage.revoked_grants`, the hub's storage provider | No upload under such a grant completes after the deletion | Until the provider clock passes the grant's expiry plus 300 seconds; the provider's sweep then removes them |
| The account id | `storage.ended_accounts`, the hub's storage provider | A lease or upload grant the hub signed before the deletion and that arrives after it is refused and leaves no hold | Until the provider's sweep reads a time 4200 seconds after the reading of the first sweep that finds the entry: 70 to 80 minutes with the default sweep interval, longer while the provider does not sweep |
| Its handles, held for nobody: the handle in use and any it gave up less than 30 days before | `profiles.handles`, the handle text without the account | No one else can take the handle at once and pass for the person | The hold ends 30 days after the profiles handler ran, or sooner for a handle given up before. Later profile writes remove the row, as for any hold that ended |

Post ids are not kept, deleted ones included: a publication needs an accepted request of the post's account, and the hub accepts no request of a deleted account again (posts section 12.1, identity section 9.5).

**Without the keys.** The hub binary can export and delete an account for its operator (`ws_identity::operator`, used by `ws-api --export-account` and `--delete-account`): the code above without the signature, so the locks, the event and the bundle are the same. An export for an authority locks nothing of the account: a request of the person that waited for it, or was refused with `export_in_progress`, would tell them. The table `identity.operator_reasons` holds why, 1 to 200 characters per entry of the staff log, by its seq. It stays after the deletion. Rejected: the reason in the log, where nobody could correct one that names a person.

**A crash.** The deletion is one transaction: before it commits nothing changed, and after it the outbox holds the event and the erasure row. The export reflects the snapshot of its successful export transaction. Once deletion commits, new origin reads of the account's profile, posts and follows withhold them. Reads already using an earlier snapshot and bytes already generated by an export can still finish delivery. Cached profiles from before the revalidation rule can remain fresh for their original lifetime. The worker resumes pending cleanup after restart. A handler that crashes is retried. With the default settings, a delivery stops after 20 failed attempts, with about eight hours of scheduled backoff plus handler runtime and dispatcher delays, and is marked `dead`; the hub still refuses the account's requests and withholds its data from new reads, but the data that handler removes stays stored, and the deletion stays not `complete`. After fixing the cause, identify the delivery by event ID and handler, reset its attempt count, set its next attempt time to now, and return it to `pending`. The statements are in [`docs/data-export-and-deletion.md`](../../../docs/data-export-and-deletion.md#recovering-a-stopped-background-step), and a test runs them.

## Suspended accounts

A moderator's decision can suspend an account for a time (`crates/modules/moderation/README.md`). `suspensions` holds one row for the case that decided it, and an account is suspended while a row of its ends after the hub clock.

`IdentityVerifier` refuses a signed request of a suspended account with 403 `account_suspended` and the end as `until`, unless the request's rate limit class is open to suspended accounts (`LimitClass::open_to_suspended` in ws-core) or its route is wrapped in `ws_core::open_to_suspended`. A new class does not compile without that answer, and a request that reaches the verifier without a class is refused. A route that is open and lets some requests reach others refuses those itself, with `Caller::refuse_suspended`. A sign-out, which the device key signs in the body and not in the header, does not pass there and is never refused for it. The deletion does pass there, and its class is open to suspended accounts.

A request that passed the check just before the decision does not publish after it: `suspend` waits for the keys' locks that every publication of a post, a comment or a story holds, and one that takes its lock later gets 503 `busy`, whose retry gets the 403. Only the account itself gets that 503: an envelope that names a key of someone else gets the same answer whether or not they are suspended. A like, a follow or a profile change under way in that moment can still arrive.

- **One gate, by rate limit class.** Rejected: a check in each module, which a new route can forget; and a second declaration for each route beside its class, which only an exception carries.
- **Reports, complaints and blocks stay open.** Everyone may report illegal content (article 16 of the Digital Services Act), and the budget of `report` bounds a flood. Rejected: closing reports, which would leave a person without protection.
- **Who may read what the account published stays its choice, in both directions.** The suspension leaves what was published before where it is, and what a decision withheld stays withheld whatever the setting says. The cost: a suspended account can still open to everybody what only signed-in people could read. Rejected: allowing only the closing, which would keep a person until the end of the suspension on a choice made by mistake.
- **Encrypted conversations go on, and reach nobody new.** A suspended account starts no group, brings no other account into one and fetches no key packages of others, since that reaches people who did not ask for it. It still adds and removes its own devices, removes members and leaves. Rejected: closing messages too, which would cut a person off from the people they already talk to for something they published.
- **`DELETE` is open in the classes that `LimitClass::open_to_suspended` names**, where it takes back what the account put there. In an organisation or a project the account ends its own membership, declines an invitation and withdraws one it sent, and touches no other member or invitation. Rejected: every `DELETE`, which let a suspended owner remove other people.
- **`POST /{id}/leave` and `DELETE /projects/{id}/publication` are open by their route**, since their classes, shared with inviting and with creating a project, are closed: leaving publishes nothing, and neither does calling off that a project goes public. Rejected: a class of its own, one more setting for a small gain; and waiting for the end of the suspension, which holds a person in a group they want to leave.
- **What takes back a word about one's posts is open by its route:** keeping one post or all of them [out of the collections](../posts/README.md#collections) in Explore, and taking the [place](../posts/README.md#places) off a post. The routes themselves refuse to let curators choose them again and to name a place.

## Closed accounts

A decision can also close an account for good. A closed account is one with a row in `suspensions` that has no end, so a closing takes the locks of a suspension, and one complaint, one export and one deletion cover both.

- **What it may do.** The verifier refuses every signed request with 403 `account_closed`, unless the route is wrapped in `ws_core::open_to_closed`. These routes are: the person's own profile, notifications, statements of reasons, withheld posts and comments, and own reports with their decisions, a complaint, leaving a project, the email address, stopping a way back by mail, and the export. Signing in on a new device, signing out, revoking a device and deleting the account check the account's keys and never pass there.
- **What others see.** `AccountStanding::hidden` answers the public reads which accounts are deleted or closed, in one query, and they leave both out. `AccountStanding::hidden_or_suspended` also names those suspended until a time to come. The directory of the collaborations module asks it, because nobody can work with them meanwhile. Keys stay readable, since a verifier needs them for what was signed before, and so does the account id behind a handle, since a sign-in with the recovery phrase starts there. The handle stays taken and media stays stored.
- **New acts on what is hidden.** The hub refuses a report of it, a comment under and a like of a closed account's post, a follow of the account, its key packages and its adding to a chat, as for a deleted account. Taking back a like or a follow still works.
- **An organisation or a project can be left with a closed owner alone.** Its last owner counts as an owner also while their account is closed, and nobody is told. It goes on without one until a complaint or staff open the account. Until then the [page of the organisation](../organisations/README.md#who-sees-what) is its members' alone, and the [admins of the project](../projects/README.md#closed-accounts) go on running it.
- **Money.** [Nobody can support the account](../payments/README.md#closed-accounts), and what was paid before stays.

Decisions:

- **A closing is a suspension without an end.** Rejected: a state or a table of its own, which needs the same lock, reversal, export and deletion a second time, and an end far in the future, which reads as a date.
- **A route is open to closed accounts only if it says so where it is defined.** Rejected: an answer per rate limit class, as for a suspension, with which a new route in an open class would be open without anyone deciding it.
- **A closing hides, it does not delete.** Rejected: treating the account as deleted, which no complaint could undo.
- **An ended row stays until the account is deleted**, for the export. Rejected: a task that removes it.

## Accounts of organisations

An organisation can have an account of its own, whose device key its members share: the voice key (section 20 of the identity protocol). The [organisations module](../organisations/README.md#the-voice-key) refuses to ask for one until the operator opens this with `WS_OPEN_VOICES`.

The organisations module checks the owner's request and calls `ws_core::OrganisationAccounts`, which this module implements, in its own transaction, to reserve the account, approve a later voice key, revoke an old one or end the account. The key then enrols at `POST /identity/accounts/{account}/certificates`. That route asks `ws_core::ActsFor` whether the approver is still an owner, and checks that the device they approved it on still acts.

Decisions:

- **An account is an organisation's if `accounts.voice_key` is set.** The column also says which voice key is the current one. Rejected: a column for the kind beside it, which could disagree with it.
- **A voice key is refused as if the hub did not know it.** One filter where the module looks up who signed a request closes every signed route, also the ones to come. Rejected: a refusal of its own in each route, which a new route can forget.
- **`AccountStanding` answers `Organisation`, not `Active`.** A module that demands `Active` refuses them, without a word about organisations: invitations, support, notifications, shares of costs. One that only refuses `Deleted`, as most writes do, would take them; there it is the request verifier that keeps them out, because no voice key signs a request. So the step that lets a member act for an organisation looks at each of these writes. Rejected: `Active` and a second question for the kind, with which also the first group would take them.
- **Approvals have a table of their own.** Rejected: the rows of `reservations`, which hold no key id and no owner, and whose ids the hub draws itself.
- **An approval is not in the owner's export.** It holds two public keys and ends after 600 seconds. It goes with the owner's account. Rejected: a record in the bundle that is nearly always empty.
- **An organisation without an account ends too**, and its id never gets one. Rejected: doing nothing, with which an enrolment under way would give a closed organisation an account.

## The account export

**Who and how often.** The account itself, with a request signed by any of its device keys for its own account id. The hub allows four export transactions across all processes and one per account: another export of the same account gets 409 `export_in_progress`, and a fifth export 429 `export_busy`. The four slots are Postgres advisory locks of class `0x69646578`, and the account's own lock is a `FOR NO KEY UPDATE NOWAIT` lock on its row of `identity.account_ids`, so neither can collide with another account. When every slot is taken, the slots decide first: a second export of the same account then also gets 429. On top of that, the rate limit class `account_export` allows each account three exports an hour (see the root README). An export whose account has no budget left is refused with 429 `rate_limited` after its signature check and before it takes its own pool connection, a slot or a lock. Only an export that holds its slot spends the budget, so a 409, a 429 `export_busy` or a 503 costs nothing of it. Each export costs a signed request and runs with bounded memory.

**An organisation's export.** An owner names the organisation in the query `organisation` and signs with a device of their own account. The bundle is then the one of the organisation's account, and so is the account in the sealed header. The hub checks the role once, before the export begins, and spends the owner's budget. Everybody else gets 404 `organisation_not_found`, and so does an owner while the organisation has no account. The sections leave out what no owner reads elsewhere: the names of followers and of who likes a post, and the requests with which members published. Rejected: admins too, because the file holds the legal notice, all members and all invitations at once, and an owner answers for them. Rejected: a new route, which would seal and lock a second time. Rejected: refusing a new device, since each owner reads the same through the app from the first day. The operator exports no organisation: an owner who lost every device signs in with their words.

**Delivery.** After validating the signed request and obtaining an export slot, the hub streams the records in the export inventory. The hub does not store a completed export file. The request names a fresh ML-KEM-1024 encapsulation key. The requesting device retains the corresponding decapsulation key. The request body is `{"recipient_key": "<base64url>"}`. The answer is a sealed export (`application/vnd.whitespace.sealed-export`, `Cache-Control: no-store`), laid out in section 10.9 of the identity protocol: an export header signed by the hub directory key, the certificates of that key by the hub root key, and the bundle in chunks of at most 32 KiB sealed with XChaCha20-Poly1305. The device verifies and decrypts it with `ExportOpener` of `ws-protocol`, then checks the bundle with `check_bundle` of `ws-core`. `ExportOpener` takes the stream in pieces and keeps at most one incomplete frame, so it suits a large file; `open_sealed_export` is the same for a stream already held in memory. Plaintext that `ExportOpener::push` returns is authentic but provisional: keep it apart, and use none of it until `finish` and `check_bundle` both succeed. The key is the directory key that the directory module loads from `WS_HUB_DIRECTORY_KEY_SEED` and checks at start, and the answer carries the certificates of that key that the hub holds. When the hub holds more than eight, the most section 10.9 allows, it carries the earliest issued and the seven valid longest, so a device's keyring gives the key the same certified time. For each export the hub checks the key at the hub clock reading the header carries, and returns 503 `export_unavailable` when the key is not active and certified at that reading (section 10.9). It also checks, in the export's own transaction and after it locks the account, that the process's hub key configuration is still the active one, as every other use of the directory key does, and returns 503 `hub_key_unusable` when it is not (the directory module's README, "Configuration"). The check holds the directory's configuration row shared from then until the header is signed, and the export lets go of it before it writes the bundle, so a start of another process waits for an export at most that long.

**Deadline and ending.** The 15-minute deadline covers export preparation and bundle generation, including waits for room in the output channel. Bytes already queued can reach the device later. If generation stops before the final chunk is queued, the response is incomplete. The deadline starts when the route accepts the request, so waiting for a pool connection counts against it. The export uses one connection of the application pool and no other.

The database server enforces the deadline on that connection as well, also when the hub process no longer talks to it. Before the export takes any lock, it sets `statement_timeout`, `idle_in_transaction_session_timeout` and `transaction_timeout` to the time left, and `lock_timeout` to five seconds, each unless the session inherits a shorter value from the server, the database or the role. A shorter inherited value stays in force and can end an export earlier. Postgres keeps the transaction timer that `BEGIN` armed with an inherited value when the setting changes to another positive value inside the transaction, so the export clears that timer and sets its own value in the same statement, and the server arms the export's timer as that statement sets it, before the export takes any lock. The server runs that statement after the hub measured the time left, so the server-side deadline is approximate and falls slightly after the hub's. When the statement or idle timeout is not shorter than the transaction timeout, Postgres arms only the transaction timer, so with equal values the transaction timeout decides, and it ends the session. `transaction_timeout` needs Postgres 17 or later, and on an older server every export fails when it sets it.

Before its transaction begins, the export also sets `client_connection_check_interval` to one second for its session. The server then checks during a running statement, a lock wait included, whether the hub closed the connection, and ends the statement, the transaction and the session when it did. A server that refuses the setting, on an operating system that cannot report a closed socket, fails only that statement, and the export runs without the check.

Every ending lets go of the connection without waiting for the database. The hub detaches the connection from the pool, which gives the pool permit back at once, and drops it, which closes its socket. Nothing is sent and nothing is awaited. The writer stops at the latest at the deadline, and at once when the bundle is complete, a module fails or the reader goes away, so the pool permit is back by then whether or not the database answers. The server releases the export's slot and locks when it finds the socket closed. Until then the old session still counts against the server's `max_connections` while the pool can already open a connection in its place. A session that holds an export slot can outlive its permit for about one second on a server with the check, and until the server-side deadline on a server without it, so leave room in `max_connections` for four sessions beyond the total of the hub's pools.

The endings:

| Ending | Response | Slot and locks released |
|---|---|---|
| Complete | ends after the final chunk | at once: the session is idle and reads the closed socket |
| A module fails | ends without the final chunk | at once: the failed statement returned |
| The deadline passes | ends without the final chunk | at once when idle, within about one second during a statement, and at the latest when the server-side deadline ends the session |
| The reader goes away, on a server with the check | nobody reads it | at once when idle, within about one second during a statement, also one that waits for a lock |
| The reader goes away, on a server without the check | nobody reads it | at once when idle; during a statement, when it returns, at the latest at the server-side deadline |

A failure or timeout during preparation answers before any byte of the export and drops the connection the same way. A server-side timeout during preparation answers 429 `export_busy`, like the hub's own deadline, with one exception: if the server has ended the session and the hub sees only the closed connection, not the server's error, it answers 503. When the hub cannot reach the server at all, the server ends the session at the server-side deadline.

**Snapshot.** The export reflects the snapshot of its successful export transaction: one `REPEATABLE READ`, read-only transaction reads every section. A change made during the export is not in the bundle. When a row the export locks changed after its snapshot, the hub rolls back and looks again on a new snapshot: a committed deletion answers 410 `account_deleted`, and any other change makes it try again, three tries in all, then 429 `export_busy`. A deletion of the account waits while an export runs. If the export still holds the account lock after five seconds of waiting for that lock, the hub returns 409 `account_busy` and records no deletion. Sign a new deletion and send it when the export ended. An export holds the account for at most its deadline. A lock timeout of five seconds on the account row, which a deletion holds, gives the export 429 `export_busy`.

**Memory and locks.** Each module reads its rows in pages of at most 100, and sealed chunks pass through a channel of 8 chunks, so a slow reader slows the export down instead of filling memory. The export holds a slot, its account's export lock and a shared lock on the account row, which only a deletion waits for, and takes no other row locks. Plain reads take no row locks. They can still wait on conflicting table locks.

**What is in it, and what is not.** The bundle holds the records each module lists in its section: the identity records below, the profile and handles, both follow lists, every post with its record and request, the media manifests and the costs per day. It leaves out:

- The outbox history: past event payloads in `ws_core.events` and their deliveries.
- The stored follow counts and the positions that order each follow list.
- The directory's stored answers about the account, which are signed copies of the identity records in the bundle.
- The sealed backup keys of earlier root keys. Only the root secret opens them, and the backups that need them are in no file either.
- The account's upload grants, and the objects behind its manifests and their leases. The `media` section holds the manifests themselves (media module README, "Account export").

Outbox messages and deliveries are internal history and can describe past changes absent from the exported records. The dispatcher removes events naming the deleted account after their deliveries are done. The export omits stored follow counts and positions. The lengths of its lists count visible follows in the export snapshot. Stored counters can still include edges awaiting deletion cleanup.

### Bundle format, version 1

Every line is one JSON object followed by a newline. Ids are lowercase hex, keys and envelopes base64url without padding, times seconds since the Unix epoch by the hub clock.

The first line is the header:

```json
{"type": "header", "format": "whitespace-account-export", "version": 1,
 "account": "<32 hex digits>", "hub": "<64 hex digits: the hub's audience>",
 "exported_at": 1800000000, "sections": ["identity", "profiles", "social", "posts", "media", "costs"]}
```

Then one line per record, sections in the order of `sections`:

```json
{"type": "record", "section": "identity", "kind": "device", "data": {...}}
```

The last line is the end line. A bundle without it is incomplete:

```json
{"type": "end", "records": 42}
```

`records` counts the record lines. A reader ignores members and kinds it does not know; a later module adds a section, and a later version of a section may add kinds and members.

### The identity section

| Kind | Data |
|---|---|
| `account` (one) | `account`, `root_key`, `root_key_id`, `recorded_at` (when the hub recorded the root key), `id_issued_at` (when the hub handed out the id), `signed_in_only` (whether the account shows what it publishes only to people who are signed in) |
| `terms` (one, or none if the hub published no terms) | `version`, `text` (the answer whose SHA-256 the version is), `minimum_age`, `accepted_at`, `request`: `body` and `signature` (the `Whitespace-Signature` header) of the request that created the account |
| `device` (one per device key, by key id) | `key_id`, `certificate` (the envelope as received), `recorded_at`, `revocation`: `null` or `kind` (`device_revocation`, `sign_out` or `root_key_change`), `envelope` (`null` for a root key change), `change` (the number of the root key change, else `null`), `recorded_at` (R); `waiting_revocation`: `null` or `envelope` and `due_at` |
| `suspension` (one per suspension or closing that neither a complaint nor a moderator ended) | `case_id`, `ends_at`, null for a closing |
| `receiving_key` (one per device key that named one, after its `device`) | `key_id`, `envelope` (as received) |
| `key_share` (one per key of an organisation that the hub keeps sealed to the device) | `key_id`, `organisation`, `kind`: `voice` or `root` |
| `root_key_change` (one per change, in their order) | `number`, from 1, `envelope` (as received), `recorded_at` (C), and for an organisation `changed_by`, while the owner in whose request it came has an account |
| `organisation_root_key_change` (one per change of an organisation's root key that this account asked for) | `organisation`, `recorded_at` (C) |
| `backup_key` (one, or none) | `statement`, the last one the hub took (as received) |
| `email` (one, or none) | `email`, null or `address`, `language`, `confirmed_on` in days since 1 January 1970 and `salt`; `consent`, what the root key said last of it, also after the address went; `consented_on`, the day the hub took that |
| `way_back` (one, or none) | `started_at`, `opens_at`, `ends_at`: a way back by mail that runs |
| `openers` (one, or none) | `list`, the last one the hub took (as received). The sealed copies are left out: only the opener opens one, and it gets it from the hub |
| `opener` (one per opener of the list) | `opener`, the hash of its public key, `taken_on` and `first_opened_on`, null if never, in days since 1 January 1970, `taken_by`, the key id of the device that sent it |
| `opener_request` (one per device that asked, also if its time is over) | `device`, its key id, `request` (as received) |
| `replay_record` (one per accepted request still remembered) | `key_id`, `nonce`, `expires_at` |

The other sections are described in the README of their module: `crates/modules/profiles`, `crates/modules/social`, `crates/modules/posts`, `crates/modules/media` and `crates/modules/costs`.

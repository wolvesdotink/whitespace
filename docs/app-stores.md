# The phone apps in the stores

How to build the apps for one hub, what the web server has to serve for their links, and what Apple and Google ask. The answers follow from the code of this version. They are no legal advice, and no lawyer has checked them. **Owner** marks what only the owner can decide or do.

## The owner's steps, in order

Steps 1 to 4 give the values that a build needs.

1. Open the accounts: the Apple Developer Program and a Google Play developer account. **Owner:** as a person or as an organisation. The stores show the name, and of a trader in the EU also an address, a phone number and an email address. Google asks a new personal account for a closed test with several testers before the first public version; the console says how many.
2. Do "What the owner sets up, once" in [the push module](../apps/mobile/modules/push/README.md): the app id at Apple, the push key, the Firebase project. At the app id, tick "Associated Domains" too.
3. At Apple, make a second key, in [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api) under "Users and Access", "Integrations": a team key with the role Admin, since the release makes a certificate with it. Download the `.p8` file; Apple gives it out once.
4. For Android, make the upload key with the command that `release.sh android` prints when the key is missing. Keep the file and its password in two places.
5. Fill in the settings below, in a file outside the repository, and set `WS_RELEASE_SETTINGS` to its path.
6. Run `apps/mobile/scripts/release.sh android <out-dir>` and, on a Mac, `apps/mobile/scripts/release.sh ios <out-dir>`. If Apple answers that the team has no devices, register one iPhone under [Devices](https://developer.apple.com/account/resources/devices/list) and run it again.
7. In [App Store Connect](https://appstoreconnect.apple.com/apps), make the app with the bundle id `ink.wolves.whitespace`. Upload the `.ipa` with Apple's app Transporter. It appears under TestFlight.
8. In the [Play Console](https://play.google.com/console), make the app and accept Play App Signing. Upload the `.aab` under "Internal testing".
9. Copy Google's fingerprint from the Play Console, "App signing", and fill in the settings of "Links that open the app". Do this before testers install: a phone reads the files at the installation.
10. Enter the answers below, the texts and the screenshots. At Google, fill in the declaration on child safety too, see "Child safety".
11. Try on a real phone what no simulator shows: a push after a second sign-in, a link in a message, and the camera, by the list in "Known gaps" of `apps/mobile/README.md`.

## The settings of a release

The script names each one that is missing and stops. The file holds `NAME=value` lines that bash reads.

| Setting | For | Value |
|---|---|---|
| `WS_HUB_URL` | both | The hub's address, `https://` and the host |
| `WS_HUB_ROOT_KEY` | both | The full path of the hub's `root.public`, the public key |
| `WS_WEB_APP_URL` | both | The web app's address, `https://` and the host, without a port. Its links open the app, and the app shares them |
| `WS_APP_VERSION` | both | What people see, such as `1.0.0` |
| `WS_APP_BUILD` | both | A whole number, higher with each upload, at most 2100000000 |
| `WS_FIREBASE_CONFIG` | Android | What `base64 -w0 google-services.json` prints, on macOS `base64 -i google-services.json` |
| `WS_ANDROID_KEYSTORE`, `WS_ANDROID_KEYSTORE_PASSWORD`, `WS_ANDROID_KEY_ALIAS` | Android | The full path of the upload key's file, its password, and `upload` |
| `ANDROID_HOME`, `ANDROID_NDK_HOME` | Android | The Android SDK and the NDK that `.github/workflows/android.yml` names |
| `WS_APPLE_TEAM_ID` | iPhone | From "Membership details" |
| `WS_APPLE_API_KEY`, `WS_APPLE_API_KEY_ID`, `WS_APPLE_API_ISSUER` | iPhone | The full path of the `.p8` file of step 3, its id, and the issuer id above the list of keys |
| `EXPO_PUBLIC_SOURCE_URL` | both, only if you changed Whitespace | The address of your source, for the page "Free software" |
| `EXPO_PUBLIC_OWN_COMPUTER` | both, optional | `open` shows the way to keep photos on a computer of one's own, once the hub is open for it. See "Photos on people's own computers" in [deploy.md](deploy.md) |

An app belongs to the hub it was built for. `release.sh ios-unsigned` needs only the first five and no account: it proves that the archive builds. `release.sh ios` asks Apple for the certificate and the profile. Nothing is uploaded.

## Links that open the app

`https://<web app>/u/…`, `https://<web app>/post-comments/…`, `https://<web app>/organisation-page/…`, `https://<web app>/project-page/…` and `https://<web app>/account-stories/…` open the app where it is installed. These are the pages people send each other: a person's page, a post with its comments, the public page of an organisation or a project, and a story.

The phone compares only the start of an address. The app then looks at all of it (`src/app/+native-intent.tsx`) and opens nothing but these five pages of its own web app; with any other address it opens the feed. An address scheme of its own, which any other app could use, only the development build has. On an iPhone Expo registers two more, the bundle id and `exp+whitespace`; an address with them opens the feed too.

Everything else stays in the browser:

- **Legal texts and the cost page.** Anyone may read them, and the stores and authorities link to them. A browser shows them to a person without an account, as the app would.
- **The report without an account.** Anyone may send one, and who has no account needs nothing of the app for it.
- **The pages about the own account.** Nobody sends a link to them, and a link that opens a deletion or an export in the app would help a trickster.

The phones trust only a file that the web app's own host serves. The hub's server writes both, `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json`, from these lines of the site file ([docs/deploy.md](deploy.md), "Fill in the site file"):

| Setting | Value |
|---|---|
| `WS_APPLE_PUSH_TEAM_ID`, `WS_APPLE_PUSH_TOPIC` | The team id and `ink.wolves.whitespace`, the same lines that pushes to iPhones need |
| `ANDROID_PACKAGE` | `ink.wolves.whitespace` |
| `ANDROID_CERTS` | The SHA-256 fingerprints of the keys that sign the Android app, with commas between them and no spaces. Google signs what people install from the store, so its fingerprint from the Play Console has to be there. The upload key's fingerprint, which `release.sh` prints, is needed only for an `.apk` that was installed by hand |

The same files let the app use the web app's passkeys. Without the lines of a phone, the address of its file answers 404, links stay in the browser there, and the app gets no passkey. A part of them, or a value that cannot be right, stops `setup.sh` with the name of the setting. After a change, run `pack` and the commands after it as for a renewal in [docs/deploy.md](deploy.md), without `certify`.

Apple's servers fetch the first file and hand it to the phones, so it has to be reachable from the internet, and a change can take a day.

## Privacy answers

Collected means for Apple that it reaches the hub and stays there longer than the request needs. Google counts all that leaves the phone. Everything is linked to the account, serves "App functionality" alone, and tracks nobody: the app has no advertising, analytics or crash reports.

| What the app sends | Apple | Google |
|---|---|---|
| Display name | Contact info: name | Personal info: name |
| Name and email address in a report of illegal content, optional | Contact info: name, email address | Personal info: name, email address |
| Email address of the account, optional, on a server that takes addresses. The app asks for none on any other | Contact info: email address | Personal info: email address |
| Legal notice of an organisation or a person, optional | Contact info: physical address, other contact info | Personal info: address |
| Account id, handle, public keys, the ids and names of the account's passkeys and key files | Identifiers: user ID | Personal info: user IDs |
| The push address, once the person turned notifications on: at Apple, at Google or, on Android, from the distributor that they picked | Identifiers: device ID | Device or other IDs |
| To Google alone, on Android, while notifications are on and come through Google: the app's version and up to 30 days on which it was opened, from Firebase | Not on an iPhone | App activity: app interactions |
| To Google alone, on Android 13 and below: that the app asks for a passkey, with its host and the handle. The system there leaves that to Google Play services | Not on an iPhone | Personal info: user IDs |
| Photos of posts and stories | User content: photos or videos | Photos and videos: photos |
| Videos and sound of posts, in a build with `EXPO_PUBLIC_RECORDINGS=on` | User content: photos or videos, audio data | Photos and videos: videos. Audio: voice or sound recordings, music files |
| Posts, comments, stories, bio, reports, projects | User content: other user content | App activity: other user-generated content |
| Follows, blocks, likes | Contacts (Apple counts a social graph here); usage data: product interaction | App activity: app interactions |
| The words of a search. The hub answers and keeps none of them | Not collected: Apple leaves out what serves only the request | App activity: in-app search history, marked "processed ephemerally" |
| Bytes stored and served per day | Usage data: other usage data | App activity: other actions |

- **Not collected:** location (the app removes it from photos), the phone's address book, health, payments in this version, browsing, diagnostics.
- **Google, encrypted in transit:** yes. **Deletion can be asked for:** yes, in the app and on the web.
- **Google, shared with others:** no, for the operator's own servers and for the companies that work on its behalf. **Owner:** confirm it for the real setup: a photo can come from a storage node that another person runs, which then sees the reader's network address, and the comment review has to run on the operator's servers.
- **What Google's libraries would report by themselves:** which of their calls the app makes, how long each takes and how it ends, to Google Play services. The app turns that off before each use of a passkey (`reportNothing` in [the passkey module](../apps/mobile/modules/passkey/README.md)). No library that came with passkeys has a sender of its own or an address of Google for figures. Those that Firebase brings start only with the notifications, and not with those through a distributor.
- **A phone below Android 14 without Google's services** has no passkeys. The app gets the answer `unsupported`, and the screen that asks for a passkey says so and offers the 24 words instead. It must not end the app: try it on such a phone before a release.
- **Network addresses:** the hub counts requests per address in memory and does not store it. **Owner:** what the hosting company logs.
- The privacy statement at `/legal-texts/privacy` has to say the same. [What the operator must write](legal-texts.md) lists its contents.

## Age rating

- The terms ask for 16 years. **Apple:** answer the questions, then choose the higher rating 16+. **Google:** target groups 16 to 17 and 18 and over.
- **User-generated content:** yes, and anybody can read posts and profiles, unless their owner shows them only to people who are signed in. **Messages between people:** no, in this version. **Advertising, gambling, purchases, loot boxes, open web access, location shared with others:** no.
- **Age check:** none; the person confirms the age by creating the account.
- **Violence, sexual content, drugs, strong language:** the app itself shows none. **Owner:** what the community guidelines allow people to post decides these answers.
- **What the stores ask of an app with user content** is there: terms before the account, a report on posts, comments, stories, profiles and the public pages of organisations, blocking, a review of each comment before others see it, and contact points.
- **What the reviewers may miss:** nobody reviews posts and stories before they show. Apple's rule 1.2 asks for a way to filter objectionable material, and both stores for a report of content and of users, for blocking, and for moderation that goes on. **Owner:** say in the notes how fast a report is looked at.

## Child safety

Google asks every app of the category Social for a [declaration on child safety](https://support.google.com/googleplay/android-developer/answer/14747720), whatever the age of its users:

- **Published standards** against the sexual abuse and exploitation of children, on a page that anyone can open and that names the app as the store does. The address: `https://<web app>/legal-texts/guidelines`, with the section below.
- **A way to give feedback in the app:** the report.
- **A person to contact.** **Owner:** a name and an address that somebody reads. Google writes there.
- **The statement that the app follows the law** and acts on such material. **Owner:** who reports it to the police, and how fast. The hub reports nothing to anybody by itself.

For `guidelines.en.md`:

```text
## Child safety

Sexual abuse and exploitation of children have no place on Whitespace: no such pictures, texts or drawings, no sexual remarks about children, and no contact with them for that purpose.

- Report it with "Report" at a post, a comment, a story, a profile or the public page of an organisation, in the category "Child sexual abuse". We ask for no name and no email address for it.
- Without an account you can report a post, a comment, a story, a profile or the page of an organisation or project on the page "Report content without an account".
- A person looks at each report. What breaks this rule is taken down, and its author can be suspended.
- Our contact for child safety: [name and email address]
```

For `guidelines.de.md`:

```text
## Schutz von Kindern

Sexueller Missbrauch und sexuelle Ausbeutung von Kindern haben auf Whitespace keinen Platz: keine solchen Bilder, Texte oder Zeichnungen, keine sexuellen Bemerkungen über Kinder und kein Kontakt zu ihnen mit dieser Absicht.

- Melde es mit „Melden“ an einem Beitrag, einem Kommentar, einer Story, einem Profil oder der öffentlichen Seite einer Organisation, in der Kategorie „Sexueller Missbrauch von Kindern“. Dafür fragen wir weder nach deinem Namen noch nach deiner E-Mail-Adresse.
- Ohne Konto kannst du einen Beitrag, einen Kommentar oder ein Profil auf der Seite „Inhalte ohne Konto melden“ melden.
- Ein Mensch sieht sich jede Meldung an. Was gegen diese Regel verstößt, wird entfernt, und wer es veröffentlicht hat, kann gesperrt werden.
- Unser Kontakt für den Schutz von Kindern: [Name und E-Mail-Adresse]
```

## Permission texts

| Question | English | German |
|---|---|---|
| Notifications, asked by the system after "Turn on notifications" | The system's own text; the app may add none | The same |
| Photos. Never asked, but Apple refuses an upload without the text, since the picker's code could ask | Whitespace takes only the photos you pick, and never needs to see the others. | Whitespace nimmt nur die Fotos, die du auswählst, und braucht die anderen nie zu sehen. |
| Camera, asked by the system after "Take a photo", or before the code of another device is scanned, and after the app's own sentence | Whitespace opens the camera when you take a photo for a post or a story, and gets only that photo. It also looks through the camera for the code of your other device, and keeps no picture then. | Whitespace öffnet die Kamera, wenn du ein Foto für einen Beitrag oder eine Story aufnimmst, und bekommt nur dieses Foto. Es sucht mit der Kamera auch nach dem Code deines anderen Geräts und behält dabei kein Bild. |
| Camera, in a build with `EXPO_PUBLIC_RECORDINGS=on`, also asked after "Record a video" | Whitespace opens the camera when you take a photo or record a video to publish, and gets only what you take there and keep. It also looks through the camera for the code of your other device, and keeps no picture then. | Whitespace öffnet die Kamera, wenn du ein Foto oder ein Video zum Veröffentlichen aufnimmst, und bekommt nur, was du dort aufnimmst und behältst. Es sucht mit der Kamera auch nach dem Code deines anderen Geräts und behält dabei kein Bild. |
| Microphone, in such a build and on an iPhone alone: asked by the system as its camera opens for a video, after the app's own sentence | The microphone is for the sound of a video that you record to publish. | Das Mikrofon ist für den Ton eines Videos, das du zum Veröffentlichen aufnimmst. |

Contacts, location and tracking: never asked, and no text. Without `EXPO_PUBLIC_RECORDINGS=on` the same holds for the microphone. The texts are in the message catalogues (`permission.photos`, `permission.camera`, `permission.cameraAndFilm`, `permission.microphone`). The Android app asks for notifications and the camera alone, in every build: its camera app records the sound of a video itself.

## Apple's reasons for system calls

Apple asks each program in the app why it calls certain functions of the system, in a file `PrivacyInfo.xcprivacy`, and can refuse an upload without it (ITMS-91053). The packages and the app bring theirs. The client core reads the size of its own files, reason C617.1; `scripts/build-native.sh` writes the file into its library.

## Encryption

App Store Connect asks at each build. The app uses encryption beyond the phone's own: ML-KEM and XChaCha20-Poly1305 for the account's export and for what it keeps on the phone, ML-DSA for signatures, and HTTPS. All of it is published and standard, and the source code is public.

- Proposed answers: "standard encryption algorithms instead of, or in addition to, using or accessing the encryption within Apple's operating system"; not proprietary.
- **Owner, with a lawyer:** whether the exemption for published source code applies, whether a notice to the US authorities or a yearly report is due, and whether to offer the app in France, which asks for a declaration of its own. The app sets no answer (`ITSAppUsesNonExemptEncryption`) until this is decided.

## Addresses the stores ask for

| Field | Address |
|---|---|
| Privacy policy | `https://<web app>/legal-texts/privacy` |
| Support | `https://<web app>/legal-texts/contact`, once the text names an email address |
| Account deletion | `https://<web app>/legal-texts/contact`, with the section below. `/delete-account` alone sends a visitor who is not signed in to the welcome screen, and Google wants the steps on the page |
| Marketing | None needed |

Google wants the page to name the app, to give the steps, and to say what is deleted, what stays and for how long. A section for `contact.en.md`, true to [Data export and account deletion](data-export-and-deletion.md):

```text
## Delete your Whitespace account

- Open your profile in the app or here in the web app, then "Your account", then "Delete your account".
- Type your handle to confirm. If this device does not hold the key to your account, the app asks for your passkey, your key file or your 24 words.
- If you signed in on this device less than 14 days ago, the app names the day from which it can delete the account. The wait gives you time to act if somebody else got into your account.
- Press "Delete my account for good". It takes effect at once and cannot be undone.

If you cannot sign in any more, gave us an email address and left the way back on, choose "I cannot get in" on the sign-in page. Otherwise write to us at the address above.

Deleted: your profile, your posts, comments and stories with their photos, what others commented on your posts, your likes, follows and blocks, your places in organisations and projects, your notifications, your usage per day and the keys of your devices. The photos go from our storage usually within an hour.

What stays:

- The id of your account with the time of the deletion, and the ids of your devices' keys, without your account: for good.
- Your handle, linked to no account: 30 days. After that somebody else can take it.
- Reports, complaints and decisions, without your account, but with what was written in them: [how long]. The name and email address in a report of illegal content go 184 days after the last decision about it.
- A copy of what we removed as terrorist content, with the id of your account and your handle: 184 days after the decision, or longer if an authority or a court asks for it. Nobody else gets to see it.
- Backups from before the deletion, encrypted: at most 22 days.
```

and for `contact.de.md`:

```text
## Dein Whitespace-Konto löschen

- Öffne in der App oder hier in der Web-App dein Profil, dann „Dein Konto“, dann „Dein Konto löschen“.
- Gib zum Bestätigen deinen Handle ein. Hat dieses Gerät den Schlüssel zu deinem Konto nicht, fragt die App nach deinem Passkey, deiner Schlüsseldatei oder deinen 24 Wörtern.
- Hast du dich auf diesem Gerät vor weniger als 14 Tagen angemeldet, nennt die App den Tag, ab dem es dein Konto löschen kann. Die Wartezeit gibt dir Zeit zu handeln, falls jemand anderes in dein Konto gekommen ist.
- Drücke „Mein Konto endgültig löschen“. Das wirkt sofort und lässt sich nicht rückgängig machen.

Wenn du dich nicht mehr anmelden kannst, uns eine E-Mail-Adresse gegeben und den Weg zurück eingeschaltet gelassen hast, wähle auf der Anmeldeseite „Ich komme nicht hinein“. Sonst schreib uns an die Adresse oben.

Gelöscht werden: dein Profil, deine Beiträge, Kommentare und Storys mit ihren Fotos, was andere unter deinen Beiträgen kommentiert haben, deine Likes, wem du folgst, wer dir folgt und wen du blockiert hast, deine Plätze in Organisationen und Projekten, deine Benachrichtigungen, deine Nutzung pro Tag und die Schlüssel deiner Geräte. Die Fotos verschwinden meist innerhalb einer Stunde aus unserem Speicher.

Was bleibt:

- Die Kennung deines Kontos mit dem Zeitpunkt der Löschung und, ohne dein Konto, die Kennungen der Schlüssel deiner Geräte: für immer.
- Dein Handle, mit keinem Konto verbunden: 30 Tage. Danach kann ihn jemand anderes nehmen.
- Meldungen, Beschwerden und Entscheidungen, ohne dein Konto, aber mit dem, was darin geschrieben steht: [wie lange]. Name und E-Mail-Adresse in einer Meldung rechtswidriger Inhalte gehen 184 Tage nach der letzten Entscheidung darüber.
- Eine Kopie von dem, was wir als terroristischen Inhalt entfernt haben, mit der Kennung deines Kontos und deinem Handle: 184 Tage nach der Entscheidung, oder länger, wenn eine Behörde oder ein Gericht das verlangt. Sonst bekommt sie niemand zu sehen.
- Sicherungen von vor der Löschung, verschlüsselt: höchstens 22 Tage.
```

**Owner:** the time in brackets. The hub sets no limit for these records today. The 184 days are the default of `WS_REPORTER_CONTACT_DAYS` and run on while a complaint is open; the 22 days are those of [deploy.md](deploy.md). Where payments are on, their records stay too, and the page has to say so.

Somebody who has no passkey, no key file and no words any more cannot sign the deletion. The operator then acts for them, with `ws-api --export-account` and `ws-api --delete-account`; `docs/deploy.md` describes both under "When somebody who cannot sign in asks". **Owner:** how the operator makes sure that the person asking is the one the account belongs to.

## The reviewers' account

Nobody can type a passkey into a console, so this account signs in with 24 words. There is no password. **Owner:** create it on the real hub, choose "Use 24 words instead" where the app offers a passkey, give it a profile, a few posts and photos and an account it follows, and enter the words in the two consoles, nowhere else. A console that also asks for a user name gets the handle, which the app does not ask for. Whoever has the words can delete the account, so make it for this alone.

Notes for the reviewers, in English for both stores:

```text
Sign in: on the first screen choose "I already have an account", then "Sign in with 24 words", and enter them. The app asks for no user name and no password.
Report: at a post, a comment, a story or an account's page. Block: an account's page.
Delete the account: profile, "Your account", "Delete your account". A device that signed in with the words can do it after 14 days, and the screen names the day. To see a deletion at once, create an account in the app and delete that one.
Notifications: the app offers them after the sign-in. They tell a person that another device signed in to their account.
The app sells nothing and shows no advertising. Its source code is public under the AGPL-3.0.
```

## Screenshots

- **iPhone:** 6.9 inch, 1320 by 2868 pixels, one to ten for each language. **iPad:** 13 inch, 2064 by 2752, since the app runs on it. **Owner:** offering the first version for the iPhone alone saves these (`supportsTablet` in `app.json`).
- **Android:** two to eight of a phone, at least 1080 pixels wide; an icon of 512 by 512; a picture of 1024 by 500 for the top of the page.
- **Screens:** the feed, a post with several photos, an account's page, the comments, the cost page. Use pictures and people that agreed to it, no real accounts.

## Texts for the store pages

| Field, longest | English | German |
|---|---|---|
| Name, 30 | Whitespace | Whitespace |
| Subtitle, 30; Google's short description, 80 | Photos and text, without ads | Fotos und Texte ohne Werbung |
| Keywords, 100, Apple alone | photos,posts,stories,community,creators,no ads,open source,chronological | fotos,beiträge,stories,community,kreative,werbefrei,open source,chronologisch |
| Category at Apple; at Google | Social Networking; Social | Soziale Netze; Soziale Netzwerke |

English description:

```text
Share photos and text with the people who follow you.

- Your feed shows the accounts you follow, newest first. Nothing is ranked or added.
- No advertising and no tracking.
- Only you see how many people follow you and like your posts.
- Comments are reviewed for their manner, never for their opinion, before others see them.
- Stories end after 24 hours.
- Your account is a key on your device. A passkey or 24 words bring it back.
- Export your data or delete your account in the app at any time.
- See what the platform costs, month by month.

You must be at least 16 years old. The source code is public.
```

German description:

```text
Teile Fotos und Texte mit den Menschen, die dir folgen.

- Dein Feed zeigt die Konten, denen du folgst, das Neueste zuerst. Nichts wird umsortiert oder eingeschoben.
- Keine Werbung und kein Tracking.
- Nur du siehst, wie viele dir folgen und wie vielen deine Beiträge gefallen.
- Kommentare werden auf ihren Ton geprüft, nie auf ihre Meinung, bevor andere sie sehen.
- Stories enden nach 24 Stunden.
- Dein Konto ist ein Schlüssel auf deinem Gerät. Ein Passkey oder 24 Wörter bringen es zurück.
- Exportiere deine Daten oder lösche dein Konto jederzeit in der App.
- Sieh Monat für Monat, was die Plattform kostet.

Du musst mindestens 16 Jahre alt sein. Der Quellcode ist öffentlich.
```

## Before the first public version

- The report of a profile from an account's page, and the operator's two commands for people who cannot sign in any more, have to be in it: the texts above speak of both.
- **Owner:** code of other contributors may go to the App Store only with their agreement. Its [text](../CONTRIBUTOR_AGREEMENT.md) is a draft that a lawyer has to read first.
- **Owner, with a lawyer:** the Android app holds Google's Play services libraries, which `firebase-messaging` needs for pushes, and `androidx.credentials` for passkeys on Android 13 and below. They are not free software (Android Software Development Kit License). Whether they may go into one program with code under the AGPL is open, above all with code of other contributors.
- **Owner:** the operator's five legal texts have to be on the hub, or the links above lead to a page that says there are none.
- **Owner:** whether the operator is a trader under the EU's Digital Services Act. Both stores ask.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who builds a release | A script on the owner's Mac | Expo's build service: it would hold the signing keys. A runner at GitHub: the keys would lie there before anybody needs it |
| How Apple signs | A key of App Store Connect, with which Xcode makes the certificate | An account signed in to Xcode: it changes the Mac for all projects. A certificate by hand: more steps, and it runs out unnoticed |
| Who signs the Android app | Google, with an upload key of ours | A key of ours alone: Google takes no new app without its own signing, and a lost key would end the app |
| Which processors | 64-bit ARM alone | 32-bit ARM too: the client core is built and tested for 64 bits, and a phone without it could not start the app |
| Which links open the app | The five paths above | All paths: the pages above would leave the browser, where they belong |
| Which iPhone app opens them | The one the hub sends pushes to | Settings of their own: the team id would stand in the site file twice. The cost: no links to an iPhone app without its push key |

# Before Whitespace opens

Everything a person has to do before people use Whitespace, in order. No program does any of it. Each step links to the page that says how, and that page counts if the two differ. What only a change of the code opens or builds stands in [the plan](PLAN.md#what-nobody-has-built-yet).

## 1. Ask and decide first

The answers take weeks, and the later steps need them.

1. **The lawyer, before anybody is invited:** the five legal texts and the questions in [What the operator must write](legal-texts.md#questions-for-the-lawyer), the ones on [orders of authorities](decisions/0009-orders-of-authorities.md#for-the-lawyer), on [known pictures of child abuse](decisions/0010-known-images.md) and on [collections in Explore](decisions/0012-explore-collections-and-places.md#8-questions-for-the-lawyer). Also our reading of the Digital Services Act and the words of the advertising label ([the plan](PLAN.md#open-questions), questions 10 and 12).
2. **The lawyer, before a part opens:** the [patents on the video format](decisions/0008-transcoding-service.md#for-the-lawyer) and the music rights before videos and sound, the legal notice and the website check before organisations, and [the questions on money](decisions/0006-money.md#questions-for-the-lawyer) before the first live payment.
3. **The lawyer, before code of others goes into the stores:** the draft of the [contributor agreement](../CONTRIBUTOR_AGREEMENT.md), and whether Google's push library may go into the Android app ([Before the first public version](app-stores.md#before-the-first-public-version)).
4. **The tax adviser, before the first live payment:** the questions on [money](decisions/0006-money.md#questions-for-the-tax-adviser) and on [VAT](decisions/0014-vat-on-the-commission.md#10-questions-for-the-tax-adviser). The invoices with VAT are built after the answers.
5. **The owner's own answers.** Each has a recommendation: [the plan](PLAN.md#open-questions), [servers](decisions/0013-operating-from-the-admin-app.md#10-questions-for-the-owner), [orders](decisions/0009-orders-of-authorities.md#for-the-owner), [organisations](decisions/0007-organisation-voice.md#6-questions-for-the-owner), [working together](decisions/0011-collaborations.md#14-questions-for-the-owner), [money](decisions/0006-money.md#what-the-owner-must-do-or-decide), [VAT](decisions/0014-vat-on-the-commission.md#9-questions-for-the-owner), [videos](decisions/0008-transcoding-service.md#6-questions-for-the-owner), [Explore](decisions/0012-explore-collections-and-places.md#7-questions-for-the-owner), [storage nodes](decisions/0005-connect-a-node.md#open-questions-for-the-owner), [deletion](data-export-and-deletion.md#decisions-to-confirm).
6. **An outside review of the cryptography.** The plan asks for one. [What it covers](crypto-review.md) is all that a reviewer needs to make an offer and to start.

## 2. Accounts and contracts

7. **Done:** private vulnerability reporting on GitHub, which [SECURITY.md](../SECURITY.md) sends people to.
8. The hosting provider, a domain, a mail provider with IMAP, one that carries [the hub's emails](deploy.md#emails), which can be the same, and an address that takes alerts: ["What you get"](deploy.md#what-you-get). Ask the lawyer which of them need a contract on processing personal data (article 28 of the GDPR).
9. Apple and Google: steps 1 to 4 of [the owner's steps](app-stores.md#the-owners-steps-in-order). Opening them can take longer than building the apps.
10. Shield, the list of known pictures: sign up and ask what [decision 0010](decisions/0010-known-images.md) lists.
11. Stripe, only for money: an account with [these settings](../crates/ws-stripe/README.md#what-the-operator-sets-at-stripe). Two of them protect the recipients' money from whoever gets into their login: recipients can neither start a payout nor change when payouts go.

## 3. Keys and servers

12. Make the keys on a machine that never goes online, and keep a second copy in another place. Then rent the servers and set them up: [steps 1 to 8 of the guide](deploy.md#1-make-the-keys-offline). `WS_API_SIGN_UP` stays `nobody`.
13. Give a second person SSH, a console login and the offline keys. Enrol a second owner the same day.
14. Reboot both servers once and look at [what only a real server shows](deploy.md#what-only-a-real-server-shows).
15. Let [something outside](deploy.md#what-only-a-watch-from-outside-notices) watch the hub, and stop Caddy once to see its alert.
16. Rehearse the loss of both servers, before anybody's data is on them: [Restore](deploy.md#restore).
17. Measure what the servers carry, on a hub made for it: [Load tests](load-tests.md).
18. Choose the model that reviews comments with [the benchmark](../crates/ws-reviewer-http/README.md), and rent its server. Until then every comment waits, and only its writer sees it.
19. Set `WS_API_SIGN_UP=invited` and make accounts of your own. The drills and the walks below need them.

## 4. People

20. Find the people on call, at least two who are never away at the same time, and set up [the mailbox for authorities](deploy.md#the-mailbox-for-authorities). Give each a sheet with the numbers of the police.
21. Report the address of that mailbox to the two authorities that [Contact points](legal-texts.md#contact-points) names.
22. Enrol the moderators, at least two: a complaint goes to somebody who did not make the decision. Whoever enters costs needs the role `finance`, and whoever fills Explore the role `curator`.
23. Do the drills: the alerts of both servers and [the drill for the night](deploy.md#8-see-that-you-would-hear-of-trouble).

## 5. The phone apps

24. Build them and bring them to TestFlight and the internal test: steps 5 to 9 of [the owner's steps](app-stores.md#the-owners-steps-in-order). It needs a Mac.
25. Put the push keys of both on the servers: [Pushes and the comment reviewer](deploy.md#pushes-and-the-comment-reviewer).
26. Make the [reviewers' account](app-stores.md#the-reviewers-account), the screenshots and the answers for both stores.

## 6. Try it by hand

The tests run in Chromium, on emulators and on simulators. Nobody has tried these on real devices. Use an iPhone, an iPad, a current and an old Android phone, and a computer with Safari and Firefox.

27. **Start:** create an account with a passkey, on the iPhone, on both Android phones and in Safari and Firefox on the computer. Then:
    - Sign in with that passkey on a second device to which it syncs. Make the account on an iPhone and sign in on a Mac, then the same from an Android phone to a browser. The passkey has to open the account in the app and in the web app alike.
    - Block the second device from the first, with a touch.
    - Create an account with "Use 24 words instead", and sign in with the words on a second device.
    - Make a key file on a phone and on a computer, put it on a USB stick, and sign in with it on both.
    - In Safari on a Mac, an iPhone and an iPad, close the sheet of the passkey and press the button again: the sheet has to come back. Then open another website in the tab, sign out of Whitespace in a second tab, and go back in the first: it must show nothing of the account.
    - Follow "Keep your key off your phone" to its end with two key files. The passkey of the phone must open nothing afterwards.
    - Give an account an address. Begin the way back on another device, stop it once from the mail and once from a device of the account. Then begin again, wait the 14 days and finish it.
    - Try a phone without a screen lock, and one below Android 14 without Google's services: each has to say what to do, and go on.

    Then add a device with "Add a device", once with the code of the new device and once with "This device has no camera", between two phones and between a phone and a computer. Also between Safari and Firefox, with a yes and with a no to the question for the camera.
28. **Photos:** post pictures from the phone's own camera, several at once, on an old phone too. Post one in Safari on the iPhone. On the old Android phone and on the iPhone, [measure how long the smaller file takes](decisions/0017-modern-photo-formats.md#measure-it-on-a-phone), ten minutes each.
29. **Reading:** the feed, stories with taps and swipes, a comment with the keyboard open, large text, dark mode, the edges around the camera and the clock.
30. **Pushes:** a sign-in on another device, with the app closed. On both phones, and in Chrome, Firefox and Safari. On Android once through Google and once through a distributor from a shop without Google: then uninstall the distributor, and the app has to say that the notifications ended.
31. **Links:** a link in a message opens the app, and a link that leaves the app comes back.
32. **The web app on the home screen of an iPhone:** the strip under the clock, choosing a photo, downloading the export.
33. **Screen readers:** VoiceOver and TalkBack through sign-up, feed, post, comment and report.
34. **Words:** somebody whose first language is German reads the app, the admin app and the texts for the stores.
35. **Leaving:** export the data, then delete the account on the device that made it.
36. **Before each closed part opens:** walk through it on the same devices. For videos and sound also with [recordings of real phones](../crates/ws-video/README.md#not-here-yet): look at the colours on a real iPhone, since the simulator shows false ones, and play while a call comes, while a headset is pulled out, after a minute in another app, and on a slow line. Post them from the phone too:
    - From the photos, from Files and Downloads, and from a cloud app whose file is not on the phone. The app then has to say that the file must be saved there first.
    - On an iPhone and on Android, a video in 4K, one in HDR, one in slow motion and one of ten minutes, each below 1 GB. The hub takes H.264 up to 1080p as it is, so record the last two in HEVC. The app converts each and says so. Look at the colours of the HDR one, which in a trial with Apple's exporter came out darker than the recording, and at a moving scene, listen whether the sound stays with the picture, and write down how long it takes, how warm the phone gets and what it costs of the battery. Stop one in the middle. During another, leave the app for some minutes, and take a call: the conversion should go on, or end with a sentence. The app still refuses a file over 1 GB before it converts anything, and ten minutes in 4K are often larger. If time and heat are fine, let it convert such files too. On the iPhone, also record one with surround or spatial sound: Apple's exporter made stereo of surround in the simulator and left it as it was on a Mac, and the hub refuses more than two channels. Also pick a 4K video in HEVC from the photos and look how long the system prepares it before the app says anything. The app asks for a compatible file, so the system converts it first and the app perhaps again. If that takes long or costs detail, ask for the file as it is (`Current` in `nativeRecordings.ts`), so that the app converts it once and shows how far it is.
    - "Record a video", with a yes and with a no to the camera and the microphone, held upright and sideways. The video must have its sound.
    - A long video with the phone left alone: the screen must stay on until it is posted, and turn off afterwards.
    - A story with a video, filmed and picked: it starts without sound, and ends into the next one. Take a call and leave the app while it plays. Turn on "Kept stories" first, and play the copy there.
    - With little free space, and by closing the app in the middle of a copy. The settings of the phone must show the space free again after the next start.

    For storage nodes with a computer behind a home line.

## 7. Open, in this order

The plan has [the switch of each part](PLAN.md#built-and-closed-until-the-owner-opens-it). A switch of the app needs a new build, for the phones also a new version in the stores.

37. **Known pictures:** Shield, once the calls at night work.
38. **People you know,** by [invitation](deploy.md#open-the-hub-step-by-step), a few at a time, as many as the moderators keep up with.
39. **The phone apps** in the stores.
40. **Everybody:** `WS_API_SIGN_UP=everybody`, once three drills for the night in a row took at most 20 minutes. Before that, name the hosting provider, its energy and the electricity of your servers on the cost page, and enter the first month's costs.

Each part below can open before or after step 40, on its own:

41. **Working together without a price,** then **public projects** and **organisations,** after the legal check of step 2. For the last two, [the guide](deploy.md#open-the-closed-parts) says what has to be true and which line opens them.
42. **Private messages,** after the review of step 6.
43. **Videos and sound,** after the answer on the patents and the music rights. Rent [the server for smaller versions](deploy.md#smaller-versions-of-videos) the same day. Video stories come last, once the apps people use can show them.
44. **Photos on people's own computers,** after question 2 of [the decision](decisions/0005-connect-a-node.md#open-questions-for-the-owner) has its answer: [what has to be true and which line comes first](deploy.md#photos-on-peoples-own-computers).
45. **Money,** each kind after its answer of steps 2 and 4: first [everything against a test account](../crates/ws-stripe/README.md#against-a-test-account), which also shows that both switches of step 11 are off, that a changed bank account gets another id and that a payout goes to the bank account it names. Then on one live account of your own, before anybody else's money: both switches again, and that a pause of its payouts in the dashboard stops the hub's ([what step 17 must show](decisions/0006-money.md#build-steps)). Then one-off support to people, then the other kinds of support, then paid work with partnerships, [which one line opens](deploy.md#open-the-closed-parts). The rules of the stores on paying outside the app come before the first.

## 8. What comes back

[The guide](deploy.md#what-runs-by-itself) says what the servers do alone. A person does the rest:

- every three weeks: [renew the key certificates](deploy.md#every-three-weeks-renew-the-key-certificates), or the hub stops;
- every month: the drills of step 23, and the invoices for the cost page;
- twice a year: rehearse the restore;
- every year before 1 March: [the report on terrorist content](decisions/0009-orders-of-authorities.md#8-what-the-yearly-report-counts).

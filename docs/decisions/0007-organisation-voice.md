# 0007: How an organisation posts in its own voice

Status: accepted, 2026-12-23. Applies to phase 4 of `docs/PLAN.md`: the identity, organisations, projects, posts, stories, media, comments, moderation, notifications and social modules, and the app. The owner put the whole plan into the first version. Section 5 says which steps are built.

Claims about today's state carry a mark:

- **[code]**: read in the source or the migrations at commit `d07c076b`. Nothing was run. What steps 1 and 2 stand on was read again on 2026-12-23 and corrected here.
- **[text]**: read only in a README, a protocol document or the plan.
- **[open]**: not checked. Someone must check it before the step that needs it.

Sentences without a mark are the proposal, or arithmetic on sizes the protocols fix.

## Decision

An organisation gets an account of its own, with a root key and one signing key, the **voice key**. In protocol terms the voice key is a device key of the organisation's account. Owners hold the root key and the voice key. Admins and editors hold the voice key only. Members' devices receive it from each other, encrypted, and the hub never sees it.

To publish, a member's device signs the post with the voice key and the request with the member's own device key. The hub checks the member's role at that moment and records who published. A reader sees a post signed by the organisation and verifies it with today's code. Nothing the reader receives names the member.

The hub's role check stops a former editor at once. The key rotates afterwards, when an owner next opens the app.

A member's own post stays signed by the member. Which organisation and project it shows under is a fact the hub stores, not a signature. Followers' feeds read the followed pages when asked, with no copy per follower.

## 1. The key

### The alternatives

**A. One certified key per member device.** The organisation is an account, and an owner certifies a key for each device of each member who may post.

**B. One shared voice key.** The decision above.

**C. The hub signs.** The hub checks the member's request and role, then signs the post for the organisation with a hub key.

| | A: key per device | B: shared voice key | C: hub signs |
|---|---|---|---|
| Former editor, honest hub | Refused at once | Refused at once | Refused at once |
| Former editor working with a dishonest or stolen hub | Until their key is revoked, then only with a receipt time before the revocation | The same, until the voice key is rotated | No need for the editor: the hub can post alone |
| Former owner | Knows the root key until an owner changes it (step 19). The hub's role check stops them until then | The same as A | Nothing left |
| Stolen device of an editor | Until the device is revoked or the role ends | The same. The thief may also copy the voice key, which then needs rotation | Until the device is revoked or the role ends |
| Hub or stolen hub alone | Cannot sign. Can show a false root key to a reader without a pin | The same as A | Can post as every organisation |
| What a reader verifies | The organisation's root key certified the signer | The same as A | That the hub says so |
| Member leaves or loses the role | Revoke each of their keys | Certify a new key, share it, revoke the old one | Nothing |
| Lost key | Certify another | Get it from another holder, or certify another | Nothing to lose |
| Keys a member's device handles | One per organisation, plus its own | One per organisation, plus its own and one receiving key | Its own |
| Signature on a post | 3310 bytes | 3310 bytes | 3310 bytes with ML-DSA-65 |
| Key material a reader fetches | About 10 KB for each device that posted | About 10 KB for each voice key | The hub's keyring, which readers hold already |
| Identity protocol reused | All of it | All but the sharing of the key | None: a new record and a new context |
| What a reader learns about the member | Which posts came from the same device, and when that device was added and removed | That access changed when the key changed | Nothing |

The 10 KB are a key standing answer: a device certificate of about 6.6 KB (a 1953-byte key and a 4628-byte signature, plus fields) and the hub's 3310-byte signature. A revocation adds about 4.7 KB.

### Why B

A fails the plan's rule that readers "cannot tell which member did" (docs/PLAN.md, "Organisations", "Voice"). Every envelope names its signer's key id, so A sorts an organisation's posts by device. The certificate's times and the revocation time then match a device to a member who joined or left. A fresh key per post would hide this. It would cost each reader about 10 KB per post, and an owner would have to certify batches in advance.

C hides the member best and is the simplest to run. But the hub could then speak for every organisation, and so could anyone who takes over the hub. Posts section 6.1 refuses hub signing for people for this reason **[text]**. An organisation's statement is worth more to a forger than most people's.

B gives readers the same check as for a person, with the same code, and hides the member behind one key.

**C was the closest.** I would change to C if either of these holds:

- Members' devices cannot be trusted to keep or pass on a key. A second device signs in with the recovery phrase, which only a person who wrote it down has. If few people have a second device or their phrase, B would lose organisations their keys.
- The owner decides that "readers can verify" may mean "the hub confirms".

Also rejected:

- Group or ring signatures. They hide the member with one key each, but none is in the plan's table of algorithms.
- A certificate signed by an owner's personal root key. It would show readers who the owner is.

### Who holds what

| Key | Held by | Signs |
|---|---|---|
| Organisation root key, ML-DSA-87 | Owners' devices | Certificates and revocations of voice keys, the end of the account |
| Voice key, ML-DSA-65 | Devices of owners, admins and editors | Posts, stories, media manifests, its own enrolment |
| Receiving key, ML-KEM-1024 | Every device of a person who may hold a voice key | Nothing. Others encrypt to it |

The voice key signs no other request, no sign-out, no comment and no MLS certificate. The hub refuses each of these for an organisation's account. Without that rule a former editor could sign the voice key out, and a former owner could delete the account through the routes that need only a signed body. For a person, only the sign-out needs nothing but a signed body. A revocation, a root key change and a deletion also need a request signed by a device key of the account **[code]**, and a former editor holds that key too. The hub therefore leaves voice keys out where it looks up who signed a request.

Revoking a voice key therefore goes through a request signed by a current owner's own device, with the root-signed statement inside. Closing the organisation needs the owner's request alone, because an owner without the root key must be able to close it too. No root-signed statement goes along: the hub keeps no deletion statement of any account **[code]**, so nobody would read it.

The voice key is an exception to identity section 6, which forbids exporting a device key **[text]**. It is a software key, encrypted at rest, and never lives in the Secure Enclave.

Rejected: admins hold the root key too. Whoever has it decides who posts for the organisation. After a loss only its website helps, so it should have few copies, on the devices of owners.

### Setting it up

An organisation's id is 16 random bytes that the organisations module draws itself **[code]**. The account takes the same id.

1. An owner's device makes the root key and the voice key.
2. The owner's signed request asks the hub to reserve the organisation's id as an account with this root key. The identity module takes the organisation's id again after a reservation that expired, and refuses only one that has an account or had one. An account is an organisation's if it has a current voice key.
3. The voice key signs the ordinary enrolment request (identity section 10.8), which proves the owner's device holds it.

A later voice key takes the same path: an owner's signed request approves its key id, then the key enrols.

An approval names the voice key it replaces. The hub takes it under the organisation's lock, and only while that key is the current one. So of two owners who rotate at once, one wins, and the other's app starts again from the new key. The hub checks at the enrolment that the approver is still an owner, and it never revokes the last working voice key of an open organisation.

Rejected: a key id for the organisation that is not an account. Posts, media, blocks, follows, reports and erasure all work by account id, and each would need a second case.

### Sharing the voice key

1. Each member device publishes a receiving key, signed by its device key. This is a new identity structure.
2. A holder's device encrypts the voice key's 32-byte seed to each receiving key, with the pattern of the sealed export (identity section 10.9). One share is about 1.7 KB.
3. The hub stores each share for its one recipient until the key is replaced. It takes shares of the voice key from owners and admins only, and shares of the root key from owners only.
4. The recipient's device derives the public key from the seed and compares it with the certificate signed by the organisation's root key. So a false share fails, and a share needs no signature.

Who may share the voice key: a device of an owner or admin, after that person confirmed the new member by name. After that, other devices of the same member get their shares without a prompt, because their certificates come from the root key the sharing device pinned.

So somebody who signed in with a member's stolen recovery words gets the voice key as soon as an owner's or admin's app shares it. Two things answer that. The list of receiving devices says since when each is there, and the app names a new one to the person before it shares (step 15). And the hub tells every owner and admin when a device got a key in its first 14 days, with the notification `key_shared`. Later than that the holder of the words had the time to block it. Rejected: a prompt for every further device, which people learn to confirm without reading.

The prompt matters. A dishonest hub could list an invented editor, or give a false root key for a real one, and so be sent the voice key. The prompt offers a code to compare in person. Without the comparison, trust rests on first contact, as elsewhere in version 1 (directory section 8.4).

An owner's device shares the root key with another owner in the same way, always with the prompt.

Rejected:

- An MLS group for each organisation. The app had no MLS binding when this was decided. MLS could replace the sharing later, and readers would see no difference.
- MLS key packages as receiving keys. They are used once and belong to another protocol.

**What a person notices:** a new editor cannot post in the voice until an owner or admin has opened the app. The app says so.

### Rotation, loss and handover

| Event | What happens |
|---|---|
| A holder leaves, or drops below editor | The hub refuses them at once, and deletes the shares for their devices in the same transaction. An owner's app then certifies a new voice key, shares it, and revokes the old one |
| A holder's device is revoked | The same. The identity module deletes what was shared with the device, in the transaction that ends it **[code]**. Rejected: the organisations module drops the shares by the event of the revocation, which arrives later, so that a share outlives its device |
| A post was signed with the old key and arrives after the rotation | `wrong_signer`. The app signs it again with the new key |
| One device loses the voice key | Another holder shares it again |
| Every holder loses the voice key | An owner certifies a new one |
| An owner leaves | The voice key rotates. The former owner still knows the root key until the organisation changes it, and only the hub's role check stops them |
| Every owner loses the root key | The voice goes on, but its key cannot change until an owner replaces the root key |
| The last owner's account is deleted and an admin becomes owner | As in the row above, because the admin has no root key |

The order of a rotation is certify, share, revoke, so there is always one key that works.

Two things follow:

- Before somebody whose device holds the root key signs out, leaves, steps down or deletes their account, the question says what is lost if no other owner holds it, and where to pass it on first. It rests on what the device knows. The hub cannot enforce this: it knows roles, and not who holds the key. Rejected: holding the person until another owner's device has confirmed the root key, since nobody else may be there to confirm it.
- An organisation can change its root key, and replace one it lost. The next section says how.

### Replacing the root key

Identity section 20.6 and directory section 8.7 hold the formats and the rules. Built in the steps 19a to 19e.

**A planned change** is signed by the old and the new root key, as a person's is (type code 20) **[code]**. It goes inside the request of a current owner, and lists voice keys where a person's lists devices. Followers see nothing of it.

**A replacement after a loss** is signed by the new root key alone and has a type code of its own, 24. It also goes inside an owner's request, and the organisation's website shows the code of the new root key, in a file or a DNS record of its own. The replacement shows nothing about who held the old one, so each follower's app asks before it takes the new root key. It asks once a post or a story needs the answer, or the reader opens the organisation's public page. A replacement leaves the voice key in use, so posts go on verifying under the old root key. When an owner then replaces the voice key too, the new root key vouches for the next one and for the end of the old one, and without an answer the app can check neither new posts nor old ones.

**What the old root key can still do.** Followers are not told of a change. Their app hears of one when it asks the directory: at a post or story that the root key it keeps does not vouch for, and when the reader opens the organisation's public page. While the voice key stays the same, every post verifies. So the app of a follower who does not open the page stays with the old root key, after a planned change too. Whoever still has that one, a former owner or a thief, can then together with a dishonest hub certify a voice key of their own or sign another planned change, and those followers' apps take it without a question. An honest hub records neither. So whoever changes the root key because somebody else has the old one replaces the voice key as well. The next post then leads each app to the new root key, or to the question, while the website still shows the code. Rejected: to look at every start for each organisation somebody follows. It costs a request for each, and tells the hub nothing it does not know, so it can still come if this turns out to be too little.

**After a thief.** Somebody with an owner's unlocked device can make a planned change A to a root key of their own. The owner's replacement B then names A as the change before it. From then on nothing that A's root key or the one before it signs counts for an app that took B, and an honest hub records nothing from them. What a dishonest hub can still do with an old revocation is in identity section 20.6. A late change by the thief fails: after B with `broken_chain`, and in place of B with `root_key_changed`. Test vectors hold both.

**Only a website the hub has known for 14 days counts.** Whoever has an owner's unlocked device can name a website of their own for the organisation and prove it within a minute. So the hub notes since when it has known a website as the organisation's, and a younger one vouches for no root key. The time counts up to the last look that found the code. When an owner names another website, the hub keeps the note for 30 days from that look, so an owner who gets back in can name the old one again and use it at once, if it had its 14 days. The hub looks once a day. A website that lost its verification after two weeks without the code therefore has about 16 of the 30 days left. The note goes at once when the website shows the code of another organisation. The cost: an organisation that is new or changed its website is without a way back for two weeks. During that time a lost root key leaves the voice as it is, and whoever has a stolen one can be stopped only once the time is over.

**One look a minute for each owner.** A look can take 21 seconds, so the hub starts one a minute for an account, and gives these looks places of their own beside the checks of websites. It counts the account and not the organisation, or a thief who is an owner too could keep the others from the way back.

**A suspended owner replaces nothing**, as a suspended person changes nothing for an organisation. If they are the only owner, a stolen root key stays with the thief until the suspension ends, and for good if a moderator closed their account.

**No help from staff.** An owner who lost the root key and cannot prove the website can close the organisation, and no more. The app says so where they start, and what then becomes of the posts and the money.

**No change, but another root key.** If the hub shows a follower another root key without a change that leads to it, the app refuses and says so, as for a person today, and never asks.

**Only for organisations.** A person's root key cannot be replaced without the old one. If the hub serves a replacement for a person, the app refuses it as a changed root key and asks nothing. A dishonest hub could otherwise tell a person's followers that the person lost their key. What counts is what kind of account the app knew when it pinned the root key, and not what the hub says then. The app knows the kind from the page on which the person followed. Of a follow that the device did not see, such as one from another device, only the hub's list of follows says it. Known limit: a dishonest hub can call a person an organisation there, and the app then takes a replacement of that person's root key at first contact and asks about a later one. Of an account whose root key the device does not keep, the app believes the hub that it is an organisation, also in a list (directory section 8.7).

**No voice key is left out.** The hub refuses a change or a replacement that does not name every voice key that no earlier one ended. The current one goes on. So old posts go on verifying for everybody who takes the new root key, whoever made the change. The price: posts that a thief signed with the voice key verify too, until the organisation deletes them. So after a replacement the owner's app says that posts the organisation did not write stay up until it deletes them, and leads to its posts. Rejected: letting an owner leave out the thief's voice keys, because then a thief can leave out the organisation's, and all its old posts stop verifying.

| Decision | Rejected | Who decides |
|---|---|---|
| The app keeps the root key of the organisations a person follows or belongs to | Keeping none, as today: a dishonest hub waits for the next start, and the question below is worth nothing. Keeping those of everybody seen: a list of whom a person looked at | Owner |
| Each follower agrees once after a replacement, to exactly the root key whose code they compared | Showing the new posts with a notice: whoever breaks into the hub could post as any organisation | Owner, question 3 |
| The website shows the code of the new root key before the hub takes a replacement | The random code of today, which no reader can compare with anything | Owner, with question 2 |
| The code of the root key has a place of its own on the website | One file with both codes: the check of the verification would have to accept something beside its code | Owner |
| The website counts only once the hub has known it as the organisation's for 14 days | Any website that verifies the organisation: a thief with an owner's device names their own | Owner |
| The 14 days end at the last look that found the code, and count again if the organisation comes back within 30 days | Counting on while the website does not verify the organisation: a website it left long ago, which somebody else may own by now, would vouch for it at once. Starting anew each time: a thief who names another website costs the owners two weeks | Owner |
| A replacement holds at once | A waiting time in which another owner can object: the honest owner would be kept out for as long as the thief, who already holds the voice key, and the website is the second proof | Owner |
| Staff cannot replace a root key | A staff action for who lost the website too: one staff account could take over every organisation | Owner |
| Every owner and admin gets a notification and a push that no setting turns off, with who made the change | Telling the owners alone: a thief can be the only owner left, and an admin then notices first | Owner |
| A planned change is silent for followers | Telling them, which makes a precaution public | Owner |
| A replacement asks for no signature of the voice key | Asking for one: it can be lost too, and former editors have it | Settled here |

**What the app keeps** is, for each of these organisations, its account id, its current root key and whether the person follows it or belongs to it, beside the account's own state on the device. While a replacement waits for an answer it also keeps the new root key, the time that the replacement names, and whether the person said no. No name and no time, so nothing in it says when a page was looked at. It keeps no viewer state for them, because that holds the times of the hub's answers. Unfollowing or leaving the organisation on this device erases its entry, unless the other reason holds, and signing out erases all. An entry does not go because the hub no longer lists the follow, for example after an unfollow on another device: a dishonest hub could make the app forget a root key that way, and then show a false one as at first contact. A browser can drop what it stores; the next look is then a first contact.

**What it does not stop.** At first contact a dishonest hub can put a false root key behind true old posts, because the replacement lists the voice keys that signed them. The public page shows the date in the replacement, but that is no protection: whoever makes the replacement chooses it, and a dishonest hub can date it back. Only the code on the website protects a first contact. An organisation without a proven website cannot make a replacement, and proves one first.

### What a reader can still learn

| Trace | What we do |
|---|---|
| The key id changes when access changes | Accept it. Show it nowhere in the app |
| `created at` beside the hub's receipt time shows a device's clock error | The app corrects by the hub's time and rounds down to the minute, for posts and manifests. A story needs the correction most, because it must reach the hub less than 300 seconds after its `created at` |
| The language tag | Default to the organisation's language, not the device's |
| The way a photo was encoded can show the platform | Accept it. The app already removes the photo's metadata **[text]** |
| The same photo on a member's own profile has the same content id | The app warns when it knows, of a photo and not yet of a video or a sound. The hub cannot prevent it |
| A manifest can name a member's own storage node | Refuse it. The organisation has its own upload target |
| Only one visible member may publish | Accept it. The app says so to the member |

The hub knows who published each post, and so does whoever takes it over. That is the plan's choice.

## 2. What it changes

### Protocol sections

No format that a reader verifies changes, except for the root key replacement of step 19.

| Document | Sections | Change |
|---|---|---|
| Identity | 3, 4, 6 | The organisation as an account, the voice key's holders, the exception for export |
| | 7.3, 20 | Code 23 for the receiving key. The share is not signed, so it has a magic and no code |
| | 9.2, 9.3, 9.5 | For an organisation: no sign-out. Revocation and deletion only inside a current owner's request |
| | 7.3, 20.6 | Code 24 for the root key replacement, and who may ask for either change |
| | 10, 10.8 | An organisation's keys sign no request but their own enrolment, which needs an owner's approval |
| | 12, 18 | What the hub records. Questions 2 and 3 |
| Directory | 8.6, 8.7 | A replacement in the chain, and the question to the reader |
| | 8.2, 8.3 | Owners' devices watch the organisation's root key statement and its keys, as a device does for its own account |
| Posts | 5.3, 12.1, 12.2 | An editor or above deletes. The hub's check of the acting member. The recorded publisher |
| | 11 | Step 2: a followed page may show a post of another author, and which page is the hub's word |
| Stories | 10, 14, 15 | The same check. Question 4 is answered. The row groups by page |
| Comments | 3, 11 | Who acts as the post's author. No comments in the voice |
| Storage | 8, 10 | Manifests and grants for the organisation's account |

### Publishing

`PUT /posts/{id}` stays as it is. The member's own key signs the request, and the post inside names the organisation as its account. Today the hub refuses a post whose account is not the caller's **[code]**. The new rule: if the post names another account, ask who may act for it.

A new `ws-core` trait, working name `ActsFor`, answers whether a person holds at least a given role in an organisation. The organisations module implements it. It locks the organisation's row in shared mode, which every change of a role takes exclusively, so a role cannot end between the check and the commit. In `publish` it comes after the locks of the post id and the accounts, and before those of the keys. Someone without the role gets the same `wrong_account` as today.

The post's row gets one new column, `published_by`. The hub already stores the signed publication request **[code]**, which is the evidence. Only owners and admins read the column. A story's row gets the same column. The stories module stores no publication request today **[code]**, and does not need to: the column is enough for a story, which is gone after a day.

Rejected: a signed statement by the member inside or beside the post. Whoever obtained it could show who wrote the post.

### Posts

Built in step 8:

- An editor or above publishes, and the role and the account of the organisation hold until the publication commits. The page is asked in the same transaction and can stop being public just before the commit. How long the uploads before it took does not matter. The posts README says what each refusal answers.
- A new post needs a public page, `page_not_public` otherwise, since docs/PLAN.md lets an organisation only draft before its website is verified. Rejected: publishing while a moderator keeps the page down, to an account that no reader can look up.
- A voice key that was replaced works until it is revoked, or the editors who have no share of the new one yet could not publish. Rejected: the newest key alone.
- An editor or above deletes, whoever published, a story too. Who published a post and lost the role does not. **Built** in the app.
- Owners and admins read who published a post at `GET /posts/{post_id}/publisher`. **Built** in the app, for a story too. The member does not read it there, but finds the post in their export, also after they left.
- The member who published reads the statement about a removal of that post at `GET /moderation/statements?organisation=…`, and the post at `GET /posts/withheld/{post_id}`, while they are a member. They do not complain. No other member below admin learns that there is a statement.
- A post counts for the budget of the member and of the organisation. A deletion counts for the member alone, so that a flood keeps nobody from taking posts down.

Step 18 names the organisation as the account of the post and shows owners and admins who published it. **Built** in the app: the choice of who a post is from, with the sentence of who learns that the member published it, behind `EXPO_PUBLIC_VOICES`. The device gets the current voice key from the hub for each post. After a `wrong_signer` it asks once more and signs again, but not a post whose first copy may have arrived, which would be a second one. Lists, posts and the story viewer name an organisation by its public page, to people who are signed in. The app reads it unsigned with a reading pass, as a profile, from `GET /organisations/{id}/page`, so the hub does not learn who opened a post. Rejected: the signed read of the page, which names the reader; the name in every answer with a post, for which every read of posts would ask the organisations module.

The hub knows no language of an organisation, so the app takes that of its newest post. Rejected: a field for it on the page, which an owner would have to fill in and keep right for the sake of a default.

### Stories

Built in step 9, as posts are, with these differences:

- Nobody is served a story of an organisation whose page is not public. Rejected: showing it to the members, as section 3 says for posts, because the read would need a signature and the story ends within a day.
- `GET /stories/{story_id}/publisher` answers until the story ends or is deleted, and the member's export names the story for as long. For a story that a moderator removed, owners and admins read who published it for as long as its case keeps the story, since they decide whether to complain. Nothing of who published stays after that.
- The member who published has no read of a removed story as `GET /posts/withheld/{post_id}` is for a post, only the statement.
- Step 18, **built** in the app behind the same switch: the choice above a story, made anew for each. The photos of a story are not compared with the member's posts: the copy for a story is cut anew, so its bytes differ.
- Editors, admins and owners read how often a story was viewed, as question 9 recommends, and nobody reads who viewed it.

### Reading and acting for an organisation

Existing routes that answer "my" data, such as notifications, statements and usage, take a signed query parameter `organisation`. The module checks the role and then uses the organisation's account id.

Rejected: routes under `/organisations/{id}/...` for each of these. The organisations module would have to read other modules' data.

### Module by module

| Area | Rule |
|---|---|
| Media | The organisation's account owns and pays for the storage: its own limit, usage and upload target. Today a manifest must name the caller's account **[code]** |
| Comments | Editors and above hide comments and close them on posts in the voice. Version 1 has no comments in the voice |
| Counts | Likes of posts in the voice, and the organisation's follower count, are for its members. The views of its posts and stories are for its editors and above |
| Notifications | One row, under the organisation's account, that editors and above read. It does not record who read it |
| Blocks | A person can block an organisation like any account. Admins and owners block for the organisation |
| Costs | `AccountCount` counts people only, so an organisation does not count as a user |

### Media

Built in step 5. The routes under `/media` take the query `organisation`. Whoever may publish in the voice uploads, registers, reads and deletes for it; only an owner connects or disconnects its storage node, and not from a new device.

- The organisation's account holds every byte: its limit, its usage and its upload target count. Owners and admins read the usage at `GET /costs/usage`. The bytes are in the platform's totals, and the cost per account divides those by people alone. The limit is the one a person has, so somebody with several organisations has it several times. Rejected: charging the member who uploads, whose limit would end with their time in the organisation.
- A member's own storage node takes nothing of an organisation, since the hub looks up the node of the account the request acts for. A node becomes the organisation's when an owner connects it with a code that names the organisation.
- The upload grant names the hub grant key where a person's names the device that asked. Whoever stores the object, such as the operator of a node, would otherwise learn which member uploaded it. Rejected: the member's device key, which nobody checks; and the voice key, for which the hub would ask another module at each upload.
- Who leaves can still use a grant they hold, for at most 65 minutes by the clock of whoever stores the object, and for the exact bytes it names. Nobody can register them without the role, so they go after the six hours of an upload, and count against the organisation's limit until then. Rejected: ending the grants with the role, for which every storage node would need a list of ended grants.
- A scan and a delisting know the organisation's account and the bytes. Nothing they find touches the account of a member, and the statement of a removal goes to the organisation (step 6).
- The media stays when the member who uploaded it leaves or deletes their account, and goes when the organisation ends. The media module keeps no trace of who uploaded.

Steps 8 and 9 find a manifest of the organisation as one of a person, by the account of the post or story. Step 18 passes the parameter in the app, and shows owners and admins the usage and the node. **Built.**

### Comments, likes and blocks

Built in step 7. The query `organisation` lets a member act as the author of a post in the voice, with the role checked at every request:

| Role | May |
|---|---|
| Every member | Read how many like a post. **Built** in the app |
| Editor and above | Hide a comment and show it again, pin one, read the hidden ones, close and open the comments of a post. **Built** in the app |
| Admin and above | Block an account for the organisation, lift the block, read the blocks. **Built** in the app |

- The answer about likes holds the number alone, for owners too. Rejected: names for owners, because who likes a post did not choose to tell the people of an organisation (question 6).
- Without the parameter, a member who published a post is a stranger to it, as everybody else is.
- A block of the organisation ends the follow, hides the comments of the blocked account under the organisation's posts, and refuses new comments, likes and follows. The likes stay, unlike with a person's block, because an admin could otherwise read from the number whether a named person likes a post. An admin who blocks somebody can still see from the number of followers whether they followed. A member the organisation blocks keeps their role and acts for it, but cannot like, comment or follow as themselves until an admin or owner lifts it. A block says nothing about the members, whom the blocked account still meets as people. Rejected: a block for every member too, who did not ask for it and could not see where it came from.
- What an editor hid or closed stays so when they leave, and the hub does not record who did it.
- A suspended person changes nothing for an organisation, also where a person may take back or protect what is their own. They still read and contest its decisions. Rejected: letting them block for it, because a block takes comments and follows from others in a name they may not use now.
- Comments have no count for anybody. A comment by a member under such a post is their own.

### Moderation

The decision and the statement of reasons go to the organisation, read by its owners and admins, and to the member who published. Owners and admins may complain, once for each decision. The moderator sees the organisation and not the member. A lawyer must confirm who counts as the recipient of the service here **[open]**.

Built in step 6:

- Owners and admins read the statements and complain, editors only read the notification that something was removed. The role is checked at each read, so who left sees nothing more. Notifications that owners got before the organisation had an account stay theirs: each holds a case id alone, whose statement they no longer read.
- The organisation is one complainant, and the hub does not record which of them wrote. An only owner who is suspended or closed still reads and complains for it. The successor of one who is gone does by their role. When the organisation ends, a moderator still decides an open complaint, and nobody is told.
- A removal counts against no person's account: the hub stored no publisher, and an owner need not know of the post. The decision keeps who owned the organisation, for 184 days, and the next case of any of their organisations, or of their own, tells the moderator how many removals there were. Rejected: counting them as the owner's own.
- No decision suspends an organisation, so a moderator can only remove one thing after another. Whether that is enough is a question for the owner before step 18.

What later steps rely on:

- A route that writes calls `acting_account` first on its transaction, one that also touches other accounts `acting_account_on`, and one that reads `reading_account`. All answer 404 `organisation_not_found` to everybody without the role.
- A post whose account is the organisation's needs nothing more: its cases, statements, complaints and rows are the organisation's, and so is `post_commented`. `followed` is never stored for one.
- Step 18 shows the organisation's list of posts in the app, its statements and its notifications. **Built.** Step 20 exports the list. The export holds the statements too. A person's export says which removals name them as an owner.

### Export and deletion

- **A member's export** lists the ids and times of what they published in a voice, not the content. The content belongs to the organisation.
- **A member's deletion** leaves the post up. It clears `published_by` and the stored request, whose header names the member. These request columns must become nullable. Owners then see "a former member".
- **An organisation's closing** ends its account and publishes `identity.account_deleted` for its id. The modules then erase its data through the handlers they already have. The projects module passes on a project the organisation owned and takes it out of the others. Attached posts stay with their authors, and the posts module clears their attachment.
- **Automatic closing** does the same. Every transaction locks accounts before organisations, as the organisations and the social module do today **[code]**. Closing locks the organisation's account and keys, then its row, then its members. The erasure of a person first locks the accounts of the organisations they belong to, because which of them closes shows only under the locks of the rows.
- **An organisation's export** is for owners. The hub's part is built: see "The account export" in the README of the identity module. **Built** in the app, on a page of its own for owners.

The hub closes an orphaned organisation without a root-signed statement, because no one is left to sign. Readers lose nothing by this: the hub can stop serving any account anyway.

## 3. Attaching a member's post

The hub stores three facts on the post's row: at most one organisation, at most one project, and whether the post is on the author's timeline. One column each makes "at most one" true by construction.

| Fact | Who sets it | Who signs |
|---|---|---|
| Author, words, media, paid-partnership label | The author | The author, in the post, as today |
| Organisation, project, on the author's timeline | The author, when publishing or later | The author's signed request. The hub keeps the latest one, but for a post in the voice only the one that published it, since a later one names another person |
| Detached | An owner or admin of the page, or the author | That person's signed request |

The post itself says nothing about pages, for three reasons:

- A post never changes, but an admin can detach it, and the author can put it back on their timeline.
- The author's signature would not show a reader that the author is a member, or that an admin has not detached the post.
- The hub decides what a timeline shows anyway. It cannot change who wrote the words, because every attached post shows its author and verifies against them.

So a dishonest hub could show a member's post on a page it was never attached to. The author can see where the hub says a post shows. Readers cannot check it, and the protocol text must say so.

Rules:

- Attaching needs current membership, and in a project the role of contributor. The organisation must be verified.
- The app warns a member who hides their membership before they attach (docs/PLAN.md, "Who sees a membership").
- A post keeps its place in time when it is attached later. Otherwise detaching and attaching again would push it to the top.
- A post in the voice can belong to a project the organisation is in, and is not attached to an organisation.
- A post on no page is visible to its author only. The same holds for a post in a private project, which only the project's members see.

Several reads need no signature today: a post, an account's posts, an account's stories and the comments under a post **[code]**. Comments and likes ask the posts module whether a post is published, and it looks only at deletion and removal **[code]**. All of these, and the explore sample, must refuse a post that is on no public page before the first such post can exist, so step 11 changed them together, and step 11b lets posts be attached. Step 14 does the same for the posts of a private project, and step 14d for its stories.

The author reads their posts on no page, and a project's members its private posts, through signed requests: `GET /posts/own`, `GET /posts/by-project/{project}` and `GET /posts/{post_id}/in-project`, which the posts module answers because it holds the posts. Its stories are read by `GET /stories/by-project/{project}`, from the stories module.

**A story in a project** (step 14d) names it when it is published, as the member who sends it or in the voice of an organisation that is a member, for which its owners and admins ask. The project's page and the row of its followers show it, and its author's page does not. To be confirmed by the owner:

- It stands in one place and cannot be moved. Rejected: also on its author's page, because whoever follows both would meet it twice.
- One sent while the project is private is for the present members until it ends, also when the project goes public before. Rejected: letting it go public with the project, which needs a mark for those who leave, for something that is gone after a day.
- The owner and the admins take a story off the project. Then its author alone reads it, marked as taken off, and nobody one in the voice of an organisation. Nobody tells them. Rejected: leaving it to a moderator, because it stands in the project's name for a day.
- In the row the caller's own stories in a project do not count, nor those of an account that one of the two blocks. The project's page shows them, as it does with posts.
- **Built** in the app: reading them on the project's two pages and in the row, sending one from the page for members, and taking one off, behind `EXPO_PUBLIC_PROJECTS`. The author of one that was taken off reads so in the viewer.

**When a private project goes public**, the posts of its present members go public with it. The announcement tells each member, and in the 7 days each can take theirs out or leave. The posts of those who left or were removed show nowhere, neither there nor on the timeline, until their author says after that day where they show. Leaving within the 7 days counts as leaving before them. Who joins again before the day is a present member. Who leaves a public project leaves their posts on it. Rejected: publishing them after telling the former member, who may not look within 7 days (question 10).

**What was commented in a private project stays with its members** (step 14c), for good: a comment sent while the post stood in a private project is read by who is in that project now, by its writer, who can delete it, and by moderators in a case, wherever the post shows later. Nobody wrote it for everyone. The announcement and the app's question say so. In the list of anybody else it is missing as a deleted one is, and what is sent once the project is public everyone reads. A post that moves to another project takes none of its comments along. To be confirmed by the owner. Rejected: publishing the comments with the posts, which publishes words whose writer was never asked. Rejected: publishing those of present members and marking the others when a membership ends, which misses a member of an organisation who loses their role there, a post that was taken out of the project before its writer left, and a post that moved to another project. Rejected: deleting the comments of who leaves, which tears holes into the members' conversation.

**When an organisation loses its verification**, as when another one proves the same website, its page goes. What was attached to it shows there again once it is verified again, and until then only where else it stands. Follows stay and bring nothing. Its posts in the voice are served to its members only, and the app tells the owners.

Rejected: an extension in the signed post, which cannot be undone. Rejected: a separate signed statement for each attachment, which needs a new format and a revocation, and still leaves membership to the hub. Rejected: a table of placements, which would copy each post's place in the order.

## 4. Following

### Whom one can follow

People, verified organisations and public projects share one follow table and one limit of 5000. An organisation's id is its account id, and a project's id is also 16 random bytes **[code]**. `follow` asks the `ws-core` trait `Pages` whether the page is public and of which kind it is, and records the kind with the follow **[code]**. A page never changes its kind, so this copy cannot drift. A page that is not public answers a follow as an id that nothing has, and its follows stay hidden until it is public again. They end with the organisation or the project.

### Reading the feed

The feed today joins the followed accounts to an index of posts by account and publication sequence, in batches **[code]**. Two more partial indexes, by organisation and by project, allow these reads:

| Followed page | Reads |
|---|---|
| Person | Posts by the account that are on its timeline |
| Organisation | Posts by its account, and posts attached to it, without those in a private project |
| Project | Posts in it |

Each read takes at most one batch, newest first. The hub merges them by sequence number, drops repeats and keeps only the newest n of the merged posts, where n is the size of a batch: each of them is among the newest n of the read that returns it, so nothing newer is missing. The next batch starts below the last one kept, also when the hub then drops some of them. Without this cut, a post that one read had not reached yet would be skipped for good. The cursor stays the sequence number, so a post reaches a person once, also across feed pages.

The hub then drops what the reader may not see: posts by an author with a block in either direction, also on a page they follow, posts in a private project, and the reader's own, which nobody follows. A followed page that is not public or that a moderator removed brings nothing. The projects module owns whether a project is public and answers through a trait. As today, the hub reads another batch when too few posts remain.

The answer names the organisation and the project a post shows on, as every list does, so the app can say "attached to Studio North" beside the author. That is the hub's word. Rejected: a field for the page that brought the post, since two pages can, and the reader sees both.

Measured in step 12, as the pages Postgres reads for the whole answer, on a hub with 80,000 posts, half of them attached to one of 200 organisations and half to one of 200 projects:

| Newest posts | 200 people, before | 200 people, after | With 50 pages, before | With 50 pages, after |
|---|---|---|---|---|
| Of many authors, on their timelines | 4217 | 4230 | 4368 | 5539 |
| 5000 of five followed people, off the timeline | 9125 | 4107 | 9276 | 5368 |
| The same 5000 in a private project | 55,980 | 56,159 | 57,479 | 131,928 |

Before, a followed page brought nothing. The second row needed an index of each author's timeline alone: Postgres otherwise reads past every post an author keeps off it. In the third the hub reads ten batches to pass the posts, and each batch asks every followed page again. That takes thousands of posts in a private project among the newest of a few authors, so it stays. If all 5000 follows were organisations, a batch would read 267,000 pages where it reads 120,000 for people, about 2.2 times as many, see the posts README.

The explore sample must draw only from posts that show on a public page. Today it draws from all posts that are not deleted or withheld **[code]**.

Rejected: a row per follower and post, written at publication. It makes one post by a popular page cost as many writes as it has followers, and every attach, detach, block and unfollow would have to correct the copies.

### Counts

Followers of an organisation are counted for its members, and followers of a project for its members. The tests that keep counts private get a case for a stranger, a former member and a member.

## 5. Build steps

Each step is one pull request of at most about 600 lines with its tests. The sizes are estimates. The order is the order of merging.

Two switches keep the early steps safe on `main`. The website check and the public page of an organisation exist already, so an organisation can be verified before it has a voice. Setting up a voice key, publishing in a voice, attaching and following an organisation therefore stay behind a switch of the hub, `VoicesOpen`. Publishing a project stays behind another, `ProjectsOpen`. Steps 16 and 18 are built. Both switches are off by default, and the operator turns them on, in the order and under the conditions of ["Open the closed parts"](../deploy.md#open-the-closed-parts).

| Step | What | Needs | Lines |
|---|---|---|---|
| 1 | Protocol text. Types and test vectors for the receiving key and the share. **Built**: identity section 20 | | 600 |
| 2 | Identity: account kind, the refusals for organisations, the trait that reserves, approves, revokes and ends. `AccountCount` counts people. **Built**: `OrganisationAccounts` in `ws-core`, which step 3 calls | 1 | 550 |
| 3 | Organisations: owner routes for keys, `ActsFor`, closing ends the account. **Built**: the routes refuse everybody while `VoicesOpen` is off | 2 | 550 |
| 4 | Receiving keys and stored shares, and a read that names the current voice key, which an owner needs to replace it. **Built**: see "The keys of an organisation" in the README of the identity module, which keeps the shares. The hub tells an owner since when a key is due for rotation | 1, 3 | 850 |
| 5 | Media: grants, manifests, usage and upload target for an organisation. **Built**: see "Media" in section 2 | 3 | 400 |
| 6 | Moderation and notifications: statements, complaints and rows for an organisation. **Built**: `acting_account` and `reading_account` in `ws-core` read the query parameter `organisation` for every later step | 3 | 500 |
| 7 | Comments and likes: who acts as the post's author, who sees counts, and blocks for the organisation. **Built** | 3 | 350 |
| 8 | Posts in the voice: role check, `published_by`, member's erasure and export. **Built**: see "Posts" in section 2 | 5, 6, 7 | 600 |
| 9 | Stories in the voice. **Built**: see "Stories" in section 2 | 8 | 450 |
| 10 | Social: follow public pages only, the kind of page, follower count for members. **Built**: `Pages` in `ws-core`, which organisations implement, behind `VoicesOpen`, and which step 13 implements for projects | 3 | 350 |
| 11 | Posts: the three columns, and every read of section 3 with its rule, the explore sample and the answer to comments and likes included. **Built**: a post in a private project is read by its author alone, on every way in; step 14 adds its members | 8 | 550 |
| 11b | Posts: attaching and detaching after the publication, and the author's own list. **Built**: the routes refuse everybody while `VoicesOpen` is off, for a project while `ProjectsOpen` is. See "Where a post shows" in the posts README | 11 | 500 |
| 12 | Posts: the feed's new reads and the measurement. **Built**: a followed page costs one or two short index reads for each batch, and posts off the timeline cost their followers nothing. See "Reading the feed" | 10, 11 | 400 |
| 13 | Projects: publishing a project, its public page, who may post, following it. **Built**: publishing refuses everybody while `ProjectsOpen` is off. `ProjectPlaces::may_post` in `ws-core` serves steps 11b and 14 | 10 | 600 |
| 13b | Projects: organisations as owners and members, invited and accepting through the people who act for them, and their erasure, which passes on what they owned. **Built**: every route of projects takes the parameter `organisation` from its owners and admins, see "Organisations" in the projects README. | 3, 13 | 500 |
| 14 | Posts in a project, also those an organisation that is a member publishes there in its voice, for a private one to its present members only, with their comments and likes, and naming the pages when publishing. **Built**: see "Where a post shows" in the posts README. 14b, 14c and 14d complete it | 11b, 12, 13, 13b | 500 |
| 14b | Posts: which of them go public with a private project, see section 3. **Built** | 14 | 500 |
| 14c | Comments: those sent in a private project stay with its members, see section 3. **Built** | 14b | 150 |
| 14d | Stories in a project, also in the voice of an organisation that is a member, for a private one to its present members only, and blocks in the row of stories. **Built**: see "A story in a project" in section 3 | 9, 14 | 500 |
| 15 | App: key setup, sharing, the prompts for a new member and for a rotation, and a way for a recipient to say that a share did not open. **Built** | 4 | 600 |
| 16 | App: project pages, attach, detach, follow, words for `page_not_found`, the notification and the statement of a removed page, and whether a push tells of an announcement. **Built**: the public pages with their posts, following them, announcing a project and calling it off, and that a moderator removed the page. **Opens projects to users**, once the app refuses a post in a feed or on a page if it is of neither an account it asked for nor a page the hub names for it, as section 11 of `docs/protocol/posts.md` asks, and a way to one post of a private project, which `GET /posts/{post_id}` does not serve | 14c, 14d | 600 |
| 17 | Organisations: a member hides their membership. **Built**: the public page names its members and a profile its organisations, see "Who sees what" in the organisations README. If question 2 is answered with yes, the check looks for the key's code | 3 | 300 |
| 18 | App: posting as the organisation. **Built**, behind a switch of the build. **Opens the voice to users** once the operator sets `WS_OPEN_VOICES` | 9, 12, 13b, 15, 16, 17 | 600 |
| 18b | Projects: an organisation names other members of its own to act for it in one project, as the plan says. **Built**: they do what an admin of the project may, and what binds or ends the organisation there stays with its owners and admins ("Whom an organisation names" in the [projects module](../../crates/modules/projects/README.md)) | 13b, 18 | 300 |
| 19a | `root-change-core`: type code 24, the chain with it, the vectors. Then `root-change-client`: the client core and its bindings. **Built**: identity section 20.6, directory section 8.7 | 18 | 700 |
| 19b | `root-change-hub`: the route for both, the website with the new code, the notification, races, the places kept free for replacements and the limit on voice keys. **Built**: "Another root key" in the README of the organisations module. The apps follow in 19c to 19e | 17, 19a | 450 |
| 19c | `root-change-keys`: owners' and members' devices, and the root keys that the app keeps. **Built**: `OrganisationKeys` in `packages/crypto/README.md`. The stored viewer state keeps its name, because no replacement gets into it | 19a | 450 |
| 19d | `root-change-app`: the owner's screens, the question to everybody who can post for the organisation, and the way to the posts a thief may have written. **Built**: the page "The main key" (`/organisation-key/<id>`) in the README of the app | 19b, 19c | 450 |
| 19e | `root-change-readers`: the question to followers, the line on the public page, and first contact with an organisation whose main key was replaced. **Built**: "The keys of organisations" in the README of the app | 19b, 19c | 450 |
| 20 | An organisation's export. **Built** | 18 | 400 |

If an app step grows past the limit, split it by screen.

### Where an organisation's account is not a person

Every module that asks for the standing of an account gets `Standing::Organisation`, which is neither `Active` nor `Deleted`. What demands an active account refuses an organisation. What only refuses a deleted one, such as the writes of posts, media, stories, comments and profiles, would take it, and is safe because no voice key signs a request. A step that lets a member act for an organisation there decides about each write.

| Place | Since step 2 | Changes in |
|---|---|---|
| Requests, sign-out, revocation, root key change and deletion by a voice key | Refused, as from an unknown key or account. A root key change comes in the request of an owner since step 19b | |
| Sign-in with a recovery phrase | The lookup does not find an organisation's root key | |
| Count of people, for costs and the operator | Left out | |
| Usage of storage | Counted for the organisation since step 5, shown to its owners and admins in the app | |
| Follow | Until the switch opens, refused as an id that nothing has. A follow of its id from before the kind was recorded then counts as one of the organisation | 18 |
| Block | Allowed. A person may block an organisation, and its admins and owners block for it | |
| Notifications | Stored since step 6, apart from new followers | |
| Suspension and closing by a moderator | Refused. A case can take the organisation's page and posts off, and not its account | |
| The author a moderation case names | The organisation, since step 6 | |
| Likes and comments under a post of an organisation | Accepted, as under a person's. Its members act as the author, by role | |
| Invitations to a chat, an organisation or a project | Refused, apart from a project since step 13b: it invites an organisation whose page is public | |
| Support with money | Accepted, once or each month, when an owner set the organisation up and while its page is public, since step 22 of [decision 0006](0006-money.md) | |
| Export and deletion by the operator without a signature | Answered as for an unknown account | |
| Root key and key standing in the directory | Shown. A reader needs them to verify a post | |

Since step 3 the hub has all it needs for these accounts, and one switch keeps them out: `VoicesOpen` of `ws-core`, which the operator turns on with `WS_OPEN_VOICES`. Without it, the owner routes for the voice key refuse everybody with `voices_closed`, so no organisation gets an account. Following an organisation and the routes of step 4 ask for the same switch. The other routes that act for an organisation do not: they answer 404 because no organisation has an account. It has to be the same in the hub and in `ws-worker`, which does not run beside a hub that opened something else: without the switch the worker passes the project of an account that ended to no organisation. **The switch keeps out what is new, and hides nothing.** A post or story that an organisation published goes with its page whether the switch is on or off. Rejected: leaving the pages of organisations out everywhere without it, as we did first. The hub then took an organisation for a person, and its posts stayed after a moderator had removed its page. The routes stay shut although a voice key alone can publish nothing, because an account is for good: an organisation that lost its root key and cannot prove its website can only be closed.

### Publishing a project

A project has a switch of its own, `ProjectsOpen` of `ws-core`, which the operator turns on with `WS_OPEN_PROJECTS`. Without it, publishing refuses everybody with `projects_closed`, and as no project is public, nobody reads or follows one they are not in. Rejected: `VoicesOpen` for both, because projects open before the voice.

The plan lists everyone in a public project with their role, so nobody in one can be left out, unlike a member of an organisation (step 17). A member's choice is to be in the project or not. So publishing takes effect 7 days after the owner decided it. The hub tells every member at once, the owner too, whose stolen phone may have announced it, and whoever joins later when they join, and an invitation says it too. Telling is an entry in the app's list, without a push: every push says that somebody signed in and leads to the devices, so one for this needs words and a target of its own in the push worker and both phone apps, which step 16 decides about, since a week is short for somebody who does not open the app. Whoever does not want to be named leaves before. The owner can call it off until then, and archiving does. A project that is public stays so, and an archived one still answers as public. Rejected: publishing at once and telling the members afterwards, when their names were out. Rejected: asking each member, with which one who does not answer holds up the others.

The plan makes a paid collaboration public at the latest when its first deliverable goes live. The step that builds collaborations must announce the project 7 days before that, or have both sides agree to the time in the terms.

Moderators can take the page of a project down, as step 16 needs. Built after step 6:

- A project is a kind of its own in reports and cases. A case keeps the reported name, description and links, and the staff read shows them beside what the page says now.
- A removal withholds the page, the list of members and following from everyone but the members, and ends when it is reversed. The projects module keeps the cases that removed the page, and `Pages`, the page and the list ask that one column.
- The owner is notified, and whoever owns the project at the time reads the statement and complains, also an admin who took it over since. No decision suspends anybody for a page.
- `PublishedPages` in `ws-core` serves organisations and projects. Rejected: a second trait with the same six questions.

Step 16 adds in the app: reporting a project's page, the words for the notification `project_removed`, the statement in `project_statements`, and that a member reads on the page that it was removed (`removed_by_cases` of `GET /projects/{id}`). The owners and admins of an organisation that owns a project read its statement and contest it (step 13b).

### Devices that are new

An owner's device that is new (identity section 9.7) approves and revokes no voice key, closes no organisation and takes the role of owner from nobody. No new device of an owner or admin makes anybody an owner or an admin of an organisation: an admin decides everything in its projects, so a thief would act there through an older account of their own. It hands over, archives and publishes no project, and does not end an owner's place in an archived project. It may call off that a project goes public: a device is new for 14 days and the notice runs for 7, so an owner who lost their phone could not stop its thief otherwise. An approval ends with the device that gave it. Rejected: letting a new device do it, which hands an organisation or a project to whoever has just stolen the recovery phrase. Rejected: deleting the approvals of a device where it is revoked, which every way of ending a device would have to do.

Step 15 also depends on the app's flow for a second device and on accounts in native builds. Both exist now **[text]**. The plan asks for a short legal check of the legal notice and the website check before phase 4.

The plan also lets members draft posts together before verification. Drafts shared through the hub are not part of this design. The [organisations module](../../crates/modules/organisations/README.md#shared-drafts) has them.

## 6. Questions for the owner

1. **From when on may organisations post?** Our recommendation was to wait until a lost or stolen main key can be replaced (step 19). The main key is a secret on the owners' devices that proves who the organisation is. That step is built now. Recommendation: open it once everybody's app has step 19e, because an older one refuses the posts of an organisation whose main key was replaced.
2. **Should the code an organisation puts on its website be the fingerprint of its main key?** Today it is a random code. With the fingerprint, anyone could check on the website that posts really come from this organisation, even if our server were broken into. The organisation would then have to set up its keys before its page goes public, and one that is verified already would check again. Recommendation: yes.
3. **When an organisation had to replace a lost main key, must each follower agree before they see its new posts?** Recommendation: yes, with a plain message. Otherwise somebody who breaks into our server could post in its name unnoticed. Followers who do not answer see no new posts.
4. **May an organisation comment?** Recommendation: not in version 1. The plan names posts and stories only, and it can follow later.
5. **When a member leaves, do the posts they attached stay on the organisation's page?** Recommendation: yes, until the author or an admin takes them off. The plan says this for projects and is silent for organisations.
6. **Do members see who liked a post of the organisation and who follows it, or only the numbers?** Recommendation: only the numbers. Names would reach many people whom the follower did not choose.
7. **Does the member who published get the reasons when moderators remove the post, and may they complain?** Recommendation: they get the reasons. Owners and admins complain, because the post is the organisation's. Ask the lawyer.
8. **Whose name stands on a project's story, and who sees its views?** Recommendation: the member who posts it, or the organisation if it posts, beside the project's name. That author sees the views, as for a project's posts.
9. **Who sees how many times a story of an organisation was viewed, once we count views?** Recommendation: its editors, admins and owners see the number. Nobody sees names, as for a person's story.
10. **When a private project goes public, what becomes of the posts in it?** Recommendation: those of present members go public with it, after 7 days in which each was told and can take theirs out. Those of people who left do not, until they say so themselves. The comments sent while the project was private go public with none of them.
11. **May an organisation whose page moderators removed still invite people to its projects?** The invitation shows its name. Recommendation: no, until its page is back. Built that way, for the owner of the platform to confirm. Rejected: letting it, as before.

# 0007: How an organisation posts in its own voice

Status: proposed, 2026-12-22. Applies to phase 4 of `docs/PLAN.md`: the identity, organisations, projects, posts, stories, media, comments, moderation, notifications and social modules, and the app. Nothing of it is built.

Claims about today's state carry a mark:

- **[code]**: read in the source or the migrations at commit `d07c076b`. Nothing was run.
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

The 10 KB are a key standing answer: a device certificate of about 6.6 KB (a 1952-byte key and a 4628-byte signature, plus fields) and the hub's 3310-byte signature. A revocation adds about 4.7 KB.

### Why B

A fails the plan's rule that readers "cannot tell which member did" (docs/PLAN.md, "Organisations", "Voice"). Every envelope names its signer's key id, so A sorts an organisation's posts by device. The certificate's times and the revocation time then match a device to a member who joined or left. A fresh key per post would hide this. It would cost each reader about 10 KB per post, and an owner would have to certify batches in advance.

C hides the member best and is the simplest to run. But the hub could then speak for every organisation, and so could anyone who takes over the hub. Posts section 6.1 refuses hub signing for people for this reason **[text]**. An organisation's statement is worth more to a forger than most people's.

B gives readers the same check as for a person, with the same code, and hides the member behind one key.

**C was the closest.** I would change to C if either of these holds:

- Members' devices cannot be trusted to keep or pass on a key. The app has no second-device and no recovery flow today, and native builds have no account yet **[text]**. If that stays so at the start of phase 4, B would lose organisations their keys.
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

The voice key signs no other request, no sign-out, no comment and no MLS certificate. The hub refuses each of these for an organisation's account. Without that rule a former editor could sign the voice key out, and a former owner could delete the account through the routes that need only a signed body. Today the request verifier accepts any unrevoked device key of the account a request names, and the sign-out, revocation and deletion routes carry their signature in the body **[code]**.

Revoking a voice key and ending the account therefore go through a request signed by a current owner's own device, with the root-signed statement inside.

The voice key is an exception to identity section 6, which forbids exporting a device key **[text]**. It is a software key, encrypted at rest, and never lives in the Secure Enclave.

Rejected: admins hold the root key too. A root key cannot be replaced yet, so it should have few copies.

### Setting it up

An organisation's id is 16 random bytes that the organisations module draws itself **[code]**. The account takes the same id.

1. An owner's device makes the root key and the voice key.
2. The owner's signed request asks the hub to reserve the organisation's id as an account with this root key. The identity module records its kind as organisation. There is no account kind today **[code]**.
3. The voice key signs the ordinary enrolment request (identity section 10.8), which proves the owner's device holds it.

A later voice key takes the same path: an owner's signed request approves its key id, then the key enrols.

Rejected: a key id for the organisation that is not an account. Posts, media, blocks, follows, reports and erasure all work by account id, and each would need a second case.

### Sharing the voice key

1. Each member device publishes a receiving key, signed by its device key. This is a new identity structure.
2. A holder's device encrypts the voice key's 32-byte seed to each receiving key, with the pattern of the sealed export (identity section 10.9). One share is about 1.7 KB.
3. The hub stores each share for its one recipient until the key is replaced.
4. The recipient's device derives the public key from the seed and compares it with the certificate signed by the organisation's root key. So a false share fails, and a share needs no signature.

Who may share: a device of an owner or admin, after that person confirmed the new member by name. After that, other devices of the same member get their shares without a prompt, because their certificates come from the root key the sharing device pinned.

The prompt matters. A dishonest hub could list an invented editor, or give a false root key for a real one, and so be sent the voice key. The prompt offers a code to compare in person. Without the comparison, trust rests on first contact, as elsewhere in version 1 (directory section 8.4).

An owner's device shares the root key with another owner in the same way, always with the prompt.

Rejected:

- An MLS group for each organisation. The app has no MLS binding yet **[code]**. MLS could replace the sharing later, and readers would see no difference.
- MLS key packages as receiving keys. They are used once and belong to another protocol.

**What a person notices:** a new editor cannot post in the voice until an owner or admin has opened the app. The app says so.

### Rotation, loss and handover

| Event | What happens |
|---|---|
| A holder leaves, or drops below editor | The hub refuses them at once. An owner's app then certifies a new voice key, shares it, and revokes the old one |
| A holder's device is revoked | The same |
| A post was signed with the old key and arrives after the rotation | `wrong_signer`. The app signs it again with the new key |
| One device loses the voice key | Another holder shares it again |
| Every holder loses the voice key | An owner certifies a new one |
| An owner leaves | The voice key rotates. The former owner still knows the root key until root rotation exists, and only the hub's role check stops them |
| Every owner loses the root key | The voice goes on, but its key cannot change |
| The last owner's account is deleted and an admin becomes owner | As in the row above, because the admin has no root key |

The order of a rotation is certify, share, revoke, so there is always one key that works.

Two things follow:

- Before a last owner deletes their account, the app asks them to make someone else an owner and to share the root key.
- Root key replacement comes in a later step. A planned change is signed by the old and the new root key, for which type code 20 is free **[text]**. After a loss, the organisation proves its website again, the hub records the new root key, and followers' apps show the change and ask before they accept it. Until then a pinned reader refuses a new root key (directory section 8.2).

### What a reader can still learn

| Trace | What we do |
|---|---|
| The key id changes when access changes | Accept it. Show it nowhere in the app |
| `created at` beside the hub's receipt time shows a device's clock error | The app corrects by the hub's time and rounds down to the minute, for posts and manifests. A story needs the correction most, because it must reach the hub less than 300 seconds after its `created at` |
| The language tag | Default to the organisation's language, not the device's |
| The way a photo was encoded can show the platform | Accept it. The app already removes the photo's metadata **[text]** |
| The same photo on a member's own profile has the same content id | The app warns when it knows. The hub cannot prevent it |
| A manifest can name a member's own storage node | Refuse it. The organisation has its own upload target |
| Only one visible member may publish | Accept it. The app says so to the member |

The hub knows who published each post, and so does whoever takes it over. That is the plan's choice.

## 2. What it changes

### Protocol sections

No format that a reader verifies changes.

| Document | Sections | Change |
|---|---|---|
| Identity | 3, 4, 6 | The organisation as an account, the voice key's holders, the exception for export |
| | 7.3 | Codes for the receiving key and the share, from the free codes 23 to 31 |
| | 9.2, 9.3, 9.5 | For an organisation: no sign-out. Revocation and deletion only inside a current owner's request |
| | 10, 10.8 | An organisation's keys sign no request but their own enrolment, which needs an owner's approval |
| | 12, 18 | What the hub records. Questions 2 and 3 |
| Directory | 8.2, 8.3 | Owners' devices watch the organisation's root key statement and its keys, as a device does for its own account |
| Posts | 5.3, 12.1, 12.2 | An editor or above deletes. The hub's check of the acting member. The recorded publisher |
| | 11 | Step 2: a followed page may show a post of another author, and which page is the hub's word |
| Stories | 10, 14, 15 | The same check. Question 4 is answered. The row groups by page |
| Comments | 3, 11 | Who acts as the post's author. No comments in the voice |
| Storage | 8, 10 | Manifests and grants for the organisation's account |

### Publishing

`PUT /posts/{id}` stays as it is. The member's own key signs the request, and the post inside names the organisation as its account. Today the hub refuses a post whose account is not the caller's **[code]**. The new rule: if the post names another account, ask who may act for it.

A new `ws-core` trait, working name `ActsFor`, answers whether a person holds at least a given role in an organisation. The organisations module implements it. It locks the membership row in shared mode, so a role cannot end between the check and the commit. In `publish` the lock comes after the lock of the post id and before all others. Someone without the role gets the same `wrong_account` as today.

The post's row gets one new column, `published_by`. The hub already stores the signed publication request **[code]**, which is the evidence. Only owners and admins read the column.

Rejected: a signed statement by the member inside or beside the post. Whoever obtained it could show who wrote the post.

### Reading and acting for an organisation

Existing routes that answer "my" data, such as notifications, statements and usage, take a signed query parameter `organisation`. The module checks the role and then uses the organisation's account id.

Rejected: routes under `/organisations/{id}/...` for each of these. The organisations module would have to read other modules' data.

### Module by module

| Area | Rule |
|---|---|
| Media | The organisation's account owns and pays for the storage: its own limit, usage and upload target. Today a manifest must name the caller's account **[code]** |
| Comments | Editors and above hide comments and close them on posts in the voice. Version 1 has no comments in the voice |
| Counts | Likes and counts of posts in the voice, and the organisation's follower count, are for its members. Today only the post's own account gets them **[code]** |
| Notifications | One row, under the organisation's account, that editors and above read. It does not record who read it |
| Blocks | A person can block an organisation like any account. Admins and owners block for the organisation |
| Costs | `AccountCount` counts people only, so an organisation does not count as a user |

### Moderation

The decision and the statement of reasons go to the organisation, read by its owners and admins, and to the member who published. Owners and admins may complain, once for each decision. The moderator sees the organisation and not the member. A lawyer must confirm who counts as the recipient of the service here **[open]**. Today a statement goes to the content's author account alone **[code]**.

### Export and deletion

- **A member's export** lists the ids and times of what they published in a voice, not the content. The content belongs to the organisation.
- **A member's deletion** leaves the post up. It clears `published_by` and the stored request, whose header names the member. These request columns must become nullable. Owners then see "a former member".
- **An organisation's closing** ends its account and publishes `identity.account_deleted` for its id. Every module then erases its data through the handler it already has. Attached posts stay with their authors, and the posts module clears their attachment.
- **Automatic closing** does the same. Today it deletes the organisation's rows and tells no other module **[code]**. The transaction locks the organisation's row first, then the account and its keys.
- **An organisation's export** is for owners and comes in step 20.

The hub closes an orphaned organisation without a root-signed statement, because no one is left to sign. Readers lose nothing by this: the hub can stop serving any account anyway.

## 3. Attaching a member's post

The hub stores three facts on the post's row: at most one organisation, at most one project, and whether the post is on the author's timeline. One column each makes "at most one" true by construction.

| Fact | Who sets it | Who signs |
|---|---|---|
| Author, words, media, paid-partnership label | The author | The author, in the post, as today |
| Organisation, project, on the author's timeline | The author, when publishing or later | The author's signed request. The hub keeps the latest one |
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

`GET /posts/{id}` needs no signature today **[text]**. It must refuse posts that are on no public page before the first such post can exist.

Rejected: an extension in the signed post, which cannot be undone. Rejected: a separate signed statement for each attachment, which needs a new format and a revocation, and still leaves membership to the hub. Rejected: a table of placements, which would copy each post's place in the order.

## 4. Following

### Whom one can follow

People, verified organisations and public projects share one follow table and one limit of 5000. An organisation's id is its account id, and a project's id is also 16 random bytes **[code]**. Today `follow` checks standing, blocks and the limit, and does not check that the page exists **[code]**. It must ask a `ws-core` trait whether the page is public and of which kind it is, and record the kind with the follow. A page never changes its kind, so this copy cannot drift.

### Reading the feed

The feed today joins the followed accounts to an index of posts by account and publication sequence, in batches **[code]**. Two more partial indexes, by organisation and by project, allow these reads:

| Followed page | Reads |
|---|---|
| Person | Posts by the account that are on its timeline |
| Organisation | Posts by its account, and posts attached to it |
| Project | Posts in it |

Each read takes at most one batch, newest first. The hub merges them by sequence and drops repeats by post id. Any post among the newest n overall is among the newest n of each read that returns it, so the merge misses nothing. The cursor stays the sequence number, so a post reaches a person once, also across feed pages.

The hub then drops what the reader may not see: posts by an author with a block in either direction, also on a page they follow, and posts in a private project. The projects module owns whether a project is public and answers through a trait. As today, the hub reads another batch when too few posts remain.

The answer names the page that brought each post, such as "attached to Studio North". That is the hub's word, and the app shows the author beside it.

The README reports 80 to 88 ms for 5000 followed accounts with one read each **[text]**. If all 5000 were organisations, the reads would double. The step that adds them must measure this case, with the plan test in the posts module.

The explore sample must draw only from posts that show on a public page. Today it draws from all posts that are not deleted or withheld **[code]**.

Rejected: a row per follower and post, written at publication. It makes one post by a popular page cost as many writes as it has followers, and every attach, detach, block and unfollow would have to correct the copies.

### Counts

Followers of an organisation are counted for its members, and followers of a project for its members. The tests that keep counts private get a case for a stranger, a former member and a member.

## 5. Build steps

Each step is one pull request of at most about 600 lines with its tests. The sizes are estimates. The order is the order of merging.

Two switches keep the early steps safe on `main`. No organisation counts as verified until step 18, and voice publishing, attaching and following all refuse an unverified one. No project can be published until step 16.

| Step | What | Needs | Lines |
|---|---|---|---|
| 1 | Protocol text. Types and test vectors for the receiving key and the share | | 600 |
| 2 | Identity: account kind, the refusals for organisations, the trait that reserves, approves, revokes and ends. `AccountCount` counts people | 1 | 550 |
| 3 | Organisations: owner routes for keys, `ActsFor`, closing ends the account | 2 | 550 |
| 4 | Receiving keys and stored shares | 1, 3 | 500 |
| 5 | Media: grants, manifests, usage and upload target for an organisation | 3 | 400 |
| 6 | Moderation and notifications: statements, complaints and rows for an organisation | 3 | 500 |
| 7 | Comments and likes: who acts as the post's author, who sees counts | 3 | 350 |
| 8 | Posts in the voice: role check, `published_by`, member's erasure and export | 5, 6, 7 | 600 |
| 9 | Stories in the voice | 8 | 450 |
| 10 | Social: follow public pages only, the kind of page, follower count for members | 3 | 350 |
| 11 | Posts: the three columns, gated reads, attach and detach | 8 | 600 |
| 12 | Posts: the feed's new reads, the explore sample, the measurement | 10, 11 | 450 |
| 13 | Projects: publishing a project, its public page, who may post, following it | 10 | 500 |
| 14 | Posts and stories in a project | 9, 12, 13 | 500 |
| 15 | App: key setup, sharing, the prompts for a new member and for a rotation | 4 | 600 |
| 16 | App: project pages, attach, detach, follow. **Opens projects to users** | 14 | 600 |
| 17 | Organisations: website check and legal notice. The result is stored and not yet used | 3 | 500 |
| 18 | App: public page, verification, posting as the organisation. **Opens the voice to users** | 9, 12, 15, 16, 17 | 600 |
| 19 | Root key change and replacement, with the reader's prompt | 18 | 600 |
| 20 | An organisation's export | 18 | 400 |

If an app step grows past the limit, split it by screen.

Step 15 also depends on the app's flow for a second device and on accounts in native builds. Neither exists yet **[text]**. The plan asks for a short legal check of the legal notice and the website check before phase 4.

The plan also lets members draft posts together before verification. Drafts shared through the hub are not part of this design.

## 6. Questions for the owner

1. **May the voice launch before a root key can be replaced (step 19)?** Recommendation: yes. Until then the hub alone stops a former owner, and an organisation that loses its root key keeps its voice but cannot change its key.
2. **Should the code for the website check be the organisation's root key id?** Recommendation: yes. The site then lets anyone compare the key without the hub. A page would need its keys before it can go public.
3. **When an organisation's root key was replaced after a loss, must each follower accept the new one?** Recommendation: yes, with a plain message. Accepting silently would let a stolen hub replace any key.
4. **May an organisation comment?** Recommendation: not in version 1. The plan names posts and stories only, and an answer in the organisation's name can follow with the same key.
5. **When a member leaves, do their attached posts stay on the organisation's page?** Recommendation: yes, until the author or an admin detaches them. The plan says this for projects and is silent for organisations.
6. **Do members see who liked a post in the voice and who follows the organisation, or only the numbers?** Recommendation: only the numbers. Names would reach many people whom the follower did not choose.
7. **Does the member who published get the statement of reasons, and may they complain?** Recommendation: they get it. Owners and admins complain, because the post is the organisation's. Ask the lawyer.
8. **Who signs a project's story?** Recommendation: the member who posts it, or the organisation in its voice. Readers see that author's name beside the project's, as for a project's posts. The view count goes to that author. A project then needs no key.

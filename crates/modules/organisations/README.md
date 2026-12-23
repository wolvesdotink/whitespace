# ws-organisations

The organisations module: organisations, their members and invitations, in the Postgres schema `organisations`. An organisation is any company, studio, label, association or other group. Its page is private until it is verified by its website; before that only its members see it. It fetches from a website through `ws-fetch` alone. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core, and whether a block stands between two accounts through `BlockCheck` of ws-core.

The crate docs (`cargo doc -p ws-organisations --open`) hold the full rules. This file is the short version.

## Routes

Every route but the search is signed, and the account that acts or reads is always the signer. Every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /organisations` | The caller creates an organisation and becomes its owner. A retry with the same `creation_key` returns the existing one with the caller's current role and compares nothing of the body. A caller who is no longer a member gets 404 | 201 created, 200 already exists, 400, 401, 404, 409, 410, 413 |
| `GET /organisations/{id}` | One organisation the caller is a member of, or the public page of a verified one that no moderator removed and that has an owner whose account is open | 200, 400, 401, 404, 410, 413 |
| `PUT /organisations/{id}` | An owner changes the name and the description | 200, 400, 401, 403, 404, 409, 410, 413 |
| `DELETE /organisations/{id}` | An owner closes the organisation, for its other owners and members too. A non-member always gets 204, a member below owner 403 | 204, 400, 401, 403, 410, 413 |
| `GET /organisations/search` | The public pages whose name matches, in pages, for anyone with a reading pass | 200, 400, 401 |
| `GET /organisations` | The organisations the caller is a member of, newest membership first, in pages | 200, 400, 401, 410, 413 |
| `POST /organisations/{id}/invitations` | An admin or owner invites an account with a role up to their own. A repeat while the invitation is open returns it unchanged | 201 created, 200 already open, 400, 401, 403, 404, 409, 410, 413, 422 |
| `GET /organisations/{id}/invitations` | The open invitations of the organisation (admin or owner) | 200, 400, 401, 403, 404, 410, 413 |
| `DELETE /organisations/{id}/invitations/{invitation_id}` | The invited person declines, or an admin or owner withdraws. A non-member always gets 204, a member below admin 403 | 204, 400, 401, 403, 410, 413 |
| `GET /organisations/{id}/members` | The members of the organisation (any member) | 200, 400, 401, 404, 410, 413 |
| `GET /organisations/invitations` | The caller's own open invitations, in pages. Invitations whose inviter blocks the caller or vice versa are left out before the page is chosen, so neither a short page nor a cursor tells of one | 200, 400, 401, 410, 413 |
| `POST /organisations/{id}/invitations/{invitation_id}/accept` | The caller accepts an invitation and becomes a member. A repeat of an accept that already held answers 200 with the membership | 200, 400, 401, 404, 410, 413 |
| `PUT /organisations/{id}/members/{account}` | An admin or owner sets a member's role, or a member lowers their own. Setting the role they already have returns the membership unchanged | 200, 400, 401, 403, 404, 409, 410, 413, 422 |
| `DELETE /organisations/{id}/members/{account}` | An admin or owner removes a member. A non-member caller always gets 204, a member below admin 403 | 204, 400, 401, 403, 409, 410, 413 |
| `POST /organisations/{id}/leave` | The caller ends their own membership. A non-member gets 204 | 204, 400, 401, 403, 409, 410, 413 |
| `PUT /organisations/{id}/legal-notice` | An owner sets who answers for the organisation | 200, 400, 401, 403, 404, 410, 413 |
| `PUT /organisations/{id}/website` | An owner names the website and gets the code that proves it. The website it has already returns its code and changes nothing | 200, 400, 401, 403, 404, 410, 413 |
| `POST /organisations/{id}/website/check` | The hub fetches the code from the website and verifies the organisation if it is there (owner). A verified organisation is returned without a fetch | 200, 400, 401, 403, 404, 409, 410, 413, 422, 503 |
| `PUT /organisations/{id}/voice-key/approval` | An owner approves the next [voice key](#the-voice-key) | 200, 400, 401, 403, 404, 409, 410, 413 |
| `POST /organisations/{id}/voice-key/revocations` | An owner revokes a voice key that another one replaced. A repeat answers with the time of the first | 200, 400, 401, 403, 404, 409, 410, 413, 422 |

Rate limit classes of `ws-api`: `POST /organisations`, `PUT` and `DELETE /organisations/{id}`, `PUT .../legal-notice`, `PUT .../website` and both routes under `.../voice-key` are `organisation_write` (10 per account per 10 minutes). `POST .../website/check` is `website_check` (10 per account per 10 minutes), and the module starts at most one check a minute for one organisation, with the same 429 `rate_limited`. `POST .../invitations` (invite), `DELETE .../invitations/...` (decline or withdraw), `POST .../accept`, `PUT .../members/...` (set role), `DELETE .../members/...` (remove) and `POST .../leave` are `invitation_write` (60 per account per 10 minutes). The search is `profile_search`, one budget with the search for people, since the app asks both at once. All other reads are `account_read`. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `POST /organisations`: `{"name": "...", "description": "...", "creation_key": "<32 hex digits>"}`. A 201 also has `Location: /organisations/{id}`.
- `GET /organisations/{id}`: `{"id": "<32 hex digits>", "name": "...", "description": "...", "verified": true, "verified_at": <epoch>|null, "website": "https://example.org"|null, "legal_notice": {"entity", "address", "contact"}|null, "created_at": <epoch>, "role": "owner"}`. The public page leaves out `created_at` and `role`. While a moderator's decision removes the page, a member also gets `removed_by_cases`, the case ids; an owner reads the reasons in the statement of each case.
- `PUT /organisations/{id}`: `{"name": "...", "description": "...", "replaces": {"name": "...", "description": "..."}}`, the new words by the rules of a new organisation, and those the caller read. If neither pair stands, 409 `words_changed`. Answers as `GET /organisations/{id}`.
- `DELETE /organisations/{id}`: no body. Answers 204.
- `GET /organisations/search?q=<query>`: `{"organisations": [{"id", "name", "website"}], "next_cursor": "..."|null}`, with `cursor` and `limit` as below.
- `GET /organisations`: `{"organisations": [{"id": "...", "name": "...", "role": "..."}], "next_cursor": "..."|null}`. Pages take a `cursor` and a `limit` of 1 to 100, 50 by default. An entry whose caller is the last owner has `on_account_deletion` too: `closes` or `passes_to_admin`, what the deletion of the account would do now.
- `POST /organisations/{id}/invitations`: `{"account": "<32 hex digits>", "role": "member"|"editor"|"admin"|"owner"}`. Answers `{"id", "organisation", "name", "role", "invited_by"|null, "invited_at"}`.
- `GET /organisations/{id}/invitations`: `{"invitations": [{"id", "account", "role", "invited_by"|null, "invited_at"}], "next_cursor": "..."|null}`.
- `GET /organisations/{id}/members`: `{"members": [{"account", "role", "joined_at"}], "next_cursor": "..."|null}`.
- `GET /organisations/invitations`: `{"invitations": [{"id", "organisation", "name", "role", "invited_by"|null, "invited_at"}], "next_cursor": "..."|null}`.
- `POST /organisations/{id}/invitations/{invitation_id}/accept`: `{"organisation", "name", "role", "joined_at"}`.
- `PUT /organisations/{id}/members/{account}`: `{"role": "member"|"editor"|"admin"|"owner"}`. Answers `{"account", "role", "joined_at"}`.
- `DELETE /organisations/{id}/members/{account}`: no body. Answers 204.
- `POST /organisations/{id}/leave`: no body. Answers 204.
- `PUT /organisations/{id}/legal-notice`: `{"entity": "...", "address": "...", "contact": "..."}`, each 1 to 300 grapheme clusters with a letter or a digit; `entity` is one line, the others at most 6. Answers as `GET /organisations/{id}`.
- `PUT /organisations/{id}/website`: `{"website": "https://example.org"}`. Answers `{"website", "file": "https://example.org/.well-known/whitespace-verification.txt", "code": "<32 hex digits>"}`.
- `POST /organisations/{id}/website/check`: no body. Answers as `GET /organisations/{id}`.
- `PUT /organisations/{id}/voice-key/approval`: `{"key_id": "<64 hex digits>", "root_key": "<base64url>"}` for the first voice key, `{"key_id", "replaces": "<64 hex digits>"}` for a later one. Answers `{"expires_at": <epoch>}`.
- `POST /organisations/{id}/voice-key/revocations`: `{"revocation": "<base64url>"}`. Answers `{"recorded_at": <epoch>}`.

A `GET` with a body is refused (413). A deleted account gets 410 `account_deleted` on every route.

`src/error.rs` lists every error code.

## Who sees what

A member sees the organisations it belongs to, and every signed-in person the page of a verified one that no moderator removed and that has an owner whose account is open: name, description, website, legal notice and the time of the verification. For anyone else before that, after a removal, while no owner's account is open, and for an id that does not exist, the same 404 with the same body and headers, so the route tells nobody whether an unverified organisation exists. No count of members anywhere.

The members list is visible to every member. The invitations list is visible to admins and owners. A member below admin gets 403 `forbidden` on the invitations list, because the existing reads already tell them the organisation exists.

Someone who is neither a member nor invited gets the answer an organisation that does not exist gives, from every route but the page of a verified one, and never waits for an organisation's lock, which would tell of it by a late answer.

## Reports

Anyone can report a public page. The [moderation module](../moderation/README.md) asks for its words through `PublishedOrganisations` of ws-core, which `OrganisationRecords` implements, and keeps a copy with the case. A decision there can remove the page: then members alone read it, until a moderator reversed every decision that removed it. The moderation module learns the owners, whom it tells, and nothing of the other members.

## Roles

Stored as an integer: 0 = member, 1 = editor, 2 = admin, 3 = owner. Each includes the rights of the roles below it. An admin or owner may invite anyone with any role up to their own, and may set any role up to their own on a member whose current role is not above theirs. Only an owner may invite or change an owner. A member may lower their own role, and an owner only when another owner remains.

## Verification

1. An owner sets the legal notice and names the website, in any order. The hub draws a code for this organisation and this website.
2. The owner puts the code, and nothing else, into the file `/.well-known/whitespace-verification.txt` of the website. Spaces and line breaks around it do not count.
3. The owner asks for a check. The hub fetches the file through `ws-fetch`. If it holds the code, the organisation is verified and its page is public, unless a moderator removed it.

The hub opens no transaction and holds no lock while it fetches. Afterwards the caller must still be an owner, and the code still the current one. A failed check changes nothing and says what to correct: `website_unreachable`, `website_redirects`, `website_file_missing`, `website_file_too_large` or `website_file_wrong`. While a moderator's decision holds the website, a check that found the code is refused with `website_held` (409). `website_check_busy` (503) means that the hub has no slot free.

## The voice key

An organisation can speak with a key that its members share ([identity protocol](../../../docs/protocol/identity.md), section 20). The identity module holds the account and its keys. This module says who the owners are: it asks for each decision through `ws_core::OrganisationAccounts`, and answers `ws_core::ActsFor` with `Roles`. Refusals of the identity module go to the caller as they are, such as `voice_key_replaced`, `last_voice_key` and `device_too_new`.

- **Both routes refuse everybody with `voices_closed` until step 18 of [decision 0007](../../../docs/decisions/0007-organisation-voice.md).** They open where the state holds `ws_core::VoicesOpen`, which no hub installs. An organisation keeps its first root key, and no app can pass one on or replace it yet. Rejected: a setting in the environment, with which an operator could open what the other modules do not know yet.
- **An owner's device that signed in less than 14 days ago changes no voice key, closes no organisation, and neither makes someone an owner nor ends that role for anyone**, its own person included, as it cannot delete its owner's account. Without the last part, a thief would make an account of their own the owner, whose device is not new. Everything else an owner does stays open to it. This holds for every organisation, also one without a voice, for the owner to confirm. Rejected: only for those with a voice, with which a stolen recovery phrase closes all others at once.

## Storage

Six tables in the `organisations` schema: `organisations` with the id, name, description, creation time, legal notice, website, code, time of the last check and the cases that removed the page; `verified_websites` with the website, the one organisation it is verified for and the time; `held_websites` with the website, without a leading `www.`, and the case whose decision holds it; `creation_keys` with the account, the client key and the organisation it made, keyed by `(account, client_key)`; `members` with the organisation, account, role and join time; and `invitations` with the id, organisation, invited account, role, inviter account (nullable) and creation time, unique on `(organisation, account)`. An organisation holds at most 100 open invitations.

Locks are taken in this order: where an organisation may close or its voice key changes, its own account in the identity module, account standings (shared), organisation rows (`FOR UPDATE` to invite, to change or end a membership, to set the name and description, the legal notice, the website or a verification, to remove the page or lift that, to delete it, and to erase, `FOR SHARE` to accept, to report a public page and to act for the organisation), invitation rows, the table of held websites, rows of verified websites, and for a voice key or an end the hub clock. A check locks that table (`SHARE`) before it verifies, so it waits for a removal under way, which writes there. A write reads the caller's role after it holds the organisation's lock. An erasure takes organisation rows in ascending id order, so two never deadlock.

## Search

A page that everyone who is signed in can read is found by its name: every word of the query starts a word of the name, without regard to case, by the same rules as the [search for people](../profiles/README.md#search), which `ws-core` holds for both. An organisation without a page for them is never found. The search steps over one whose owners' accounts are all closed. The newest verification comes first. No answer says how many match.

The search first reads every name that matches through an index on the words of the names, then the verifications of those, and sorts them. So its work grows with the names that match, not with all organisations. Rejected: walking the verifications in order until a page is full, which Postgres chooses by itself and which reads all of them for a name that nobody has.

## Deleting an organisation

An owner closes the organisation at once and for good, and so does the erasure of the last owner's account when no admin follows: `store::close` ends its account in the identity module, also one it never had, which keeps the id for good and tells every module to erase what it holds under it. Whoever knows the id, 16 random bytes, can then read at `GET /identity/accounts/{account}/deletion` that it is gone. It deletes the row, and every other row of this module about the organisation goes with it, except the website that a removal of its page holds. What stays is outside this module: a [moderation case](../moderation/README.md) keeps the reported page with its legal notice, and its reporter still reads the id. The payments and costs modules hold nothing about an organisation; one that comes to hold a record that must stay has to refuse the deletion here. An owner reads the statement about a removed page, and contests it, only while the organisation exists.

## Deleted accounts

When an account is deleted, its memberships go. When the last owner goes, the longest-serving admin becomes the owner, and of two who joined at the same time the one with the smaller id. The new owner starts without the legal notice and the verification. An organisation with no admin either closes: its rows go. Then the invitations the account received go, and `invited_by` becomes null on those it sent: they belong to the organisation and stand. An invitation answers `invited_by: null` from the moment the hub deletes the inviter's account.

## Export

The `organisations` section of the account export lists the account's memberships (organisation id, name and role, and for an owner the website and the legal notice) and open invitations the account received (invitation id, organisation id and name, role, who invited or null, when). It leaves out the invitations that the account's own list leaves out.

## Decisions

- **The creation key is the caller and 16 client bytes.** Two callers cannot collide because the caller's account id is part of the key. The client draws the random part, so a retry after a lost answer uses the same key and gets the existing organisation. Rejected: a server-drawn key returned in a reservation step, which adds a round trip and a table for a problem the client can solve.
- **A repeat with the same key and another body answers 200 with the stored organisation and compares nothing.** The answer shows the stored name, so it claims nothing false. The role is the caller's current one, not the owner role the creation gave. A caller who left or was removed gets 404 `not_found`, the same answer a non-member gets on every other route: the creation key stays so an old retry does not create a second organisation. Rejected: a 409 for a body that differs, which needs the body's digest stored for a case only a broken client reaches. Rejected: deleting the creation key when a member leaves, which lets a lost retry create a second organisation nobody asked for.
- **An account creates no organisation while it owns 10 or more.** An owner can do everything for an organisation, and an organisation that loses its last owner closes. Ten is enough for a person with several businesses and low enough to bound the work of closing them all when the account goes. An owner's invitation or promotion, and the deletion handler, can take it above: the account agreed to be a member. Rejected: no limit, which lets one account create many organisations and fill the database.
- **Roles are integers.** 0 = member, 1 = editor, 2 = admin, 3 = owner, each including the rights below. A new role between two existing ones is a new integer, with one migration to shift the ones above it, or a new column. The alternative, a text column, needs no shift but costs a comparison on every read and write, and a text the code has never seen is a valid role. Rejected: an enum type, which needs a migration to add a variant and cannot change the order.
- **Rate limit class `organisation_write` with 10/600 for creating.** Creating an organisation inserts rows and locks the caller's standing, the same cost as a profile write. A class of its own so creating organisations does not stop the person from editing their profile. Rejected: sharing the class with invitations, which limits an admin who invites a team.
- **Rate limit class `invitation_write` with 60/600 for member writes.** Inviting, accepting, declining, withdrawing, setting a role, removing a member and leaving share one class. Each is one lock and one write, and 60 per 10 minutes is enough for an admin who invites a team and manages roles. Rejected: a class of its own for role changes and removal, which adds a budget for the same cost; sharing the class with organisation creation, which uses a budget of 10 and would stop the team from being invited.
- **One neutral answer for accounts that cannot be invited.** An account that does not exist, a deleted one, the caller itself, and an account that blocks the inviter or that the inviter blocks all get the same 422 `cannot_invite_account` with the same sentence, body and headers. The inviter learns nothing about the other account from the response. Rejected: a specific code for each cause, which leaks the other account's state.
- **The invite route checks the caller's right to invite before it checks the target's standing and blocks.** So only an admin or owner who may send this invitation reaches the neutral refusal. Rejected: checking the target first, which tells a stranger or a member whether two accounts block each other.
- **The block check runs inside the transaction, without locking.** A new block committed between the check and the invitation's commit can race through. The window is narrow and the invited person can decline. Rejected: locking the blocks inside the transaction, which would couple the two modules' lock orders and add waiting.
- **An invitation whose inviter leaves, is removed or is demoted stays.** It is the organisation's invitation. The inviter's later departure or demotion does not revoke it. When the inviter's account is erased, `invited_by` is set to null and the lists and export answer null. Rejected: revoking invitations above the sender's new role, which silently undoes the organisation's action.
- **100 open invitations per organisation.** Enough for a large team and low enough to bound the rows. Rejected: no limit, which lets one admin fill the table.
- **A member below admin gets 403 on the admin reads.** The module's existing reads already show a member that the organisation exists, so 404 would be a lie they see through. Rejected: 404, which is inconsistent with the 200 on `GET /organisations/{id}`.
- **Accept converges.** A repeat of an accept that already held answers 200 with the membership: the caller is a member, and the response says so. Rejected: a column on `members` that remembers the invitation, which is a second copy of what the membership already says.
- **The caller's invitation list leaves out blocked invitations.** An invitation whose inviter blocks the caller or vice versa does not show on the caller's list and cannot be accepted. The row stays and counts against the limit, and the organisation's own list shows it. Rejected: deleting on the block event, which is another coupling, and the organisation would learn of the block from the vanished invitation at once.
- **The export includes open invitations the account received.** The hub holds them about the account, so the export's rule (what the hub holds about the account) includes them. An invitation with a block between the account and its inviter is not among them, because beside the account's own list it would tell of the block. Rejected: leaving all of them out, which would miss data the account can see through the API; marking the hidden ones, which tells of the block outright.
- **A caller may step down but not promote themselves.** A self-change to a lower role is allowed, an equal role returns unchanged, a higher role is refused. An owner may step down only when another owner remains. Rejected: allowing self-promotion, which lets any admin become owner.
- **Removing a non-member, and leaving without being a member, answer 204.** A repeat converges, and a stranger gets 204 for every id. Rejected: 404, which tells whether the organisation or the target exists.
- **One index on the members holds the role.** `members (organisation, joined_at DESC, account DESC) INCLUDE (role)` serves the list and the look for owners. Rejected: a second index on the owners alone, 1 ms faster at 10,000 members and written on every role change.
- **The last owner gets 409 `last_owner`.** The same code for all three routes: set-role, remove and leave. An owner whose account the hub deleted does not count, also before the erasure ran: the erasure would then find no owner and could close the organisation with its members. The sentence says to make another member owner first. Rejected: separate codes per route, which adds codes for the same rule.
- **An invitation publishes `organisations.account_invited`** (`ws_core::AccountInvited`) in its transaction, with the organisation and the invited account. The [notifications module](../notifications/README.md) tells the account by it, once for each organisation, and asks `InvitationRecords` whether an invitation is still open. Rejected: an event for its end as well, which the outbox could deliver first.
- **A new legal notice does not end the verification.** The mark says that the website was verified, and the hub never checked the text of the notice. Rejected: ending it, which takes the page down over a corrected address and makes an owner leave an outdated one.
- **A new name does not end the verification either, for the owner to confirm.** The mark speaks of the website alone, and the public page says that nobody checked the name: an owner can choose any name before the first check too, and the same file would pass the next one. A name that misleads is for a report, whose case keeps the words it was made about. Rejected: ending the verification, which takes the page down over a corrected typo and stops nobody.
- **A change of the words names those it replaces.** So no owner undoes unseen what another one just wrote, and a repeat after a lost answer still succeeds. Rejected: the last one wins; a version number, one more column that says no more than the words do.
- **Any owner deletes the organisation, also while it has others, for the owner to confirm.** The plan gives each owner every right, closing included. Rejected: refusing while another owner remains, which the same owner gets around by removing the others first.
- **The search is unsigned and needs a reading pass.** The hub does not learn who searched, and a visitor finds no more than they can open. Rejected: signing it, which would link a person to what they look for; answering without a pass, which would list pages to people who may not read them.
- **A search does not look into the description.** A name beside its website is what a person can judge; a description could hold the names of others. Rejected: matching both.
- **The hub asks nothing back before a deletion.** The app has the person type the name. Rejected: the name in the request, which checks nothing that the signature of an owner does not; a waiting period, in which the address of a legal notice stays on the hub after its owner took it back.
- **A deletion takes the creation keys with it.** A creation request sent again after it makes a new organisation. Rejected: keeping the keys, which hold the id of an account beside an organisation that is gone.
- **The code sits in a file of a fixed path, and the whole file is the code.** A site that repeats the path of a request, or shows texts of its visitors, then proves nothing. Rejected: a path that holds the code; looking for the code anywhere in the answer.
- **The code is random and stored with one organisation and one website.** Whoever reads the file learns nothing they can use: the hub compares a file only with the code of the organisation that asks. A new website gets a new code. Rejected: a code derived from the ids with a key, which is one more key to keep.
- **A website is verified for one organisation, and the newest proof wins.** Any number may name a website, and no answer tells one of another. When a second one proves it, the first loses its verification: the file shows who controls the website now. Rejected: refusing the second, which lets the former holder of a domain keep the new one out; verifying both, which leaves two pages with the same mark.
- **A redirect proves nothing, also one to the same domain.** The owner names the website that serves the file itself. Rejected: following it, which would read the code from a site the owner did not name.
- **One code, `website_unreachable`, for every failure on the way to the website.** A name that leads into the hub's network answers like one that does not exist. The sentence lists what a website needs. Rejected: a code for each cause, which tells a stranger how a name looks from inside.
- **One check a minute for one organisation, counted from the start of the last one,** also after a change of website, on top of the budget per account. An owner with many accounts gets no more through one organisation. Rejected: a limit per website, which lets a stranger who names the website keep its owner from checking.
- **A check of a verified organisation fetches nothing.** A repeat after a lost answer converges. Rejected: fetching again, where an outage of the website would have to end the verification or mean nothing.
- **An admin who follows the last owner starts without the legal notice and the verification.** The notice can hold the name and address of a person whose account is gone, and the new owner vouched for neither. The website and its code stay, so a new notice and a check bring the page back, unless a moderator removed it. Rejected: keeping both, which shows a deleted person's address on a public page.
- **Only an owner's export holds the website and the legal notice.** An owner answers for them, and a sole trader's notice is the owner's own data. Rejected: every member's export, which puts that address into the files of others; leaving them out, which would miss data about the owner.
- **The module takes its way to a website as a value (`Organisations::with_reader`).** `ws-fetch` allows no test network from outside. Rejected: a setting that lets the hub fetch from a loopback address.
- **A removal stands on the organisation's own row, one entry per case.** So no change of the words, the website, the proof or the owners ends it, and lifting one leaves another. Rejected: a mark on the verified website, which a new proof replaces; one case id, with which the reversal of the second decision would show what the first removed.
- **A removed page stays verified for its members.** The website still proves what it proved, and a check changes nothing. Rejected: ending the verification, which a reversal would have to bring back.
- **Any member sees that the page was removed, an owner why.** Rejected: telling owners alone, which leaves the others with a page that only looks public.
- **While no owner's account is open, the page is its members' alone, for the owner to confirm.** An account is open when it is neither deleted nor closed by a moderator. Nobody could correct such a page, answer for its legal notice or take it down. Nothing is stored, so a reversal brings the page back as it was, and members go on as before. Rejected: making an admin the owner or closing the organisation, as after a deletion, neither of which a reversal could undo; leaving the page up, with which a closed account goes on speaking. The cost: nobody tells the members, and a moderator reads such a page as shown.
- **A removed page holds its website, also when its organisation is deleted.** The decision writes down the website the page was reported with and the one it has, and only its reversal frees them, so an owner gets the page back neither with a new organisation nor by deleting this one before or after the decision. The website with and without `www.` is one. Another subdomain is not held: to tell which names share an owner takes the public suffix list, and without it a hold would close every shop of a shared host. Rejected: freeing the website with the organisation, which makes the deletion the way round the removal; and a hold on the owner's account, which a second account escapes. The cost, for the owner of the platform to confirm: whoever buys the domain later cannot use it here until a moderator reverses the decision, and once the organisation is deleted nobody can contest it on the platform.
- **Only whoever proved the website learns that it is held.** The check says so after it found the code. Rejected: refusing when the website is named, which tells every stranger who types it.

## Not here yet

- **Verification by a DNS record.** It needs a resolver that reads TXT records, with bounds on time, size and requests like those of `ws-fetch`, which asks the system for addresses only.
- **A later check from time to time.** Without it, an organisation whose domain passes to somebody else keeps the page and the mark until the new holder verifies an organisation of their own for the website, or its owner names another. It needs a task in the worker, a rule for how many failures over how many days end a verification, and a message to the owners before.
- **A message to the owners when another organisation takes over the website,** one to the others when an owner deletes the organisation, and a way to take a page off the public without naming another website.

Also: a member's title; hiding a membership; a picture, links or a handle; the member list on the public page; posts and stories in the organisation's voice; attaching posts; following; projects; money; invitations by link or by email; a notification of a removal.

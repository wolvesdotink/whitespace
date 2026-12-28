# ws-messaging

The messaging module: MLS key packages, the commits and messages of each group and the queue of each device, in the Postgres schema `messaging`. It is build steps 3 and 5 of the messaging protocol (section 19 of `docs/protocol/messaging.md`). A device publishes key packages, and another account's device fetches them to start a conversation. It creates a group and changes it by commits. The hub checks each commit, takes one per epoch, and puts it and its welcome into the queues of the devices, which read and acknowledge them. A device sends encrypted messages, which go the same way.

The module uses `ws-mls` to check key packages and to decide what a group takes. It depends on no other module crate and reads no other module's tables. It asks for the standing of an account through `AccountStanding` of ws-core, for a block through `BlockCheck`, for device keys through `KeyDirectory`, and for the tag on a message through `MessageTagger`: the franking key stays in the hub binary. It asks who belongs to the thread of a collaboration through `CollaborationRequests`. It implements `Conversations` of ws-core, by which the moderation module asks whether an account is in a conversation it reports from, the media module whether a device can send into one and whether it goes on, and the collaborations module which group carries a thread.

## Routes

Every route is signed. Every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `POST /messaging/key-packages` | Publishes a batch for the calling device, all or nothing. Publishing a batch again changes nothing and answers as the first time | 200, 400, 401, 409, 410, 413, 422, 429 |
| `GET /messaging/key-packages/{account}` | Hands out one key package per device of the account, to another account at most two of each device a day | 200, 400, 401, 410, 413, 429 |
| `GET /messaging/key-packages` | The caller's stock: how many regular packages each of its devices has, and whether a last-resort one is there | 200, 400, 401, 410, 413, 429 |
| `DELETE /messaging/key-packages` | Deletes the calling device's packages: the ids in the body, at most 100, or all of them without a body | 204, 400, 401, 410, 413, 429 |
| `POST /messaging/groups` | Creates a group from its epoch 0, its first commit and the welcome, all or nothing | 201, 400, 401, 403, 409, 410, 413, 422, 429 |
| `POST /messaging/groups/{group}/commits` | Takes a commit with its welcome as the step to the next epoch | 200, 400, 401, 403, 409, 410, 413, 422, 429 |
| `POST /messaging/groups/{group}/messages` | Takes an application message of the current epoch for every other device in the group | 204, 400, 401, 403, 409, 410, 413, 429 |
| `POST /messaging/groups/{group}/leave` | Takes the proposals by which the caller's account leaves, one for each of its leaves | 204, 400, 401, 403, 409, 410, 413, 422, 429 |
| `POST /messaging/groups/{group}/lost` | The calling device cannot go on in the group and waits to be added again | 204, 400, 401, 403, 410, 413, 429 |
| `POST /messaging/groups/{group}/followed` | The calling device goes on in a group that replaces this one | 204, 400, 401, 403, 410, 413, 429 |
| `GET /messaging/queue` | The oldest entries of the calling device's queue, at most 100 and about 2 MiB, the groups in which it fell behind, and the devices that wait in its groups | 200, 400, 401, 410, 413, 429 |
| `GET /messaging/queue/{number}/tree` | The ratchet tree for the welcome with this number in the calling device's queue | 200, 400, 401, 404, 410, 413, 429 |
| `DELETE /messaging/queue/{number}` | Deletes the entries of the calling device's queue up to and including this number | 204, 400, 401, 410, 413, 429 |

Publishing and deleting key packages have the rate limit class `key_package_publish`, the fetch has `key_package_fetch`, the count `account_read`, a new group `group_create`, a commit and a leave `group_commit`, a message `message_send`, and the three queue routes, `lost` and `followed` `message_queue`. No route names another device's queue: the device is the one that signed the request.

A creation or a commit whose answer was lost is sent again as it was. The hub answers `epoch_conflict`, and the device finds its own commit in its queue if the first one counted (section 8.2). It answers so before it judges the packages and accounts of a repeated creation, which may have expired or gone since. It keeps nothing of a creation by which it could give the first answer again. A leave sent again answers `not_a_member` if the first one counted.

A message whose answer was lost is encrypted again, so the hub cannot tell it from a new one. Each device gets both and drops the second by its message id (section 9.1). The repeat costs one more stored message, an entry in each queue and a request of the sender's budget.

## Problem codes

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The body, an id or the path does not parse, the batch is empty, a query is there, a delete names more than 100 ids, or an MLS message is not what the route takes |
| `batch_too_large` | 400 | More than 20 key packages in one request |
| `device_package_limit_reached` | 409 | The device would hold more than 100 regular packages |
| `too_many_devices` | 409 | Ten other devices of the account hold packages |
| `account_deleted` | 410 | The hub deleted the caller's account |
| `invalid_key_package` | 422 | A package failed a check. The detail says which package and why, and `pointer` names the entry, such as `/key_packages/3`. Also when the device key was revoked while the request ran; then there is no `pointer` |
| `not_reachable` | 403 | A block lies between two accounts that the commit would bring together, or between the two of the direct chat that a message is for, or the hub knows no such account, or deleted or closed it. `accounts` names every account that this holds of, but one alone for a block, and nothing says why |
| `welcome_not_found` | 404 | No welcome with this number waits in the queue: the device acknowledged it, or a later commit overtook it. The device reads its queue again |
| `direct_chat_full` | 409 | The commit brings a third account into a group created with two |
| `not_founder` | 403 | The commit adds an account to a group, or removes a device that could stay, and the caller is not the account that created the group |
| `account_left` | 409 | The commit brings back an account that left. `accounts` names every such account |
| `thread_exists` | 409 | The creation names a request whose thread has a group. The device waits for its welcome |
| `already_replaced` | 409 | Another group replaces the same one and leaves out the same account, or nobody like this one. The device waits for its welcome |
| `thread_closed` | 403 | A message in the thread of a collaboration, or the creation of one, while its people cannot write to each other. It names no reason |
| `fell_behind` | 409 | The device sends a message to a group of which it missed entries, and among them may be the notice of a revoked device. It asks with `lost`, and another member adds it again |
| `rate_limited` | 429 | The device asks with `lost` for the second time on a day, after somebody added it. Also the limits of a fetch and of the classes above |

A route that takes MLS messages also answers with the codes of `ws_mls::HubError::code`: 400 for `malformed` and `over_limit`, 403 for `not_a_member`, also when there is no such group, 409 for `epoch_conflict`, `stale_epoch`, `future_epoch` and `group_full`, and 422 for the rest.

## Who changes a group

The account that creates a group of more than two is its founder, and alone brings accounts in and takes them out (protocol sections 7.4 and 7.6). Every member does what has to be done, also after the founder left: removes a device that is revoked, whose account left, was deleted or closed, or that comes back with a new leaf, and adds and removes devices of its own account. `founder.rs` holds the rule. It runs in the transaction of the commit, by what the directory and the standings say then.

`messaging.former` keeps, for as long as the group exists, which accounts left, so that nobody brings them back, and which went because their last device was revoked or the hub closed them, so that any member may. An account that the founder took out has no row there. One whose devices are all revoked or whose account is closed gets its row from the founder's commit too, since the hub cannot tell why the commit removes them (protocol section 7.6).

The founder's rule comes before the blocks, so a member that may bring nobody in learns nothing about them. An account that comes back is not held against the blocks made since (protocol section 7.2).

A welcome in the queue says whether its group is one, and who founded it.

## The thread of a collaboration

A creation with `thread`, the id of an accepted request to work together, makes the group of its thread (protocol section 7.9). The column `groups.thread` is unique and stands nowhere else, so of two creations at once one wins. Such a group has neither a founder nor the two accounts of a direct chat. The [collaborations module](../collaborations/README.md#the-message-thread) says who belongs to it and whether it is open. This module keeps no copy: it asks in the transaction of each creation, commit and message, after the row of the group is locked. `founder.rs` holds this rule beside the founder's. A welcome says `thread` instead of a founder.

Whoever belongs to it no more is taken out by `threads.rs`: memberships and waiting entries go, and the notice of a deleted account goes to the others and to the devices taken out. It runs after each of these events:

| Event | When |
| --- | --- |
| `organisations.member_changed` | Somebody leaves an organisation, is removed, gets a lower role or begins to hide the membership |
| `collaborations.thread_people_changed` | An organisation takes a member out, a member who hides the membership takes part no more, or a side is deleted, which an organisation is with its account |
| `moderation.account_suspended` | A moderator closes an account |

The deletion of an account needs none of them: its handler takes the account out of every group. If an event is lost, nobody who stopped belonging gets a message even so, because each message asks the list. What is late is the notice, and with it the commit that removes the leaves. The task `settle_threads` compares every thread with its list once an hour and does the same. A second run finds nobody.

## Which packages count

A package is usable when it is not consumed, not expired, and of a device whose key the directory knows and has not revoked. Only usable packages are handed out, counted and held against a limit. The condition stands once in `store.rs`, in `usable!`.

A publish deletes the account's rows that are not usable, except those of the packages it repeats. Rows of an account that never publishes again stay until they are deleted with the account; a periodic job that removes them is not built.

A package expires 7 days after its publication, a last-resort package one year after, or when its own leaf's lifetime ends if that is sooner.

## The last-resort package

The publish request marks it. A device has at most one, and a new one replaces the old. The hub hands it out when no regular package of the device is left, and does not consume it.

## The limit of a fetch

An account gets at most two packages of each device of another account per day of the hub clock, the last-resort package included (section 6.4). A device above the limit is left out of the answer. If that leaves none, the answer is 429 `rate_limited` with the seconds until the next day in `Retry-After`. So a caller compares the devices in the answer with those the directory lists before it creates a group. A count goes up only for a device with a usable package. Fetches for the own account do not count: a new device needs one package for each conversation, and somebody who drains their own devices harms only themselves. Rejected: one limit for everybody, with which a second conversation a day uses up what a person's other devices may give.

A device that joins or returns to several conversations of the same two accounts gets no exception yet (section 17, question 13).

## A replacement group

A creation with `replaces` takes the place of a group that cannot go on (section 8.10 of the protocol, `replacements.rs`). It reads what the old group is from its row and not from the request: the two of a direct chat, the founder or the request of a thread. Who left and who may still come back goes into `messaging.former` of the new group, so `founder.rs` applies the same rules there. The account left out has no row, as one that the founder took out, unless it left by itself.

`groups.replaces` holds the ids of the groups before it, the one it replaces first, at most 100. They stay after those groups are gone. `left_out` goes when the account is deleted, and `leaves_out` keeps that there was one, so that a second replacement with nobody left out is still a different one. The id of the new group still depends on that account (section 8.10 of the protocol), so somebody who has both ids can test whether it was a given one.

The groups that replace the group of a thread carry its request too. A creation with `thread` is refused while any of them exists, and the collaborations module hears of the last one.

The account left out gets the notice `replaced` in the old group. No route tells who started the replacement or its id.

The device that starts a replacement goes on there at once, and every other says so with `followed`. Its membership of the old group is then marked `followed`. It gets nothing of that group, cannot send, commit or wait there, and does not keep it: once every device in it is revoked, left or is marked, the group goes with its state. The mark goes if a commit adds the device again.

A leave is for the whole conversation unless the request says `only_this_group` (`leave_all`). The conversation is every group before the one that is left, and every one that replaces it or one of those. In each the devices of the account count as leaving, whatever they did there: went on, were revoked, or never heard of a replacement. An account without a device in one of them counts there as one that left. So nobody adds it to any of them or starts another replacement with it, and a group in which it was the last goes. In the groups other than the one that is left, no other device hears of it, because no proposal is there.

Decision: the request says how far a leave goes, and the app knows it from what the person chose. Rejected: to read it from the marks of the devices. The hub cannot tell a person who declines a replacement from one who wants to be left alone, nor a tablet in a drawer from one that is in use. Rejected: to keep every leave with its group. The old group stays while the account left out is in it, and whoever is there could bring back somebody who left the new one, as an old member and so past a block.

The devices of the account left out follow nothing, so the old group stays while one of them is in it.

`Conversations` answers across a replacement. Whoever is in a group can report from every group in its `replaces`, and an attachment of one of those is kept while the group exists, also after the old one is gone.

## Lock order of the key packages

Each route is one transaction. It takes its locks in this order:

1. Account standing, shared, through `AccountStanding::lock_standing`: the caller's, and on a fetch the target's in the same call.
2. Publish: the caller's device key, shared, through `KeyDirectory::lock_device_key`. A revocation waits until the publish commits.
3. Publish and delete: an advisory transaction lock keyed by the account, so these run one after the other for one account.
4. A fetch from another account: the counts of section "The limit of a fetch", in the order of their ids. It waits here for another fetch of the same account for the same device. The hourly task deletes counts of past days and skips those a fetch holds, so it waits for none.
5. Key package rows. A fetch skips rows that another transaction holds, so it waits for no row.

The count takes only the first. The erasure takes only rows, after the deletion of the account committed.

## Lock order of groups and queues

A creation, a commit or a leave loads the stored group, parses it and checks what came before it begins its transaction, on threads that answer no request. The transaction parses nothing. It takes its locks in this order:

1. Account standing, shared: the caller's and that of each account the commit adds a device of, in one call.
2. Device keys, shared: the caller's and each added one.
3. The row of the group. A commit or a leave whose group was written since it loaded it ends here with `epoch_conflict`. A replacement takes the row of the old group, and then writes its own, which nobody else can wait for. A leave of a whole conversation takes the rows of all its groups in the order of the ids, its own among them.
4. Queues: it inserts the missing ones in the order of the device key ids, then locks those of all members, of the members of the group that a creation replaces or of the other groups that a leave is for, and of the added devices, in that order.
5. The memberships of the devices the commit adds or removes, and of each device that gets or loses an entry: only who holds the row of its queue moves the count of what waits in it. Before step 4 the founder's rule reads and writes the former accounts of the group, under the row of the group alone. A leave does the same with the rows of its account, under the rows of all groups that it is for.
6. Entries and messages, the messages in the order of their ids.
7. The hub clock, for the time of the entries.

A message takes the same steps with its caller alone. After step 3 it reads the epoch and the members, never the state, checks the message and, in a direct chat, looks for a block and for a closed account. Step 5 counts the entry, or marks the device for which the group has no room left. The check of a message parses a frame of at most 256 KiB, before a queue is locked.

An acknowledgement takes step 1 for its own account, the queues of all devices of the account in the order of step 4, and then steps 5 and 6. With its own queue alone it could wait in a circle with the acknowledgement of another device of the account, as both write the same memberships. The expiry takes one device's queue per transaction, then steps 5 and 6.

The transaction that settles a thread takes the row of the group, the queues of its members in the order of step 4, and step 6. It reads the list after the row of the group, without a lock: a change of the list that commits later has its own event.

The handlers of a deletion and of a revocation run after it committed. They take one group per transaction, from step 3 on, and then each queue that ends, alone, with step 6. They read no state of a group. The handler of a revocation takes step 1 first and stops for a deleted account, which the other handler takes care of.

- **Two commits, two leaves, or one of each.** The second waits for the row of the group and finds another revision. A leave keeps the epoch, so the epoch alone would let a commit undo it.
- **A message and a commit or a leave.** The row of the group orders them. A message that comes second finds the next epoch, or that its account left or its device was removed. So a queue never holds a message after the commit that ended its epoch.
- **Two messages.** The row of the group orders them too, so every queue has them in the same order. Rejected: a shared lock, with which a flood of messages can keep the commit that removes its sender waiting. Each waits with a connection to the database, so a process works on three messages at once and lets the others wait without one: a flood into one group leaves the rest of the hub its connections.
- **A commit and a block.** The check for blocks runs in the transaction of the commit and locks nothing. It either sees the block and refuses, or the commit came first, and a later block changes nothing for a member (section 7.2). A message in a direct chat runs the same check. The block reads nothing here, so no third outcome exists.
- **A commit and the deletion of an account in it, or the revocation of a device.** The deletion waits for step 1 and the revocation for step 2. After either, a commit that the account or the device sends, or that adds it, is refused. So when a handler runs, no commit can bring the account or the device back, and it finds every group that has it.
- **A handler and a commit that removes the account.** The first to get the row of the group goes first. If that is the commit, the handler finds nobody to take off and sends no notice. Two members who both remove the account are two commits.
- **A deletion and a replacement of a group that has the account.** The replacement copies the ids of accounts that it does not lock. The handler waits for the row of the old group, and looks for groups again until it finds none, so it finds the new one. Rejected: locking every account of the old group, which has to be read before the lock and can change until then.
- **Two replacements of one group.** The second waits for the row of the old group and sees the first.
- **A leave of a conversation and what brings the account into another group of it.** The leave waits for the row of that group, or for the one that the new group replaces, and then reads the groups again. If the other came first, the account leaves there too, and otherwise it is refused.
- **A handler that runs twice, or both handlers.** The second finds the device taken off the group already. A notice goes out in the transaction that takes it off, and only then.

## What the tables tell

Somebody who reads the database sees which device of which account is in which group, which two accounts share a direct chat, who founded a group and who left it, which group carries the thread of which collaboration, which group replaces which, without which account and since which day, which device went on in one, the epoch of a group, and for each queue what waits in it, for which group, how large it is and when the hub received it. A commit names its sender in clear, and the row of a message its account and device. This is what section 3 of the protocol admits. The tag of a message adds nothing for a reader without the franking key: it looks like random bytes, and it is the same for every device that gets the message. No table says when a device fetched or acknowledged.

A welcome holds the tree of its epoch, at most 2 MiB and measured at 1.5 MB for 100 members, which names every account in the group.

A message goes with the last entry that points to it: when every device acknowledged it, after 30 days, or, for a welcome, when a later commit overtakes it. What remains of a queue is how many entries it ever had, because its numbers must not start again.

A message asks `ws_core::MessagePushes` to wake the devices whose account chose that, before the hub clock is read, and a read of the queue tells it that the device looked. The [notifications module](../notifications/README.md#messages-a-push-when-somebody-writes) says what it notes and whom it leaves out. Commits, leaves, welcomes and notices ask for nothing.

## A full queue

Each group has room for 10,000 entries or 50 MiB of their data in the queue of a device (section 13.2). Every kind of entry counts. A message, a commit or a leave that does not fit is dropped for that device only, and the device falls behind in the group: the next read of its queue names the group. Entries of its other groups go in as before, and no sum over all groups stops them. The answer to the sender is the same.

Three things always get in, because nothing later would make up for them: a welcome, which is the way back into a group, a notice, without which the device would go on writing to somebody who still holds the keys, and the commit that removes the device, whose membership is gone and cannot carry the mark. What can pile up this way is one welcome for each group, one notice for each device or account that ends, and one commit for each removal, all bounded by the rate limits of the requests that cause them.

One member can still use up the room of a group on purpose, and offline devices then fall behind in that group. Section 17, question 12, of the protocol says what this costs the hub in storage. The bound on that is in the hub's rate limiter: `WS_API_RATE_LIMIT_MESSAGING_KIB` in the root README.

A device that a commit removes keeps what waits for it, and if a later commit adds it again, that counts from the start. Adding and removing it over and over makes no room.

## A device that waits to be added again

A device that fell behind, or that refused a commit or a welcome, asks with `lost` (section 7.7 of the protocol, `lost.rs`). Its membership is then marked `waits`, and each read of a queue names it to the devices that can commit in the group, until a commit adds or removes it. A device of a closed account is not named. The membership also keeps the day on which the device asked last, because it can ask once a day in a group. So the table tells when that was.

While a welcome for the group lies in the queue of the device, `lost` changes nothing. A device acknowledges a welcome that it refuses before it asks.

`lost` takes steps 1 to 3 of the lock order, the queue of the device, and steps 5 and 6. It reads the hub clock without storing it, as the limit of a fetch does. `followed` takes steps 1 to 6: it can delete the memberships of others with the group, so it holds their queues.

## Who learns what

A fetch answers the same status, body and headers when either side blocks the other, when the account is deleted, closed or never existed, and when it has no packages. All of these run the same statements, but the time of an answer can still show that an account behind a block has rows here, because the hub reads its devices either way.

The hub stores that a package was consumed, not who fetched it. For the limit it keeps a count under a hash of the fetching account, the device and the day. The hash only keeps the ids out of plain sight: somebody who reads the database can try every account with every device and learn who fetched whose packages that day. The hourly task deletes the counts of past days.

## Revocation and deletion

Revoking a device deletes nothing here. From then on its packages are not handed out or counted, and the account's next publish deletes them. A fetch that is running when the revocation commits can still hand one out. The handler of the revocation puts a notice into the queues of the other members of the device's groups, marks its membership and removes its queue.

When an account is deleted, the handler of the deletion event removes its key packages, its memberships and its queues, takes it out of the two of a direct chat, of the founders, of the former accounts and of those left out, and puts a notice into the queues of the other members. What still names the account then is the stored state of each group, until a member commits its removal, and what waits in other devices' queues: the notice, messages it sent, commits that add it or that it sent, and the trees of welcomes.

A group in which no device is left that can commit, because each is revoked, goes on in a replacement or its account left, goes with its state. Entries of it that wait in the queue of a former member stay their 30 days. A device that fell behind still counts, so a group of such devices stays with every name in its state (section 17, question 11).

## Export

The `messaging` section of the account export lists each group that has a device of the account, revoked ones included: the group id, the key ids of these devices, whether the account founded it, the request whose thread it carries, and the other accounts, without deleted ones. A group that the account left, or in which it lost its last device, stands there without a device and without other accounts. It names no other account in a group where each of these devices is revoked, fell behind or goes on in a replacement, because the person can no longer see who joins it. Then it lists each group that was started again without the account, as a record `left_out` with the id of the old group and the day, for as long as the new group exists. It says neither who started it nor its id, and the new group is not in the list above, also if the account had left the old one. Another account that left the old group or did not come into the new one yet reads the id of a group in which it never was. It leaves out key packages, which are public keys for others to fetch, the state of the groups, and the queues, whose entries are encrypted for the device that fetches them.

## Decisions

- **A notice of a revocation is plain and names the device key.** Section 5.5 of the protocol says why, and rejects the signed answer in the queue.
- **A notice holds the id it is about as its data.** Rejected: columns for an account and a device, which are empty for every other kind of entry.
- **The membership of a revoked device stays, marked, until a commit removes its leaf.** If the account is deleted next, the directory answers nothing about the key, and only the notice of the deletion lets the members remove the leaf. Rejected: removing the membership, after which the deletion finds no group to tell.
- **The list of a thread is asked for each time.** Rejected: a copy of it beside the group, which events keep up to date. After a lost event somebody who left an organisation would go on reading.
- **Every member's device brings in who is on the list.** Rejected: the creator alone, as in other groups. Nobody new would come in once the creator left the organisation.
- **A leave goes to every other device in the group, also of accounts that left before.** A commit names the proposals it carries out by their hash, so whoever processes it needs them all. Rejected: leaving out accounts that left, which then could not process the commit that removes them.
- **A device that did not fetch a notice for 30 days fell behind in the group.** Rejected: dropping the notice in silence, which leaves the device sending to a revoked one.
- **The stored group is a column of its row, kept out of line.** It is about 1.5 MB at 100 members, and Postgres reads such a column only for a statement that names it. Only the load of a commit does; the queue routes do not touch the table. Rejected: a table of its own, which is the same storage and one more join, and object storage, which cannot change in the transaction that takes the commit.
- **A commit is checked without a lock and stored only if the group is still at the revision it was checked at.** The loser of two commits did its work for nothing. Rejected: parsing under the lock of the group, which makes each queue the commit touches wait for a check of tens of milliseconds.
- **The table keeps the day of a replacement that leaves somebody out, for their export.** Rejected: the second, which would tell a reader of the database more than the person needs.
- **The limit counts for each group in the queue of a device.** The count stands in the membership. Rejected: one limit for the whole queue, with which a hostile member of one group made a device lose its direct chats, and such a limit on top of this one, which opens the same hole again. Section 17, question 12, of the protocol weighs the numbers and two other rules.
- **What waits is counted as it comes and goes.** Rejected: counting the entries, up to 10,000 for each of 100 devices with every message.
- **The bytes an account sends are counted in memory, by the hub's limiter.** A restart forgets them, as with every other budget. Rejected: a sum for each account in the database, which would tell its reader who writes how much.
- **One account sends 60 messages a minute to one group and 300 to all.** The hub's limiter keeps a second budget, a fifth of the account's, for the group in the path. Rejected: a column with the time of the last message, which would tell a reader of the database when each member last wrote.
- **A message gets its tag in the statement that sets its time.** So the tag covers the time the device reads, and a message without a tag is never committed. Rejected: the time read first and the tag stored with the message, which holds the hub clock while the entries are written.
- **An entry does not repeat the epoch and the commitment the tag covers.** The hub took the message only with the epoch of the group, and both stand in the message in clear. Rejected: a copy beside it, which could differ from what the device decrypts.
- **A message from before the tags has none, and its entry says so by leaving `tag` out.** No app sent messages then. Rejected: tagging it at the upgrade, code that would run once and for nobody.
- **What several devices get is stored once, and each queue points to it.** Rejected: a copy for each device, which writes a commit of 1 MiB up to 100 times.
- **The tree of an epoch is a column of the welcome that leads to it.** So it is there as long as a device can need it, and goes with the last such device. Rejected: a table of trees by group and epoch, with a rule of its own for when a tree goes.
- **The tree travels in JSON as base64url, as every MLS message here.** At 100 leaves it is about 2 MB instead of 1.5, once for each group a device joins. Rejected: the bare bytes, which need a new kind of answer in the client.
- **An acknowledgement covers every entry up to its number.** A device processes its queue in order, so it never has a gap to report. Rejected: a list of numbers, which leaves holes the hub has to keep.
- **A device falls behind in one group, not as a whole.** The mark sits with its membership, stays until a commit adds the device again, and stops the entries of that group, which it could not decrypt. Rejected: a mark that the next fetch clears, which a lost answer would lose.
- **A device that a commit removes and adds again gets the welcome alone.** Rejected: the commit as well, which it cannot process.
- **The limits of 10 commits a minute and of the queue count by account.** Section 13.1 says per group and per device. The hub's limiter counts by account, and this is the stricter reading. Rejected: the budget for one group that messages have. A person rarely changes several groups in one minute.
- **An epoch 0 may be as large as a key package.** Its group info and its tree hold one leaf each. Rejected: the 256 KiB of the other MLS messages, which no group of one needs.
- **The counts of fetches are rows in the database.** Rejected: counts in memory, which each process of the hub would keep for itself and lose at a restart.
- **A count stands under a hash without a key.** Rejected: the two ids in clear, which show at a glance who wants to talk to whom, and a hash with the franking key, which section 12.2 of the protocol keeps for the tags.
- **The limit counts by calendar day of the hub clock.** An account can so get four packages around midnight, and 16 in the 7 days a package lives. Rejected: the time of each fetch, which the table would then show.
- **The publish limit is 100 requests an hour per account.** Section 13.1 of the protocol says per device. The hub's limiter counts by account, and one budget for at most ten devices is the stricter reading. Rejected: a second limiter keyed by device.
- **Capabilities must equal those of `ws_mls::capabilities`.** Rejected: accepting a superset, which lets a package advertise extensions and proposals the rule exists to keep out.
- **One answer for every kind of "nothing there".** Rejected: 404 for a missing account, which tells the caller whether an account exists.
- **A publish cleans up, not a fetch.** Rejected: deleting in the fetch, which makes a stranger's request wait for the owner's rows.
- **The id of a used package stays until the package expires, without its bytes.** A device whose publish got no answer repeats it, and another device of the account may have published in between. The hub then still knows which packages it handed out. Rejected: deleting used rows at the next publish, which hands such a package out twice; the second person who used it could not start a conversation with it.
- **The id is the first 16 bytes of the BLAKE3 hash of the package.** The same bytes have the same id, so a repeat finds its row. Rejected: a random id, which needs a second key to find a repeat.

## Not here yet

- The same package again for the same account and group (section 6.2). Until then an answer that got lost uses up one of the two packages of the day.
- The exception to the limit of a fetch for a device that joins or returns to a conversation (section 17, question 13).
- The setting of who may start a conversation (section 7.2).
- The report of a group's name. Its founder can put anything into it, and a person who objects can only report the messages of the group or leave it (section 12.3 of the protocol).
- A way to leave for an account whose only device in the group fell behind: its proposals name an epoch that has passed. It leaves after somebody added it again (section 7.7).
- The exception to the block check for an account whose last device was removed after its revocation (section 7.7).

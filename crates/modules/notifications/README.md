# ws-notifications

The notifications module: for each account, a list of things that happened which the account should know of, in the Postgres schema `notifications`. It builds the first steps of the module `notifications` in [docs/PLAN.md](../../../docs/PLAN.md): one of your posts was removed, one of your comments was removed, one of your stories was removed, your profile was removed, the page of an organisation you own was removed, the picture of a page you own was removed, a request to work together was removed for what you wrote in it, your account was suspended, your account was closed, one of your reports was decided, one of your complaints was decided, one of your comments was not published, your appeal for one was decided, others commented under one of your posts, somebody mentioned you in a story, somebody follows you, an organisation or a project invited you, you became the owner of a project, a new device got a key of an organisation you run, somebody asks you to work together, the other side of a request accepted it, wrote terms or signed them, an organisation added you to the messages about one, and the website of an organisation you own lacks its code. Article 17 of the Digital Services Act asks that the author of removed content gets the statement of reasons at the latest when the removal takes effect, article 16(5) that a person who reported content is told of the decision on the report without undue delay, and article 20(5) that a complainant is informed of the reasoned decision; the hub held each for the person to read and told no one. Now the person's device can learn of them from the hub. Whoever posts also learns that somebody answered: see "What other accounts did".

It also wakes the devices of an account, for a sign-in, and for news if the account chose that. When somebody signs in on a new device, every other device gets a push that carries nothing about the account; its app then asks the hub what changed, so an owner can stop a device that is not theirs in time. A device that the root key revokes gets one last push. See "Waking a device" and "News: a push for something new".

The module depends on no other module crate and reads no other module's tables. It asks `ws_core::AccountStanding` whether an account exists before it writes. When an account reads its list, it asks `PublishedPosts`, `PublishedComments`, `PublishedStories`, `FollowGraph`, `OpenInvitations`, `ProjectPlaces`, `CollaborationRequests`, `PublishedPages`, `AccountStanding` and `BlockCheck` of ws-core what still stands. It handles `moderation.post_removed` (`ws_core::PostRemoved`), `moderation.comment_removed` (`ws_core::CommentRemoved`), `moderation.story_removed` (`ws_core::StoryRemoved`), `moderation.profile_removed` (`ws_core::ProfileRemoved`), `moderation.organisation_removed` (`ws_core::OrganisationRemoved`), `moderation.project_removed` (`ws_core::ProjectRemoved`), `moderation.picture_removed` (`ws_core::PictureRemoved`), `moderation.request_removed` (`ws_core::RequestRemoved`), `moderation.account_suspended` (`ws_core::AccountSuspended`), `moderation.suspension_ended` (`ws_core::SuspensionEnded`), `moderation.report_decided` (`ws_core::ReportDecided`), `moderation.complaint_decided` (`ws_core::ComplaintDecided`), `comments.comment_published` (`ws_core::CommentPublished`), `comments.comment_decided` (`ws_core::CommentDecided`), `social.followed` (`ws_core::Followed`), `organisations.account_invited` (`ws_core::AccountInvited`), `projects.place_offered` (`ws_core::ProjectPlaceOffered`), `projects.announced` (`ws_core::ProjectAnnounced`), `collaborations.changed` (`ws_core::CollaborationChanged`), `stories.mention_changed` (`ws_core::StoryMentionChanged`), `stories.story_ended` (`ws_core::StoryEnded`), `identity.account_keys_changed` (`ws_core::AccountKeysChanged`), `identity.device_revoked` (`ws_core::DeviceRevoked`) and `identity.account_deleted`. It publishes no events.

## Routes

| Route | Signed | Does | Answers |
|---|---|---|---|
| `GET /notifications/mine` | by an account | The caller's notifications, or with `organisation` those of an organisation, newest first, 125 a page | 200, 400, 401, 404 |
| `GET /notifications/push` | by an account | What the hub can wake, whether it wakes the device that signed, and what the account chose about news and messages | 200, 400, 401 |
| `PUT /notifications/push` | by an account | Register where the hub wakes the device that signed | 204, 400, 401, 409, 422 |
| `DELETE /notifications/push` | by an account | Turn the push off for the device that signed | 204, 400, 401 |
| `PUT /notifications/push/news` | by an account | Choose when the account's devices are woken for something new | 200, 400, 401, 409 |
| `PUT /notifications/push/messages` | by an account | Choose whether they are woken when somebody writes to the account | 200, 400, 401, 409 |

Rate limit classes of `ws-api`: `account_read` for the reads, like every signed read of the caller's own records, and `push_target` for registering, removing and choosing. See "Rate limits" in the [root README](../../../README.md#rate-limits).

The query of `/mine` takes `cursor`, the `next_cursor` of the page before, and `newer_than`, the highest `id` the device has shown; both are optional and combine. It names no account: it reads the notifications of the account that signed the request, by a key of one of its devices. With `organisation`, the id of an organisation with an account of its own, its editors, admins and owners read the one list it has. The hub checks the role at each read and records nobody who read, so each device keeps its own `newer_than` for it. Nobody else learns whether there is such an organisation: 404 `organisation_not_found`. An organisation gets no row for a new follower, since it learns how many follow it and never who, and no push. A request of a deleted account's key is refused as section 10 of the [identity protocol](../../../docs/protocol/identity.md) says.

```
GET /notifications/mine?newer_than=4   (signed)
200 {"notifications": [{"id": 5, "made_at": 1800000000,
                        "about": {"kind": "post_removed", "case_id": "9a3e...0c"}}],
     "next_cursor": null}
```

`id` grows with each notification of the account, so a newer one has a higher id. It counts per account and tells nothing about other accounts. `made_at` is when the thing happened, for a removal when the decision was recorded.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The query names `cursor` or `newer_than` more than once, the body is not a push target or not a choice, or a request to `/push`, `/push/news` or `/push/messages` has a query |
| `invalid_cursor` | 400 | `cursor` or `newer_than` is not an id: decimal digits, at most 18 |
| `revoked` | 409 | The device was signed out or revoked while the request ran |
| `push_kind_unavailable` | 422 | This hub sends no push of this kind |
| `push_address_refused` | 422 | The address is not one of a push service this hub sends to, or is longer than 2048 bytes |

## The kinds

A notification is a pointer: what happened (`kind`), the ids to follow, and when. It holds no content of its own. `about` carries `kind`, and each kind names its own members, so a later kind adds a variant and changes nothing of the shape.

- `post_removed`, with `case_id`: a moderator's decision removed one of the account's posts. The client leads the person to the statement with this case id at `GET /moderation/statements` (section 6 of [moderation requests](../../../docs/protocol/moderation.md)). It does not name the post, the reasons or who reported.

The handler `notifications.notify_post_removed` writes it. `moderation.post_removed` exists if and only if a decision withheld a post, so a removal of a post its author had deleted before the decision makes no notification: the author has no statement to read either. An event of a post whose author's account was deleted before the decision names nobody and makes none. A removal that a reporter's reversed complaint made publishes the same event and notifies the author the same way.

- `comment_removed`, with `case_id`: a moderator's decision removed one of the account's comments. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `comment_statements`. It does not name the comment, the post it stood under, the reasons or who reported.

The handler `notifications.notify_comment_removed` writes it, as `notify_post_removed` writes `post_removed`. `moderation.comment_removed` exists if and only if a decision withheld a comment whose writer's account stands, for the decision of a comment's case and for the removal a reporter's reversed complaint makes, so a removal of a comment that was gone before the decision makes none. A reversal of the removal makes none either, and a removal made before this kind existed makes none.

- `story_removed`, with `case_id`: a moderator's decision removed one of the account's live stories. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `story_statements`. It does not name the story, the reasons or who reported.

The handler `notifications.notify_story_removed` writes it, as `notify_post_removed` writes `post_removed`. A removal of a story that had ended withholds nothing and makes none.

- `profile_removed`, with `case_id`: a moderator's decision removed the account's profile or a part of it. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `profile_statements`, which gives the removed words. The notification names neither the words, the reasons nor who reported.

The handler `notifications.notify_profile_removed` writes it, as `notify_comment_removed` writes `comment_removed`. A removal that names only what the owner had changed before the decision withholds nothing and makes none.

- `organisation_removed`, with `case_id`: a moderator's decision removed the page of an organisation the account owned then, or the page of the organisation whose list it is. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `organisation_statements`, which names the organisation. Who no longer owns it finds none there. The notification names neither the organisation, the reasons nor who reported.

The handler `notifications.notify_organisation_removed` writes it, once for the organisation, or for each owner while that has no account.

- `project_removed`, with `case_id`: the same for the page of a project, for who owned it then. The statement is under `project_statements`.

The handler `notifications.notify_project_removed` writes it.

- `picture_removed`, with `case_id`: a moderator's decision removed the picture of the page of an organisation or a project, and the page stays. It goes to whom a removal of the page would go, and the statement is where that one would be. A removed picture of a person is a `profile_removed`.

The handler `notifications.notify_picture_removed` writes it.

- `request_removed`, with `case_id`: a moderator's decision removed a request to work together for what the account wrote in it. The statement is under `request_statements`. The other side gets none of this kind: it learns of the decision from its own report.

The handler `notifications.notify_request_removed` writes it.

- `topic_removed`, with `case_id`: a moderator's decision took the topic off one of the account's posts, which stays. The statement is under `statements`. A kind of its own, not `post_removed`, whose event hides the post.

The handler `notifications.notify_topic_removed` writes it.

- `area_removed`, with `case_id`: the same for the place that a post of the account was about.

The handler `notifications.notify_area_removed` writes it.

- `marked_as_ad`, with `case_id`: a moderator's decision found that one of the account's posts or stories is an advertisement without its label. It stays, with the hub's mark. The statement is under `statements` or `story_statements`.

The handler `notifications.notify_marked_as_ad` writes it.

- `messages_warned`, with `case_id`: a moderator's decision found that messages the account sent broke the law or a rule. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `message_statements`, which gives the messages. The notification names neither the messages, the conversation, the reasons nor who reported.

The handler `notifications.notify_messages_warned` writes it.

- `account_suspended`, with `case_id`: a moderator's decision suspended the account for a time. The client leads the person to the statement with this case id at `GET /moderation/statements`, which says until when, why and how to contest it. The notification names none of these.

- `account_closed`, with `case_id`: a moderator's decision closed the account for good. The client leads to the statement in the same way.

The handler `notifications.notify_account_suspended` writes both, beside the notification of the removal when the decision also withheld something.

- `suspension_ended`, with `case_id`: a moderator ended a suspension of the account before its time. The statement with this case id gives the reasons. The handler `notifications.notify_suspension_ended` writes it. A suspension that ends by itself or by a reversal makes none, since the person knows its end or gets `complaint_decided`.

- `report_decided`, with `report_id`: a moderator decided the case of one of the account's reports. The client leads the person to their reports at `GET /moderation/reports` (section 7 of [moderation requests](../../../docs/protocol/moderation.md)), where they read the decision, its ground, the redress and a later reversal. It does not name the outcome, the content, its author or another reporter.

The handler `notifications.notify_report_decided` writes it. The moderation module publishes `moderation.report_decided` once for each report of a case it decides, whatever the outcome, also for the case of a comment and for the open case that the removal on a reversed reporter's complaint decides, and only for a report that still names its reporter. So every reporter of the case gets one, the author of the post too when they reported it, and a person who reported the same content in an earlier, closed case gets none for this one. A reversal tells the reporters of the reversed decision nothing: they read `reversed_at` and `replaced_by` in their list. A decision made before this kind existed makes none either, since a handler gets no event published before it subscribed, and nothing fills them in afterwards.

- `complaint_decided`, with `complaint_id`: a moderator decided one of the account's complaints. The client leads the person to their statements at `GET /moderation/statements` (author or writer) or to their reports at `GET /moderation/reports` (reporter), where they read the outcome and the moderator's reasons in the complaint. It does not name the outcome, the content, the case or the other side.

The handler `notifications.notify_complaint_decided` writes it. The moderation module publishes `moderation.complaint_decided` once per complaint whose complainant's account still stands, in the transaction that decides it, whatever the outcome, for the author's complaint on a post's case, the writer's on a comment's case and a reporter's. A complaint whose complainant's account was deleted, which the moderation module records as `complainant IS NULL`, publishes nothing. A reversal of a reporter's complaint against no action also decides the content's open case if one exists, or a new case that has no reports, and publishes `report_decided` for the reporters of that case, never the reporters of the contested case. The reporter who complained gets `report_decided` from the reversal only if they also sent a later report that sits in the open case; otherwise they get `complaint_decided` alone. A decision made before this kind existed makes none.

### What became of a comment

- `comment_not_published`, with `post_id`: the review sent one of the account's comments under this post back for other words, held it, or could not review it. The client leads the person to the post, where they see their comment with its reason and what they can do: write it in other words, send it again, or appeal.
- `appeal_decided`, with `post_id`: a moderator decided the account's appeal for one of its comments under this post. It does not say how: the person sees the comment under the post, and the decision in the statement at `GET /moderation/statements`.

The handler `notifications.notify_comment_decided` writes both, from the one event that the comments module publishes for either. The hub stores one notification for each comment, with the comment's id alone. The list asks `PublishedComments::decided_comments` for the post and for what became of the comment, so the decision of an appeal takes the place of `comment_not_published` and moves the notification up, with a new `id` and `made_at`. The list leaves out a comment that the writer deleted or replaced, one that went with its post, and one that a moderator removed, which `comment_removed` tells of. A comment that waits makes none, nor does one that the post's author hides: the app promises the author that.

### A post in a collection

- `post_collected`, with `post_id`: staff chose one of the account's posts for a collection in Explore. A post has one notification however many collections it is in; a later one moves it up. The client reads the title and the end at `GET /posts/collections/mine`, where the collection stands while it runs, and leads the person to the post, which they can take out. The handler `notifications.notify_post_collected` writes it, from the event of the posts module. The list leaves it out while nobody could open the post who asks: a post that was deleted or removed, or that moved into a private project they are not in. No other account causes it, so it falls under the bound for decisions. Rejected: the title in the notification, a copy that a curator's change would leave wrong.

### What other accounts did

- `post_commented`, with `post_id`: others commented under one of the account's posts. A post has one notification however many comments it gets; a later comment moves it up, with a new `id` and `made_at`. The client leads the person to the comments of the post. It names no writer and no comment, and the hub stores neither with it.
- `story_mentioned`, with `story_id`, `account` and for a story in a project `project`: that account mentioned the caller in this story. The client leads the person to the stories of the account, or of the project, where they can take their name out at `DELETE /stories/{story_id}/mention`. The hub stores the story id alone; the list asks `PublishedStories::mentions_of` for the rest.
- `followed`, with `account`: that account follows the caller. The client shows who it is as it does in a list of people.
- `organisation_invited`, with `organisation`: the organisation with this id invited the account. The client leads the person to their invitations at `GET /organisations/invitations`, where the one of this organisation names the organisation and who sent it.
- `project_invited`, with `project`: the project with this id invited the account. The client leads the person to their invitations at `GET /projects/invitations`.
- `project_owned`, with `project`: the account became the owner of the project with this id, because the owner handed it over or their account was deleted. The client leads the person to the project at `GET /projects/{id}`.
- `project_announced`, with `project` and `public_at`: a project the account is a member of or owns is public since `public_at`, in seconds since the Unix epoch, or goes public then, and everyone can see from then on that they are in it. The list asks the projects module for the time as it is read, so it names the day that stands. The client leads the person to the project at `GET /projects/{id}`.
- `project_part_expected`, with `project` and `part_from`: the terms of the collaboration that made a project have a price since now, and the account was a member before and is neither side. The first paid part takes the project public, not before `part_from`, in seconds since the Unix epoch, so the account can take its posts out or leave until then. It stands while the project is private and its terms have a price, also after the request was removed or went with a deleted account, and a price that comes back after it went makes a new one with a new day. The client leads the person to the project at `GET /projects/{id}`.
- `key_shared`, with `organisation`: a device that is new on the account of a member (section 9.7 of the [identity protocol](../../../docs/protocol/identity.md)) got a key of the organisation with this id, which the account owns or is an admin of. An organisation has one however many devices follow; a later one moves it up. The client leads the person to the organisation, whose devices `GET /identity/receiving-keys` lists with the day each was added.
- `website_unproven`, with `organisation`: the hub looked and did not find the code of an organisation the account owned then at its website ([organisations module](../organisations/README.md#verification)). A later one moves it up. `verification_ended`, with `organisation`: the code stayed away and the page is not public any more. The client leads the person to the organisation, which says where the code goes.
- `collaboration_requested`, with `request`: somebody asks the account to work together. The client leads the person to the requests they received at `GET /collaborations/requests/received`, where the one with this id says who asks and for what.
- `collaboration_accepted`, `terms_written` and `terms_signed`, with `request`: the other side accepted the account's request, wrote a version of the terms, or signed one. The client leads the person to the terms at `GET /collaborations/requests/{id}/terms`. A request has one notification of each kind, and a later version or signature moves it up. Only a request that the account sent or accepted makes them, so they fall under the bound for decisions. A no and a request that was taken back make none: both lists show them or leave them out, and there is nothing to do.
- `draft_submitted`, `draft_approved` and `draft_changes_asked`, with `request`: the other side submitted a draft of a part, approved one of the account's, also by its silence, or asked for changes. `draft_answer_due`, with `request`: a draft waits for the account, and a day later its silence is a yes. The client leads the person to the drafts at `GET /collaborations/requests/{id}/parts`. A request has one notification of each kind, and a later one moves it up, under the bound for decisions like those of the terms.
- `part_paid` and `part_returned`, with `request`: the money for a part that the account delivers is there, so it can begin, and the money for a part went back to the side that paid. The payments module publishes both. The client leads the person to the parts at `GET /collaborations/requests/{id}/parts`, which say where the money of each one is and whether it is over. Neither names an amount, and the second does not say why. Both sides get `part_returned`. If the charge came for a part that nobody was to pay any more, only the side that paid does: for the other the part was never paid. Money that is released makes none, because the part was done and the page of the money shows it. One notification of each kind for a request, under the bound for decisions.
- `thread_offered`, with `request` and `organisation`: an owner or admin of the organisation added the account to the message thread of a request, and the account hides being its member, so it belongs to the thread only once it says so. The client leads the person to the thread at `GET /collaborations/requests/{id}/thread`, for that organisation. The list asks the collaborations module for the organisation as it is read, and leaves the notification out once nothing waits for the word of the account. Whoever is taken out and added again finds it moved up. Nobody else reads of it, also not in the list of the organisation. People other than the account cause it, so it falls under the bound of 12.
- `support_received`, with `payment`: somebody supported the account with money, or a project, of which it gets a part or, as the owner, the fund. The payment stands in `GET /payments/received`, which the client leads to; the notification names neither the giver nor the amount.
- `support_given_back`, with `payment`: money that the account gave goes back to it. The client leads to `GET /payments/support`.
- `support_taken_back`, with `payment`: money of which the account had a part, or as the owner the fund of a project, went back to who gave it. The client leads to `GET /payments/received`. Neither says why, and the lists do as far as they may. A payment makes at most one of each, and losing money must not go unread, so both fall under the bound for decisions. Rejected: the bound of 12 of `support_received`, with which the 13th return removes the first.
- `monthly_charge_failed`, `monthly_ended`, `monthly_terms_changed` and `monthly_commission_changed`, with `support`: what somebody has to know of a support they give each month. It stands in `GET /payments/monthly`, which says why it ended and at which rate it goes on. A support has one notification of each kind, and a later month that fails, or other terms again, move it up. No other account can cause them more than once for each support, so they fall under the bound for decisions, and a block or a deletion takes none away.
- `payout_failed`, with `payout`: the bank returned a payout of money the account got. The payout stands in `GET /payments/payouts`. The client leads the person to the page for receiving money, from where they reach the payment provider to correct their bank details. The notification names no amount.
- `organisation_payout_failed` and `organisation_login_open`, with `organisation`: the bank returned a payout of an organisation that the account owns, or somebody no longer owns it who may still have a login at the payment provider. Each owner has one of each kind for an organisation, and a later one moves it up. The list leaves both out once the account does not own the organisation any more, and the organisation's own notifications, which editors read, hold neither. The phone app has no words for either yet and says that it cannot show them. They must come before support to organisations opens.

The handlers `notifications.notify_website_unproven`, `notifications.notify_collaboration`, `notifications.notify_key_shared`, `notifications.notify_payout_failed`, which asks `PublishedPages` for the owners of an organisation, `notifications.notify_former_owner_login`, `notifications.notify_monthly_support`, `notifications.notify_support_received`, `notifications.notify_support_went_back`, `notifications.notify_post_commented`, `notifications.notify_followed`, `notifications.notify_organisation_invited`, `notifications.notify_project_place`, `notifications.notify_project_announced` and `notifications.notify_project_part_expected` write them, `notify_project_place` both `project_invited` and `project_owned`. The comments module publishes no event for a comment under the writer's own post. Its event does not say who wrote, so that the outbox keeps no record of who commented where; the list finds out when the author looks.

The handlers `notifications.follow_mention` of `stories.mention_changed` and `notifications.end_mention` of `stories.story_ended` do the same: they ask which account the story mentions now, write its notification, or remove the one there is. So the notification goes from the table with the name, when the person takes it out, a block begins, one of the two accounts is deleted or the story ends.

The list leaves out a notification while nothing stands behind it: a story that ended, that a moderator withholds, that was taken off its project, that the person cannot read since they left it or whose organisation has no public page now, a post without a published comment of another account, a follow that ended, an invitation that was withdrawn, accepted or declined, a project the account no longer owns, one whose owner called off that it goes public or that the account left, a key of an organisation in which the account is neither owner nor admin any more, a request to work together that no longer waits for the account's answer, or one that was accepted and is gone since, a thread that does not wait for the word of the account any more, comments, a mention and a follow of accounts that were deleted or that a decision closed, and a follow, a mention or an invitation while a block stands between the two accounts. The collaborations module says which requests stand, by the rules of its own lists: a block hides one that waits for an answer, and none that was accepted, since its absence would tell of the block. A block is not asked about for a comment. When the caller blocks its writer, the comments module hides it. When the writer blocks the caller, it stays public, and a notification that disappeared would tell the caller of the block. So a comment that was hidden, removed or deleted before the person looked leaves no trace in the list, and the other comments under the post keep its notification. When a comment or a closed account comes back, a block ends, an account follows or an organisation or project invites again, or the account gets a project back, the notification stands where it stood, with the `id` it had, so what a device has shown does not become new again. A project that is announced again is new: it goes public at another time. The list asks about the newest 50 comments of each post.

Of an organisation's list, `project_invited`, `project_owned`, `project_announced`, `project_part_expected` and the ten of a request to work together are for its owners and admins, who act for it there. An editor's list leaves them out, since they show that a private project or a request exists. `post_commented` of a post in a project that is not public is for whoever is in it: not for an editor who is not, nor for an author who left.

A mark that a client showed can therefore find nothing new behind it, when the one comment that lit it is gone by the time the person looks.

The table holds one row per thing that happened: a unique key on the account, the kind and the id it points to. So the same event delivered again adds nothing. The handler locks the standing of the accounts first and writes nothing when one is not active. A payload that does not parse is logged by its event id and dropped, so its delivery ends at once instead of failing every attempt. An event of a decision names one account, so it holds only that account's erasure, and only until its delivery ends: a reporter who deleted their account before the delivery gets nothing, and the other reporters' events go on.

## Waking a device

```
GET /notifications/push   (signed)
200 {"kinds": ["web", "apple", "google"], "application_server_key": "BPx...", "registered": null,
     "news": {"when": "off"}, "messages": false}

PUT /notifications/push   (signed)
{"kind": "web", "endpoint": "https://updates.push.services.mozilla.com/wpush/v2/..."}
{"kind": "apple", "token": "00fc13ad..."}
{"kind": "google", "installation_id": "dR3kX9v_T0y..."}
204
```

A device registers one target, for itself alone: the key that signed names it. `kind` is `web`, with the `endpoint` of the browser's subscription, `apple`, with the device token of the app on an iPhone in lowercase hex, or `google`, with the Firebase installation id of the app on an Android phone. The hub takes a kind that it has a `ws_core::PushProvider` for, and `kinds` lists them, so an app asks before it registers. A second registration replaces the first, and an address that another device had moves to the one that registers it. A target ends when its device removes it or signs out, when the account is deleted, and when the push service says that it reaches nobody. So an app asks `GET /notifications/push` when it opens, and registers again when `registered` is null although the person wants pushes, when the key it subscribed with is no longer the `application_server_key`, and when the browser changes its subscription. A new registration after failed pushes starts fresh.

A device that the root key revokes gets one last push, at once and also when none was waiting, and then its target goes. Whoever has the 24 words can sign in and revoke the owner's devices in the same minute, and without this push nobody would tell the owner. The address of a revoked device therefore stays until that push is taken, refused as gone or given up, at most six days while the worker runs. No later sign-in keeps it, and the device cannot register again. A hub that has no key for its kind any more removes it at once. The deletion of the account removes every target at once and so wins over a push that still waits.

The handler `notifications.wake_devices` of `identity.account_keys_changed` marks every target of the account but that of the device the event names, which signed in, blocked a device or replaced the recovery words, also when that device registered before the handler ran. The task `notifications.wake_devices` of the worker looks for marked targets every 5 seconds and sends, up to 32 at once and each for at most 30 seconds. A push that fails is tried again after a pause that doubles from 1 minute to 6 hours, 30 times in less than six days. After a push that was taken, the device gets no other for an hour; the sign-ins of that hour share one push at its end. After a push that was given up, the next sign-in does not wait. So however often somebody signs in, a device gets at most one push an hour, one after the last sign-in, and one when it is revoked. A redelivered event or a worker that stops during a send can make one push too many, which says nothing false: the app asks and finds what there is.

## News: a push for something new

```
PUT /notifications/push/news   (signed)
{"when": "daily", "hour": 17}
200 {"when": "daily", "hour": 17}
```

An account chooses when its devices are woken for a new entry in its list: `off`, where every account starts, `as_it_happens`, at most once an hour, or `daily`, at an `hour` of the day in UTC from 0 to 23. The choice holds for each device with a target. It changes nothing about sign-ins. Each kind in the list can wake, and nothing else: no like, no view, no new post of somebody the account follows. The list of an organisation wakes nobody.

A row in `push_choices` holds the choice, the newest id of the list and the id up to which the account was told. The task looks for rows whose time has come, asks what `GET /notifications/mine` would show above that id now, and marks the devices if there is something. So what a block, an unfollow or a withdrawn invitation takes off the list wakes nobody. The first page of the list, read without `newer_than` or `cursor`, moves the id too, so no push announces what a device showed.

At most one push for news goes out in an hour or a day. The daily one tells of everything since the last, and none goes out when there is nothing. If the task gets to it more than an hour late, it waits for the next day. A push for news that the push service does not take is tried again for an hour. It starts no pause, and a sign-in takes the place of one that waits, so no sign-in ever waits for news.

## Messages: a push when somebody writes

```
PUT /notifications/push/messages   (signed)
{"on": true}
200 {"on": true}
```

An account chooses whether its devices are woken when somebody writes to it. It is off for every account at the start, and apart from the choice about news. It holds for each device with a target.

The messaging module calls `ws_core::MessagePushes` in the transaction that puts a message into the queues, and `MessageTargets` here answers. So this module knows nothing of groups, and no event says who got a message. A device gets a push for the first message. It gets the next one only after it read its queue (`GET /messaging/queue`), or after an hour. Each device counts alone. The push goes 10 seconds after the message at the earliest and about 15 at the latest, and a device that reads its queue before that gets none. A page that shows a conversation reads every 5 seconds while people write, so it stays quiet.

What wakes nobody:

- what the account itself wrote on another device;
- a message of somebody whom the account blocks or who blocks it, in a group too, where such a message still goes into the queue;
- a message for a closed account;
- a commit, a leave, a welcome or a notice: the hub knows the kind of each entry. So being added to a group wakes nobody, and the first message in it does.

The hub cannot read a message. A new name of a group, or a message that an app cannot show, is a message for the hub and wakes like one with words. Then the person finds the group with its new name and no new line.

A push for a message that the push service does not take is tried again for an hour. In the hour after a push for a sign-in it waits for the end of that hour. While another push waits already, a message adds none; one that comes after that push went does. A sign-in or news takes the place of a push that waits for a message, and then a read of the queue does not drop it.

## Who learns what

The push service of the browser's maker, such as Google, Mozilla, Apple or Microsoft, carries each push and learns that this installation got one and when, which hub sent it, by its public key, and the contact in `WS_WEB_PUSH_CONTACT`. It does not learn why: the push has no content, and is the same whatever happened to the account. It can guess that installations woken in the same second belong to one account. A push to a phone carries the names of two texts of the app, because a closed app shows nothing by itself: see [`ws-phone-push`](../../ws-phone-push/README.md). An account that chose news or messages has other texts than one that chose neither, for a sign-in too. So Apple and Google learn that the account chose one of the two, but not which, nor which push is a sign-in. A push at the same minute each day tells any push service that the account chose the daily one, and its hour. Apple knows the hub by its team, its key and the app's id, Google by its Firebase project and service account. A push for a message comes 10 to 15 seconds after somebody wrote. So who sees many of these pushes and also when people send, such as the operator of both networks, can guess who writes to whom. The hub tells no push service about a group, a sender or a number, and a second message within the hour shows only if the device read its queue between. What else a service knows of the installation, such as its network address or the person's account there, it knows without the hub.

The hub keeps the address of each target with the device and account it belongs to, answers no request with it and writes it to no log. Whoever knows an address can register it for a device of their own and so end the push to its owner, which is one more reason to show it to nobody.

Only the account reads its own notifications. No answer counts them for anyone else, and no public answer names them. Reading writes nothing, except for an account that chose news: then the hub notes the highest id a device showed, without a time.

For messages the hub notes with a push target until when no other push may go, an hour after it marked the last one. Who reads the database learns from it when a message for the device came, which the queue says too, and that the device did not read since. A read of the queue clears the note, and so does turning the choice off, and nothing says when the device read. The request log records what it records for every route, and the rate limiter keeps the caller's account in its `account_read` budget, in memory.

## How long a notification stays

The hub keeps the newest 500 notifications of decisions about an account, of projects that go public, of keys that new devices got and of requests to work together after a yes (`KEPT`), and the newest 12 of each kind that people cause as often as they like (`ACTIVITY_KEPT`): the nine others of what other accounts did, and what became of the account's own comments, whose two kinds count as one here, and removes older ones in the transaction that adds a new one. The two bounds do not touch each other, and the kinds together fill less than a page, so no flood of followers or comments removes a decision or takes the newest one off the first page. A notification is a pointer, and what it points to has its own retention: the statement stays at `GET /moderation/statements` whether or not its notification does.

An account deletion removes every notification of the account, every one of other accounts that names it as a follower, its choices about news and messages, and the push targets of its devices: the handler `notifications.erase_account` of `identity.account_deleted` deletes the rows, so a second run finds nothing. Until it ran, the list and the export of another account leave such a follower out.

## Account export

The module adds the section `notifications` to the account export (bundle format in `crates/modules/identity/README.md`): one record of kind `notification` for each notification the hub keeps, oldest first, with the members of the route's answer (`id`, `made_at`, `about`), also one that the list leaves out now, but none that names a deleted follower, and one of kind `push_target` for each device the hub wakes, with `device_key_id` and `kind`. An account that chose news has one of kind `push_choice`, with `news`, the choice, and `told_up_to`, the id up to which it was told. One that chose messages has one of kind `message_push_choice`, with `on`. It leaves the address out, because a reader of the file must not be able to wake the device, and a revoked device whose last push waits. What became of a comment is there as `comment_decided` with the `comment_id`, whose post and state the section `comments` holds, unless the comment went with its post. So the author of a post in a private project they left still finds there that somebody commented on it and when the last one did, not who or what. Rejected: leaving it out, for which the export would have to ask the posts module about every notification.

## What the rule of the plan means here

The plan's principle "No pull-back mechanics" limits what this module may ever hold: things done to the account or decided about it, such as a decision about its content, its comment, its report or its complaint, a comment, a follow, an invitation, a project handed to it, and messages. Never a reminder to come back, a suggestion, a summary of other people's activity or anything that exists to bring a person back to the app. A notification never asks a person to return. A push goes out for a change of the account's keys, which its owner may have to act on, and for a new entry in the list or a message only to an account that asked for it. Nothing in this module counts or ranks.

## Decisions

- **The hub keeps no record of what a person has read, except for an account that chose news, for the owner to confirm.** The device remembers the highest `id` it has shown and asks with `newer_than`. Rejected: a read mark at the hub, which would sync across a person's devices but tell the hub when a person looked, a record of behaviour the plan keeps out.
- **One notification for a post, which moves up.** A thousand comments are one thing to look at, and the person reads them in one place. Rejected: one for each comment, which floods the list; one for each day and post, which needs a day the hub cannot know; and naming the newest writer, whose name the person would see before choosing to look.
- **The event of a comment names the post and its author, not the writer.** The outbox keeps an event after its delivery, and would be a list of who commented where. Rejected: the writer in the event, with which the handler could look at a block sooner than the list does.
- **A comment published after a long wait makes none, for the owner to confirm.** There is nothing to know or to do: a notification comes when a comment is not published, and until then the post shows that it waits. Rejected: one for a comment that waited more than an hour, which after an outage of the reviewer tells every writer at once that all is well.
- **One notification for each comment, which says what holds now.** Rejected: a second one for the decision of the appeal, beside one that still says that the comment was not published.
- **The event of a comment that was not published names the comment and its writer, not the post, the state or the reason.** So the outbox does not say who commented where or why it was kept back, and the event goes with the writer's account. Rejected: the comment alone, which would stay after the writer's deletion; and the writer alone, with which the handler could not tell a new comment from one whose notification the bound removed.
- **Followers stay one by one.** Each leads to a page, and the list of followers has the rest. Rejected: one notification for all followers, which has to name one of them or to count them.
- **The newest 12 of each kind that people cause as often as they like, apart from the bound for decisions.** Rejected: one bound for all, with which a thousand followers, or the account's own comments, push out the removal of a post; fewer of each to fit the kinds into a page of 50, which takes comments and followers off the list for kinds most people never get; and two lists, which a client would have to ask for and show apart.
- **The list asks the modules that own the comment, the follow, the invitation and the project.** Rejected: handlers that remove a notification when a comment is hidden or a follow ends. The outbox delivers in no fixed order, so an end delivered before its beginning would leave a notification for ever.
- **A mention is the exception: handlers remove its notification.** The hub promises to forget the name, and a row of the list would keep who was mentioned in which story. The event names the story alone and says neither which nor whom, and each delivery asks for what holds now under a lock on the story, so the order of two does not matter. Rejected: leaving it out of the list alone, as with the others.
- **An account that follows again is not new, nor is an organisation or project that invites again, nor a project that comes back to a former owner**, also after the person declined. Rejected: moving it up, with which somebody could light the mark as often as they like by following and unfollowing; and one notification for each invitation, with which an organisation that invites and withdraws also pushes out the invitations of others.
- **A project that goes public counts with the decisions.** A member has 7 days to leave, so none may go unread, and nobody gets one for a project they did not join. Rejected: the bound of 12, with which the 13th announcement removes the first, also after that one was called off.
- **A key that went to a new device names the organisation alone, and counts with the decisions, for the owner to confirm.** The list of devices says which it was, and is there only for owners and admins. Rejected: the member and the device in the notification, which would have to go with that member's account and could contradict the list; and one for each device, with which somebody who signs in often pushes out decisions.
- **One notification of each kind for a request, which moves up.** The person opens the terms and sees the newest version. Rejected: one for each version, with which one side that writes a hundred fills the list of the other; and one for the request, whatever happened, which could not say whether there is something to sign.
- **Every owner and admin is told, also who shared the key.** A thief can hold the device that shares. Rejected: a row in the organisation's own list, which the editors read too, who do not learn of each other's devices.
- **Bounds by number, removed as a new one comes.** It needs no clock and no worker task. Rejected: a time after which a row goes, which needs a task and a retention period nobody has decided; and an unbounded table.
- **An id per account, not one sequence for the hub.** A sequence shared by all accounts would let a person count how many notifications the hub made for others between two of theirs. Each write locks the account's row in `last_ids`, so ids grow in commit order, also after the newest notification went with its follower, and `newer_than` misses nothing.
- **One row per account, kind and id.** The unique key makes a redelivery add nothing, and the time of the event keeps it from moving a post up again, without a column for the event id. Rejected: the event id as the key, which a later kind that does not come from an event would not have. An event delivered again after its row was removed by the bound would come back as the newest; that needs as many newer notifications of its kind as the bound holds between two deliveries of one event.
- **An organisation has one list, which everybody who acts for it reads.** Rejected: a copy for each member, which one who leaves would keep.
- **The route is `GET /notifications/mine`, with no account in the path.** A route that names no account cannot be asked about another. Rejected: a path with the account, which every handler would compare with the signer.
- **The handler decodes the event itself.** A payload that does not parse ends its delivery with a log line, so it cannot hold up the account's erasure. Rejected: decoding through `Delivery<PostRemoved>`, where such a payload fails every attempt for about nine hours and then stops the erasure of every account it names. All kinds share the handler and differ only in what they read from their event.
- **A removed comment points to the case, as a removed post does.** The writer reads the comment, the post and the reasons in the statement, which the case id finds. Rejected: the comment id or the post id as well, which the phone app would not show and which would make the row say more than the decision's page does.
- **A decided report points to the report, not to the decision.** The reporter reads the decision on their report, and the report id is what their list and their export name. The notification says nothing of the outcome, so a later reversal does not make it false. Rejected: the outcome in the notification, which a reversal would contradict, and the case id, which no answer to a reporter names.
- **A decided complaint points to the complaint id.** The complaint id is what the confirmation gave every complainant, and the person's reads (statements or reports) each show the complaint by its id. Rejected: the case id for the author or writer and the report id for a reporter, which would need two notification kinds for one event and two code paths for the same behaviour.
- **When the reporter who complained also has a report in the case the reversal decides, they get both `complaint_decided` and `report_decided`.** Each points to `GET /moderation/reports`, where the person reads both decisions, and dropping either would leave a gap in what article 20(5) or article 16(5) asks. Rejected: suppressing either, which would need the notifications handler to read the moderation module's data to match the two events.
- **A push for news only for who turns it on, for the owner to confirm.** The plan lets people have notifications and batch them. Rejected: none at all, since a push is a warning about the account and more of them teach people to ignore it. That stays true for who turns them on, and the app says so there.
- **Every kind of the list can wake, follows too, for the owner to confirm.** The plan bounds the list already. Rejected: a second list of kinds, or a setting for each, which has to be kept right for every new kind.
- **The text follows from the choice, not from the cause.** Rejected: one text for all accounts, which makes the warning of a sign-in weaker for those who get nothing else; and one for each cause, by which Apple and Google learn who had a sign-in.
- **The id up to which an account was told moves when a device shows the list, for the owner to confirm.** The row does not say whether a push or a device moved it, nor when, and goes when the account turns news off. Rejected: no such note, with which the evening push announces what the person read at noon.
- **An hour in UTC.** It is one of 24 values. At the change to summer time the push comes an hour later by the person's clock. Rejected: a time zone, which names a region; and the wished hour on the device too, a second copy that two devices can disagree on.
- **Whether something is new is asked when the push is due.** Rejected: asking when the event comes, which misses a block or an unfollow after it.
- **A push for messages is a choice of its own, off at the start, for the owner to confirm.** Rejected: one choice for news and messages, with which who wants to answer a friend is also told of every follower.
- **At once, and the next only after the device read its queue or after an hour, for the owner to confirm.** Rejected: the rule for news, at most one an hour whatever happens, with which nobody can hold a conversation; a push for each message, with which a stranger rings a phone all night; and no second one before a read, with which who only glanced at the first misses what comes hours later. A stranger can still ring once an hour until the person blocks them.
- **Each device counts alone.** Rejected: a read on one device that settles all, with which a laptop left open on a conversation silences the phone in the person's pocket.
- **A push waits 10 seconds, in which a read drops it.** Rejected: a note of when each device last read its queue, which the hub keeps nowhere, and sending in the same second, with which a phone rings for the conversation that it shows.
- **The same general text as for news.** Rejected: "You have a new message", a text for each cause, by which Apple and Google learn the cause; and sealed content in every push, which only a browser or an extension of the iPhone app could open, and for which the hub would have to keep a key of each browser. The device cannot ask the hub before it shows a push: the browser's worker holds no key, and a phone shows the text without starting the app.
- **The messaging module asks in its own transaction, through a port.** Rejected: an event, which the outbox keeps after its delivery, so that it would list who got a message and when.
- **A handler marks, a task sends.** The marks cost one statement, so a push service that is down holds up neither the outbox nor an account's erasure. Rejected: sending in the handler, where a round of the outbox waits for its slowest delivery.
- **One push an hour per device, 30 tries, kept by the service for 14 days, for the owner to confirm.** The first sign-in is told of at once. Rejected: a push per sign-in, which lets somebody with the 24 words fill the owner's screen until they turn the pushes off; and dropping the sign-ins within the hour, which would hide the second one.
- **A revoked device gets a last push, one that signs out gets none.** The person who signs out is at the device. Rejected: removing the target at every revocation, which lets a thief silence the owner's devices.
- **An address belongs to the device that registered it last.** One installation holds one account at a time, and a former one whose sign-out never arrived must not keep it. Rejected: several devices per address, which would wake an installation for an account it no longer holds.
- **A device reads whether it has a target.** Rejected: telling nobody that a target ended, after which a device would stay silent for good without its owner knowing.
- **One event per report, not per case.** The moderation module's README gives the reason: an event holds the erasure of every account it names until its deliveries end.

## Not here

Each is a later change: the half of the phone app that registers and holds the texts; quiet hours; email; settings per kind; settings per conversation; a push for the list of an organisation; a notification of a reversal to the author, the writer and the reporters, which needs an event of the moderation module that does not exist yet; filling in what happened before its kind existed. Messages stand in no list here: they wait in a queue for each device. Likes make none on purpose: their total stays where the author reads it.

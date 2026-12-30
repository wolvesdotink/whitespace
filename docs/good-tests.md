# Good tests

These tests caught a mistake between 26 November and 26 December 2026. Before you delete or weaken one, name the test that would catch the same mistake. `scripts/rules.mjs` (`good-test`) fails when a test in this list is gone from its file. Rename a test here and in its file together. If a good test has become a duplicate, delete it and its row in the same change, and say so in the pull request.

How a test got here:

- **A pull request:** it failed in CI, and the change to the product made it fail. A test that failed and then passed again on the same commit does not count, and neither does one that was repaired itself.
- **A local change:** it failed while an agent worked on this repository, the session had not edited that test, and it passed after a fix to the source.

A test that is not here is not useless. Most guard code that nobody broke in those 30 days, and the tests that the table in `AGENTS.md` names stay too.

| File | Test | What it caught |
| --- | --- | --- |
| `apps/admin/e2e/setup.e2e.ts` | a member decides a reported post and the complaints about it, reads the log, and leaves nothing on the device | 2 local changes |
| `apps/admin/e2e/setup.e2e.ts` | a moderator removes a reported comment and a reported story, and gives each back on a complaint | 1 local change |
| `apps/admin/e2e/setup.e2e.ts` | a moderator removes an organisation's page, which says something else by then, and gives it back on its owner's complaint | 1 local change |
| `apps/admin/e2e/setup.e2e.ts` | a moderator removes the bio of a reported profile, which says other words meanwhile, and gives it back | 1 local change |
| `apps/admin/e2e/setup.e2e.ts` | a moderator suspends the author of a second illegal post, once, also when the hub's answer is lost, and closes the account for a grave one | 1 local change |
| `apps/admin/e2e/setup.e2e.ts` | a staff member sets up a device, sees what the role allows, and as an owner enrols, changes and revokes another | 2 local changes |
| `apps/admin/e2e/setup.e2e.ts` | an owner reads the servers, reboots one and enters a cost, until the role goes | 1 local change |
| `apps/mobile/e2e/specs/account-data.e2e.ts` | the deletion asks for the handle, then signs out every tab and keeps the root key | 1 local change |
| `apps/mobile/e2e/specs/account-data.e2e.ts` | the export downloads one checked file and keeps nothing in the browser | 3 local changes |
| `apps/mobile/e2e/specs/clean-copy.e2e.ts` | a picked video becomes a clean copy on the disk, or says why not | 2 local changes |
| `apps/mobile/e2e/specs/comment-replace.e2e.ts` | a writer replaces a comment the reviewer sent back | 2 local changes |
| `apps/mobile/e2e/specs/compose.e2e.ts` | a post the hub takes while the person is on another tab is announced, and they stay there | 1 local change |
| `apps/mobile/e2e/specs/compose.e2e.ts` | a post written on the create tab opens the profile tab with the post first, and the hub holds it | 1 local change |
| `apps/mobile/e2e/specs/compose.e2e.ts` | a text post by keyboard keeps focus on the status while it is sent or checked, gives it back to the control pressed, and a second Enter acts on nothing | 1 local change |
| `apps/mobile/e2e/specs/compose.e2e.ts` | after a lost answer the text locks, and the next run publishes the same post once | 2 local changes |
| `apps/mobile/e2e/specs/compose.e2e.ts` | after a lost answer, Edit the post finds the post published and keeps it once | 1 local change |
| `apps/mobile/e2e/specs/costs-empty.e2e.ts` | an empty ledger reads as no costs entered yet | 1 local change |
| `apps/mobile/e2e/specs/costs.e2e.ts` | anyone reads the costs from the welcome screen, opens a month and loads earlier ones | 1 local change |
| `apps/mobile/e2e/specs/cross-origin.e2e.ts` | the app works against a hub on another origin: creation, a refusal, an edit, a reload and signing out | 1 local change |
| `apps/mobile/e2e/specs/delete-post.e2e.ts` | a post is deleted only after its question, from the timeline and the hub | 1 local change |
| `apps/mobile/e2e/specs/feed-accessibility.e2e.ts` | every screen of the feed, the composer, the pages and the lists passes axe in light and dark | 1 local change |
| `apps/mobile/e2e/specs/feed.e2e.ts` | Enter on a byline and a tap on its initials open the author's page, and Tab stops at the byline once | 1 local change |
| `apps/mobile/e2e/specs/feed.e2e.ts` | a post its author deleted stays until the feed reads again, then is gone | 1 local change |
| `apps/mobile/e2e/specs/feed.e2e.ts` | the feed shows two accounts' posts newest first, the next page on request, and a refresh | 4 local changes |
| `apps/mobile/e2e/specs/hub-down.e2e.ts` | a creation while the hub does not answer says so, and creating works once it is back | 3 local changes |
| `apps/mobile/e2e/specs/hub-down.e2e.ts` | the profile tab says the hub did not answer, and Try again works once it is back | 2 local changes |
| `apps/mobile/e2e/specs/kept-stories.e2e.ts` | a person has this browser keep their stories, finds one after a reload, and deletes all of them | 1 local change |
| `apps/mobile/e2e/specs/keyboard.e2e.ts` | every screen from onboarding to signing out works with the keyboard alone, with visible focus | 2 local changes |
| `apps/mobile/e2e/specs/languages.e2e.ts` | a long right-to-left post shows in full and fits 360 wide | 1 local change |
| `apps/mobile/e2e/specs/languages.e2e.ts` | a right-to-left name shows in full and fits 360 wide | 1 local change |
| `apps/mobile/e2e/specs/languages.e2e.ts` | onboarding reads in German and fits 360 wide | 1 local change |
| `apps/mobile/e2e/specs/legal.e2e.ts` | a stranger reads the licences, which load only with their page | 3 local changes |
| `apps/mobile/e2e/specs/legal.e2e.ts` | a stranger reads the terms, then signs up past the words about age and terms | 1 local change |
| `apps/mobile/e2e/specs/legal.e2e.ts` | an invitation link fills in its code, also after a reload, and no request before the account names it | 1 local change |
| `apps/mobile/e2e/specs/likes.e2e.ts` | a reader likes and takes back a post in the feed, and only its author sees who and how many | 2 local changes |
| `apps/mobile/e2e/specs/likes.e2e.ts` | the like control and the author's list read in German and fit 360 wide | 3 local changes |
| `apps/mobile/e2e/specs/open-report.e2e.ts` | a stranger reports a post by its address and reads its state with the code | 1 local change |
| `apps/mobile/e2e/specs/organisation-page.e2e.ts` | an owner sets the notice, names the website and has it checked, and a stranger reads the page | 1 local change |
| `apps/mobile/e2e/specs/post-images.e2e.ts` | a new account that follows nobody sees the image of its own post, and its menu | 3 local changes |
| `apps/mobile/e2e/specs/post-images.e2e.ts` | another account's posts show their images on its page and in the feed, each fetched once | 1 local change |
| `apps/mobile/e2e/specs/push.e2e.ts` | a browser that turned pushes on shows one for a sign-in elsewhere, and it leads to what is new | 1 local change |
| `apps/mobile/e2e/specs/rate-limit.e2e.ts` | the hub's rate limit shows the sentence with the minutes to wait | 1 local change |
| `apps/mobile/e2e/specs/report.e2e.ts` | a person reports the story on screen, comes back to it, and reads its removal | 2 local changes |
| `apps/mobile/e2e/specs/reports.e2e.ts` | a reporter reads what became of their report, with the redress, complains from the page, and reads the removal in its place | 1 local change |
| `apps/mobile/e2e/specs/shared-links.e2e.ts` | a shared page and a shared post open without an account | 3 local changes |
| `apps/mobile/e2e/specs/sign-out.e2e.ts` | signing out on the account screen leaves nothing of the account in the browser | 1 local change |
| `apps/mobile/e2e/specs/slow-core.e2e.ts` | a client core that arrives after 15 seconds lifts the cover, says so, and goes on by itself | 1 local change |
| `apps/mobile/e2e/specs/stories.e2e.ts` | a follower opens an account's new story from the row above the feed, and the preview stays opened, also after a reload | 1 local change |
| `apps/mobile/e2e/specs/walk.e2e.ts` | the walk passes a page whose focus shows as an outline or a box shadow | 1 local change |
| `apps/mobile/e2e/specs/who-can-see.e2e.ts` | a person shows what they publish only to people who are signed in: somebody without an account finds them no more, a signed-in reader does | 2 local changes |
| `apps/mobile/src/__tests__/account-data.test.tsx` | asks for the handle, deletes, and ends on the signed-out screen | 1 local change |
| `apps/mobile/src/__tests__/account-data.test.tsx` | says that a lost answer may have deleted the account, and deletes on a retry | 1 local change |
| `apps/mobile/src/__tests__/account-data.test.tsx` | sends one deletion when the person taps twice | 2 local changes |
| `apps/mobile/src/__tests__/blocks.test.tsx` | confirms the block: the follow control hides and Unblock shows | 1 local change |
| `apps/mobile/src/__tests__/compose-photos.test.tsx` | changes a photo's frame and shows the new copy | 1 local change |
| `apps/mobile/src/__tests__/compose-photos.test.tsx` | names each photo's buttons by its place, with the words they show | 1 local change |
| `apps/mobile/src/__tests__/compose-photos.test.tsx` | says why Post is off, in words beside it | 1 local change |
| `apps/mobile/src/__tests__/compose.web.test.tsx` | asks first while the draft holds a photo | 1 local change |
| `apps/mobile/src/__tests__/composer.hub.test.ts` | signs out anyway while a copy of a post may still arrive, and leaves the post to the hub | 1 local change |
| `apps/mobile/src/__tests__/core-import.test.ts` | takes only types from the client core's package, in the app and in the design system | 1 local change |
| `apps/mobile/src/__tests__/draft.test.ts` | does not publish while any copy is being made, so no photo on screen is left out | 1 local change |
| `apps/mobile/src/__tests__/draft.test.ts` | empties the draft and says so when the post was published and deleted since | 1 local change |
| `apps/mobile/src/__tests__/draft.test.ts` | end the draft store with them: no timer is left and no run starts afterwards | 1 local change |
| `apps/mobile/src/__tests__/draft.test.ts` | is a photo the person picked | 1 local change |
| `apps/mobile/src/__tests__/feed-screen.test.tsx` | moves up to the newest post only once the person has reached it | 1 local change |
| `apps/mobile/src/__tests__/hub-proxy.test.ts` | forwards no route file of the app | 2 local changes |
| `apps/mobile/src/__tests__/image-owner.test.ts` | lets only the image store's path bring image bytes in | 1 local change |
| `apps/mobile/src/__tests__/legal.test.tsx` | asks for the invitation before it offers an account, and holds nothing else up meanwhile | 1 local change |
| `apps/mobile/src/__tests__/legal.test.tsx` | asks nobody to accept terms that the server does not publish | 1 local change |
| `apps/mobile/src/__tests__/legal.test.tsx` | reads the terms again once the server refused them, and hands over the ones it then holds | 1 local change |
| `apps/mobile/src/__tests__/likes-screens.test.tsx` | leads from a row to that account's page | 1 local change |
| `apps/mobile/src/__tests__/message-photo.test.tsx` | says why a photo is not on its way, tries it again, and says when it never will be | 1 local change |
| `apps/mobile/src/__tests__/messages.test.ts` | gives each button a name for screen readers that holds the words of its label, in every language | 1 local change |
| `apps/mobile/src/__tests__/messages.test.ts` | speaks of the device, not of a browser, in every text a phone can show | 1 local change |
| `apps/mobile/src/__tests__/no-counts.test.ts` | finds no name like a count | 12 local changes |
| `apps/mobile/src/__tests__/no-counts.test.ts` | reads the feed, navigation, screens and every design system component | 1 local change |
| `apps/mobile/src/__tests__/onboarding.test.tsx` | creates an account, sets up the profile, shows it and signs out | 2 local changes |
| `apps/mobile/src/__tests__/onboarding.test.tsx` | edits the profile, with a bio, and shows it on the tab | 1 local change |
| `apps/mobile/src/__tests__/onboarding.test.tsx` | ends onboarding when the account already has a profile, and sends nothing | 1 local change |
| `apps/mobile/src/__tests__/onboarding.test.tsx` | gives an unfinished post up before signing out, and stays signed in while a copy may still arrive | 1 local change |
| `apps/mobile/src/__tests__/onboarding.test.tsx` | shows the screen at once and no form to save while the read is slow | 1 local change |
| `apps/mobile/src/__tests__/onboarding.test.tsx` | walks an account whose step was lost from the recovery screen to the home tab | 2 local changes |
| `apps/mobile/src/__tests__/open-report.test.tsx` | gives the code only from the hub's answer, and repeats a lost report as the same one | 1 local change |
| `apps/mobile/src/__tests__/open-report.test.tsx` | opens the form for a post shown to signed-in people only, from the address a link filled in | 1 local change |
| `apps/mobile/src/__tests__/open-report.test.tsx` | says how long the hub keeps a name and an email address where it asks for them | 1 local change |
| `apps/mobile/src/__tests__/opening.test.tsx` | mounts the app under the opening, lets the first touch through and never plays it twice | 1 local change |
| `apps/mobile/src/__tests__/own-comments.test.tsx` | keeps the text after a lost answer and sends the same signed comment again | 1 local change |
| `apps/mobile/src/__tests__/post-images.test.tsx` | fetches an image the feed showed not again on the author's page, and stops the feed's downloads there | 1 local change |
| `apps/mobile/src/__tests__/post-menu.web.test.tsx` | puts focus on Try again when the deletion fails, so Escape closes the menu | 1 local change |
| `apps/mobile/src/__tests__/rtl.test.tsx` | follows the device locale into and out of right to left | 1 local change |
| `apps/mobile/src/__tests__/screens.test.tsx` | falls back to English for an unsupported locale | 1 local change |
| `apps/mobile/src/__tests__/screens.test.tsx` | stays left to right when the device uses an RTL language we do not ship | 1 local change |
| `apps/mobile/src/__tests__/screens.test.tsx` | switches tabs | 1 local change |
| `apps/mobile/src/__tests__/screens.test.tsx` | uses the first supported locale in the device's list | 1 local change |
| `apps/mobile/src/__tests__/search.test.tsx` | drops a late answer of an older search and keeps Show more | 1 local change |
| `apps/mobile/src/__tests__/search.test.tsx` | says when nothing matched | 1 local change |
| `apps/mobile/src/__tests__/search.test.tsx` | shows matching profiles, announces results, and links to the account's page | 1 local change |
| `apps/mobile/src/__tests__/search.test.tsx` | stand in a section of their own, lead to the public page, and stay when the order changes | 1 local change |
| `apps/mobile/src/__tests__/session-environment.web.test.ts` | asks whether the storage is kept when persist says no | 1 local change |
| `apps/mobile/src/__tests__/session-environment.web.test.ts` | cannot say without the API, or when it throws | 1 local change |
| `apps/mobile/src/__tests__/session-environment.web.test.ts` | reports a browser without IndexedDB | 1 local change |
| `apps/mobile/src/__tests__/session-environment.web.test.ts` | says the browser keeps it when persist agrees | 1 local change |
| `apps/mobile/src/__tests__/session-environment.web.test.ts` | uses the page's own origin for a hub at /, which the dev server forwards | 1 local change |
| `apps/mobile/src/__tests__/session-posts.test.ts` | show a post with an image as its text and its image's alt text, checked with its manifest | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | gives the feed the scroll props, throttled to the token | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | grows at once when Reduce Motion turns on, and needs a new scroll after it turns off | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | grows when a compact tab is pressed, and opens that tab at once | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | grows when a screen is pushed over the tabs, and ignores the hidden feed | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | grows when the app comes back from the background | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | grows when the feed reaches the top | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | grows when the open tab is pressed on the compact bar | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | keeps the feed's place when the user comes back to it | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | keeps the room the feed reserves for the bar when it shrinks | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | shrinks while the feed scrolls down and grows when it scrolls up | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | stays full while a screen reader runs | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.test.tsx` | stays full with Reduce Motion on | 1 local change |
| `apps/mobile/src/__tests__/tab-bar-scroll.web.test.tsx` | shrinks while the feed scrolls down, and grows when keyboard focus enters the tabs | 1 local change |
| `bins/ws-api/tests/deletion.rs` | a_deleted_account_leaves_only_what_the_deletion_keeps | 1 local change |
| `bins/ws-api/tests/image_stories.rs` | a_deleted_storys_picture_leaves_with_the_last_story_that_shows_it | a pull request |
| `bins/ws-api/tests/image_stories.rs` | a_removal_of_an_image_story_can_delist_its_picture | a pull request |
| `bins/ws-api/tests/image_stories.rs` | an_image_story_is_published_and_served_with_its_manifest | a pull request |
| `bins/ws-api/tests/image_stories.rs` | an_image_story_is_refused_for_each_media_check | a pull request |
| `bins/ws-api/tests/image_stories.rs` | the_photo_of_a_story_nobody_else_sees_is_shown_to_moderators_alone | a pull request |
| `bins/ws-api/tests/image_stories.rs` | what_plays_a_video_story_goes_with_it_to_moderators_alone | a pull request |
| `bins/ws-api/tests/kept_posts.rs` | a_reported_comment_that_goes_stays_for_its_case_alone_and_not_for_good | 1 local change |
| `bins/ws-api/tests/kept_posts.rs` | a_reported_post_its_author_deletes_stays_for_its_case_alone_and_not_for_good | 1 local change |
| `bins/ws-api/tests/kept_posts.rs` | the_photo_of_a_withheld_or_kept_post_is_shown_to_moderators_alone | 1 local change |
| `bins/ws-api/tests/kept_removals.rs` | a_photo_outlives_its_account_for_184_days_and_is_served_to_nobody | 1 local change |
| `bins/ws-api/tests/kept_removals.rs` | every_kind_of_content_is_kept_and_longer_when_a_court_asks | 1 local change |
| `bins/ws-api/tests/media.rs` | a_deleted_accounts_media_leaves_the_hub_and_its_provider | 1 local change |
| `bins/ws-api/tests/media.rs` | a_deletion_while_hosted_storage_is_down_completes_and_the_next_start_sweeps | 1 local change |
| `bins/ws-api/tests/media.rs` | an_image_is_granted_uploaded_registered_read_and_deleted | 1 local change |
| `bins/ws-api/tests/metering.rs` | a_clean_shutdown_hands_over_the_last_served_bytes | 1 local change |
| `bins/ws-api/tests/metering.rs` | a_start_whose_first_step_fails_every_try_still_serves | 1 local change |
| `bins/ws-api/tests/metering.rs` | a_step_that_holds_the_standings_too_long_commits_nothing | 1 local change |
| `bins/ws-api/tests/metering.rs` | an_object_two_accounts_hold_shows_neither_of_them_its_reads | 1 local change |
| `bins/ws-api/tests/metering.rs` | usage_reaches_its_owner_and_never_names_the_reader | 1 local change |
| `bins/ws-api/tests/openapi.rs` | committed_document_matches_the_code | 5 local changes |
| `bins/ws-api/tests/openapi.rs` | documents_the_posts_routes | 3 local changes |
| `bins/ws-api/tests/openapi.rs` | documents_the_profiles_routes | 2 local changes |
| `bins/ws-api/tests/openapi.rs` | documents_the_social_routes | 1 local change |
| `bins/ws-api/tests/organisation_accounts.rs` | only_its_members_find_a_post_in_a_private_project | a pull request |
| `bins/ws-api/tests/posts.rs` | the_first_publication_request_is_stored_and_verifies_later | 1 local change |
| `bins/ws-api/tests/races.rs` | an_account_list_reads_again_when_the_directory_withholds_a_post | 1 local change |
| `bins/ws-api/tests/rate_limit.rs` | every_documented_route_has_a_class_and_documents_429 | 1 local change |
| `bins/ws-api/tests/readers.rs` | every_unsigned_read_of_content_asks_who_may_read_it | a pull request |
| `bins/ws-api/tests/stories.rs` | a_deleted_story_is_gone_and_its_id_refused_until_and_after_its_end | 1 local change |
| `bins/ws-api/tests/stories.rs` | a_story_is_served_until_its_end_and_never_published_again | 1 local change |
| `bins/ws-api/tests/stories.rs` | a_story_mentions_another_person_without_a_block_between_them | 1 local change |
| `bins/ws-api/tests/stories.rs` | the_likes_of_a_story_last_until_it_ends_or_is_deleted | 1 local change |
| `bins/ws-api/tests/stories.rs` | the_row_holds_the_followed_accounts_with_a_live_story_by_the_newest | 1 local change |
| `bins/ws-ops/tests/servers.rs` | the_committed_document_is_the_one_the_binary_prints_and_stays_under_ops | a pull request |
| `bins/ws-worker/tests/process.rs` | sigterm_while_the_database_stalls_a_round_still_exits | 1 local change |
| `crates/modules/directory/src/tests/races.rs` | two_lookups_of_a_stale_answer_sign_it_once | 1 local change |
| `crates/modules/media/src/tests/concurrency.rs` | a_deletion_that_waits_for_a_renewal_ends_the_renewals | 1 local change |
| `crates/modules/media/src/tests/concurrency.rs` | a_renewal_that_waits_for_a_deletion_signs_no_lease | 1 local change |
| `crates/modules/media/src/tests/concurrency.rs` | the_receipt_time_is_read_after_the_acknowledgement | 1 local change |
| `crates/modules/media/src/tests/concurrency.rs` | two_copies_of_one_registration_register_it_once | 1 local change |
| `crates/modules/media/src/tests/renewal.rs` | a_pass_reads_every_page_of_a_backlog | 1 local change |
| `crates/modules/moderation/tests/comments.rs` | a_comment_case_closes_on_no_action_and_a_reporters_reversal_removes_the_comment | 1 local change |
| `crates/modules/moderation/tests/comments.rs` | a_comment_others_cannot_see_under_the_post_gets_one_answer | 1 local change |
| `crates/modules/moderation/tests/comments.rs` | a_removal_withholds_the_comment_and_a_reversal_of_the_writers_complaint_lifts_it | 3 local changes |
| `crates/modules/moderation/tests/comments.rs` | a_report_of_a_comment_opens_a_case_the_staff_reads_name_with_its_post | 2 local changes |
| `crates/modules/moderation/tests/complaints.rs` | a_moderator_decides_a_complaint_once_and_a_reversal_serves_the_post_again | 1 local change |
| `crates/modules/moderation/tests/complaints.rs` | a_reversal_of_a_reporters_complaint_against_no_action_removes_the_post | 1 local change |
| `crates/modules/moderation/tests/complaints.rs` | a_reversal_removes_the_post_once_whatever_became_of_it_meanwhile | 1 local change |
| `crates/modules/moderation/tests/decisions.rs` | a_report_and_a_decision_of_its_case_at_once_both_end | 2 local changes |
| `crates/modules/moderation/tests/own.rs` | a_deletion_takes_report_rows_in_the_order_a_decision_does | 2 local changes |
| `crates/modules/moderation/tests/own.rs` | the_export_holds_own_reports_and_a_deletion_keeps_them_without_the_account | 1 local change |
| `crates/modules/profiles/tests/no_counts.rs` | no_identifier_in_the_source_is_named_like_a_count | 3 local changes |
| `crates/modules/profiles/tests/no_counts.rs` | the_module_sql_has_no_count_except_the_allowed_ones | 1 local change |
| `crates/modules/profiles/tests/validation.rs` | display_name_table | 1 local change |
| `crates/modules/profiles/tests/validation.rs` | each_named_character_is_refused_at_the_start_middle_and_end | 1 local change |
| `crates/modules/profiles/tests/validation.rs` | every_character_of_the_refused_properties_is_refused_in_plain_text | 1 local change |
| `crates/modules/profiles/tests/validation.rs` | one_cluster_holds_at_most_16_code_points | 1 local change |
| `crates/modules/profiles/tests/validation.rs` | scripts_and_emoji_that_need_invisible_characters_pass | 1 local change |
| `crates/modules/projects/tests/invitations.rs` | a_stranger_learns_nothing | 1 local change |
| `crates/modules/social/tests/registration.rs` | every_route_is_registered_in_router_through_routes | 2 local changes |
| `crates/ws-imaging/tests/hints.rs` | output_is_deterministic | 1 local change |
| `crates/ws-imaging/tests/inspect.rs` | a_sequential_jpeg_needs_no_room_for_coefficients | 1 local change |
| `crates/ws-imaging/tests/inspect.rs` | each_jpeg_header_check_gives_its_reason | 1 local change |
| `crates/ws-imaging/tests/inspect.rs` | jpeg_bombs | 1 local change |
| `crates/ws-imaging/tests/inspect.rs` | jpeg_row_buffers_follow_the_sampling | 1 local change |
| `crates/ws-imaging/tests/inspect.rs` | jpeg_segments_carry_only_their_fields | 1 local change |
| `crates/ws-mls/tests/sizes.rs` | sizes_2_and_10 | 1 local change |
| `crates/ws-protocol/tests/backup_key_vectors.rs` | committed_vectors_match_the_generator | 4 local changes |
| `crates/ws-protocol/tests/backup_vectors.rs` | committed_vectors_match_the_generator | 4 local changes |
| `crates/ws-protocol/tests/comment_vectors.rs` | committed_vectors_match_the_generator | 4 local changes |
| `crates/ws-protocol/tests/comment_vectors.rs` | committed_vectors_pass | 2 local changes |
| `crates/ws-protocol/tests/connection_vectors.rs` | committed_vectors_match_the_generator | 2 local changes |
| `crates/ws-protocol/tests/connection_vectors.rs` | committed_vectors_pass | 2 local changes |
| `crates/ws-protocol/tests/directory_vectors.rs` | committed_vectors_match_the_generator | 3 local changes |
| `crates/ws-protocol/tests/directory_vectors.rs` | committed_vectors_pass | 1 local change |
| `crates/ws-protocol/tests/http_vectors.rs` | committed_vectors_match_the_generator | 3 local changes |
| `crates/ws-protocol/tests/http_vectors.rs` | committed_vectors_pass | 1 local change |
| `crates/ws-protocol/tests/identity_export_vectors.rs` | committed_vector_is_current | 1 local change |
| `crates/ws-protocol/tests/identity_export_vectors.rs` | committed_vector_opens | 1 local change |
| `crates/ws-protocol/tests/identity_vectors.rs` | committed_vectors_match_the_generator | 3 local changes |
| `crates/ws-protocol/tests/identity_vectors.rs` | committed_vectors_pass | 1 local change |
| `crates/ws-protocol/tests/key_sharing_vectors.rs` | committed_vectors_match_the_generator | 4 local changes |
| `crates/ws-protocol/tests/messaging_vectors.rs` | committed_vectors_match_the_generator | 4 local changes |
| `crates/ws-protocol/tests/messaging_vectors.rs` | committed_vectors_pass | 2 local changes |
| `crates/ws-protocol/tests/messaging_vectors.rs` | what_a_device_keeps_of_a_message_passes_the_check_of_a_report | a pull request |
| `crates/ws-protocol/tests/post_vectors.rs` | committed_vectors_match_the_generator | 3 local changes |
| `crates/ws-protocol/tests/post_vectors.rs` | committed_vectors_pass | 1 local change |
| `crates/ws-protocol/tests/vectors.rs` | committed_vectors_match_the_generator | 3 local changes |
| `crates/ws-protocol/tests/vectors.rs` | committed_vectors_pass | 1 local change |
| `crates/ws-storage-http/src/serve/abort/tests.rs` | an_abort_refuses_every_byte_after_it | 1 local change |
| `crates/ws-storage-http/src/serve/abort/tests.rs` | an_abort_waits_for_a_write_in_progress_and_no_write_starts_after_it | 1 local change |
| `crates/ws-storage/src/tests/accounts.rs` | rows_from_before_the_accounting_count_for_no_account | 1 local change |
| `crates/ws-storage/src/tests/cancel.rs` | a_start_dropped_between_reservation_and_creation_releases_the_grant | 1 local change |
| `crates/ws-storage/src/tests/cancel.rs` | an_abort_dropped_halfway_still_releases_the_grant | 1 local change |
| `crates/ws-storage/src/tests/cancel.rs` | finish_dropped_after_the_bytes_are_durable | 1 local change |
| `crates/ws-storage/src/tests/cancel.rs` | finish_dropped_after_the_bytes_verified | 1 local change |
| `crates/ws-storage/src/tests/cancel.rs` | finish_dropped_inside_step_one | 1 local change |
| `packages/api-client/test/generated.test.ts` | match a fresh rendering of the API documents | 1 local change |
| `packages/api-client/test/generated.test.ts` | the signature table marks exactly the operations the spec secures | 2 local changes |
| `packages/crypto/test/account.hub.test.ts` | the hub verifies signatures over percent-encoded queries, empty and JSON bodies | 1 local change |
| `packages/crypto/test/messages.hub.test.ts` | a backup counts only as the one of the device that wrote it | 1 local change |
| `packages/crypto/test/messages.hub.test.ts` | a device deletes the backups that it took over once theirs are signed out | 1 local change |
| `packages/crypto/test/publish.test.ts` | a hub that cannot say whether it has the post leaves the manifest | 1 local change |
| `packages/crypto/test/publish.test.ts` | a post with images whose answer was lost is published, and its manifest stays | 1 local change |
| `packages/crypto/test/publish.test.ts` | a text post whose answer was lost is published, and abandoning says so | 1 local change |
| `packages/crypto/test/publish.test.ts` | abandoning while a run sends the post: the hub had not taken it | 1 local change |
| `packages/crypto/test/publish.test.ts` | abandoning while a run sends the post: the hub took it first | 1 local change |
| `packages/crypto/test/stories.hub.test.ts` | a video story is read back with what a player may load, and withheld without it | 1 local change |
| `packages/ui/src/__tests__/feed-components.test.tsx` | sets nothing that would clip text when it grows | 1 local change |
| `packages/ui/src/__tests__/icons.test.tsx` | mirrors what points along the reading direction, and nothing else | 1 local change |

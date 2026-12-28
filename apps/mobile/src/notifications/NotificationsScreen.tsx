import { excerptOf, Panel, PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { bylinesOf, storesFor, useLeaveOut } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import {
  followerOf,
  type NotificationEntry,
  notificationSentence,
  readNotificationsPage,
} from "./notifications";

const WORDS: DecisionsWords = {
  title: "notifications.title",
  intro: "notifications.intro",
  ...(COLLABORATIONS_OFFERED && { note: "notifications.work" }),
  loading: "notifications.loading",
  empty: "notifications.empty",
  rule: null,
  more: "notifications.more",
  loadingMore: "notifications.loadingMore",
};

const VOICE_WORDS: DecisionsWords = {
  ...WORDS,
  title: "notifications.voice.title",
  intro: "notifications.voice.intro",
  ...(COLLABORATIONS_OFFERED && { note: "notifications.voice.work" }),
  empty: "notifications.voice.empty",
};

/** Enough of a post to know it by: about two lines on a phone. */
const EXCERPT = 80;

/**
 * The account's notifications, or those of `organisation`, newest first, each
 * with the links to where the person reads it.
 */
export function NotificationsScreen({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation?: string;
}) {
  const { notifications, blockStore, newNotificationsOf } = storesFor(api);
  const [list] = useState(() =>
    organisation === undefined
      ? notifications
      : new PagedList<NotificationEntry>((cursor) =>
          readNotificationsPage(
            api,
            cursor,
            (accounts) => bylinesOf(api, accounts),
            (id) => newNotificationsOf(organisation).shown(id),
            organisation,
          ),
        ),
  );
  useLeaveOut(blockStore, list, followerOf);
  return (
    <DecisionsPage
      list={list}
      words={organisation === undefined ? WORDS : VOICE_WORDS}
      testID="notifications"
    >
      {(entry) => (
        <NotificationPanel
          key={entry.id}
          entry={entry}
          account={organisation ?? api.account}
          voice={organisation !== undefined}
        />
      )}
    </DecisionsPage>
  );
}

/** One notification, with the links its kind names. */
function NotificationPanel({
  entry,
  account,
  voice,
}: {
  entry: NotificationEntry;
  account: string;
  voice: boolean;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { notification, follower, post, complaint } = entry;
  const words = post?.parts
    .map((part) => (part.kind === "text" ? part.text : ""))
    .join(" ")
    .trim();
  const { sentence, since, role, links } = notificationSentence(notification, account, voice);
  const said = role?.(intl);
  return (
    <Panel gap="md" testID="notification">
      <Text variant="title" level={2}>
        {intl.formatMessage(
          { id: "notifications.heading" },
          { date: dateOf(notification.made_at) },
        )}
      </Text>
      <Text>
        {intl.formatMessage(
          { id: complaint ?? sentence },
          { ...(since !== undefined && { date: dateOf(since) }), ...(said && { role: said.name }) },
        )}
      </Text>
      {said && <Text>{said.means}</Text>}
      {post !== undefined && (
        <Text tone="muted">
          {words
            ? intl.formatMessage(
                { id: voice ? "notifications.voice.post" : "notifications.yourPost" },
                { text: isolate(excerptOf(words.replace(/\s+/g, " "), EXCERPT)) },
              )
            : intl.formatMessage(
                { id: voice ? "notifications.voice.postOf" : "notifications.yourPostOf" },
                { date: dateOf(post.publishedAt) },
              )}
        </Text>
      )}
      {follower !== undefined && (
        <BylineView
          byline={bylineOf(follower.byline, intl, (handle) =>
            linkTo(pageHref(handle, follower.account)),
          )}
        />
      )}
      {links.map((l) => (
        <PillButton key={l.label} label={intl.formatMessage({ id: l.label })} {...linkTo(l.href)} />
      ))}
    </Panel>
  );
}

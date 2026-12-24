import { excerptOf, Panel, PillButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import type { AccountApi } from "../session/controller";
import { storesFor, useLeaveOut } from "../state/accountStores";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { followerOf, type NotificationEntry, notificationSentence } from "./notifications";

const WORDS: DecisionsWords = {
  title: "notifications.title",
  intro: "notifications.intro",
  loading: "notifications.loading",
  empty: "notifications.empty",
  rule: null,
  more: "notifications.more",
  loadingMore: "notifications.loadingMore",
};

/** Enough of a post to know it by: about two lines on a phone. */
const EXCERPT = 80;

/** The account's notifications, newest first, each with the links to where the person reads it. */
export function NotificationsScreen({ api }: { api: AccountApi }) {
  const { notifications, blockStore } = storesFor(api);
  useLeaveOut(blockStore, notifications, followerOf);
  return (
    <DecisionsPage list={notifications} words={WORDS} testID="notifications">
      {(entry) => <NotificationPanel key={entry.id} entry={entry} account={api.account} />}
    </DecisionsPage>
  );
}

/** One notification, with the links its kind names. */
function NotificationPanel({ entry, account }: { entry: NotificationEntry; account: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { notification, follower, post, complaint } = entry;
  const words = post?.parts
    .map((part) => (part.kind === "text" ? part.text : ""))
    .join(" ")
    .trim();
  const { sentence, since, links } = notificationSentence(notification, account);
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
          since === undefined ? undefined : { date: dateOf(since) },
        )}
      </Text>
      {post !== undefined && (
        <Text tone="muted">
          {words
            ? intl.formatMessage(
                { id: "notifications.yourPost" },
                { text: isolate(excerptOf(words.replace(/\s+/g, " "), EXCERPT)) },
              )
            : intl.formatMessage(
                { id: "notifications.yourPostOf" },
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

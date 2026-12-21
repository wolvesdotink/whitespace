import { Panel, PillButton, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { type NotificationEntry, notificationSentence } from "./notifications";

const WORDS: DecisionsWords = {
  title: "notifications.title",
  intro: "notifications.intro",
  loading: "notifications.loading",
  empty: "notifications.empty",
  more: "notifications.more",
  loadingMore: "notifications.loadingMore",
};

/** The account's notifications, newest first, each with a link to where the person reads it. */
export function NotificationsScreen({ api }: { api: AccountApi }) {
  return (
    <DecisionsPage list={storesFor(api).notifications} words={WORDS} testID="notifications">
      {(entry) => <NotificationPanel key={entry.id} entry={entry} />}
    </DecisionsPage>
  );
}

/**
 * One notification. A removal links to the decisions page, not to its
 * statement: that page lists statements in pages and has no address for
 * one, and a case id in the address would stay in the browser's history.
 */
function NotificationPanel({ entry }: { entry: NotificationEntry }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { notification } = entry;
  const sentence = notificationSentence(notification);
  return (
    <Panel gap="md" testID="notification">
      <Text variant="title" level={2}>
        {intl.formatMessage(
          { id: "notifications.heading" },
          { date: dateOf(notification.made_at) },
        )}
      </Text>
      <Text>{intl.formatMessage({ id: sentence.id })}</Text>
      {sentence.decisions && (
        <PillButton
          label={intl.formatMessage({ id: "statements.link" })}
          {...linkTo("/decisions")}
        />
      )}
    </Panel>
  );
}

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

/** The account's notifications, newest first, each with the links to where the person reads it. */
export function NotificationsScreen({ api }: { api: AccountApi }) {
  return (
    <DecisionsPage list={storesFor(api).notifications} words={WORDS} testID="notifications">
      {(entry) => <NotificationPanel key={entry.id} entry={entry} />}
    </DecisionsPage>
  );
}

/** One notification, with the links its kind names. */
function NotificationPanel({ entry }: { entry: NotificationEntry }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { notification } = entry;
  const { sentence, links } = notificationSentence(notification);
  return (
    <Panel gap="md" testID="notification">
      <Text variant="title" level={2}>
        {intl.formatMessage(
          { id: "notifications.heading" },
          { date: dateOf(notification.made_at) },
        )}
      </Text>
      <Text>{intl.formatMessage({ id: sentence })}</Text>
      {links.map((l) => (
        <PillButton
          key={String(l.href)}
          label={intl.formatMessage({ id: l.label })}
          {...linkTo(l.href)}
        />
      ))}
    </Panel>
  );
}

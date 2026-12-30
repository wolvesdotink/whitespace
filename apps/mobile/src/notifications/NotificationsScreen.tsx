import {
  excerptOf,
  IconButton,
  type IconName,
  IconTile,
  PillButton,
  Text,
  through,
  useTheme,
} from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { Pressable, StyleSheet, useWindowDimensions, View } from "react-native";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { isolate } from "../i18n/isolate";
import { fullDate, timeOf } from "../i18n/when";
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
  intro: "notifications.short",
  about: {
    label: "notifications.about",
    texts: [
      "notifications.intro",
      ...(COLLABORATIONS_OFFERED ? ["notifications.work" as const] : []),
    ],
  },
  loading: "notifications.loading",
  empty: "notifications.empty",
  rule: null,
  more: "notifications.more",
  loadingMore: "notifications.loadingMore",
};

const VOICE_WORDS: DecisionsWords = {
  ...WORDS,
  title: "notifications.voice.title",
  intro: "notifications.voice.short",
  about: {
    label: "notifications.about",
    texts: [
      "notifications.voice.intro",
      ...(COLLABORATIONS_OFFERED ? ["notifications.voice.work" as const] : []),
    ],
  },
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
      madeAt={({ notification }) => notification.made_at}
    >
      {(entry) => (
        <NotificationRow
          key={entry.id}
          entry={entry}
          account={organisation ?? api.account}
          voice={organisation !== undefined}
        />
      )}
    </DecisionsPage>
  );
}

/** What a notification is about, by the first part of the message its first link leads with. */
const ICONS: Readonly<Record<string, IconName>> = {
  collaborations: "briefcase",
  collections: "bookmark",
  comments: "comments",
  money: "wallet",
  organisations: "building",
  projects: "folder",
  reports: "flag",
  statements: "shield",
  stories: "photo",
};

/** The least width, in text of the usual size, that has room for the way on beside the words. */
const WITH_ARROW = 300;

/**
 * One notification: what happened, of which post, and when. The one link its
 * kind names is an arrow at the end, and a press anywhere on the row follows it
 * too. Several links are named, one under the other.
 */
function NotificationRow({
  entry,
  account,
  voice,
}: {
  entry: NotificationEntry;
  account: string;
  voice: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { width, fontScale } = useWindowDimensions();
  const { notification, follower, post, complaint } = entry;
  const words = post?.parts
    .map((part) => (part.kind === "text" ? part.text : ""))
    .join(" ")
    .trim();
  const { sentence, since, role, links } = notificationSentence(notification, account, voice);
  const said = role?.(intl);
  const [first] = links;
  const only = links.length === 1 ? first : undefined;
  const way = only && linkTo(only.href);
  const icon = follower === undefined ? ICONS[first?.label.split(".")[0] ?? ""] : "user";
  const made = notification.made_at;
  return (
    <View testID="notification">
      {way !== undefined && (
        <Pressable
          accessible={false}
          focusable={false}
          tabIndex={-1}
          onPress={way.onPress}
          style={StyleSheet.absoluteFill}
        />
      )}
      <View
        style={[
          {
            flexDirection: "row",
            flexWrap: width / fontScale < WITH_ARROW ? "wrap" : "nowrap",
            gap: theme.space.md,
          },
          through,
        ]}
      >
        <IconTile icon={icon ?? "bell"} />
        <View
          style={[
            { flexGrow: 1, flexShrink: 1, flexBasis: WITH_ARROW / 3, gap: theme.space.xs },
            through,
          ]}
        >
          <Text>
            {intl.formatMessage(
              { id: complaint ?? sentence },
              {
                ...(since !== undefined && { date: dateOf(since) }),
                ...(said && { role: said.name }),
              },
            )}
          </Text>
          {said && (
            <Text variant="caption" tone="muted">
              {said.means}
            </Text>
          )}
          {post !== undefined && (
            <Text variant="caption" tone="muted">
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
          {links.length > 1 && (
            <View style={{ alignItems: "flex-start", gap: theme.space.sm }}>
              {links.map((l) => (
                <PillButton
                  key={l.label}
                  label={intl.formatMessage({ id: l.label })}
                  {...linkTo(l.href)}
                />
              ))}
            </View>
          )}
          <Text variant="caption" tone="muted" spoken={fullDate(made, intl)}>
            {timeOf(made, intl)}
          </Text>
        </View>
        {only !== undefined && way !== undefined && (
          <View style={{ alignSelf: "center", marginStart: "auto" }}>
            <IconButton icon="forward" label={intl.formatMessage({ id: only.label })} {...way} />
          </View>
        )}
      </View>
    </View>
  );
}

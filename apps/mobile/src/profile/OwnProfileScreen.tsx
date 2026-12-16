import { EmptyState, IconButton, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect, useRouter } from "expo-router";
import { useCallback, useEffect, useMemo } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { PageHeader } from "../page/PageHeader";
import { Timeline, type TimelineItem } from "../page/Timeline";
import type { AccountApi, OwnPost } from "../session/controller";
import { messageOf } from "../session/problems";
import { useOwnProfile } from "./useOwnProfile";

/**
 * The profile tab of the signed-in account: the page header with what only
 * the owner sees, and the account's posts, newest first. The shell draws at
 * once; the profile, the numbers and the posts load after it.
 */
export function OwnProfileScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const theme = useTheme();
  const own = useOwnProfile(api);
  const { loadHeader, loadFirstPage } = own;

  // The header loads again each time the tab comes into view, so an edit
  // shows at once. The posts load once and on refresh.
  useFocusEffect(
    useCallback(() => {
      void loadHeader();
    }, [loadHeader]),
  );
  useEffect(() => {
    void loadFirstPage();
  }, [loadFirstPage]);

  const items = useMemo(
    () => own.posts.items.map((post) => timelineItem(post, intl)),
    [own.posts.items, intl],
  );

  // The row shows in every state of the header, so the device screen, and
  // with it signing out, can always be reached: also when the hub no longer
  // accepts this device and every read fails.
  const toolbar = (withEdit: boolean) => (
    <View
      style={{ flexGrow: 1, flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
      testID="profile-actions"
    >
      {withEdit && (
        <PillButton
          label={intl.formatMessage({ id: "ownProfile.edit" })}
          onPress={() => router.push("/edit-profile")}
        />
      )}
      <View style={{ flexDirection: "row", marginStart: "auto" }}>
        <IconButton
          icon="refresh"
          label={intl.formatMessage({ id: "ownProfile.refresh" })}
          onPress={() => void own.refresh()}
        />
        <IconButton
          icon="settings"
          label={intl.formatMessage({ id: "ownProfile.device" })}
          onPress={() => router.push("/account")}
        />
      </View>
    </View>
  );

  let header: React.ReactElement;
  if (own.profile.kind === "loading") {
    header = (
      <Panel testID="profile-header-loading" gap="lg">
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "ownProfile.loading" })}
        </Text>
        {toolbar(false)}
      </Panel>
    );
  } else if (own.profile.kind === "error") {
    // A device the hub no longer accepts gets nothing from trying again.
    // Its way on is the device screen, which signs it out.
    const notAccepted = own.profile.problem.kind === "device_not_accepted";
    header = (
      <Panel gap="lg">
        <ProblemNotice
          problem={own.profile.problem}
          action={
            notAccepted
              ? {
                  label: intl.formatMessage({ id: "account.signOut" }),
                  onPress: () => router.push("/account"),
                }
              : {
                  label: intl.formatMessage({ id: "common.tryAgain" }),
                  onPress: own.retryHeader,
                }
          }
        />
        {toolbar(false)}
      </Panel>
    );
  } else if (own.profile.value === null) {
    header = (
      <Panel gap="lg">
        <EmptyState
          icon="user"
          title={intl.formatMessage({ id: "ownProfile.noneTitle" })}
          body={intl.formatMessage({ id: "ownProfile.noneBody" })}
          action={{
            label: intl.formatMessage({ id: "ownProfile.noneAction" }),
            onPress: () => router.push("/edit-profile"),
          }}
        />
        {toolbar(false)}
      </Panel>
    );
  } else {
    const profile = own.profile.value;
    const numbers = own.numbers;
    header = (
      <PageHeader
        testID="profile-header"
        name={profile.display_name}
        identifier={intl.formatMessage({ id: "ownProfile.handle" }, { handle: profile.handle })}
        {...(profile.bio !== null && profile.bio !== undefined && { description: profile.bio })}
        ownerOnly={
          <View style={{ gap: theme.space.xs }} testID="profile-own-numbers">
            {numbers.kind === "ready" ? (
              <Text variant="label">
                {intl.formatMessage(
                  { id: "ownProfile.numbers" },
                  {
                    followedBy: numbers.value.follower_count,
                    follows: numbers.value.following_count,
                  },
                )}
              </Text>
            ) : numbers.kind === "error" ? (
              <Text tone="muted">{intl.formatMessage(messageOf(numbers.problem))}</Text>
            ) : null}
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "ownProfile.numbersPrivate" })}
            </Text>
          </View>
        }
        actions={toolbar(true)}
      />
    );
  }

  const first = own.posts.first;
  const more = own.posts.more;
  return (
    <Timeline
      testID="own-timeline"
      header={header}
      items={items}
      rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
      label={intl.formatMessage({ id: "timeline.label" })}
      readMore={intl.formatMessage({ id: "feed.readMore" })}
      showLess={intl.formatMessage({ id: "feed.showLess" })}
      empty={{
        title: intl.formatMessage({ id: "timeline.emptyTitle" }),
        body: intl.formatMessage({ id: "timeline.emptyBody" }),
      }}
      status={
        first.kind === "loading"
          ? { kind: "loading", label: intl.formatMessage({ id: "timeline.loading" }) }
          : first.kind === "error"
            ? {
                kind: "error",
                message: intl.formatMessage(messageOf(first.problem)),
                retry: {
                  label: intl.formatMessage({ id: "common.tryAgain" }),
                  onPress: own.retryPosts,
                },
              }
            : { kind: "ready" }
      }
      more={
        more.kind === "end"
          ? { kind: "end" }
          : more.kind === "loading"
            ? { kind: "loading", label: intl.formatMessage({ id: "timeline.loadingMore" }) }
            : more.kind === "error"
              ? {
                  kind: "error",
                  message: intl.formatMessage(messageOf(more.problem)),
                  retry: {
                    label: intl.formatMessage({ id: "common.tryAgain" }),
                    onPress: () => void own.loadMore(),
                  },
                }
              : {
                  kind: "idle",
                  load: {
                    label: intl.formatMessage({ id: "timeline.loadMore" }),
                    onPress: () => void own.loadMore(),
                  },
                }
      }
      refresh={{ refreshing: own.refreshing, onRefresh: () => void own.refresh() }}
    />
  );
}

function timelineItem(post: OwnPost, intl: ReturnType<typeof useIntl>): TimelineItem {
  switch (post.kind) {
    case "text":
      return {
        id: post.id,
        kind: "text",
        text: post.text,
        date: intl.formatDate(new Date(post.publishedAt * 1000), { dateStyle: "medium" }),
      };
    case "unverified":
      return {
        id: post.id,
        kind: "notice",
        text: intl.formatMessage({ id: "timeline.unverified" }),
      };
    case "unsupported":
      return {
        id: post.id,
        kind: "notice",
        text: intl.formatMessage({ id: "timeline.unsupported" }),
      };
  }
}

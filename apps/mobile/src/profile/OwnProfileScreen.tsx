import { EmptyState, IconButton, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useFocusEffect, useIsFocused, useRouter } from "expo-router";
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ShownPartners } from "../collaborations/ShownPartners";
import { CommentsLink } from "../comments/CommentsLink";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { HighlightRow } from "../highlights/HighlightRow";
import { MESSAGES_OFFERED } from "../messages/offered";
import { MESSAGES_PATH } from "../messages/routes";
import { RECEIVE_PATH } from "../money/routes";
import { useLinkTo } from "../navigation/useLinkTo";
import { ShownOrganisations } from "../organisations/FoundOrganisations";
import { listMore, listStatus, postItem } from "../page/lists";
import { PageHeader } from "../page/PageHeader";
import { Timeline } from "../page/Timeline";
import { likersHref, postPagesHref } from "../people/routes";
import { PlacesLine } from "../places/PlacesLine";
import { readByOf } from "../places/pages";
import type { AccountApi } from "../session/controller";
import { ShareButton } from "../share/ShareButton";
import { storesFor, useSnapshot } from "../state/accountStores";
import { pictureOf } from "../state/pictures";
import { useHeld } from "../statements/useHeld";
import { StoriesLink } from "../stories/StoriesLink";
import { PostMenu } from "./PostMenu";
import { type Loaded, useOwnProfile } from "./useOwnProfile";

/**
 * The profile tab of the signed-in account: the page header with what only
 * the owner sees, and the account's posts, newest first. The shell draws at
 * once; the profile, the numbers and the posts load after it.
 */
export function OwnProfileScreen({
  api,
  reminder,
}: {
  api: AccountApi;
  /** What the person still has to do for their account, above the header. */
  reminder?: ReactNode;
}) {
  const intl = useIntl();
  const router = useRouter();
  const linkTo = useLinkTo();
  const theme = useTheme();
  const own = useOwnProfile(api);
  const { loadHeader } = own;
  const { ownPosts, highlights, announcer, images, newNotifications } = storesFor(api);
  const fresh = useSnapshot(newNotifications);
  const focused = useIsFocused();
  const waits = useHeld(api).length > 0;
  const posts = useSnapshot(ownPosts);
  const start = useRef<FocusTarget>(null);
  // Deleting the last story leads here. The announcement that says so shows
  // until the next one, or until the person leaves this tab.
  const said = useSnapshot(announcer);
  const [left, setLeft] = useState<number>();
  useFocusEffect(useCallback(() => () => setLeft(announcer.getSnapshot()?.id), [announcer]));
  const storyDeleted = said?.message === "stories.deleted" && said.id !== left;

  // The header loads again each time the tab comes into view, so an edit,
  // a follow or an unfollow shows in the numbers at once. The posts load
  // when the tab first shows, on refresh, after this device publishes a
  // post, and when the tab shows after a send whose answer was lost.
  useFocusEffect(
    useCallback(() => {
      void loadHeader();
      void ownPosts.load();
      void highlights.load();
    }, [loadHeader, ownPosts, highlights]),
  );
  const refresh = () => {
    void loadHeader();
    void ownPosts.refresh();
    void highlights.refresh();
  };

  const items = useMemo(
    () =>
      posts.items.map((post) => {
        // The hub serves an address and comments only of a post that everyone reads,
        // and nobody likes one that only its author does.
        const readBy = post.kind === "text" ? readByOf(post) : null;
        const open = readBy === null || readBy === "everyone";
        return postItem(post, intl, {
          menu: (
            <>
              {open && <CommentsLink postId={post.id} author={api.account} />}
              {post.kind === "text" && open && <ShareButton post={post.id} />}
              <PostMenu
                onDelete={async () => {
                  const answer = await api.deletePost(post.id);
                  if (!answer.ok) return answer;
                  ownPosts.filter((item) => item.id !== post.id);
                  // The focused menu left with its post.
                  focus(start.current);
                  announcer.say("postMenu.deleted");
                  return { ok: true };
                }}
                {...(post.kind === "text" && {
                  links: [
                    ...(readBy === "author"
                      ? []
                      : [
                          {
                            href: likersHref(post.id),
                            label: intl.formatMessage({ id: "likers.open" }),
                          },
                        ]),
                    ...(post.places !== undefined
                      ? [
                          {
                            href: postPagesHref(post.id),
                            label: intl.formatMessage({ id: "places.title" }),
                          },
                        ]
                      : []),
                  ],
                })}
              />
              {post.kind === "text" && <PlacesLine post={post} />}
            </>
          ),
        });
      }),
    [posts.items, intl, api, ownPosts, announcer],
  );

  // The row shows in every state of the header, so the notifications and the
  // account screen, and with it signing out, can always be reached: also when the hub no longer
  // accepts this device and every read fails.
  const toolbar = (handle?: string) => (
    <View
      // It may shrink to the header's width, so its buttons wrap inside it.
      style={{
        flexGrow: 1,
        flexShrink: 1,
        minWidth: 0,
        flexDirection: "row",
        flexWrap: "wrap",
        gap: theme.space.sm,
      }}
      testID="profile-actions"
    >
      <PillButton
        label={intl.formatMessage({ id: fresh ? "notifications.linkNew" : "notifications.link" })}
        {...linkTo("/inbox")}
      />
      {MESSAGES_OFFERED && (
        <PillButton
          label={intl.formatMessage({ id: "messages.title" })}
          {...linkTo(MESSAGES_PATH)}
        />
      )}
      {handle !== undefined && (
        <>
          <PillButton
            label={intl.formatMessage({ id: "ownProfile.edit" })}
            onPress={() => router.push("/edit-profile")}
          />
          {/* Before the link, which shows only while a story is live, so
              its coming and going moves nothing else. */}
          <PillButton
            label={intl.formatMessage({ id: "ownProfile.newStory" })}
            onPress={() => router.push("/new-story")}
          />
          <StoriesLink api={api} account={api.account} />
        </>
      )}
      {/* The icons stay together, also where the pills leave them no room.
          Sharing comes last, so that what it says stands under them all. */}
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          justifyContent: "flex-end",
          maxWidth: "100%",
          marginStart: "auto",
        }}
        testID="profile-icons"
      >
        <IconButton
          icon="refresh"
          label={intl.formatMessage({ id: "ownProfile.refresh" })}
          onPress={refresh}
        />
        <IconButton
          icon="settings"
          label={intl.formatMessage({ id: "ownProfile.account" })}
          onPress={() => router.push("/account")}
        />
        {handle !== undefined && <ShareButton handle={handle} />}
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
        {toolbar()}
      </Panel>
    );
  } else if (own.profile.kind === "error") {
    // A device the hub no longer accepts gets nothing from trying again.
    // Its way on is the account screen, which signs it out.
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
        {toolbar()}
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
        {toolbar()}
      </Panel>
    );
  } else {
    const profile = own.profile.value;
    const numbers = own.numbers;
    header = (
      <PageHeader
        testID="profile-header"
        name={profile.display_name}
        avatar={pictureOf(profile.account, profile.picture, true)}
        identifier={intl.formatMessage({ id: "ownProfile.handle" }, { handle: profile.handle })}
        {...(profile.bio !== null && profile.bio !== undefined && { description: profile.bio })}
        links={profile.links}
        title={profile.title}
        notice={profile.legal_notice}
        ownerOnly={
          <View style={{ gap: theme.space.xs }} testID="profile-own-numbers">
            {profile.removed_fields.map(({ field }) => (
              <Text key={field}>{intl.formatMessage({ id: "ownProfile.removed" }, { field })}</Text>
            ))}
            {profile.removed_fields.some(
              ({ field }) => field !== "goal" && field !== "legal_notice",
            ) && (
              <View style={{ alignItems: "flex-start" }}>
                <PillButton
                  {...linkTo("/edit-profile")}
                  label={intl.formatMessage({ id: "ownProfile.removedAction" })}
                />
              </View>
            )}
            {profile.removed_fields.some(({ field }) => field === "goal") && (
              <View style={{ alignItems: "flex-start" }}>
                <PillButton
                  {...linkTo(RECEIVE_PATH)}
                  label={intl.formatMessage({ id: "money.goal.change" })}
                />
              </View>
            )}
            {profile.legal_notice != null && (
              <View style={{ alignItems: "flex-start" }}>
                <PillButton
                  {...linkTo(RECEIVE_PATH)}
                  label={intl.formatMessage({ id: "organisation.changeNotice" })}
                />
              </View>
            )}
            {numbers.kind === "ready" ? (
              <>
                <Text variant="label">
                  {intl.formatMessage(
                    { id: "ownProfile.numbers" },
                    {
                      followedBy: numbers.value.follower_count,
                      follows: numbers.value.following_count,
                    },
                  )}
                </Text>
                <Text variant="caption" tone="muted">
                  {intl.formatMessage({ id: "ownProfile.numbersPrivate" })}
                </Text>
              </>
            ) : numbers.kind === "error" ? (
              <ProblemNotice problem={numbers.problem} />
            ) : null}
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              <PillButton
                {...linkTo("/followers")}
                label={intl.formatMessage({ id: "ownProfile.followersLink" })}
              />
              <PillButton
                {...linkTo("/following")}
                label={intl.formatMessage({ id: "ownProfile.followingLink" })}
              />
              <PillButton
                {...linkTo("/blocked-accounts")}
                label={intl.formatMessage({ id: "block.listLink" })}
              />
            </View>
          </View>
        }
        actions={toolbar(profile.handle)}
      />
    );
  }

  // The public read of the posts leaves out a closed account's, also for the
  // person. Only the signed read of the numbers says that it is closed.
  const { numbers } = own;
  const closed = saysClosed(numbers);
  const unsure = numbers.kind === "loading" && posts.items.length === 0;
  // What was read while it was closed holds no posts, so the next look at
  // this tab reads them again, in case a complaint opened the account.
  useEffect(() => {
    if (saysClosed(numbers)) ownPosts.markStale();
  }, [numbers, ownPosts]);
  return (
    <Timeline
      testID="own-timeline"
      images={{ store: images, active: focused }}
      startRef={start}
      header={
        <View style={{ gap: theme.space.lg }}>
          {storyDeleted && (
            <Text testID="story-deleted">{intl.formatMessage({ id: "stories.deleted" })}</Text>
          )}
          {reminder}
          {waits && (
            <Panel gap="md" testID="waits">
              <Text>{intl.formatMessage({ id: "ownProfile.waits" })}</Text>
              <PillButton
                label={intl.formatMessage({ id: "statements.link" })}
                {...linkTo("/decisions")}
              />
            </Panel>
          )}
          {header}
          <HighlightRow list={highlights} images={images} active={focused} />
          <ShownOrganisations api={api} account={api.account} />
          <ShownPartners api={api} account={api.account} />
        </View>
      }
      items={items}
      rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
      label={intl.formatMessage({ id: "timeline.label" })}
      readMore={intl.formatMessage({ id: "feed.readMore" })}
      showLess={intl.formatMessage({ id: "feed.showLess" })}
      empty={
        closed
          ? {
              icon: "user",
              title: intl.formatMessage({ id: "ownProfile.closedPosts" }),
              action: {
                label: intl.formatMessage({ id: "account.export" }),
                onPress: () => router.push("/export-data"),
              },
            }
          : {
              title: intl.formatMessage({ id: "timeline.emptyTitle" }),
              body: intl.formatMessage({ id: "timeline.emptyBody" }),
              action: {
                label: intl.formatMessage({ id: "timeline.emptyAction" }),
                onPress: () => router.navigate("/create"),
              },
            }
      }
      status={
        unsure
          ? { kind: "loading", label: intl.formatMessage({ id: "timeline.loading" }) }
          : listStatus(posts, ownPosts, intl)
      }
      more={listMore(posts, ownPosts, intl)}
      refresh={{ refreshing: posts.refreshing, onRefresh: refresh }}
    />
  );
}

function saysClosed(numbers: Loaded<unknown>): boolean {
  return numbers.kind === "error" && numbers.problem.kind === "account_closed";
}

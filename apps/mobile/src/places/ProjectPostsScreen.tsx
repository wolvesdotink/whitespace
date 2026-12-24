import { IconButton, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useCallback, useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { listMore, listStatus, postItem } from "../page/lists";
import { PageHeader } from "../page/PageHeader";
import { Timeline, type TimelineStatus } from "../page/Timeline";
import { postPagesHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { PostMenu } from "../profile/PostMenu";
import { PROJECTS_PATH } from "../projects/routes";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { Opening } from "./Opening";
import { hidesElsewhere, type PlacePage, readPlacePage } from "./pages";

/**
 * The account's own posts in one project, and taking them out: what a member
 * does who wants none of them on its page before it goes public.
 */
export function ProjectPostsScreen({ api, id }: { api: AccountApi; id: string }) {
  const leave = useLeave(PROJECTS_PATH);
  const read = useCallback(() => readPlacePage(api, "project", id), [api, id]);
  return (
    <Opening testID="project-posts" back={leave} read={read}>
      {(project) => <Posts api={api} project={project} leave={leave} />}
    </Opening>
  );
}

function Posts({
  api,
  project,
  leave,
}: {
  api: AccountApi;
  project: PlacePage;
  leave: () => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const { ownPosts, images, announcer } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  // An owner or admin may have taken a post out since the list was read.
  useEffect(() => {
    ownPosts.markStale();
    void ownPosts.load();
  }, [ownPosts]);
  const snapshot = useSnapshot(ownPosts);
  const more = listMore(snapshot, ownPosts, intl);
  // The hub lists the own posts wherever they are, so the whole list is read.
  const next = snapshot.more.kind === "idle" && !snapshot.refreshing ? snapshot.more.cursor : null;
  useEffect(() => {
    if (next !== null) void ownPosts.loadMore();
  }, [next, ownPosts]);

  // Taking a post out sends where else it shows, so no post is offered from an older read.
  const fresh = snapshot.first.kind === "ready" && !snapshot.refreshing;
  const name = isolate(project.name ?? intl.formatMessage({ id: "places.unnamed" }));
  const items = (fresh ? snapshot.items : []).flatMap((post) => {
    if (post.kind !== "text" || post.places?.project !== project.id) return [];
    // Out of a project that hides them, posts show nowhere until their author says so.
    const places = hidesElsewhere(project)
      ? { organisation: null, project: null, onTimeline: false }
      : { ...post.places, project: null };
    const nowhere = places.organisation === null && !places.onTimeline;
    const takeOut = async () => {
      const answer = await api.placePost(post.id, places);
      if (!answer.ok) return answer;
      ownPosts.update(post.id, (now) =>
        now.kind === "text" ? { ...now, places, readers: null } : now,
      );
      // The focused menu left with its post.
      focus(start.current);
      announcer.say("projectPosts.takenOut");
      return { ok: true } as const;
    };
    return [
      postItem(post, intl, {
        menu: (
          <PostMenu
            subject="projectPost"
            values={{ name, left: nowhere ? "nowhere" : "elsewhere" }}
            onDelete={takeOut}
            links={[
              { href: postPagesHref(post.id), label: intl.formatMessage({ id: "places.title" }) },
            ]}
          />
        ),
      }),
    ];
  });
  const read = listStatus(snapshot, ownPosts, intl);
  // None found yet is not none.
  const status: TimelineStatus =
    read.kind !== "ready" || items.length > 0 || (fresh && more.kind === "end")
      ? read
      : more.kind === "error"
        ? more
        : { kind: "loading", label: intl.formatMessage({ id: "timeline.loading" }) };
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID="project-posts">
      <Timeline
        testID="project-posts-timeline"
        images={{ store: images, active: focused }}
        startRef={start}
        header={
          <PageHeader
            name={intl.formatMessage({ id: "projectPosts.title" })}
            description={intl.formatMessage({ id: "projectPosts.means" }, { name })}
          />
        }
        items={items}
        rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
        label={intl.formatMessage({ id: "projectPosts.title" })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{ title: intl.formatMessage({ id: "projectPosts.none" }) }}
        status={status}
        more={more}
      />
      <BottomBar testID="project-posts-actions">
        <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}

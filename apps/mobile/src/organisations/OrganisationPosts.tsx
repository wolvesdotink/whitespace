import { IconButton, useTheme } from "@whitespace/ui";
import { useFocusEffect, useIsFocused } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { CommentsLink } from "../comments/CommentsLink";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { managesPage } from "../members/api";
import { listMore, listStatus, postItem } from "../page/lists";
import { PageHeader } from "../page/PageHeader";
import { Timeline } from "../page/Timeline";
import { postPagesHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { Opening } from "../places/Opening";
import { PlacesLine } from "../places/PlacesLine";
import { readByOf } from "../places/pages";
import { PostMenu } from "../profile/PostMenu";
import type { AccountApi, Post } from "../session/controller";
import { ShareButton } from "../share/ShareButton";
import { storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { isPublic, type Organisation } from "./api";
import { ORGANISATIONS_PATH } from "./routes";
import { edits, voiceMenu } from "./voiceMenu";

/**
 * What an organisation published in its voice, for its members, wherever it
 * shows and also while its page is not public. Each post says who sees it if
 * that is not everyone.
 */
export function OrganisationPosts({
  api,
  organisation,
}: {
  api: AccountApi;
  organisation: string;
}) {
  const leave = useLeave(ORGANISATIONS_PATH);
  const read = useCallback(() => api.organisations.read(organisation), [api, organisation]);
  return (
    <Opening testID="organisation-posts" back={leave} read={read} loading="organisation.loading">
      {(page) => <Posts api={api} page={page} leave={leave} />}
    </Opening>
  );
}

function Posts({ api, page, leave }: { api: AccountApi; page: Organisation; leave: () => void }) {
  const { id: organisation, name, role } = page;
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const { images, announcer, voicePosts } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  // The posts live as long as the page: nothing keeps them after it closes.
  const [list] = useState(
    () =>
      new PagedList<Post>(async (cursor) => {
        const answer = await api.readPosts(cursor, organisation);
        if (!answer.ok) return answer;
        const { posts, nextCursor } = answer.value;
        return { ok: true, value: { items: posts, nextCursor } };
      }),
  );
  useEffect(() => {
    voicePosts.set(organisation, list);
    return () => {
      if (voicePosts.get(organisation) === list) voicePosts.delete(organisation);
    };
  }, [voicePosts, organisation, list]);
  // Back from a post that went elsewhere it reads again, and otherwise nothing.
  useFocusEffect(useCallback(() => void list.load(), [list]));
  const snapshot = useSnapshot(list);
  const items = snapshot.items.map((post) => {
    if (post.kind !== "text") return postItem(post, intl);
    const readBy = readByOf(post);
    const { onDelete, links = [] } = voiceMenu(api, intl, { organisation, role, post: post.id });
    // While its page is not public the post shows nowhere, whatever stands there.
    const places = edits(role) &&
      isPublic(page) && {
        href: postPagesHref(post.id, organisation),
        label: intl.formatMessage({ id: "places.title" }),
      };
    const remove = async () => {
      const answer = await api.deletePost(post.id, organisation);
      if (!answer.ok) return answer;
      list.filter((item) => item.id !== post.id);
      // The focused menu left with its post.
      focus(start.current);
      announcer.say("postMenu.deleted");
      return { ok: true } as const;
    };
    return postItem(post, intl, {
      menu: (
        <>
          {/* The hub serves an address and comments only of a post that everyone reads. */}
          {(readBy === null || readBy === "everyone") && (
            <>
              <CommentsLink
                postId={post.id}
                author={organisation}
                organisation={edits(role) ? organisation : undefined}
              />
              <ShareButton post={post.id} />
            </>
          )}
          <PostMenu
            links={places ? [...links, places] : links}
            {...(onDelete && { onDelete: remove })}
          />
          <PlacesLine post={post} voice />
        </>
      ),
    });
  });
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID="organisation-posts">
      <Timeline
        testID="organisation-posts-timeline"
        images={{ store: images, active: focused }}
        startRef={start}
        header={
          <PageHeader
            name={intl.formatMessage({ id: "voicePosts.title" })}
            description={intl.formatMessage(
              { id: "voicePosts.about" },
              { name: isolate(name), all: String(managesPage({ role })) },
            )}
          />
        }
        items={items}
        rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
        label={intl.formatMessage({ id: "voicePosts.title" })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{ title: intl.formatMessage({ id: "voicePosts.none" }) }}
        status={listStatus(snapshot, list, intl)}
        more={listMore(snapshot, list, intl)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: () => void list.refresh() }}
      />
      <BottomBar testID="organisation-posts-actions">
        <IconButton icon="back" label={intl.formatMessage({ id: "common.back" })} onPress={leave} />
      </BottomBar>
    </View>
  );
}

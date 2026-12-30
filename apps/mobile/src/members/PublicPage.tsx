import type { MessageId } from "@whitespace/i18n";
import { IconButton, Panel, Text, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { BackButton } from "../components/BackButton";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useEntryItems } from "../feed/useEntryItems";
import { isolate } from "../i18n/isolate";
import { useDropGone } from "../page/LikeControl";
import { listMore, listStatus } from "../page/lists";
import { PageHeader } from "../page/PageHeader";
import { Timeline } from "../page/Timeline";
import { FollowControl, StateNotice } from "../people/FollowControl";
import { useLeave } from "../people/useLeave";
import type { PostMenuProps } from "../profile/PostMenu";
import type { AccountApi, Outcome } from "../session/controller";
import { type PageKind, pageRefusal } from "../session/problems";
import { ShareButton } from "../share/ShareButton";
import {
  entryAuthor,
  entryList,
  storesFor,
  useLeaveOut,
  useSnapshot,
} from "../state/accountStores";
import { pictureOf } from "../state/pictures";
import type { PublicWords } from "./api";

/**
 * The public page of an organisation or project, the same for a member and
 * for anyone else who is signed in: its words, what `children` adds for its
 * kind, its posts, each with its author, and the way to follow it. One that
 * is not public, one that a moderator removed and one that does not exist
 * read the same. Its owners and admins can take the posts of others off it.
 * `voiceMenu` is what the menu of a post in its own voice offers besides the
 * report; a post it deleted leaves the page. Who `edits` it decides about the
 * comments on its own posts.
 */
export function PublicPage<P extends PublicWords>({
  api,
  id,
  kind,
  read,
  words,
  followable,
  voiceMenu,
  edits,
  children,
}: {
  api: AccountApi;
  id: string;
  kind: PageKind;
  /** The same function while the screen is open. */
  read: (id: string) => Promise<Outcome<P>>;
  words: Readonly<Record<"loading" | "missing", MessageId>>;
  /** Whether the hub lets people follow a page of this kind. */
  followable: boolean;
  /** The same function while the screen is open. */
  voiceMenu?: (page: P, post: string) => PostMenuProps;
  edits?: (page: P) => boolean;
  /** `refresh` reads the posts again. */
  children: (page: P, refresh: () => void) => ReactNode;
}) {
  const intl = useIntl();
  const leave = useLeave();
  const [answer, setAnswer] = useState<Outcome<P> | null>(null);
  const load = useCallback(async () => {
    setAnswer(null);
    setAnswer(await read(id));
  }, [read, id]);
  useEffect(() => void load(), [load]);
  if (answer?.ok) {
    return (
      <Found
        api={api}
        id={id}
        kind={kind}
        page={answer.value}
        followable={followable}
        voiceMenu={voiceMenu}
        edits={edits?.(answer.value) === true}
      >
        {children}
      </Found>
    );
  }
  return (
    <ActionScreen testID={`${kind}-page`} back={leave}>
      {answer === null ? (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: words.loading })}
        </Text>
      ) : pageRefusal(answer.problem) === "not_found" ? (
        <Panel testID={`${kind}-page-missing`}>
          <Text aria-live="polite">{intl.formatMessage({ id: words.missing })}</Text>
        </Panel>
      ) : (
        <ProblemNotice
          problem={answer.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void load(),
          }}
        />
      )}
    </ActionScreen>
  );
}

function Found<P extends PublicWords>({
  api,
  id,
  kind,
  page,
  followable,
  voiceMenu,
  edits,
  children,
}: {
  api: AccountApi;
  id: string;
  kind: PageKind;
  page: P;
  followable: boolean;
  voiceMenu: ((page: P, post: string) => PostMenuProps) | undefined;
  edits: boolean;
  children: (page: P, refresh: () => void) => ReactNode;
}) {
  const { name, description, links, manages } = page;
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave();
  const focused = useIsFocused();
  const { images, likes, blockStore, followStore, announcer } = storesFor(api);
  const start = useRef<FocusTarget>(null);
  // The posts live as long as the page: nothing keeps them after it closes.
  const [list] = useState(() =>
    entryList(api, (cursor) => api.readPagePosts(id, cursor), blockStore),
  );
  useLeaveOut(blockStore, list, entryAuthor);
  useDropGone(likes, list, focused, start);
  useEffect(() => void list.load(), [list]);
  const snapshot = useSnapshot(list);
  const menuOf = useCallback(
    (post: { id: string; author: string }): PostMenuProps => {
      const leaves =
        (remove: NonNullable<PostMenuProps["onDelete"]>, said: MessageId) => async () => {
          const answer = await remove();
          if (!answer.ok) return answer;
          list.filter((entry) => entry.id !== post.id);
          // The focused menu left with its post.
          focus(start.current);
          announcer.say(said);
          return { ok: true } as const;
        };
      // A post in the voice of the page is its own, and not attached to it.
      if (post.author === id) {
        const { onDelete, ...menu } = voiceMenu?.(page, post.id) ?? {};
        return onDelete ? { ...menu, onDelete: leaves(onDelete, "postMenu.deleted") } : menu;
      }
      if (!manages) return {};
      return {
        subject: "pagePost",
        values: { name: isolate(name) },
        onDelete: leaves(() => api.takeOffPage(post.id, id), "pagePost.takenOff"),
      };
    },
    [api, id, page, name, manages, voiceMenu, list, announcer],
  );
  const items = useEntryItems(api, snapshot.items, menuOf, edits ? id : undefined);
  const refresh = () => void list.refresh();
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID={`${kind}-page`}>
      <Timeline
        testID="page-timeline"
        images={{ store: images, active: focused }}
        startRef={start}
        header={
          <View style={{ gap: theme.space.lg }}>
            <PageHeader
              name={name}
              avatar={pictureOf(id, page.picture)}
              description={description}
              links={links}
              corner={
                <>
                  <IconButton
                    icon="refresh"
                    variant="soft"
                    label={intl.formatMessage({ id: "accountPage.refresh" })}
                    onPress={refresh}
                  />
                  <ShareButton
                    {...(kind === "project" ? { project: id } : { organisation: id })}
                    variant="soft"
                  />
                </>
              }
            />
            {children(page, refresh)}
          </View>
        }
        items={items}
        rule={intl.formatMessage({ id: "timeline.rule.newestFirst" })}
        label={intl.formatMessage({ id: "accountPage.postsLabel" }, { name: isolate(name) })}
        readMore={intl.formatMessage({ id: "feed.readMore" })}
        showLess={intl.formatMessage({ id: "feed.showLess" })}
        empty={{
          title: intl.formatMessage({ id: "timeline.emptyTitle" }),
          body: intl.formatMessage({ id: "accountPage.emptyBody" }, { name: isolate(name) }),
        }}
        status={listStatus(snapshot, list, intl)}
        more={listMore(snapshot, list, intl)}
        refresh={{ refreshing: snapshot.refreshing, onRefresh: refresh }}
      />
      <BottomBar testID="page-actions">
        {followable && <StateNotice store={followStore} account={id} />}
        <BackButton onPress={leave} />
        {followable && <FollowControl api={api} account={id} name={name} page={kind} />}
      </BottomBar>
    </View>
  );
}

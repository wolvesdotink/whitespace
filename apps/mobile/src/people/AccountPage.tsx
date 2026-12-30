import { IconButton, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useIsFocused, useRouter } from "expo-router";
import {
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { AskLink } from "../collaborations/AskScreen";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { askHref } from "../collaborations/routes";
import { ShownPartners } from "../collaborations/ShownPartners";
import { CommentsLink } from "../comments/CommentsLink";
import { ActionScreen } from "../components/ActionScreen";
import { BackButton } from "../components/BackButton";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { HighlightRow } from "../highlights/HighlightRow";
import { isolate } from "../i18n/isolate";
import { MESSAGES_OFFERED } from "../messages/offered";
import { conversationHref } from "../messages/routes";
import { RaisedPanel } from "../money/Raised";
import { supportHref } from "../money/routes";
import { SupportersLink } from "../money/Supporters";
import { SupportLink } from "../money/SupportScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { ShownOrganisations } from "../organisations/FoundOrganisations";
import { LikeControl, useDropGone, useShown } from "../page/LikeControl";
import { listMore, listStatus, postItem } from "../page/lists";
import { PageHeader } from "../page/PageHeader";
import { Timeline, type TimelineProps } from "../page/Timeline";
import { ReportMenu, ReportPageLink } from "../report/ReportLink";
import type { AccountApi, Post, PublicProfile, ReaderApi, VisitorApi } from "../session/controller";
import { ShareButton } from "../share/ShareButton";
import { highlightList, storesFor, useSnapshot } from "../state/accountStores";
import type { ImageStore } from "../state/images";
import { PagedList } from "../state/pagedList";
import { pictureOf } from "../state/pictures";
import { StoriesLink } from "../stories/StoriesLink";
import { useVisitorImages } from "../visitor/useVisitorImages";
import { VisitorLine } from "../visitor/VisitorLine";
import { BlockControl } from "./BlockControl";
import { FollowControl, StateNotice } from "./FollowControl";
import { type PageTarget, resolvePage } from "./resolvePage";
import { pageHref, reportProfileHref } from "./routes";
import { useLeave } from "./useLeave";

type PageState = { readonly kind: "loading" } | PageTarget;

/**
 * Another account's page, by handle: the page header, the follow control
 * and the account's posts, with the same components as the own profile
 * and without any number. Opening the account's own handle leads to the
 * profile tab. A person without an account reads the same page without the
 * controls that need one.
 */
export function AccountPage({
  api,
  handle,
  account,
}: {
  api: ReaderApi;
  handle: string;
  account?: string;
}) {
  const intl = useIntl();
  const router = useRouter();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const [state, setState] = useState<PageState>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    let live = true;
    void resolvePage(api, handle, account).then((target) => {
      if (live) setState(target);
    });
    return () => {
      live = false;
    };
  }, [api, handle, account, attempt]);

  // It would replace a screen that opened over this one meanwhile.
  const front = useIsFocused();
  useEffect(() => {
    if (front && state.kind === "own") router.replace("/profile");
  }, [front, state.kind, router]);

  if (state.kind === "found") {
    return api.account === null ? (
      <VisitorPage api={api} profile={state.profile} />
    ) : (
      <FoundPage api={api} profile={state.profile} />
    );
  }

  const back = <BackButton onPress={leave} />;
  let body: React.ReactElement;
  let other: React.ReactElement | null = null;
  switch (state.kind) {
    case "loading":
    case "own":
      body = (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "accountPage.loading" })}
        </Text>
      );
      break;
    case "error":
      if (state.problem.kind === "signed_in_only") {
        body = <ProblemNotice problem={state.problem} />;
        // Without its page: the form cannot find a profile the hub keeps from strangers.
        other = <VisitorLine />;
        break;
      }
      body = (
        <ProblemNotice
          problem={state.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => {
              setState({ kind: "loading" });
              setAttempt((n) => n + 1);
            },
          }}
        />
      );
      break;
    case "missing":
      body = (
        <>
          <Text variant="title" role="heading">
            {intl.formatMessage({ id: "accountPage.missingTitle" })}
          </Text>
          <Text>
            {intl.formatMessage(
              { id: "accountPage.missingBody" },
              { handle: isolate(state.handle) },
            )}
          </Text>
        </>
      );
      break;
    case "linkedDeleted":
      body = (
        <>
          <Text variant="title" role="heading">
            {intl.formatMessage({ id: "accountPage.linkedTitle" })}
          </Text>
          <Text>
            {intl.formatMessage(
              { id: "accountPage.linkedDeletedBody" },
              { old: isolate(state.handle) },
            )}
          </Text>
        </>
      );
      break;
    case "linked": {
      const { linked } = state;
      body = (
        <>
          <Text variant="title" role="heading">
            {intl.formatMessage({ id: "accountPage.linkedTitle" })}
          </Text>
          <Text>
            {intl.formatMessage(
              { id: "accountPage.linkedBody" },
              {
                old: isolate(state.handle),
                handle: isolate(linked.handle),
                name: isolate(linked.display_name),
              },
            )}
          </Text>
        </>
      );
      // Not the page's main action: the link's maker chose this account.
      other = (
        <PillButton
          {...linkTo(pageHref(linked.handle, linked.account), "replace")}
          label={intl.formatMessage(
            { id: "accountPage.openLinked" },
            { handle: isolate(linked.handle) },
          )}
        />
      );
      break;
    }
  }
  return (
    <ActionScreen
      testID="account-page"
      actions={
        <>
          {back}
          {other}
        </>
      }
    >
      <Panel gap="lg">{body}</Panel>
    </ActionScreen>
  );
}

/**
 * The account's posts, and with each read of them the day it got a new key by
 * email. That is read first: it takes the root key that the posts are checked
 * with. They live as long as the page: nothing keeps them after it closes.
 */
function usePostsOf(api: ReaderApi, account: string) {
  const [list] = useState(
    () =>
      new PagedList<Post, number | null>(async (cursor) => {
        const meta = cursor === null ? await api.readCameBack(account) : undefined;
        const answer = await api.readPostsOf(account, cursor);
        if (!answer.ok) return answer;
        const { posts, nextCursor } = answer.value;
        return {
          ok: true,
          value: { items: posts, nextCursor, ...(meta !== undefined && { meta }) },
        };
      }),
  );
  useEffect(() => void list.load(), [list]);
  return list;
}

/** The account's highlights, for as long. */
function useHighlightsOf(api: ReaderApi, account: string) {
  const [list] = useState(() => highlightList(api, account));
  useEffect(() => void list.load(), [list]);
  return list;
}

function VisitorPage({ api, profile }: { api: VisitorApi; profile: PublicProfile }) {
  const intl = useIntl();
  const store = useVisitorImages(api);
  const list = usePostsOf(api, profile.account);
  const { items: posts } = useSnapshot(list);
  const items = useMemo(
    () => posts.map((post) => postItem(post, intl, { menu: <CommentsLink postId={post.id} /> })),
    [posts, intl],
  );
  return (
    <PostsPage
      profile={profile}
      list={list}
      items={items}
      images={store}
      links={<VisitorLine page={pageHref(profile.handle)} />}
      highlights={useHighlightsOf(api, profile.account)}
      raised={<Shown api={api} account={profile.account} />}
    />
  );
}

function FoundPage({ api, profile }: { api: AccountApi; profile: PublicProfile }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { followStore, blockStore, images, likes, seen } = storesFor(api);
  useEffect(() => blockStore.watch(profile.account), [blockStore, profile.account]);
  const readBlock = useCallback(
    () => blockStore.get(profile.account),
    [blockStore, profile.account],
  );
  const blockState = useSyncExternalStore(blockStore.subscribe, readBlock, readBlock);
  const blocked = blockState.kind === "ready" && blockState.on;
  // Whoever blocked the account finds the way back without looking for it. It
  // stays open after that, so that the pressed control does not disappear.
  const [more, setMore] = useState<boolean | null>(null);
  if (blocked && more === null) setMore(true);
  const shown = more === true;
  // It opens at the other end of the page, within thumb reach: focus follows.
  const asked = useRef(false);
  const actions = useRef<FocusTarget>(null);
  useEffect(() => {
    if (shown && asked.current) focus(actions.current);
  }, [shown]);
  const focused = useIsFocused();
  const start = useRef<FocusTarget>(null);
  const list = usePostsOf(api, profile.account);
  const highlights = useHighlightsOf(api, profile.account);
  const snapshot = useSnapshot(list);
  // Only a verified post can be liked: its id is the post the person reads.
  const likeable = useMemo(
    () => snapshot.items.filter((post) => post.kind === "text").map((post) => post.id),
    [snapshot.items],
  );
  useShown(likes, likeable);
  useEffect(
    () =>
      blockStore.onChange((account, on) => {
        if (on && account === profile.account) likes.ended(likeable);
      }),
    [blockStore, likes, likeable, profile.account],
  );
  useDropGone(likes, list, focused, start);
  const own = profile.account === api.account;
  const author = profile.display_name.trim() || intl.formatMessage({ id: "feed.unnamed" });
  const items = useMemo(
    () =>
      snapshot.items.map((post) =>
        postItem(post, intl, {
          menu: (
            <>
              {!blocked && <LikeControl store={likes} id={post.id} />}
              <CommentsLink
                postId={post.id}
                {...(post.kind !== "unverified" && { author: post.author })}
              />
              {post.kind === "text" && <ShareButton post={post.id} />}
              {!own && <ReportMenu postId={post.id} author={author} />}
            </>
          ),
        }),
      ),
    [snapshot.items, intl, likes, own, author, blocked],
  );
  const name = profile.display_name;
  return (
    <PostsPage
      profile={profile}
      list={list}
      items={items}
      images={images}
      startRef={start}
      onSeen={(id) => seen.saw("posts", id)}
      links={<StoriesLink api={api} account={profile.account} />}
      corner={
        <IconButton
          icon="more"
          variant="soft"
          label={intl.formatMessage({ id: "accountPage.more" })}
          expanded={shown}
          onPress={() => {
            asked.current = !shown;
            setMore(!shown);
          }}
        />
      }
      highlights={blocked ? null : highlights}
      raised={
        blockState.kind === "ready" && !blocked && <Shown api={api} account={profile.account} />
      }
      below={
        <>
          <ShownOrganisations api={api} account={profile.account} />
          <ShownPartners api={api} account={profile.account} />
        </>
      }
      notice={
        <>
          {!blocked && <StateNotice store={followStore} account={profile.account} />}
          <StateNotice store={blockStore} account={profile.account} />
          {!blocked && (
            <SupportLink api={api} of={profile.account} href={supportHref(profile.handle)} />
          )}
          {COLLABORATIONS_OFFERED && !own && blockState.kind === "ready" && !blocked && (
            <AskLink api={api} account={profile.account} href={askHref(profile.handle)} />
          )}
        </>
      }
    >
      {!blocked && <FollowControl api={api} account={profile.account} name={name} />}
      {MESSAGES_OFFERED && !own && blockState.kind === "ready" && !blocked && (
        <View style={{ flexGrow: 1 }}>
          <PillButton
            label={intl.formatMessage({ id: "messages.write" })}
            {...linkTo(conversationHref(profile.account))}
          />
        </View>
      )}
      {shown && (
        <View
          ref={actions}
          tabIndex={-1}
          role="group"
          aria-label={intl.formatMessage({ id: "accountPage.more" })}
          testID="account-more"
          style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm, maxWidth: "100%" }}
        >
          <BlockControl
            store={blockStore}
            account={profile.account}
            handle={profile.handle}
            name={name}
            api={api}
          />
          {!own && (
            <ReportPageLink
              href={reportProfileHref(profile.account)}
              labels="reportProfile"
              name={author}
            />
          )}
        </View>
      )}
    </PostsPage>
  );
}

/** What the account shows of the money it got: how much, and from whom. */
function Shown(shown: { api: ReaderApi; account: string }) {
  return (
    <>
      <RaisedPanel {...shown} />
      <SupportersLink {...shown} />
    </>
  );
}

/** The page of `profile` for every reader: its header with `links` and what stands in its `corner`, whether it got a new key by email, its `highlights`, `below` them more and what it `raised`, its posts, and what `children` can do, with a `notice` above it. */
function PostsPage({
  profile,
  list,
  items,
  images,
  startRef,
  onSeen,
  links,
  corner,
  highlights,
  raised,
  below,
  notice,
  children,
}: Pick<TimelineProps, "items" | "startRef" | "onSeen"> & {
  profile: PublicProfile;
  list: PagedList<Post, number | null>;
  images: ImageStore;
  links?: ReactNode;
  /** A round button of its own beside the picture. */
  corner?: ReactNode;
  /** Null while the reader blocks the account. */
  highlights: PagedList<Post> | null;
  raised: ReactNode;
  below?: ReactNode;
  notice?: ReactNode;
  children?: ReactNode;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const leave = useLeave();
  const focused = useIsFocused();
  const snapshot = useSnapshot(list);
  const cameBackAt = snapshot.meta ?? null;
  const name = profile.display_name;
  const refresh = () => {
    void list.refresh();
    void highlights?.refresh();
  };
  return (
    <View style={{ flex: 1, backgroundColor: theme.colors.frame }} testID="account-page">
      <Timeline
        testID="account-timeline"
        images={{ store: images, active: focused }}
        {...(startRef !== undefined && { startRef })}
        {...(onSeen !== undefined && { onSeen })}
        header={
          <View style={{ gap: theme.space.lg }}>
            <PageHeader
              testID="account-header"
              name={name}
              avatar={pictureOf(profile.account, profile.picture)}
              identifier={intl.formatMessage(
                { id: "ownProfile.handle" },
                { handle: profile.handle },
              )}
              {...(profile.bio !== null &&
                profile.bio !== undefined && { description: profile.bio })}
              links={profile.links}
              title={profile.title}
              notice={profile.legal_notice}
              actions={links}
              corner={
                <>
                  <IconButton
                    icon="refresh"
                    variant="soft"
                    label={intl.formatMessage({ id: "accountPage.refresh" })}
                    onPress={refresh}
                  />
                  {corner}
                  <ShareButton handle={profile.handle} variant="soft" />
                </>
              }
            />
            {cameBackAt !== null && (
              <Panel>
                <Text aria-live="polite" testID="came-back-page">
                  {intl.formatMessage(
                    { id: "cameBack.page" },
                    { date: new Date(cameBackAt * 1000) },
                  )}
                </Text>
              </Panel>
            )}
            {highlights !== null && (
              <HighlightRow list={highlights} images={images} active={focused} />
            )}
            {below}
            {raised}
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
      <BottomBar testID="account-actions">
        {notice}
        <BackButton onPress={leave} />
        {children}
      </BottomBar>
    </View>
  );
}

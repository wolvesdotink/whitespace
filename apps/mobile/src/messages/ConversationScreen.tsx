import { List, Notice, PillButton, Text, useTheme } from "@whitespace/ui";
import {
  type ComponentRef,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { type IntlShape, useIntl } from "react-intl";
import {
  type NativeScrollEvent,
  type NativeSyntheticEvent,
  type ScrollView,
  View,
} from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { PageAvatar } from "../page/PageAvatar";
import { useStateOf } from "../people/FollowControl";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Story } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { useStoriesOfBoth } from "../stories/useStories";
import { BackupAsk } from "./BackupScreen";
import { AskWhoItIs, askedOf, CameBackMark, useWhoAsked } from "./CameBack";
import { AskToGoOn } from "./GoingOn";
import { namesIn } from "./group";
import { type Among, type LinePlace, LineView, placesOf, stateOf } from "./lines";
import { useAction } from "./MessageField";
import { MessageWriter } from "./MessagePhoto";
import { MESSAGES_PATH, reportMessagesHref } from "./routes";
import type { ConversationStore, Thread, ThreadLine } from "./store";
import { PersonOfThread, ThreadBar, useMore } from "./ThreadBar";
import { OpeningState, useConversations } from "./useConversations";

/** How many lines show at first, and how many more each time. */
const LINES = 50;
/** From how close to the end, in points, the newest line stays in sight. */
const NEAR = 40;

/**
 * What stands on the page of `place`, the account of a person or the id of a
 * group, and marks it as seen. `account` needs a name also without a line.
 */
export function useThread(api: AccountApi, place: string, account: string | null) {
  const page = useConversations(api, account);
  const { store, front } = page;
  const { thread, scroll, toEnd, earlier } = useLines(page, place);
  useEffect(() => {
    if (front && thread !== null) store.seen(place).catch(() => {});
  }, [store, place, front, thread]);
  const last = thread?.lines.at(-1);
  const wroteLast = last?.kind === "message" && last.account === api.account ? last.key : null;
  // Before the view tells of the new line: who writes wants to see it, from wherever they read.
  useLayoutEffect(() => {
    if (wroteLast !== null) toEnd();
  }, [wroteLast, toEnd]);
  return { page, thread, scroll, earlier };
}

/** The newest lines of what stands on the page of `place`, and more of them after `earlier`. */
export function useLines(
  {
    store,
    phase,
    conversations,
  }: Pick<ReturnType<typeof useConversations>, "store" | "phase" | "conversations">,
  place: string,
) {
  const [most, setMost] = useState(LINES);
  const [thread, setThread] = useState<Thread | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: another array of conversations has other lines.
  useEffect(() => {
    if (phase !== "ready") return;
    let live = true;
    store.read(place, most).then(
      (read) => live && setThread(read),
      // The store is gone, as after a sign-out. The next look says so.
      () => {},
    );
    return () => {
      live = false;
    };
  }, [store, place, phase, most, conversations]);
  const { scroll, keep, toEnd } = useEnd();
  const earlier = () => {
    keep.current = true;
    setMost(most + LINES);
  };
  return { thread, scroll, toEnd, earlier };
}

type LinesProps = {
  api: AccountApi;
  page: Pick<ReturnType<typeof useConversations>, "store" | "front" | "uploads" | "people">;
  thread: Thread;
  earlier: () => void;
  among: Among;
  stories: readonly Story[];
};

/** The lines, with a button for older ones if there are any, and the question about a backup. */
export function ThreadLines(props: LinesProps) {
  const { api, page, thread } = props;
  return (
    <>
      {/* Above the lines, or the newest one would leave the sight of who did not answer yet. */}
      {(thread.open !== null || thread.lines.length > 0) && (
        <BackupAsk api={api} store={page.store.backup} />
      )}
      <Lines {...props} />
    </>
  );
}

const ALONE: LinePlace = { day: null, begins: true, ends: true };

/** The lines, with a button for older ones if there are any. */
export function Lines({
  api,
  page: { store, front, uploads, people },
  thread,
  earlier,
  among,
  stories,
}: LinesProps) {
  const intl = useIntl();
  const places = placesOf(thread.lines, intl);
  return (
    <>
      {thread.earlier && (
        <PillButton label={intl.formatMessage({ id: "messages.earlier" })} onPress={earlier} />
      )}
      {thread.lines.length > 0 && (
        <View role="list">
          {thread.lines.map((line, index) => (
            <LineView
              key={line.key}
              api={api}
              store={store}
              line={line}
              place={places[index] ?? ALONE}
              among={among}
              people={people}
              front={front}
              upload={uploads.get(line.key)}
              stories={stories}
            />
          ))}
        </View>
      )}
    </>
  );
}

/**
 * What the account and one person wrote to each other, oldest first, with the
 * field below. Every conversation of the two is on this page, one after
 * another. Opening it starts none: that takes key packages of the other
 * person, which the hub hands out twice a day.
 */
export function ConversationScreen({ api, account }: { api: AccountApi; account: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const leave = useLeave(MESSAGES_PATH);
  const { page, thread, scroll, earlier } = useThread(api, account, account);
  const { store, front, phase, conversations, people, problem } = page;
  const { blockStore } = storesFor(api);
  useEffect(() => blockStore.watch(account), [blockStore, account]);
  const block = useStateOf(blockStore, account);
  const byline = people.get(account);
  const nameOf = namesIn(people, intl);
  const name = nameOf(account);
  const among = { own: api.account, nameOf, other: account, founder: null };
  useHeard(api, thread, front, among);
  const stories = useStoriesOfBoth(api, account);
  const ending = useConfirmation(thread?.open);
  const more = useMore();
  const top = useRef<FocusTarget>(null);
  useAsked(api, thread, front, top);
  const blocked = block.kind === "ready" && block.on;
  const back = store.cameBack(account);
  const who = blocked ? null : askedOf(store, null, account, nameOf);
  // The other question comes first, and the page shows one at a time.
  const asks = thread?.asking === null ? who : null;
  const question = useWhoAsked(api, thread === null ? undefined : asks, front, top);

  if (phase !== "ready" || byline === undefined || thread === null) {
    // `scroll` from the start, since the view tells its height once, as it comes.
    return (
      <ActionScreen testID="conversation" back={leave} scroll={scroll}>
        <OpeningState store={store} phase={phase === "ready" ? "loading" : phase} problem={null} />
      </ActionScreen>
    );
  }
  const wrote = thread.lines.some(
    (line) => line.kind === "message" && line.account === api.account,
  );
  const open = conversations.find((one) => one.id === thread.open);
  const line = bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, account)));
  const ends = open?.state === "open";
  const reports = thread.lines.some((line) => line.kind === "message" && line.account === account);
  return (
    <ActionScreen
      testID="conversation"
      back={leave}
      bar={
        <ThreadBar
          more={
            ends || reports
              ? {
                  state: more,
                  actions: (
                    <>
                      {ends && (
                        <PillButton
                          ref={ending.trigger}
                          label={intl.formatMessage({ id: "messages.end" })}
                          onPress={ending.ask}
                        />
                      )}
                      {reports && (
                        <PillButton
                          label={intl.formatMessage({ id: "report.messagesTitle" })}
                          {...linkTo(reportMessagesHref(account))}
                        />
                      )}
                    </>
                  ),
                }
              : undefined
          }
        >
          <PersonOfThread byline={line} />
        </ThreadBar>
      }
      scroll={scroll}
      actions={
        <Writer
          api={api}
          store={store}
          account={account}
          name={name}
          thread={thread}
          ending={ending}
          blocked={blocked}
          asksWho={who !== null}
        />
      }
    >
      <View
        ref={top}
        tabIndex={-1}
        style={{ alignItems: "center", gap: theme.space.md, paddingTop: theme.space.md }}
      >
        <PageAvatar name={line.name} picture={line.picture} size="page" />
        <Text variant="title" level={1} align="center">
          {intl.formatMessage({ id: "messages.with" }, { name })}
        </Text>
      </View>
      {back !== null && who === null && (
        <CameBackMark account={account} at={back.at} people={people} nameOf={nameOf} />
      )}
      {!wrote && !thread.earlier && (
        <View testID="messages-about">
          <List
            items={(["who", "where", "later"] as const).map((about) =>
              intl.formatMessage({ id: `messages.about.${about}` }, { name }),
            )}
          />
        </View>
      )}
      <ThreadLines
        api={api}
        page={page}
        thread={thread}
        earlier={earlier}
        among={among}
        stories={stories}
      />
      {thread.asking !== null && (
        <AskToGoOn
          store={store}
          id={thread.asking}
          among={among}
          onAnswer={(on) => {
            storesFor(api).announcer.say(on ? "messages.asking.goesOn" : "messages.over.left");
            refocus(top.current);
          }}
        />
      )}
      {asks !== null && (
        <AskWhoItIs
          store={store}
          asked={asks}
          top={question}
          onYes={() => storesFor(api).announcer.say("messages.cameBack.said", { name })}
        />
      )}
      <OpeningState store={store} phase={phase} problem={problem} />
    </ActionScreen>
  );
}

/** Says that the page asks once that happens in `front`, and moves focus to `view`: the field is gone. */
function useAsked(
  api: AccountApi,
  thread: Thread | null,
  front: boolean,
  view: RefObject<FocusTarget | null>,
): void {
  const { announcer } = storesFor(api);
  const asks = thread === null ? undefined : thread.asking !== null;
  const before = useRef(asks);
  useEffect(() => {
    const began = before.current === false && asks === true;
    before.current = asks;
    if (!began || !front) return;
    announcer.say("messages.asking.about");
    refocus(view.current);
  }, [announcer, asks, front, view]);
}

/** What is said of a message: its text, or that it is a photo, with its description. */
function heardOf({ text, photo }: Extract<ThreadLine, { kind: "message" }>, intl: IntlShape) {
  if (photo === undefined) return text ?? intl.formatMessage({ id: "messages.unreadable" });
  return text
    ? intl.formatMessage({ id: "messages.photoOf" }, { description: isolate(text) })
    : intl.formatMessage({ id: "timeline.imageWithoutAlt" });
}

/**
 * Says each message that comes while the page shows, once and all of one look
 * together, and else what became of the last one that this device sent.
 */
export function useHeard(
  api: AccountApi,
  thread: Thread | null,
  front: boolean,
  among: Among,
): void {
  const intl = useIntl();
  const { announcer } = storesFor(api);
  const before = useRef<Thread | null>(null);
  const names = useRef(among);
  names.current = among;
  useEffect(() => {
    if (!front || thread === null) return;
    const { current } = before;
    before.current = thread;
    if (current === null) return;
    const known = new Map(current.lines.map((line) => [line.key, line]));
    // Not the older lines that a person asked for.
    const from = thread.lines.findLastIndex((line) => known.has(line.key)) + 1;
    const heard: { readonly account: string; readonly texts: string[] }[] = [];
    for (const line of thread.lines.slice(from)) {
      if (line.kind !== "message" || line.account === api.account) continue;
      const text = heardOf(line, intl);
      const last = heard.at(-1);
      if (last?.account === line.account) last.texts.push(text);
      else heard.push({ account: line.account, texts: [text] });
    }
    const { nameOf } = names.current;
    const [first, ...rest] = heard.map(({ account, texts }) => ({
      name: nameOf(account),
      text: isolate(texts.join("\n")),
    }));
    if (first !== undefined) {
      const others = rest.map((one) => intl.formatMessage({ id: "messages.heard" }, one));
      const text = [first.text, ...others].join("\n");
      return announcer.say("messages.heard", { name: first.name, text });
    }
    const last = thread.lines.findLast((line) => line.kind === "message");
    const was = last === undefined ? undefined : known.get(last.key);
    if (last?.kind !== "message" || was?.kind !== "message") return;
    if (was.state === last.state) return;
    const { id, whose } = stateOf(last, names.current);
    announcer.say(id, { name: nameOf(whose), date: dateOf(last.at) });
  }, [api.account, announcer, thread, front, intl]);
}

/** Keeps the end of the content in sight, unless the person reads further up. */
export function useEnd() {
  const view = useRef<ComponentRef<typeof ScrollView>>(null);
  /** How far the end is below what shows. */
  const below = useRef(0);
  const height = useRef({ content: 0, window: 0 });
  /** Whether the next lines come above what shows. */
  const keep = useRef(false);
  const settle = useCallback(() => {
    if (below.current > NEAR && !keep.current) return;
    keep.current = false;
    const { content, window } = height.current;
    view.current?.scrollTo({ y: Math.max(content - window - below.current, 0), animated: false });
  }, []);
  const scroll = {
    ref: view,
    scrollEventThrottle: 50,
    onScroll: ({ nativeEvent }: NativeSyntheticEvent<NativeScrollEvent>) => {
      const { contentSize, contentOffset, layoutMeasurement } = nativeEvent;
      const was = height.current;
      const now = { content: contentSize.height, window: layoutMeasurement.height };
      height.current = now;
      // A height that just changed is not something that the person scrolled past. The view may tell
      // it only after this, or never if another view scrolls now. Less than a point is rounding.
      const changed = Math.max(
        Math.abs(now.content - was.content),
        Math.abs(now.window - was.window),
      );
      // Follow it now: the next scroll would read the lines that came as passed.
      if (changed >= 1) return settle();
      below.current = now.content - now.window - contentOffset.y;
    },
    onLayout: ({ nativeEvent }: { nativeEvent: { layout: { height: number } } }) => {
      height.current.window = nativeEvent.layout.height;
      settle();
    },
    onContentSizeChange: (_: number, content: number) => {
      height.current.content = content;
      settle();
    },
  };
  /** The next change of a height brings the end in sight. */
  const toEnd = useCallback(() => {
    below.current = 0;
  }, []);
  return { scroll, keep, toEnd };
}

type Ending = ReturnType<typeof useConfirmation>;

/** Asks whether to end the conversation `id`. */
function EndQuestion({
  store,
  id,
  name,
  ending,
}: {
  store: ConversationStore;
  id: string;
  name: string;
  ending: Ending;
}) {
  const intl = useIntl();
  const { busy, failed, run } = useAction();
  return (
    <Confirm
      question={intl.formatMessage({ id: "messages.endConfirm" }, { name })}
      confirmLabel={intl.formatMessage({ id: "messages.end" })}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      busy={busy}
      refused={failed !== null && failed !== "not_reachable" && <ProblemNotice problem={failed} />}
      onConfirm={() =>
        void run(async () => {
          await store.end(id);
          ending.close();
          return null;
        })
      }
      onCancel={ending.cancel}
    />
  );
}

/**
 * The field with its button, or what starts a conversation where none takes a
 * message, or that the account is `blocked`. The question whether to end the
 * conversation takes the place of each.
 */
function Writer({
  api,
  store,
  account,
  name,
  thread: { open, lines, asking },
  ending,
  blocked,
  asksWho,
}: {
  api: AccountApi;
  store: ConversationStore;
  account: string;
  name: string;
  thread: Thread;
  ending: Ending;
  blocked: boolean;
  /** Whether the page asks if the other one is still the same person. */
  asksWho: boolean;
}) {
  const intl = useIntl();
  const { busy, failed, run } = useAction();
  const field = useRef<FocusTarget>(null);
  // The field guards its photo itself.
  const away = open === null || ending.confirming;
  useUnloadGuard(!blocked && away && store.photoOf(account) !== null);
  const start = useRef<FocusTarget>(null);
  // The button or the field that had the focus is gone.
  const was = useRef(open);
  useEffect(() => {
    if (was.current !== open) refocus(open === null ? start.current : field.current);
    was.current = open;
  }, [open]);

  if (open !== null && ending.confirming) {
    return <EndQuestion store={store} id={open} name={name} ending={ending} />;
  }
  if (blocked) {
    return (
      <View ref={start} tabIndex={-1}>
        <Text>{intl.formatMessage({ id: "messages.blocked" }, { name })}</Text>
      </View>
    );
  }
  // The page asks about a conversation with this person already.
  if (asking !== null || (open === null && asksWho)) return null;
  if (open === null) {
    const label = busy ? "starting" : lines.length > 0 ? "startAgain" : "start";
    return (
      <>
        {failed === "not_reachable" ? (
          <Notice
            testID="not-reachable"
            text={intl.formatMessage({ id: "messages.notReachable" }, { name })}
          />
        ) : (
          failed !== null && <ProblemNotice problem={failed} />
        )}
        <PillButton
          ref={start}
          variant="primary"
          label={intl.formatMessage({ id: `messages.${label}` })}
          disabled={busy}
          onPress={() => void run(() => store.start(account))}
        />
      </>
    );
  }
  return (
    <MessageWriter ref={field} api={api} store={store} place={account} name={name} open={open} />
  );
}

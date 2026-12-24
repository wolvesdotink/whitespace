import { List, Notice, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import {
  type ComponentRef,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useIntl } from "react-intl";
import {
  type NativeScrollEvent,
  type NativeSyntheticEvent,
  type ScrollView,
  View,
} from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { commentRoomOf } from "../compose/rules";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { BylineView } from "../page/Timeline";
import { useStateOf } from "../people/FollowControl";
import { bylineOf, nameOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { type AccountApi, constructText } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { LineView, stateMessage } from "./lines";
import { MESSAGES_PATH } from "./routes";
import type { ConversationStore, Thread } from "./store";
import { OpeningState, useConversations } from "./useConversations";

/** How many lines show at first, and how many more each time. */
const LINES = 50;
/** From how close to the end, in points, the newest line stays in sight. */
const NEAR = 40;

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
  const page = useConversations(api, account);
  const { store, front, phase, conversations, people, problem } = page;
  const { blockStore } = storesFor(api);
  useEffect(() => blockStore.watch(account), [blockStore, account]);
  const block = useStateOf(blockStore, account);
  const [most, setMost] = useState(LINES);
  const [thread, setThread] = useState<Thread | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: another array of conversations has other lines.
  useEffect(() => {
    if (phase !== "ready") return;
    let live = true;
    store.read(account, most).then(
      (read) => live && setThread(read),
      // The store is gone, as after a sign-out. The next look says so.
      () => {},
    );
    return () => {
      live = false;
    };
  }, [store, account, phase, most, conversations]);
  useEffect(() => {
    if (front && thread !== null) store.seen(account).catch(() => {});
  }, [store, account, front, thread]);
  const byline = people.get(account);
  const name = isolate(nameOf(byline ?? { kind: "unknown" }, intl));
  useHeard(api, thread, front, name);
  const { scroll, keep, toEnd } = useEnd();
  const last = thread?.lines.at(-1);
  const wroteLast = last?.kind === "message" && last.account === api.account ? last.key : null;
  // Before the view tells of the new line: who writes wants to see it, from wherever they read.
  useLayoutEffect(() => {
    if (wroteLast !== null) toEnd();
  }, [wroteLast, toEnd]);
  const ending = useConfirmation(thread?.open);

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
  return (
    <ActionScreen
      testID="conversation"
      back={leave}
      scroll={scroll}
      actions={
        <Writer
          store={store}
          account={account}
          name={name}
          thread={thread}
          ending={ending}
          blocked={block.kind === "ready" && block.on}
        />
      }
    >
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "messages.with" }, { name })}
      </Text>
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          alignItems: "center",
          gap: theme.space.sm,
        }}
      >
        <BylineView
          byline={bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, account)))}
        />
        {open?.state === "open" && (
          <PillButton
            ref={ending.trigger}
            label={intl.formatMessage({ id: "messages.end" })}
            onPress={ending.ask}
          />
        )}
      </View>
      {!wrote && !thread.earlier && (
        <View testID="messages-about">
          <List
            items={(["who", "where", "later"] as const).map((about) =>
              intl.formatMessage({ id: `messages.about.${about}` }, { name }),
            )}
          />
        </View>
      )}
      {thread.earlier && (
        <PillButton
          label={intl.formatMessage({ id: "messages.earlier" })}
          onPress={() => {
            keep.current = true;
            setMost(most + LINES);
          }}
        />
      )}
      {thread.lines.length > 0 && (
        <View role="list" style={{ gap: theme.space.md }}>
          {thread.lines.map((line) => (
            <LineView key={line.key} line={line} own={api.account} name={name} />
          ))}
        </View>
      )}
      <OpeningState store={store} phase={phase} problem={problem} />
    </ActionScreen>
  );
}

/**
 * Says each message that comes while the page shows, once and all of one look
 * together, and else what became of the last one that this device sent.
 */
function useHeard(api: AccountApi, thread: Thread | null, front: boolean, name: string): void {
  const intl = useIntl();
  const { announcer } = storesFor(api);
  const before = useRef<Thread | null>(null);
  useEffect(() => {
    if (!front || thread === null) return;
    const { current } = before;
    before.current = thread;
    if (current === null) return;
    const known = new Map(current.lines.map((line) => [line.key, line]));
    // Not the older lines that a person asked for.
    const from = thread.lines.findLastIndex((line) => known.has(line.key)) + 1;
    const texts = thread.lines.slice(from).flatMap((line) => {
      if (line.kind !== "message" || line.account === api.account) return [];
      return line.text ?? intl.formatMessage({ id: "messages.unreadable" });
    });
    if (texts.length > 0) {
      return announcer.say("messages.heard", { name, text: isolate(texts.join("\n")) });
    }
    const last = thread.lines.findLast((line) => line.kind === "message");
    const was = last === undefined ? undefined : known.get(last.key);
    if (last?.kind !== "message" || was?.kind !== "message") return;
    if (was.state === last.state) return;
    announcer.say(stateMessage(last, api.account), { name, date: dateOf(last.at) });
  }, [api.account, announcer, thread, front, name, intl]);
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

/** One action at a time, and why the last one did not do it. */
function useAction() {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<Problem | "not_reachable" | null>(null);
  const run = async (action: () => Promise<Problem | "not_reachable" | null>) => {
    if (busy) return;
    setBusy(true);
    setFailed(null);
    setFailed(await action().catch((): Problem => ({ kind: "unexpected" })));
    setBusy(false);
  };
  return { busy, failed, setFailed, run };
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
  store,
  account,
  name,
  thread: { open, lines },
  ending,
  blocked,
}: {
  store: ConversationStore;
  account: string;
  name: string;
  thread: Thread;
  ending: Ending;
  blocked: boolean;
}) {
  const intl = useIntl();
  const [text, setText] = useState(store.drafts.get(account) ?? "");
  const write = (next: string) => {
    store.drafts.set(account, next);
    setText(next);
  };
  const { busy, failed, setFailed, run } = useAction();
  useUnloadGuard(!blocked && (text.trim() !== "" || (busy && open !== null)));
  const field = useRef<FocusTarget>(null);
  const fieldRef = useCallback((input: FocusTarget | null) => {
    field.current = input;
  }, []);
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
  // Messaging protocol section 9.1: as much as a comment.
  const room = commentRoomOf(text);
  const send = () =>
    run(async () => {
      // A look for messages can hold this up for seconds. What stays in the
      // field meanwhile would go twice, and what somebody adds would be lost.
      write("");
      focus(field.current);
      const answer = await store.send(open, constructText(text));
      // What did not go comes back, before what was written since, also for
      // the next conversation if this one is over.
      const since = store.drafts.get(account) ?? "";
      if (answer !== null) write(since === "" ? text : `${text}\n${since}`);
      return answer === "over" ? null : answer;
    });
  const problem = failed === "not_reachable" ? null : failed;
  const error =
    problem?.kind === "message_text"
      ? intl.formatMessage(messageOf(problem))
      : room.kind === "over"
        ? intl.formatMessage({ id: "messages.tooLong" }, { over: room.over })
        : undefined;
  return (
    <>
      <TextField
        ref={fieldRef}
        testID="message-text"
        label={intl.formatMessage({ id: "messages.label" })}
        value={text}
        onChangeText={(next) => {
          write(next);
          setFailed(null);
        }}
        multiline
        {...(room.kind === "left" && {
          hint: intl.formatMessage({ id: "compose.left" }, { left: room.left }),
        })}
        {...(error !== undefined && { error })}
      />
      {problem !== null && problem.kind !== "message_text" && <ProblemNotice problem={problem} />}
      <View style={{ flexDirection: "row" }}>
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: busy ? "messages.sending" : "messages.send" })}
          disabled={busy || room.kind === "empty" || room.kind === "over"}
          onPress={() => void send()}
        />
      </View>
    </>
  );
}

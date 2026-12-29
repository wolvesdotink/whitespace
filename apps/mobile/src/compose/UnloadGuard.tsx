import type { MessageId } from "@whitespace/i18n";
import { usePreventRemove } from "expo-router";
import { useEffect, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { Alert, Platform } from "react-native";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { unfinished } from "../state/draft";
import { unfinishedStory } from "../state/storyDraft";

/**
 * Asks the browser to confirm before the tab closes or reloads while `ask`
 * holds, for a form whose text a reload would drop. Browsers show their own
 * words, and may skip the question. It does nothing on the native platforms.
 */
export function useUnloadGuard(ask: boolean): void {
  useEffect(() => {
    if (Platform.OS !== "web" || !ask) return;
    const confirm = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    window.addEventListener("beforeunload", confirm);
    return () => window.removeEventListener("beforeunload", confirm);
  }, [ask]);
}

/** The way back that the person was last asked about, and what holds the page: each form on it. */
let asked: { readonly action: unknown; readonly holds: (() => void)[] } | null = null;

/**
 * `useUnloadGuard` for a form that ends with its page: while `ask` holds, a phone
 * also asks before it goes back, in the words of the app and the platform's own
 * dialog. That is every way off the page: the button on the screen, the swipe of
 * an iPhone, and the button or gesture of Android. `body` says what is lost.
 *
 * Returns what lets the page go without the question. Call it once what the
 * person entered was sent, before the page leaves.
 */
export function useFormGuard(ask: boolean, body: MessageId = "form.leave.body"): () => void {
  useUnloadGuard(ask);
  const intl = useIntl();
  const [left, setLeft] = useState(false);
  const release = usePreventRemove(
    Platform.OS !== "web" && ask && !left,
    ({ data: { action }, repeat }) => {
      // Another form of the page asks already.
      if (asked?.action === action) return void asked.holds.push(letGo);
      const holds = [letGo];
      asked = { action, holds };
      const leave = () => {
        for (const hold of holds) hold();
        repeat();
      };
      Alert.alert(
        intl.formatMessage({ id: "form.leave.title" }),
        intl.formatMessage({ id: body }),
        [
          { text: intl.formatMessage({ id: "form.leave.stay" }), style: "cancel" },
          {
            text: intl.formatMessage({ id: "form.leave.confirm" }),
            style: "destructive",
            onPress: leave,
          },
        ],
        { cancelable: true },
      );
    },
  );
  const letGo = () => {
    setLeft(true);
    release();
  };
  return letGo;
}

/**
 * The guard for the drafts that outlive their screen, in this tab's memory
 * only (app README, "Decisions"): the post (`unfinished`), whose pending
 * state a closed tab can neither send again nor give up, the story
 * (`unfinishedStory`), and those for parts of a collaboration and for projects.
 * The words of a message only until the disk has them. It renders nothing.
 */
export function UnloadGuard({ api }: { api: AccountApi }) {
  const { conversations, draft, partDrafts, partStories, projectStories, storyDraft } =
    storesFor(api);
  const post = unfinished(useSnapshot(draft));
  const story = unfinishedStory(useSnapshot(storyDraft));
  const placed = [useSnapshot(partDrafts), useSnapshot(partStories), useSnapshot(projectStories)];
  const { subscribe, isUnkept } = conversations;
  const message = useSyncExternalStore(subscribe, isUnkept, isUnkept);
  useUnloadGuard(message || post || story || placed.some((unsent) => unsent !== "none"));
  return null;
}

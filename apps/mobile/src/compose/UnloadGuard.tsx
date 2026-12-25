import { useEffect } from "react";
import { Platform } from "react-native";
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

/**
 * The guard for the drafts that outlive their screen, in this tab's memory
 * only (app README, "Decisions"): the post (`unfinished`), whose pending
 * state a closed tab can neither send again nor give up, the story
 * (`unfinishedStory`), and those of either kind for parts of a collaboration. It renders nothing.
 */
export function UnloadGuard({ api }: { api: AccountApi }) {
  const { draft, partDrafts, partStories, storyDraft } = storesFor(api);
  const post = unfinished(useSnapshot(draft));
  const story = unfinishedStory(useSnapshot(storyDraft));
  const parts = [useSnapshot(partDrafts), useSnapshot(partStories)];
  useUnloadGuard(post || story || parts.some((unsent) => unsent !== "none"));
  return null;
}

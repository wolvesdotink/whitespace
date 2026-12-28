import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";
import { AppState } from "react-native";
import type { AccountApi, StatementsPage } from "../session/controller";
import type { Problem } from "../session/problems";

/** What closes or suspends the account at `now`, in seconds, by the decisions about it, or null. */
function standingBy(page: StatementsPage, now: number): Problem | null {
  const decisions = [
    ...page.statements,
    ...page.commentStatements,
    ...page.storyStatements,
    ...page.profileStatements,
    ...page.organisationStatements,
    ...page.projectStatements,
    ...page.requestStatements,
    ...page.messageStatements,
  ].filter((decision) => (decision.reversed_at ?? null) === null);
  if (decisions.some((decision) => (decision.account_closed ?? null) !== null)) {
    return { kind: "account_closed" };
  }
  const ends = decisions
    .filter((decision) => (decision.suspension_end ?? null) === null)
    .map((decision) => decision.suspended_until ?? 0);
  const until = Math.max(0, ...ends);
  return until > now ? { kind: "account_suspended", until } : null;
}

/** The longest that a timer waits, in milliseconds: 24 days. */
const LONGEST_WAIT = 2 ** 31 - 1;

/**
 * Why the account can publish nothing now, read each time the screen or the
 * app comes into view and when a suspension ends, so the person learns it
 * before they write. Null while nothing
 * is known: the hub decides, and refuses what this misses. `over` hears of
 * each read that finds nothing.
 */
export function useStanding(api: AccountApi, over: () => void): Problem | null {
  const [standing, setStanding] = useState<Problem | null>(null);
  useFocusEffect(
    useCallback(() => {
      let live = true;
      let ends: ReturnType<typeof setTimeout> | undefined;
      const read = async () => {
        const answer = await api.readStatements(null);
        if (!live) return;
        const now = answer.ok ? standingBy(answer.value, Date.now() / 1000) : null;
        setStanding(now);
        if (answer.ok && now === null) over();
        clearTimeout(ends);
        if (now?.kind === "account_suspended" && now.until !== undefined) {
          const left = now.until * 1000 - Date.now();
          ends = setTimeout(() => void read(), Math.min(left, LONGEST_WAIT));
        }
      };
      void read();
      const front = AppState.addEventListener("change", (state) => {
        if (state === "active") void read();
      });
      return () => {
        live = false;
        clearTimeout(ends);
        front.remove();
      };
    }, [api, over]),
  );
  return standing;
}

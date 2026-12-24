import { useFocusEffect } from "expo-router";
import { useCallback, useState } from "react";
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

/**
 * Why the account can publish nothing now, read each time the screen comes
 * into view, so the person learns it before they write. Null while nothing
 * is known: the hub decides, and refuses what this misses.
 */
export function useStanding(api: AccountApi): Problem | null {
  const [standing, setStanding] = useState<Problem | null>(null);
  useFocusEffect(
    useCallback(() => {
      let live = true;
      void api.readStatements(null).then((read) => {
        if (live) setStanding(read.ok ? standingBy(read.value, Date.now() / 1000) : null);
      });
      return () => {
        live = false;
      };
    }, [api]),
  );
  return standing;
}

import { type components, createApiClient } from "@whitespace/api-client";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { type Problem, problemOf, problemOfThrown } from "../session/problems";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch } from "../session/transport";
import type { LegalDocument } from "./routes";

export type LegalText = components["schemas"]["LegalText"];

export type LegalState =
  | { readonly kind: "loading" }
  | { readonly kind: "ready"; readonly text: LegalText }
  /** The operator of this hub publishes no legal texts at all. */
  | { readonly kind: "none" }
  | { readonly kind: "error"; readonly problem: Problem };

const LOADING: LegalState = { kind: "loading" };

export async function readLegalText(
  document: LegalDocument,
  language: LegalText["language"],
): Promise<LegalState> {
  const baseUrl = publicHubUrl();
  if (baseUrl === null) return { kind: "error", problem: { kind: "unexpected" } };
  const send = timedFetch();
  // Whoever accepts terms accepts the ones of now, so no old copy will do.
  const now: typeof send = (input, init) => send(input, { ...init, cache: "no-cache" });
  const hub = createApiClient({
    baseUrl,
    fetch: document === "terms" || document === "support" ? now : send,
  });
  const answer = await hub.get("/legal/{document}/{language}", { path: { document, language } });
  if (answer.ok) return { kind: "ready", text: answer.data };
  const { error } = answer;
  return error.kind === "problem" && error.is("no_legal_texts")
    ? { kind: "none" }
    : { kind: "error", problem: problemOf(error) };
}

/**
 * One of the operator's texts in the language of the app, read unsigned when
 * the screen opens and on `retry`. The app keeps no copy: how long an answer
 * may be used again is the hub's to say, in its cache header.
 */
export function useLegalText(document: LegalDocument): { state: LegalState; retry: () => void } {
  const language = useIntl().locale.startsWith("de") ? "de" : "en";
  const [state, setState] = useState(LOADING);
  const [attempt, setAttempt] = useState(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new attempt reads again.
  useEffect(() => {
    let live = true;
    setState(LOADING);
    void readLegalText(document, language)
      .catch((error: unknown): LegalState => ({ kind: "error", problem: problemOfThrown(error) }))
      .then((next) => {
        if (live) setState(next);
      });
    return () => {
      live = false;
    };
  }, [document, language, attempt]);
  return { state, retry: useCallback(() => setAttempt((n) => n + 1), []) };
}

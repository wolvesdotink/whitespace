import { type components, createApiClient } from "@whitespace/api-client";
import { useCallback, useEffect, useState } from "react";
import { type Problem, problemOf, problemOfThrown } from "../session/problems";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch } from "../session/transport";

export type Year = components["schemas"]["TransparencyYear"];

type Read = { readonly years: readonly Year[] } | { readonly problem: Problem };

async function readYears(): Promise<Read> {
  const baseUrl = publicHubUrl();
  if (baseUrl === null) return { problem: { kind: "unexpected" } };
  const hub = createApiClient({ baseUrl, fetch: timedFetch() });
  const answer = await hub.get("/moderation/transparency");
  return answer.ok ? answer.data : { problem: problemOf(answer.error) };
}

/** The years the hub published, newest first, read unsigned when the page opens and on `retry`. Null while it reads. */
export function useYears(): { read: Read | null; retry: () => void } {
  const [read, setRead] = useState<Read | null>(null);
  const retry = useCallback(() => {
    setRead(null);
    void readYears()
      .catch((error: unknown) => ({ problem: problemOfThrown(error) }))
      .then(setRead);
  }, []);
  useEffect(retry, [retry]);
  return { read, retry };
}

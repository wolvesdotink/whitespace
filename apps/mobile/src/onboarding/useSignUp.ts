import { type components, createApiClient } from "@whitespace/api-client";
import { useEffect, useState } from "react";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch } from "../session/transport";

export type SignUp = components["schemas"]["SignUp"];

type Hub = components["schemas"]["SignUpView"];

async function read(): Promise<Hub | "unread"> {
  const hub = createApiClient({ baseUrl: publicHubUrl() ?? "", fetch: timedFetch() });
  const answer = await hub.get("/identity/sign-up");
  return answer.ok ? answer.data : "unread";
}

/**
 * Who can create an account at this hub, and whether it keeps email addresses.
 * Read unsigned at the start and each time `online` turns true, and `undefined`
 * until a read has ended. After `unread`, a read that failed, the person goes
 * on: the hub decides when it is asked for something, and its refusal says
 * what the screen did not know.
 */
export function useSignUp(online: boolean): Hub | "unread" | undefined {
  const [hub, setHub] = useState<Hub | "unread">();
  useEffect(() => {
    if (!online) return;
    let live = true;
    void read()
      .catch(() => "unread" as const)
      .then((next) => {
        if (live) setHub(next);
      });
    return () => {
      live = false;
    };
  }, [online]);
  return hub;
}

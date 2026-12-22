import { type components, createApiClient } from "@whitespace/api-client";
import { useEffect, useState } from "react";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch } from "../session/transport";

export type SignUp = components["schemas"]["SignUp"];

async function read(): Promise<SignUp | "unread"> {
  const hub = createApiClient({ baseUrl: publicHubUrl() ?? "", fetch: timedFetch() });
  const answer = await hub.get("/identity/sign-up");
  return answer.ok ? answer.data.sign_up : "unread";
}

/**
 * Who can create an account at this hub, read unsigned at the start and each
 * time `online` turns true, and `undefined` until a read has ended. After
 * `unread`, a read that failed, the person goes on: the hub decides when it is
 * asked for the account, and its refusal says what the screen did not know.
 */
export function useSignUp(online: boolean): SignUp | "unread" | undefined {
  const [signUp, setSignUp] = useState<SignUp | "unread">();
  useEffect(() => {
    if (!online) return;
    let live = true;
    void read()
      .catch(() => "unread" as const)
      .then((next) => {
        if (live) setSignUp(next);
      });
    return () => {
      live = false;
    };
  }, [online]);
  return signUp;
}

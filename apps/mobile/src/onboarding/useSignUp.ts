import { type components, createApiClient } from "@whitespace/api-client";
import { useEffect, useState } from "react";
import { publicHubUrl } from "../session/publicHub";
import { timedFetch } from "../session/transport";

export type SignUp = components["schemas"]["SignUp"];

async function read(): Promise<SignUp> {
  const hub = createApiClient({ baseUrl: publicHubUrl() ?? "", fetch: timedFetch() });
  const answer = await hub.get("/identity/sign-up");
  return answer.ok ? answer.data.sign_up : "everybody";
}

/**
 * Who can create an account at this hub, read unsigned at the start and
 * each time `online` turns true, and `undefined` until the first read has ended. A failed read
 * counts as everybody: the hub decides when it is asked for the account, and
 * its refusal says what the screen did not know.
 */
export function useSignUp(online: boolean): SignUp | undefined {
  const [signUp, setSignUp] = useState<SignUp>();
  useEffect(() => {
    if (online) void read().then(setSignUp, () => setSignUp("everybody"));
  }, [online]);
  return signUp;
}

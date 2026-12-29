// What the page "Get back into your account" asks the hub and this device.

import { type components, createApiClient } from "@whitespace/api-client";
import type {
  FinishWayBackResult,
  OwnWayBack,
  WayBackOptions,
  WhitespaceCrypto,
} from "@whitespace/crypto";
import type { Outcome } from "../session/controller";
import type { CryptoCore, SessionEnvironment } from "../session/environment-types";
import { problemOfEmail, problemOfThrown } from "../session/problems";

export const WAY_BACK_PATH = "/way-back";

/** An account that has the address. */
export type Found = components["schemas"]["RecoveryAccount"];

/** The address as the person typed it, and the code that went there. */
export type Proof = components["schemas"]["EmailProof"];

/** How a request of this device stands at the hub. */
export interface Standing {
  /** `null` if it does not run. */
  readonly times: OwnWayBack["times"];
  /** Where the code of the last step goes. `null` as long as nobody can take it. */
  readonly address: string | null;
  /** The hub took the last step before, and its answer got lost. As after `finish`. */
  readonly taken: boolean;
}

export type WayBackApi = {
  /** The requests of this device, as it remembers them. */
  list(): Promise<Outcome<readonly OwnWayBack[]>>;
  /** Has a code sent. The hub does not say whether an account has the address. */
  askCode(address: string, language: "en" | "de"): Promise<Outcome<null>>;
  accounts(proof: Proof): Promise<Outcome<readonly Found[]>>;
  /**
   * As `accounts`, and has the link that stops each request that runs sent
   * once more. Begins nothing. The code is used if one runs.
   */
  sendLinks(proof: Proof): Promise<Outcome<readonly Found[]>>;
  /**
   * Begins one from this device. `taken`: somebody else began one, and the
   * hub sent the link that stops it once more.
   */
  begin(account: Found, proof: Proof): Promise<Outcome<"began" | "taken">>;
  /** Asks the hub how a request of this device stands. */
  read(account: string): Promise<Outcome<Standing>>;
  /** Has the code of the last step sent. `not_now`: `read` says why. */
  askLastCode(account: string): Promise<Outcome<"done" | "not_now">>;
  /** The last step, with the address that the page showed. After `done` the account is stored here, and `enter` opens it. */
  finish(account: string, proof: Proof): Promise<Outcome<"done" | "not_now">>;
  /** Signs in with what `finish` stored. */
  enter(): Promise<void>;
  /** Deletes it from this device, which then cannot go on with it. */
  forget(account: string): Promise<Outcome<null>>;
};

type Available = Extract<SessionEnvironment, { kind: "available" }>;

export function wayBackOf(
  env: Pick<Available, "fetch" | "persist" | "channel"> & { readonly core: CryptoCore },
  crypto: WhitespaceCrypto,
  options: Omit<WayBackOptions, "account">,
  enter: () => Promise<void>,
): WayBackApi {
  const hub = createApiClient({ baseUrl: options.baseUrl, fetch: env.fetch });
  // The other tabs would else take the request for one that somebody stopped.
  const taken = () => env.channel?.post();
  const accounts = async (body: Proof): Promise<Outcome<readonly Found[]>> => {
    const found = await hub.post("/identity/recovery-accounts", { body });
    if (!found.ok) return refused(found);
    // The account took another address since the mail, so the code is good for nothing.
    return found.data.accounts.length === 0
      ? { ok: false, problem: { kind: "email", why: "code_over" } }
      : { ok: true, value: found.data.accounts };
  };
  return {
    list: () => stored(async () => ({ ok: true, value: await env.core.waysBack(options.store) })),
    askCode: async (address, language) => {
      const asked = await hub.post("/identity/email-requests", { body: { address, language } });
      return asked.ok ? { ok: true, value: null } : refused(asked);
    },
    accounts,
    sendLinks: (proof) => accounts({ ...proof, send_links: true }),
    begin: ({ account, handle = null }, { address, code }) =>
      stored(async () => {
        // The key has to last for 44 days. Firefox asks the person, and answers only once they do.
        void env.persist?.();
        const asks = { ...options, account, handle, address, code };
        const begun = await env.core.beginWayBack(crypto, asks);
        if (begun.ok) return { ok: true, value: "began" };
        return begun.error.kind === "problem" && begun.error.is("recovery_running")
          ? { ok: true, value: "taken" }
          : refused(begun);
      }),
    read: (account) =>
      stored(async () => {
        const read = await env.core.readWayBack(crypto, { ...options, account });
        if (!read.ok) return refused(read);
        const { times, address, record } = read;
        if (record) taken();
        return { ok: true, value: { times, address, taken: record !== undefined } };
      }),
    askLastCode: (account) =>
      stored(async () => {
        const asked = await env.core.askWayBackCode(crypto, { ...options, account });
        return asked.ok ? { ok: true, value: "done" } : notTaken(asked);
      }),
    finish: (account, proof) =>
      stored(async () => {
        const finished = await env.core.finishWayBack(crypto, { ...options, account, ...proof });
        if (!finished.ok) return notTaken(finished);
        taken();
        return { ok: true, value: "done" };
      }),
    enter,
    forget: (account) =>
      stored(async () => {
        await env.core.forgetWayBack(options.store, account);
        return { ok: true, value: null };
      }),
  };
}

/** What `act` answers, also where the storage of this device is full or locked. */
async function stored<T>(act: () => Promise<Outcome<T>>): Promise<Outcome<T>> {
  try {
    return await act();
  } catch (error: unknown) {
    return { ok: false, problem: problemOfThrown(error) };
  }
}

const refused = ({ error }: { readonly error: Parameters<typeof problemOfEmail>[0] }) =>
  ({ ok: false, problem: problemOfEmail(error) }) as const;

/** Why the last step did not go on. */
function notTaken(
  result: Exclude<FinishWayBackResult, { readonly ok: true }>,
): Outcome<"done" | "not_now"> {
  switch (result.step) {
    case "over":
    case "not_ready":
      return { ok: true, value: "not_now" };
    case "unverified":
      return { ok: false, problem: { kind: "sign_in", why: "unverified" } };
    case "hub":
      return refused(result);
  }
}

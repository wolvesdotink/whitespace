// What the page "Get back into your account" asks the hub and this device.

import { type components, createApiClient } from "@whitespace/api-client";
import type { OwnWayBack, WayBackOptions, WhitespaceCrypto } from "@whitespace/crypto";
import type { Outcome } from "../session/controller";
import type { CryptoCore, SessionEnvironment } from "../session/environment-types";
import { problemOfEmail, problemOfThrown } from "../session/problems";

export const WAY_BACK_PATH = "/way-back";

/** An account that has the address. */
export type Found = components["schemas"]["RecoveryAccount"];

/** The address as the person typed it, and the code that went there. */
export type Proof = components["schemas"]["EmailProof"];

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
  /** Reads a request of this device. `null` if it does not run. */
  read(account: string): Promise<Outcome<OwnWayBack["times"]>>;
  /** Deletes it from this device, which then cannot go on with it. */
  forget(account: string): Promise<Outcome<null>>;
};

type Available = Extract<SessionEnvironment, { kind: "available" }>;

export function wayBackOf(
  env: Pick<Available, "fetch" | "persist"> & { readonly core: CryptoCore },
  crypto: WhitespaceCrypto,
  options: Omit<WayBackOptions, "account">,
): WayBackApi {
  const hub = createApiClient({ baseUrl: options.baseUrl, fetch: env.fetch });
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
        // The key has to last for 44 days.
        await env.persist?.();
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
        return read.ok ? { ok: true, value: read.times } : refused(read);
      }),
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

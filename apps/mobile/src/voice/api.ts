import { type ApiError, isApiError } from "@whitespace/api-client";
import type { HeldKeys, KeyDevice, KeyKind, KeyMember, OrganisationKeys } from "@whitespace/crypto";
import type { OrganisationsApi } from "../organisations/api";
import type { Outcome } from "../session/controller";
import { problemOf, problemOfThrown } from "../session/problems";

/** What this device can do in the name of an organisation. */
export type Voice = HeldKeys & {
  /** Whether an owner set it up. */
  readonly exists: boolean;
};

/**
 * Who may post as an organisation: this device, and for an owner or admin
 * the devices of the others (docs/decisions/0007-organisation-voice.md,
 * sections 1 and 5). The keys stay in the client core.
 */
export interface VoiceApi {
  /** The code that others compare before they let this person's devices in. */
  readOwnCode(): Promise<Outcome<string | null>>;
  /** Whether this device can shut others out of `organisation`, or without one of any. It asks no hub. */
  readDecides(organisation?: string): Promise<Outcome<boolean>>;
  /**
   * Fetches what the owners and admins passed on to this device, in each
   * organisation in whose name the account may post. The app calls it when it
   * starts and when it comes to the front, so that they find the device without
   * a visit of the page.
   */
  receiveAll(): Promise<void>;
  /** The same for one organisation, and what the device can do then. */
  read(organisation: string): Promise<Outcome<Voice>>;
  /** For an owner. Repeating it is safe. */
  setUp(organisation: string): Promise<Outcome<"done" | "other_owner">>;
  /** For an owner or admin: the members who may post, with their devices. */
  readMembers(organisation: string): Promise<Outcome<readonly KeyMember[]>>;
  /**
   * Remembers that the person compared `code` with the member, and with
   * `root` that they know the member to be an owner.
   */
  confirm(
    organisation: string,
    account: string,
    code: string,
    kind: KeyKind,
  ): Promise<Outcome<void>>;
  /**
   * For an owner: since which day somebody who could post is gone or lost a
   * device, in seconds since the Unix epoch as the start of a day in UTC.
   */
  readDueSince(organisation: string): Promise<Outcome<number | null>>;
  /** For an owner whose device holds `root`. Repeating it is safe. */
  replace(organisation: string): Promise<Outcome<"done" | "other_owner">>;
  /** Lets `devices` in, or with `root` lets them shut others out. */
  share(organisation: string, kind: KeyKind, devices: readonly KeyDevice[]): Promise<Outcome<null>>;
}

/** `keys` makes the client core's handle, or `null` once the session is over. */
export function voiceApi(
  keys: () => Promise<OrganisationKeys | null>,
  organisations: OrganisationsApi,
): VoiceApi {
  const run = async <T>(
    ask: (keys: OrganisationKeys) => Promise<T>,
    refused?: (error: ApiError, keys: OrganisationKeys) => Promise<T> | null,
  ): Promise<Outcome<T>> => {
    try {
      const made = await keys();
      if (made === null) return { ok: false, problem: { kind: "unexpected" } };
      try {
        return { ok: true, value: await ask(made) };
      } catch (error: unknown) {
        const instead = isApiError(error) ? refused?.(error, made) : null;
        if (instead == null) throw error;
        return { ok: true, value: await instead };
      }
    } catch (error: unknown) {
      const problem = isApiError(error) ? problemOf(error, "organisation") : problemOfThrown(error);
      return { ok: false, problem };
    }
  };
  const read = (organisation: string) =>
    run<Voice>(
      async (keys) => ({ ...(await keys.receive(organisation)), exists: true }),
      (error, keys) =>
        error.kind === "problem" && error.is("organisation_not_found")
          ? keys.read(organisation).then((held) => ({ ...held, exists: false }))
          : null,
    );
  return {
    readDecides: (organisation) => run((keys) => keys.holdsRootKey(organisation)),
    readOwnCode: () => run((keys) => keys.ownCode()),
    receiveAll: async () => {
      let cursor: string | null = null;
      do {
        const page: Awaited<ReturnType<OrganisationsApi["list"]>> =
          await organisations.list(cursor);
        if (!page.ok) return;
        for (const { id, role } of page.value.items) if (role !== "member") await read(id);
        cursor = page.value.nextCursor;
      } while (cursor !== null);
    },
    read,
    setUp: (organisation) => run((keys) => keys.setUp(organisation)),
    readDueSince: (organisation) => run((keys) => keys.dueSince(organisation)),
    replace: (organisation) => run((keys) => keys.replace(organisation)),
    readMembers: (organisation) => run((keys) => keys.members(organisation)),
    confirm: (organisation, account, code, kind) =>
      run((keys) => keys.confirm(organisation, account, code, kind)),
    share: async (organisation, kind, devices) => {
      const shared = await run((keys) => keys.share(organisation, kind, devices));
      if (!shared.ok) return shared;
      return shared.value === "shared"
        ? { ok: true, value: null }
        : { ok: false, problem: { kind: "organisation", code: "other_code" } };
    },
  };
}

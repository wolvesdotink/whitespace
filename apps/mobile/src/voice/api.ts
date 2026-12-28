import { type ApiClient, type ApiError, isApiError } from "@whitespace/api-client";
import type {
  HeldKeys,
  KeepsFor,
  KeyDevice,
  KeyKind,
  KeyMember,
  OrganisationKeys,
  ReplacedKey,
  ViewerInUse,
} from "@whitespace/crypto";
import type { OrganisationsApi, Role } from "../organisations/api";
import type { Outcome } from "../session/controller";
import { problemOf, problemOfThrown } from "../session/problems";

/** What this device can do in the name of an organisation. */
export type Voice = HeldKeys & {
  /** Whether an owner set it up. */
  readonly exists: boolean;
};

/**
 * Whether the hub and the members' devices take it from this device that it
 * shuts others out: from an owner's, and not by an old main key while the
 * person did not answer about the new one, or said no to it.
 */
export const canShutOut = (role: Role, { held, asked }: Pick<Voice, "held" | "asked">) =>
  role === "owner" && held.includes("root") && asked === null;

/** One change of an organisation's main key, which the protocol calls its root key. */
export interface MainKeyChange {
  /** When the hub recorded it, in seconds since the Unix epoch. */
  readonly at: number;
  /** The owner in whose request it came, or `null` once their account is gone. */
  readonly by: string | null;
  /** Whether the website vouched for the new one, and not the old one. */
  readonly replacement: boolean;
}

/** What a reader reads about the main key of an organisation. */
export interface ReplacedMainKey {
  /** The one the person has to compare, or said no to, if this device keeps an older one. */
  readonly asked: HeldKeys["asked"];
  /** The last replacement of a lost one, whoever made it, or `null` if there was none. */
  readonly last: ReplacedKey | null;
}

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
   * a visit of the page. The first time it also keeps the root key of each
   * organisation that the person follows or belongs to.
   */
  receiveAll(): Promise<void>;
  /** Keeps the root key of an organisation that the person followed on this device. */
  keepFollow(organisation: string): Promise<void>;
  /**
   * Asks the directory which root key of `organisation` counts now, if the
   * device keeps one. After a look that failed the device does not know whether
   * it was replaced.
   */
  lookAgain(organisation: string): Promise<Outcome<void>>;
  /**
   * The same for those of `organisations` of which the device keeps a root key,
   * and answers all it keeps one of. What the directory shows of one that does
   * not follow from its root key ends the look at that one alone.
   */
  lookAtKept(organisations: Iterable<string>): Promise<Outcome<ReadonlySet<string>>>;
  /** What the page of an organisation says to everybody about a replaced main key. */
  readReplaced(organisation: string): Promise<Outcome<ReplacedMainKey>>;
  /** The organisations about whose main key the person has not answered. It asks no hub. */
  readOpenQuestions(): Promise<Outcome<readonly string[]>>;
  /** Erases what the device keeps of `organisation`, once the person left it or ended the follow. */
  forget(organisation: string, why: KeepsFor): Promise<void>;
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
  /** For an owner: the code of the next main key, which this device makes at the first call and keeps. */
  readNextCode(organisation: string): Promise<Outcome<string>>;
  /**
   * For an owner: puts the key with that `code` in the place of the main key.
   * `planned` needs the old one on this device, `lost` the code on the website.
   * Repeating it is safe, also after it went through. `asked` says that the
   * person has to answer about a replacement first.
   */
  changeMainKey(
    organisation: string,
    how: "planned" | "lost",
    code: string,
  ): Promise<Outcome<"done" | "other_owner" | "asked">>;
  /** For an owner or admin: who changed the main key and when, the newest first. */
  readMainKeyChanges(organisation: string): Promise<Outcome<readonly MainKeyChange[]>>;
  /**
   * The person compared `code` with the website, so this device goes by that
   * main key from now on. `false` says that the hub names another one by now.
   */
  agree(organisation: string, code: string): Promise<Outcome<boolean>>;
  /** The website shows another code, so this device stays with the old main key. */
  decline(organisation: string): Promise<Outcome<void>>;
  /** Lets `devices` in, or with `root` lets them shut others out. */
  share(organisation: string, kind: KeyKind, devices: readonly KeyDevice[]): Promise<Outcome<null>>;
}

/**
 * `keys` makes the client core's handle, or `null` once the session is over.
 * `pins` answers the state that verifies what others wrote, so that it follows
 * what the device keeps and forgets.
 */
export function voiceApi(
  keys: () => Promise<OrganisationKeys | null>,
  organisations: OrganisationsApi,
  hub: ApiClient,
  pins: ViewerInUse,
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
      async (keys) => ({ ...(await keys.receive(organisation, pins)), exists: true }),
      (error, keys) =>
        error.kind === "problem" && error.is("organisation_not_found")
          ? keys.read(organisation).then((held) => ({ ...held, exists: false }))
          : null,
    );
  const kept = new Set<string>();
  /** The followed organisations that have no root key yet. */
  const waiting = new Set<string>();
  /** Whether the hub answered for all of `organisations`. */
  const keep = async (organisations: readonly string[], why: KeepsFor) => {
    const left = organisations.filter((id) => !kept.has(`${why} ${id}`));
    if (left.length === 0) return true;
    const answer = await run((keys) => keys.keep(left, why, pins));
    if (!answer.ok) return false;
    for (const id of left) {
      const has = answer.value.has(id);
      if (has) kept.add(`${why} ${id}`);
      if (why === "follow") waiting[has ? "delete" : "add"](id);
    }
    return true;
  };
  const keepPage = async (cursor: string | null) => {
    const query = { limit: 100, ...(cursor !== null && { cursor }) };
    const page = await hub.get("/social/following", { query });
    if (!page.ok) return null;
    const listed = page.data.accounts.filter(({ kind }) => kind === "organisation");
    const ok = await keep(
      listed.map(({ account }) => account),
      "follow",
    );
    return { ok, next: page.data.next_cursor ?? null };
  };
  let followedKept = false;
  return {
    readDecides: (organisation) => run((keys) => keys.holdsRootKey(organisation)),
    readOwnCode: () => run((keys) => keys.ownCode()),
    receiveAll: async () => {
      let cursor: string | null = null;
      do {
        const page: Awaited<ReturnType<OrganisationsApi["list"]>> =
          await organisations.list(cursor);
        if (!page.ok) return;
        const { items } = page.value;
        await keep(
          items.map(({ id }) => id),
          "member",
        );
        for (const { id, role } of items) {
          if (role !== "member") await read(id);
        }
        cursor = page.value.nextCursor;
      } while (cursor !== null);
      if (followedKept) {
        await keep([...waiting], "follow");
        return;
      }
      let all = true;
      do {
        const page: Awaited<ReturnType<typeof keepPage>> = await keepPage(cursor);
        if (page === null) return;
        all &&= page.ok;
        cursor = page.next;
      } while (cursor !== null);
      followedKept = all;
    },
    keepFollow: async (organisation) => {
      await keep([organisation], "follow");
    },
    lookAgain: (organisation) =>
      run(async (keys) => {
        if ((await keys.rootKeys()).has(organisation)) await keys.refresh(organisation, pins);
      }),
    lookAtKept: (organisations) => run((keys) => keys.refreshKept(organisations, pins)),
    readReplaced: (organisation) =>
      run(async (keys) => {
        const last = await keys.replaced(organisation, pins);
        return { asked: (await keys.read(organisation)).asked, last };
      }),
    readOpenQuestions: () => run((keys) => keys.open()),
    forget: async (organisation, why) => {
      kept.delete(`${why} ${organisation}`);
      if (why === "follow") waiting.delete(organisation);
      await run((keys) => keys.forget(organisation, why, pins));
    },
    read,
    setUp: (organisation) => run((keys) => keys.setUp(organisation)),
    readDueSince: (organisation) => run((keys) => keys.dueSince(organisation)),
    replace: (organisation) => run((keys) => keys.replace(organisation)),
    readNextCode: (organisation) => run((keys) => keys.nextCode(organisation)),
    changeMainKey: (organisation, how, code) =>
      run((keys) => keys.changeRootKey(organisation, how, code, pins)),
    readMainKeyChanges: async (organisation) => {
      const answer = await hub.get("/identity/root-key-changes", { query: { organisation } });
      if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "organisation") };
      const value = answer.data.changes.map(({ recorded_at, changed_by, replacement }) => ({
        at: recorded_at,
        by: changed_by ?? null,
        replacement,
      }));
      return { ok: true, value };
    },
    agree: (organisation, code) => run((keys) => keys.agree(organisation, code, pins)),
    decline: (organisation) => run((keys) => keys.decline(organisation)),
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

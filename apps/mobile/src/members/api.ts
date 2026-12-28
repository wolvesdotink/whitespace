// The requests of the organisations and of the projects module, which take
// the same ones, each with roles of its own: one signed request a call
// (crates/modules/organisations/README.md, crates/modules/projects/README.md).

import type { ApiClient, components } from "@whitespace/api-client";
import type { Outcome } from "../session/controller";
import { type PageKind, problemOf } from "../session/problems";
import type { Page } from "../state/pagedList";

/** What the account is a member of, with the account's role. */
export type Entry<R extends string> = {
  readonly id: string;
  readonly name: string;
  readonly role: R;
};
/** What the deletion of the account does to an organisation whose last owner it is. */
export type OnAccountDeletion = "closes" | "passes_to_admin";
/** An invitation the account received, to `to`. `invitedBy` is null once that account was deleted. */
export type ReceivedInvitation<R extends string> = Entry<R> & {
  readonly to: string;
  readonly invitedBy: string | null;
  /** When the project goes or went public, in seconds since the Unix epoch, if its owner announced it. */
  readonly publicAt?: number | null;
  /** Whether the first paid part of its collaboration takes the project public at once. */
  readonly publicWithPart?: boolean;
};
export type Membership<R extends string> = {
  readonly account: string;
  readonly role: R;
  /** Whether the member of an organisation hides that. Members below admin are sent none who do. */
  readonly hidden?: boolean;
};
/** An open invitation as those who may withdraw it see it. */
export type SentInvitation<R extends string> = Membership<R> & { readonly id: string };

/** What a form asks for to make a new one, and later changes. */
export type NameWords = { readonly name: string; readonly description: string };
export type Words = NameWords & { readonly links: readonly string[] };
/** The content id of the page's picture, or null for a page without one. */
export type Pictured = { readonly picture: string | null };
/** `manages`: whether the account may take the posts of others off this page. */
export type PublicWords = Words & Pictured & { readonly manages: boolean };
export type Draft = NameWords & {
  /** 32 hex digits, drawn once per form: a repeat with the same key makes no second one. */
  readonly creationKey: string;
};

/** One organisation or one project is a page `P`, and an entry `E` in the account's list. */
export interface PagesApi<R extends string, E, P> {
  /** Creates one, or answers with the one this creation key made. */
  create(draft: Draft): Promise<Outcome<P>>;
  /** Reads one. An id the hub cannot have gets the answer of one that is gone, without a request. */
  read(id: string): Promise<Outcome<P>>;
  /** Sets the words, unless others than `replaced` stand. Doing it twice is safe. */
  setWords(id: string, words: Words, replaced: Words): Promise<Outcome<P>>;
  /** One page of those the account is a member of, newest membership first. */
  list(cursor: string | null): Promise<Outcome<Page<E>>>;
  /** Ends the account's own membership. Doing it twice is safe. */
  leave(id: string): Promise<Outcome<null>>;
  /** One page of the open invitations the account received, newest first. */
  readReceivedInvitations(cursor: string | null): Promise<Outcome<Page<ReceivedInvitation<R>>>>;
  /** Accepts an invitation. Doing it twice is safe. */
  acceptInvitation(id: string, invitation: string): Promise<Outcome<null>>;
  /** Declines a received invitation, or withdraws a sent one. Doing it twice is safe. */
  endInvitation(id: string, invitation: string): Promise<Outcome<null>>;
  /** One page of the members, newest first. */
  readMembers(id: string, cursor: string | null): Promise<Outcome<Page<Membership<R>>>>;
  /** One page of the open invitations, newest first, for those who may withdraw them. */
  readSentInvitations(id: string, cursor: string | null): Promise<Outcome<Page<SentInvitation<R>>>>;
  /** Invites an account. The hub answers a repeat with the open invitation. */
  invite(id: string, account: string, role: R): Promise<Outcome<null>>;
  /** Sets a member's role. An account that is no member any more is `member_not_found`. */
  setMemberRole(id: string, account: string, role: R): Promise<Outcome<null>>;
  /** Removes a member. Doing it twice is safe. */
  removeMember(id: string, account: string): Promise<Outcome<null>>;
}

/** The lists that hold a page as an entry. Their one owner hears here of each change. */
export interface EntryLists<R extends string, E> {
  /** What the hub answered to `account`, or to whoever acts for that organisation: its role, and what is the same for every member. */
  saw(account: string, now: E): void;
  /** The role that `account` has now, or null once it is no member. */
  member(id: string, account: string, role: R | null): void;
}

/** What a list of memberships asks and changes, of the account or of an organisation it acts for. */
export type MembershipsApi<R extends string, E> = Pick<
  PagesApi<R, E, unknown>,
  "list" | "leave" | "readReceivedInvitations" | "acceptInvitation" | "endInvitation"
>;

type Answer<T> =
  | { readonly ok: true; readonly data: T }
  | { readonly ok: false; readonly error: Parameters<typeof problemOf>[0] };

/** What the hub sends of one in a list, and of one alone. A module sends only its own members. */
export type SentEntry = {
  readonly id: string;
  readonly name: string;
  readonly role: string;
  readonly archived_at?: number | null;
  readonly on_account_deletion?: OnAccountDeletion | null;
  /** Of an organisation: whether the account hides its membership. */
  readonly hidden?: boolean;
};
type SentMember = Membership<string>;
export type SentPage = Omit<SentEntry, "role"> & {
  readonly description: string;
  /** Missing when there are none. */
  readonly links?: readonly string[];
  readonly picture?: string | null;
  readonly verified_at?: number | null;
  readonly website?: string | null;
  readonly legal_notice?: {
    readonly entity: string;
    readonly address: string;
    readonly contact: string;
  } | null;
  /** Missing on the public page of a verified organisation the account is no member of. */
  readonly role?: string;
  /** The cases whose decisions removed the page, while one does. */
  readonly removed_by_cases?: readonly string[];
  /** Whether the page was public and is not now. The hub does not always say why. */
  readonly page_down?: boolean;
  /** Of a project: when it goes or went public, and whether only its members read it now. */
  readonly public_at?: number | null;
  readonly public_with_part?: boolean;
  readonly public_is_final?: boolean;
  readonly part_from?: number | null;
  readonly is_private?: boolean;
};

/** The hub tells members alone of a removal, by the cases that decided it. */
export const isRemoved = ({ removed_by_cases }: Pick<SentPage, "removed_by_cases">) =>
  (removed_by_cases ?? []).length > 0;

/** Whether the page was public and only members see it now, also where the hub names no case. */
export const isDown = (sent: Pick<SentPage, "page_down" | "removed_by_cases">) =>
  sent.page_down === true || isRemoved(sent);

/** Owners and admins, in both modules. Every other role, and no role, is refused. */
export const managesPage = ({ role }: Pick<SentPage, "role">) =>
  role === "owner" || role === "admin";

/** Whether the hub can have a page with this id. */
export const isPageId = (id: string) => /^[0-9a-f]{32}$/.test(id);

/** 16 random bytes in hex, which name what a form makes. */
export function newCreationKey(): string {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** The page a parameter of an address names, if the hub can have one with this id. */
export const pageIdOf = (param: unknown) =>
  typeof param === "string" && isPageId(param) ? param : undefined;

const wordsOf = ({
  name,
  description,
  links,
}: Words): Required<components["schemas"]["ReplacedWords"]> => ({
  name,
  description,
  links: [...links],
});

const UNEXPECTED = { ok: false, problem: { kind: "unexpected" } } as const;

/** One page as its member sees it, from what the hub answered. */
export function pageFrom<R extends string, P>(
  answer: Answer<SentPage>,
  kind: PageKind,
  roles: readonly R[],
  pageOf: (sent: SentPage & SentEntry, role: R) => P,
): Outcome<P> {
  if (!answer.ok) return { ok: false, problem: problemOf(answer.error, kind) };
  const role = roles.find((known) => known === answer.data.role);
  return role === undefined
    ? UNEXPECTED
    : { ok: true, value: pageOf({ ...answer.data, role }, role) };
}

/**
 * The requests of one module. A role this version does not know makes the
 * whole answer `unexpected`, also in a list: which rights it holds is
 * unknown, so the app could offer nothing right for it. Each request names
 * the organisation in `acting`, if any.
 */
export function pagesApi<R extends string, E, P>(
  hub: ApiClient,
  kind: PageKind,
  roles: readonly R[],
  entryOf: (sent: SentEntry, role: R) => E,
  pageOf: (sent: SentPage & SentEntry, role: R) => P,
  acting: { readonly organisation?: string } = {},
): PagesApi<R, E, P> {
  const root = `/${kind}s` as const;
  const query = (cursor: string | null) => (cursor === null ? {} : { cursor });
  const failed = (error: Parameters<typeof problemOf>[0]) =>
    ({ ok: false, problem: problemOf(error, kind) }) as const;
  const done = (answer: Answer<unknown>): Outcome<null> =>
    answer.ok ? { ok: true, value: null } : failed(answer.error);
  const one = (answer: Answer<SentPage>) => pageFrom(answer, kind, roles, pageOf);
  const many = <D extends { readonly next_cursor?: string | null }, T extends { role: string }, V>(
    answer: Answer<D>,
    entries: (data: D) => readonly T[],
    make: (entry: T, role: R) => V,
  ): Outcome<Page<V>> => {
    if (!answer.ok) return failed(answer.error);
    const items: V[] = [];
    for (const entry of entries(answer.data)) {
      const role = roles.find((known) => known === entry.role);
      if (role === undefined) return UNEXPECTED;
      items.push(make(entry, role));
    }
    return { ok: true, value: { items, nextCursor: answer.data.next_cursor ?? null } };
  };
  return {
    create: async ({ name, description, creationKey }) =>
      one(
        await hub.post(root, {
          query: acting,
          body: { name, description, creation_key: creationKey },
        }),
      ),
    read: async (id) => {
      const gone = { ok: false, problem: { kind, code: "not_found" } } as const;
      if (!isPageId(id)) return gone;
      const answer: Answer<SentPage> = await hub.get(`${root}/{id}`, {
        path: { id },
        query: acting,
      });
      // The members' page: the public one of an organisation has a read of its own.
      return answer.ok && answer.data.role === undefined ? gone : one(answer);
    },
    setWords: async (id, words, replaced) =>
      one(
        await hub.put(`${root}/{id}`, {
          path: { id },
          query: acting,
          body: { ...wordsOf(words), replaces: wordsOf(replaced) },
        }),
      ),
    list: async (cursor) =>
      many(
        await hub.get(root, { query: { ...acting, ...query(cursor) } }),
        (data): readonly SentEntry[] => ("projects" in data ? data.projects : data.organisations),
        entryOf,
      ),
    leave: async (id) =>
      done(await hub.post(`${root}/{id}/leave`, { path: { id }, query: acting })),
    readReceivedInvitations: async (cursor) =>
      many(
        await hub.get(`${root}/invitations`, { query: { ...acting, ...query(cursor) } }),
        (data) => [...data.invitations],
        (entry, role) => ({
          id: entry.id,
          to: "project" in entry ? entry.project : entry.organisation,
          name: entry.name,
          role,
          invitedBy: entry.invited_by ?? null,
          publicAt: ("public_at" in entry && entry.public_at) || null,
          publicWithPart: "public_with_part" in entry && entry.public_with_part,
        }),
      ),
    acceptInvitation: async (id, invitation_id) =>
      done(
        await hub.post(`${root}/{id}/invitations/{invitation_id}/accept`, {
          path: { id, invitation_id },
          query: acting,
        }),
      ),
    endInvitation: async (id, invitation_id) =>
      done(
        await hub.delete(`${root}/{id}/invitations/{invitation_id}`, {
          path: { id, invitation_id },
          query: acting,
        }),
      ),
    readMembers: async (id, cursor) =>
      many(
        await hub.get(`${root}/{id}/members`, {
          path: { id },
          query: { ...acting, ...query(cursor) },
        }),
        (data): readonly SentMember[] => data.members,
        ({ account, hidden = false }, role) => ({ account, role, hidden }),
      ),
    readSentInvitations: async (id, cursor) =>
      many(
        await hub.get(`${root}/{id}/invitations`, {
          path: { id },
          query: { ...acting, ...query(cursor) },
        }),
        (data) => data.invitations,
        ({ id, account }, role) => ({ id, account, role }),
      ),
    invite: async (id, account, role) =>
      done(
        await hub.post(`${root}/{id}/invitations`, {
          path: { id },
          query: acting,
          body: { account, role },
        }),
      ),
    setMemberRole: async (id, account, role) => {
      const answer = done(
        await hub.put(`${root}/{id}/members/{account}`, {
          path: { id, account },
          query: acting,
          body: { role },
        }),
      );
      // The hub answers the same for a member who is gone and for a page
      // that is. The screen reads the page next, which tells the second.
      return !answer.ok && answer.problem.kind === kind && answer.problem.code === "not_found"
        ? { ok: false, problem: { kind, code: "member_not_found" } }
        : answer;
    },
    removeMember: async (id, account) =>
      done(
        await hub.delete(`${root}/{id}/members/{account}`, {
          path: { id, account },
          query: acting,
        }),
      ),
  };
}

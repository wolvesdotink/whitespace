// The organisations part of the account API: each call is one signed request
// of the organisations module (crates/modules/organisations/README.md).

import type { ApiClient } from "@whitespace/api-client";
import type { Outcome } from "../session/controller";
import { type Problem, problemOf } from "../session/problems";
import type { Page } from "../state/pagedList";

/** The roles, each with the rights of the ones before it. */
export const ROLES = ["member", "editor", "admin", "owner"] as const;
export type Role = (typeof ROLES)[number];

/** An organisation the account is a member of, with the account's role. */
export type OrganisationEntry = { readonly id: string; readonly name: string; readonly role: Role };
export type Organisation = OrganisationEntry & {
  readonly description: string;
  readonly verified: boolean;
};

/** An invitation the account received. `invitedBy` is null once that account was deleted. */
export type ReceivedInvitation = OrganisationEntry & {
  readonly organisation: string;
  readonly invitedBy: string | null;
};
export type Membership = { readonly account: string; readonly role: Role };
/** An open invitation as the organisation's admins and owners see it. */
export type SentInvitation = Membership & { readonly id: string };

export type NewOrganisation = {
  readonly name: string;
  readonly description: string;
  /** 32 hex digits, drawn once per form: a repeat with the same key makes no second one. */
  readonly creationKey: string;
};

export interface OrganisationsApi {
  /** Creates an organisation, or answers with the one this creation key made. */
  createOrganisation(input: NewOrganisation): Promise<Outcome<Organisation>>;
  /**
   * One organisation of the account. An id that is not one gets the answer
   * of an organisation that is gone, without a request.
   */
  readOrganisation(id: string): Promise<Outcome<Organisation>>;
  /** One page of the account's organisations, newest membership first. */
  readOrganisations(cursor: string | null): Promise<Outcome<Page<OrganisationEntry>>>;
  /** One page of the open invitations the account received, newest first. */
  readReceivedInvitations(cursor: string | null): Promise<Outcome<Page<ReceivedInvitation>>>;
  /** Accepts an invitation. Doing it twice is safe. */
  acceptInvitation(organisation: string, invitation: string): Promise<Outcome<null>>;
  /** Declines a received invitation, or withdraws a sent one. Doing it twice is safe. */
  endInvitation(organisation: string, invitation: string): Promise<Outcome<null>>;
  /** One page of the members, newest first. */
  readMembers(organisation: string, cursor: string | null): Promise<Outcome<Page<Membership>>>;
  /** One page of the open invitations of an organisation, newest first, for its admins and owners. */
  readSentInvitations(
    organisation: string,
    cursor: string | null,
  ): Promise<Outcome<Page<SentInvitation>>>;
  /** Invites an account. The hub answers a repeat with the open invitation. */
  invite(organisation: string, account: string, role: Role): Promise<Outcome<null>>;
  /** Sets a member's role. An account that is no member any more is `member_not_found`. */
  setMemberRole(organisation: string, account: string, role: Role): Promise<Outcome<null>>;
  /** Removes a member. Doing it twice is safe. */
  removeMember(organisation: string, account: string): Promise<Outcome<null>>;
  /** Ends the account's own membership. Doing it twice is safe. */
  leaveOrganisation(organisation: string): Promise<Outcome<null>>;
}

type Answer<T> =
  | { readonly ok: true; readonly data: T }
  | { readonly ok: false; readonly error: Parameters<typeof problemOf>[0] };

const UNEXPECTED = { ok: false, problem: { kind: "unexpected" } } as const;

function isRole(value: string): value is Role {
  return ROLES.some((role) => role === value);
}

/**
 * An organisation from the hub's answer. A role this version does not know
 * makes the whole answer `unexpected`, here and in a page: which rights it
 * holds is unknown, so the app could offer nothing right for it.
 */
function organisationOf(
  answer: Answer<Omit<Organisation, "role"> & { readonly role: string }>,
): Outcome<Organisation> {
  if (!answer.ok) return failed(answer);
  const { id, name, description, verified, role } = answer.data;
  return isRole(role) ? { ok: true, value: { id, name, description, verified, role } } : UNEXPECTED;
}

/** A page of entries that each hold a role. */
function pageOf<D extends { readonly next_cursor?: string | null }, T extends { role: string }, R>(
  answer: Answer<D>,
  entries: (data: D) => readonly T[],
  make: (entry: T, role: Role) => R,
): Outcome<Page<R>> {
  if (!answer.ok) return failed(answer);
  const items: R[] = [];
  for (const entry of entries(answer.data)) {
    if (!isRole(entry.role)) return UNEXPECTED;
    items.push(make(entry, entry.role));
  }
  return { ok: true, value: { items, nextCursor: answer.data.next_cursor ?? null } };
}

function failed(answer: { readonly error: Parameters<typeof problemOf>[0] }): {
  readonly ok: false;
  readonly problem: Problem;
} {
  return { ok: false, problem: problemOf(answer.error, "organisation") };
}

const done = (answer: Answer<unknown>): Outcome<null> =>
  answer.ok ? { ok: true, value: null } : failed(answer);

export function organisationsApi(hub: ApiClient): OrganisationsApi {
  const query = (cursor: string | null) => (cursor === null ? {} : { cursor });
  return {
    createOrganisation: async ({ name, description, creationKey }) =>
      organisationOf(
        await hub.post("/organisations", {
          body: { name, description, creation_key: creationKey },
        }),
      ),
    readOrganisation: async (id) =>
      /^[0-9a-f]{32}$/.test(id)
        ? organisationOf(await hub.get("/organisations/{id}", { path: { id } }))
        : { ok: false, problem: { kind: "organisation", code: "not_found" } },
    readOrganisations: async (cursor) =>
      pageOf(
        await hub.get("/organisations", { query: query(cursor) }),
        (data) => data.organisations,
        ({ id, name }, role) => ({ id, name, role }),
      ),
    readReceivedInvitations: async (cursor) =>
      pageOf(
        await hub.get("/organisations/invitations", { query: query(cursor) }),
        (data) => data.invitations,
        ({ id, organisation, name, invited_by }, role) => ({
          id,
          organisation,
          name,
          role,
          invitedBy: invited_by ?? null,
        }),
      ),
    acceptInvitation: async (id, invitation_id) =>
      done(
        await hub.post("/organisations/{id}/invitations/{invitation_id}/accept", {
          path: { id, invitation_id },
        }),
      ),
    endInvitation: async (id, invitation_id) =>
      done(
        await hub.delete("/organisations/{id}/invitations/{invitation_id}", {
          path: { id, invitation_id },
        }),
      ),
    readMembers: async (id, cursor) =>
      pageOf(
        await hub.get("/organisations/{id}/members", { path: { id }, query: query(cursor) }),
        (data) => data.members,
        ({ account }, role) => ({ account, role }),
      ),
    readSentInvitations: async (id, cursor) =>
      pageOf(
        await hub.get("/organisations/{id}/invitations", { path: { id }, query: query(cursor) }),
        (data) => data.invitations,
        ({ id, account }, role) => ({ id, account, role }),
      ),
    invite: async (id, account, role) =>
      done(
        await hub.post("/organisations/{id}/invitations", {
          path: { id },
          body: { account, role },
        }),
      ),
    setMemberRole: async (id, account, role) => {
      const answer = done(
        await hub.put("/organisations/{id}/members/{account}", {
          path: { id, account },
          body: { role },
        }),
      );
      // The hub answers the same for a member who is gone and for an
      // organisation that is. The screen reads the organisation next, which
      // tells the second.
      return !answer.ok &&
        answer.problem.kind === "organisation" &&
        answer.problem.code === "not_found"
        ? { ok: false, problem: { kind: "organisation", code: "member_not_found" } }
        : answer;
    },
    removeMember: async (id, account) =>
      done(await hub.delete("/organisations/{id}/members/{account}", { path: { id, account } })),
    leaveOrganisation: async (id) =>
      done(await hub.post("/organisations/{id}/leave", { path: { id } })),
  };
}

// The organisations of the memory API: the hub's answers for what the own
// account does. The hub's rules on who may do what are not here; a test
// queues the refusal it wants to see.

import type { Membership, OrganisationsApi, ReceivedInvitation, Role } from "../organisations/api";
import type { Outcome } from "../session/controller";

export type StoredOrganisation = {
  name: string;
  description: string;
  /** Newest first, as the hub lists them. */
  members: Membership[];
  invitations: { id: string; account: string; role: Role; invitedBy: string | null }[];
};

const gone = { ok: false, problem: { kind: "organisation", code: "not_found" } } as const;
const done = { ok: true, value: null } as const;

export function memoryOrganisations(
  own: string,
  organisations: Map<string, StoredOrganisation>,
  hub: {
    requests: string[];
    queued: <T>(method: keyof OrganisationsApi) => Promise<Outcome<T>> | undefined;
    page: <T>(
      items: readonly T[],
      cursor: string | null,
    ) => {
      items: T[];
      nextCursor: string | null;
    };
  },
): OrganisationsApi {
  const { requests, queued, page } = hub;
  /** The organisation each creation key made. */
  const made = new Map<string, string>();
  const view = (id: string) => {
    const found = organisations.get(id);
    const role = found?.members.find(({ account }) => account === own)?.role;
    if (found === undefined || role === undefined) return gone;
    const { name, description } = found;
    return { ok: true, value: { id, name, description, verified: false, role } } as const;
  };
  /**
   * Records the request, then changes the stored organisation, or answers
   * what a test queued. The hub made the change too when only its answer
   * is lost (`unreachable`).
   */
  const change = async (
    method: keyof OrganisationsApi,
    request: string,
    id: string,
    apply: (stored: StoredOrganisation) => void,
  ): Promise<Outcome<null>> => {
    requests.push(request);
    const answer = await queued<null>(method);
    const lost = answer?.ok === false && answer.problem.kind === "unreachable";
    const stored = organisations.get(id);
    if (stored !== undefined && (answer === undefined || lost)) apply(stored);
    return answer ?? done;
  };
  return {
    createOrganisation: async ({ name, description, creationKey }) => {
      requests.push("POST /organisations");
      const id = made.get(creationKey) ?? `${made.size + 1}`.padStart(32, "0");
      if (!made.has(creationKey)) {
        made.set(creationKey, id);
        const members: Membership[] = [{ account: own, role: "owner" }];
        organisations.set(id, { name, description, members, invitations: [] });
      }
      // A queued answer comes after the hub stored it, as a lost one does.
      return queued("createOrganisation") ?? view(id);
    },
    readOrganisation: async (id) => {
      requests.push(`GET /organisations/${id}`);
      return queued("readOrganisation") ?? view(id);
    },
    readOrganisations: async (cursor) => {
      requests.push("GET /organisations");
      const entries = [...organisations.keys()].flatMap((id) => {
        const found = view(id);
        return found.ok ? [found.value] : [];
      });
      return queued("readOrganisations") ?? { ok: true, value: page(entries, cursor) };
    },
    readReceivedInvitations: async (cursor) => {
      requests.push("GET /organisations/invitations");
      const received = [...organisations].flatMap(([organisation, { name, invitations }]) =>
        invitations
          .filter(({ account }) => account === own)
          .map(
            ({ id, role, invitedBy }): ReceivedInvitation => ({
              id,
              organisation,
              name,
              role,
              invitedBy,
            }),
          ),
      );
      return queued("readReceivedInvitations") ?? { ok: true, value: page(received, cursor) };
    },
    acceptInvitation: (id, invitation) =>
      change(
        "acceptInvitation",
        `POST /organisations/${id}/invitations/${invitation}/accept`,
        id,
        (stored) => {
          const accepted = stored.invitations.find((item) => item.id === invitation);
          if (accepted === undefined) return;
          stored.members.unshift({ account: own, role: accepted.role });
          stored.invitations = stored.invitations.filter((item) => item !== accepted);
        },
      ),
    endInvitation: (id, invitation) =>
      change(
        "endInvitation",
        `DELETE /organisations/${id}/invitations/${invitation}`,
        id,
        (stored) => {
          stored.invitations = stored.invitations.filter((item) => item.id !== invitation);
        },
      ),
    readMembers: async (id, cursor) => {
      requests.push(`GET /organisations/${id}/members`);
      const members = organisations.get(id)?.members ?? [];
      return queued("readMembers") ?? { ok: true, value: page(members, cursor) };
    },
    readSentInvitations: async (id, cursor) => {
      requests.push(`GET /organisations/${id}/invitations`);
      const invitations = organisations.get(id)?.invitations ?? [];
      return queued("readSentInvitations") ?? { ok: true, value: page(invitations, cursor) };
    },
    invite: (id, account, role) =>
      change("invite", `POST /organisations/${id}/invitations ${account} ${role}`, id, (stored) => {
        stored.invitations.unshift({ id: `to-${account}`, account, role, invitedBy: own });
      }),
    setMemberRole: (id, account, role) =>
      change(
        "setMemberRole",
        `PUT /organisations/${id}/members/${account} ${role}`,
        id,
        (stored) => {
          stored.members = stored.members.map((member) =>
            member.account === account ? { account, role } : member,
          );
        },
      ),
    removeMember: (id, account) =>
      change("removeMember", `DELETE /organisations/${id}/members/${account}`, id, (stored) => {
        stored.members = stored.members.filter((member) => member.account !== account);
      }),
    leaveOrganisation: (id) =>
      change("leaveOrganisation", `POST /organisations/${id}/leave`, id, (stored) => {
        stored.members = stored.members.filter((member) => member.account !== own);
      }),
  };
}

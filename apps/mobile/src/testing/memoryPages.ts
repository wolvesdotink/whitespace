// The organisations and projects of the memory API: the hub's answers for
// what the own account does. The hub's rules on who may do what are not
// here; a test queues the refusal it wants to see.

import {
  type Entry,
  type Membership,
  managesPage,
  type PagesApi,
  type ReceivedInvitation,
} from "../members/api";
import type {
  FoundOrganisation,
  LegalNotice,
  Organisation,
  Role as OrganisationRole,
  OrganisationsApi,
} from "../organisations/api";
import type {
  FoundProject,
  OrganisationProjectsApi,
  Project,
  Role as ProjectRole,
  ProjectsApi,
  PublicProject,
} from "../projects/api";
import type { Outcome } from "../session/controller";
import type { PageKind } from "../session/problems";
import type { Page } from "../state/pagedList";

type StoredPage<R extends string> = {
  name: string;
  description: string;
  links?: readonly string[];
  picture?: string;
  /** Only a project can be, and has a day to go public. */
  archived?: boolean;
  publicAt?: number;
  publicIsFinal?: boolean;
  publicWithPart?: boolean;
  partFrom?: number;
  /** Newest first, as the hub lists them. */
  members: Membership<R>[];
  invitations: { id: string; account: string; role: R; invitedBy: string | null }[];
};
export type StoredOrganisation = StoredPage<OrganisationRole> & {
  legalNotice?: LegalNotice;
  website?: string;
  verifiedAt?: number;
  pageRemoved?: boolean;
  pageDown?: boolean;
};
export type StoredProject = StoredPage<ProjectRole> & {
  /** Whether the day in `publicAt` came, and no moderator removed the page. */
  isPublic?: boolean;
  pageRemoved?: boolean;
  pageDown?: boolean;
  /** Whom an organisation named to act for it there, by the organisation. */
  named?: Record<string, readonly string[]>;
};

type Method = keyof ProjectsApi | keyof OrganisationProjectsApi;
/** The requests about organisations a test queues answers for under a longer name. */
const ORGANISATION_METHODS: Partial<Record<Method, PagesMethod>> = {
  create: "createOrganisation",
  leave: "leaveOrganisation",
};
/** What a test queues an answer for: `invite` is about an organisation, `projects.invite` about a project. */
export type PagesMethod =
  | Method
  | "createOrganisation"
  | "leaveOrganisation"
  | "deleteOrganisation"
  | "searchOrganisations"
  | "setLegalNotice"
  | "setWebsite"
  | "checkWebsite"
  | "endVerification"
  | "setHidden"
  | `projects.${Method}`;

type Hub<M> = {
  readonly own: string;
  readonly requests: Pick<string[], "push">;
  readonly queued: <T>(method: M) => Promise<Outcome<T>> | undefined;
  readonly page: <T>(
    items: readonly T[],
    cursor: string | null,
  ) => { items: T[]; nextCursor: string | null };
};

const managedBy = (own: string, { members }: StoredPage<string>) =>
  managesPage(members.find(({ account }) => account === own) ?? {});

export function memoryOrganisations(
  pages: Map<string, StoredOrganisation>,
  hub: Hub<PagesMethod>,
): OrganisationsApi {
  const queued = <T>(method: Method) => hub.queued<T>(ORGANISATION_METHODS[method] ?? method);
  const gone = { ok: false, problem: { kind: "organisation", code: "not_found" } } as const;
  const viewOf = (
    id: string,
    stored: StoredOrganisation,
    role: OrganisationRole,
  ): Organisation => ({
    id,
    name: stored.name,
    role,
    description: stored.description,
    links: stored.links ?? [],
    picture: stored.picture ?? null,
    legalNotice: stored.legalNotice ?? null,
    website: stored.website ?? null,
    verifiedAt: stored.verifiedAt ?? null,
    pageRemoved: stored.pageRemoved === true,
    pageDown: stored.pageRemoved === true || stored.pageDown === true,
    hidden: stored.members.some(({ account, hidden }) => account === hub.own && hidden === true),
  });
  /** Changes what the hub stores, also when only its answer is lost, as `change` below does. */
  const write = async <T>(
    method:
      | "deleteOrganisation"
      | "setLegalNotice"
      | "setWebsite"
      | "checkWebsite"
      | "endVerification"
      | "setHidden",
    request: string,
    id: string,
    apply: (stored: StoredOrganisation) => T,
  ): Promise<Outcome<T>> => {
    hub.requests.push(request);
    const answer = await hub.queued<T>(method);
    const stored = pages.get(id);
    if (stored === undefined) return gone;
    if (answer?.ok === false && answer.problem.kind !== "unreachable") return answer;
    const value = apply(stored);
    return answer ?? { ok: true, value };
  };
  return {
    ...memoryPages("organisation", "owner", pages, { ...hub, queued }, ({ id, role }, stored) =>
      viewOf(id, { ...stored, ...pages.get(id) }, role),
    ),
    readPublicPage: async (id) => {
      hub.requests.push(`GET /organisations/${id}`);
      const stored = pages.get(id);
      if (stored === undefined || stored.pageRemoved) return gone;
      const { name, description, links = [], picture = null } = stored;
      const { legalNotice, website, verifiedAt } = stored;
      return legalNotice && website && verifiedAt
        ? {
            ok: true,
            value: {
              name,
              description,
              links,
              picture,
              legalNotice,
              website,
              verifiedAt,
              manages: managedBy(hub.own, stored),
              role: stored.members.find(({ account }) => account === hub.own)?.role ?? null,
            },
          }
        : gone;
    },
    readFound: async (id) => {
      hub.requests.push(`GET /organisations/${id}/page`);
      const { name, website, picture = null, verifiedAt, pageRemoved } = pages.get(id) ?? {};
      return name && website && verifiedAt && !pageRemoved
        ? { ok: true, value: { id, name, website, picture } }
        : gone;
    },
    search: async (query, cursor) => {
      hub.requests.push(`GET /organisations/search?q=${query}`);
      const answer = await hub.queued<Page<FoundOrganisation>>("searchOrganisations");
      const found = [...pages].flatMap(([id, { name, website, picture = null, verifiedAt }]) =>
        website && verifiedAt && name.toLowerCase().includes(query.toLowerCase())
          ? [{ id, name, website, picture }]
          : [],
      );
      return answer ?? { ok: true, value: hub.page(found, cursor) };
    },
    readShownMembers: async (id, cursor) => {
      hub.requests.push(`GET /organisations/${id}/shown-members`);
      const shown = pages.get(id)?.members.filter(({ hidden }) => hidden !== true) ?? [];
      return {
        ok: true,
        value: hub.page(
          shown.map(({ account }) => account),
          cursor,
        ),
      };
    },
    readShownBy: async (person, cursor) => {
      hub.requests.push(`GET /organisations/of/${person}`);
      const shown = [...pages].flatMap(
        ([id, { name, website, picture = null, verifiedAt, members }]) =>
          website &&
          verifiedAt &&
          members.some(({ account, hidden }) => account === person && hidden !== true)
            ? [{ id, name, website, picture }]
            : [],
      );
      return { ok: true, value: hub.page(shown, cursor) };
    },
    setHidden: (id, hidden) =>
      write("setHidden", `PUT /organisations/${id}/membership ${hidden}`, id, (stored) => {
        stored.members = stored.members.map((member) =>
          member.account === hub.own ? { ...member, hidden } : member,
        );
        return null;
      }),
    delete: (id) =>
      write("deleteOrganisation", `DELETE /organisations/${id}`, id, () => {
        pages.delete(id);
        return null;
      }),
    setLegalNotice: (id, notice) =>
      write("setLegalNotice", `PUT /organisations/${id}/legal-notice`, id, (stored) => {
        stored.legalNotice = notice;
        return viewOf(id, stored, "owner");
      }),
    setWebsite: (id, sent) =>
      write("setWebsite", `PUT /organisations/${id}/website ${sent}`, id, (stored) => {
        const website = sent.replace(/:443$/, "");
        if (stored.website !== website) delete stored.verifiedAt;
        stored.website = website;
        return {
          website,
          file: `${website}/.well-known/file.txt`,
          record: website.replace("https://", "_code."),
          code: "c0de".repeat(8),
        };
      }),
    checkWebsite: (id) =>
      write("checkWebsite", `POST /organisations/${id}/website/check`, id, (stored) => {
        stored.verifiedAt = 1_800_000_000;
        return viewOf(id, stored, "owner");
      }),
    endVerification: (id) =>
      write("endVerification", `DELETE /organisations/${id}/website/verification`, id, (stored) => {
        delete stored.verifiedAt;
        return viewOf(id, stored, "owner");
      }),
  };
}

export function memoryProjects(
  pages: Map<string, StoredProject>,
  hub: Hub<PagesMethod>,
): ProjectsApi & OrganisationProjectsApi {
  const queued = <T>(method: Method) => hub.queued<T>(`projects.${method}`);
  const gone = { ok: false, problem: { kind: "project", code: "not_found" } } as const;
  const viewOf = (entry: Entry<ProjectRole>): Project => {
    const stored = pages.get(entry.id);
    return {
      ...entry,
      description: stored?.description ?? "",
      links: stored?.links ?? [],
      picture: stored?.picture ?? null,
      archived: stored?.archived === true,
      isPrivate:
        stored?.isPublic !== true || stored.pageRemoved === true || stored.pageDown === true,
      publicAt: stored?.publicAt ?? null,
      publicIsFinal: stored?.publicIsFinal === true,
      publicWithPart: stored?.publicWithPart === true,
      partFrom: stored?.partFrom ?? null,
      pageRemoved: stored?.pageRemoved === true,
      pageDown: stored?.pageRemoved === true || stored?.pageDown === true,
    };
  };
  const publish = async (
    method: "announce" | "callOff",
    verb: "PUT" | "DELETE",
    id: string,
    at?: number,
  ): Promise<Outcome<Project>> => {
    hub.requests.push(`${verb} /projects/${id}/publication`);
    const answer = await queued<Project>(method);
    const stored = pages.get(id);
    if (answer !== undefined || stored === undefined) return answer ?? gone;
    if (at === undefined) delete stored.publicAt;
    else stored.publicAt = at;
    return { ok: true, value: viewOf({ id, name: stored.name, role: "owner" }) };
  };
  return {
    ...memoryPages("project", "owner", pages, { ...hub, queued }, viewOf, "admin"),
    listNamed: async (cursor) => {
      hub.requests.push("GET /projects/named");
      const entries = [...pages].flatMap(([id, { name, archived = false, members, named = {} }]) =>
        Object.entries(named).flatMap(([organisation, people]) => {
          const role = members.find(({ account }) => account === organisation)?.role;
          return role !== undefined && people.includes(hub.own)
            ? [
                {
                  id,
                  name,
                  archived,
                  organisation,
                  role: role === "owner" ? "admin" : role,
                } as const,
              ]
            : [];
        }),
      );
      return { ok: true, value: hub.page(entries, cursor) };
    },
    readNamed: async (id) => {
      hub.requests.push(`GET /projects/${id}/named`);
      const answer = await queued<readonly string[]>("readNamed");
      return answer ?? { ok: true, value: pages.get(id)?.named?.[hub.own] ?? [] };
    },
    setNamed: async (id, person, acts) => {
      hub.requests.push(`${acts ? "PUT" : "DELETE"} /projects/${id}/named/${person}`);
      const answer = await queued<null>("setNamed");
      const stored = pages.get(id);
      if (answer !== undefined || stored === undefined) return answer ?? gone;
      const others = (stored.named?.[hub.own] ?? []).filter((one) => one !== person);
      stored.named = { ...stored.named, [hub.own]: acts ? [...others, person] : others };
      return { ok: true, value: null };
    },
    announce: (id) => publish("announce", "PUT", id, 1_800_000_000),
    callOff: (id) => publish("callOff", "DELETE", id),
    readPublicPage: async (id) => {
      hub.requests.push(`GET /projects/${id}`);
      const stored = pages.get(id);
      const answer = await queued<PublicProject>("readPublicPage");
      if (answer !== undefined || stored?.isPublic !== true) return answer ?? gone;
      const { name, description, links = [], picture = null, archived = false } = stored;
      const manages = managedBy(hub.own, stored);
      return { ok: true, value: { name, description, links, picture, archived, manages } };
    },
    search: async (query, order, cursor) => {
      hub.requests.push(`GET /projects/search?q=${query}&sort=${order}`);
      const answer = await queued<Page<FoundProject>>("search");
      // The test stores them newest first.
      const found = [...pages].flatMap(([id, { name, description, picture = null, isPublic }]) =>
        isPublic && name.toLowerCase().includes(query.toLowerCase())
          ? [{ id, name, description, picture }]
          : [],
      );
      return (
        answer ?? {
          ok: true,
          value: hub.page(order === "newest" ? found : found.reverse(), cursor),
        }
      );
    },
  };
}

function memoryPages<R extends string, V>(
  kind: PageKind,
  owner: R,
  pages: Map<string, StoredPage<R>>,
  { own, requests, queued, page }: Hub<Method>,
  view: (entry: Entry<R>, stored: StoredPage<R>) => V,
  /** The role an owner is left with who makes another member the owner, where there is one owner. */
  formerOwner = owner,
): PagesApi<R, V, V> & Pick<ProjectsApi, "archive"> {
  const root = `/${kind}s`;
  /** The id each creation key made. */
  const made = new Map<string, string>();
  const viewOf = (id: string): Outcome<V> => {
    const stored = pages.get(id);
    const role = stored?.members.find(({ account }) => account === own)?.role;
    return stored === undefined || role === undefined
      ? { ok: false, problem: { kind, code: "not_found" } }
      : { ok: true, value: view({ id, name: stored.name, role }, stored) };
  };
  /** Records a read and answers it, unless a test queued another answer. */
  const read = async <T>(method: Method, path: string, answer: () => Outcome<T>) => {
    requests.push(`GET ${root}${path}`);
    return queued<T>(method) ?? answer();
  };
  /**
   * Records the request, then changes the stored page, or answers what a
   * test queued. The hub made the change too when only its answer is lost
   * (`unreachable`).
   */
  const change = async (
    method: Method,
    verb: "POST" | "PUT" | "DELETE",
    id: string,
    path: string,
    apply: (stored: StoredPage<R>) => void,
  ): Promise<Outcome<null>> => {
    requests.push(`${verb} ${root}/${id}${path && `/${path}`}`);
    const answer = await queued<null>(method);
    const lost = answer?.ok === false && answer.problem.kind === "unreachable";
    const stored = pages.get(id);
    if (stored !== undefined && (answer === undefined || lost)) apply(stored);
    return answer ?? { ok: true, value: null };
  };
  const without = (stored: StoredPage<R>, member: string) => {
    stored.members = stored.members.filter(({ account }) => account !== member);
  };
  return {
    create: async ({ name, description, creationKey }) => {
      requests.push(`POST ${root}`);
      const id = made.get(creationKey) ?? `${made.size + 1}`.padStart(32, "0");
      if (!made.has(creationKey)) {
        made.set(creationKey, id);
        const members = [{ account: own, role: owner }];
        pages.set(id, { name, description, members, invitations: [] });
      }
      // A queued answer comes after the hub stored it, as a lost one does.
      return queued("create") ?? viewOf(id);
    },
    read: (id) => read("read", `/${id}`, () => viewOf(id)),
    setWords: async (id, { name, description, links }, replaced) => {
      const { name: old = replaced.name } = pages.get(id) ?? {};
      if (old !== replaced.name && old !== name)
        return { ok: false, problem: { kind, code: "words_changed" } };
      const answer = await change("setWords", "PUT", id, "", (stored) => {
        Object.assign(stored, { name, description, links });
      });
      return answer.ok ? viewOf(id) : answer;
    },
    list: (cursor) =>
      read("list", "", () => {
        const mine = [...pages.keys()].map(viewOf).flatMap((one) => (one.ok ? [one.value] : []));
        return { ok: true, value: page(mine, cursor) };
      }),
    leave: (id) => change("leave", "POST", id, "leave", (stored) => without(stored, own)),
    archive: (id) =>
      change("archive", "POST", id, "archive", (stored) => {
        stored.archived = true;
        stored.invitations = [];
      }),
    readReceivedInvitations: (cursor) =>
      read("readReceivedInvitations", "/invitations", () => {
        const received = [...pages].flatMap(
          ([to, { name, invitations, publicAt = null, publicWithPart = false }]) =>
            invitations
              .filter(({ account }) => account === own)
              .map(
                ({ account: _, ...rest }): ReceivedInvitation<R> => ({
                  ...rest,
                  to,
                  name,
                  publicAt,
                  publicWithPart,
                }),
              ),
        );
        return { ok: true, value: page(received, cursor) };
      }),
    acceptInvitation: (id, invitation) =>
      change("acceptInvitation", "POST", id, `invitations/${invitation}/accept`, (stored) => {
        const accepted = stored.invitations.find((item) => item.id === invitation);
        if (accepted === undefined) return;
        stored.members.unshift({ account: own, role: accepted.role });
        stored.invitations = stored.invitations.filter((item) => item !== accepted);
      }),
    endInvitation: (id, invitation) =>
      change("endInvitation", "DELETE", id, `invitations/${invitation}`, (stored) => {
        stored.invitations = stored.invitations.filter((item) => item.id !== invitation);
      }),
    readMembers: (id, cursor) =>
      read("readMembers", `/${id}/members`, () => ({
        ok: true,
        value: page(pages.get(id)?.members ?? [], cursor),
      })),
    readSentInvitations: (id, cursor) =>
      read("readSentInvitations", `/${id}/invitations`, () => ({
        ok: true,
        value: page(pages.get(id)?.invitations ?? [], cursor),
      })),
    invite: (id, account, role) =>
      change("invite", "POST", id, `invitations ${account} ${role}`, (stored) => {
        stored.invitations.unshift({ id: `to-${account}`, account, role, invitedBy: own });
      }),
    setMemberRole: (id, account, role) =>
      change("setMemberRole", "PUT", id, `members/${account} ${role}`, (stored) => {
        stored.members = stored.members.map((member) =>
          member.account === account
            ? { ...member, role }
            : role === owner && member.role === owner
              ? { ...member, role: formerOwner }
              : member,
        );
      }),
    removeMember: (id, account) =>
      change("removeMember", "DELETE", id, `members/${account}`, (stored) =>
        without(stored, account),
      ),
  };
}

import type { ApiClient } from "@whitespace/api-client";
import {
  type Entry,
  isDown,
  isPageId,
  isRemoved,
  managesPage,
  type PagesApi,
  type Pictured,
  type PublicWords,
  pageFrom,
  pagesApi,
  type SentEntry,
  type SentPage,
} from "../members/api";
import type { Outcome, SearchOrder } from "../session/controller";
import { problemOf, searchProblemOf } from "../session/problems";
import type { Page } from "../state/pagedList";

/** The roles, each with the rights of the ones before it. A project has one owner. */
export const ROLES = ["contributor", "admin", "owner"] as const;
export type Role = (typeof ROLES)[number];

export type ProjectEntry = Entry<Role> & { readonly archived: boolean };
export type Project = ProjectEntry &
  Pictured & {
    readonly description: string;
    readonly links: readonly string[];
    /** Whether only its members read it now. */
    readonly isPrivate: boolean;
    /** When it goes or went public, in seconds since the Unix epoch, if somebody set the day. */
    readonly publicAt: number | null;
    /** Whether nobody calls `publicAt` off any more, because a paid part is live. */
    readonly publicIsFinal: boolean;
    /** Whether the first paid part of its collaboration takes it public without a new notice. */
    readonly publicWithPart: boolean;
    /** Before when no paid part does that, in seconds since the Unix epoch, if that lies ahead. */
    readonly partFrom: number | null;
    /** Whether a moderator's decision removed the public page, which then only members see. */
    readonly pageRemoved: boolean;
    /** Whether it was public and only its members see it for now: always while `pageRemoved`. */
    readonly pageDown: boolean;
  };
/** What everyone who is signed in sees of a public project, apart from its members. */
export type PublicProject = PublicWords & { readonly archived: boolean };
/** A public project as the search shows it. */
export type FoundProject = {
  readonly id: string;
  readonly name: string;
  readonly description: string;
  readonly picture?: string | null;
};
/** A project in which `organisation` named the account to act for it, with the role it acts with. */
export type NamedProject = ProjectEntry & { readonly organisation: string };

/** What only the owner does with a project, or for an organisation that owns it, its owners and admins. */
export interface OwnersActs {
  /** Archives a project for good. Doing it twice is safe. */
  archive(id: string): Promise<Outcome<null>>;
  /** Announces that the project goes public in 7 days, for good. Doing it twice is safe. */
  announce(id: string): Promise<Outcome<Project>>;
  /** Calls that off. Doing it twice is safe, until the project is public. */
  callOff(id: string): Promise<Outcome<Project>>;
}

/** The projects of an organisation, for whoever acts for it there. */
export interface OrganisationProjectsApi extends PagesApi<Role, ProjectEntry, Project>, OwnersActs {
  /** Whom the organisation named to act for it in the project, beside its owners and admins. */
  readNamed(id: string): Promise<Outcome<readonly string[]>>;
  /** Names a member of the organisation, or takes that back. Doing either twice is safe. */
  setNamed(id: string, person: string, acts: boolean): Promise<Outcome<null>>;
}

export interface ProjectsApi extends PagesApi<Role, ProjectEntry, Project>, OwnersActs {
  /** One page of the projects in which an organisation named the account, newest first. */
  listNamed(cursor: string | null): Promise<Outcome<Page<NamedProject>>>;
  /** Reads the public page. One that is not public is gone, also for a member. */
  readPublicPage(id: string): Promise<Outcome<PublicProject>>;
  /**
   * One page of the public projects whose name matches `query`, by when they
   * went public. Unsigned: the hub does not learn who searched.
   */
  search(
    query: string,
    order: SearchOrder,
    cursor: string | null,
    signal: AbortSignal,
  ): Promise<Outcome<Page<FoundProject>>>;
}

const entryOf = ({ id, name, archived_at }: SentEntry, role: Role): ProjectEntry => ({
  id,
  name,
  role,
  archived: typeof archived_at === "number",
});

const pageOf = (sent: SentPage & SentEntry, role: Role): Project => ({
  ...entryOf(sent, role),
  description: sent.description,
  links: sent.links ?? [],
  picture: sent.picture ?? null,
  isPrivate: sent.is_private !== false,
  publicAt: sent.public_at ?? null,
  publicIsFinal: sent.public_is_final === true,
  publicWithPart: sent.public_with_part === true,
  partFrom: sent.part_from ?? null,
  pageRemoved: isRemoved(sent),
  pageDown: isDown(sent),
});

const ownersActs = (hub: ApiClient, query: { readonly organisation?: string }): OwnersActs => ({
  archive: async (id) => {
    const answer = await hub.post("/projects/{id}/archive", { path: { id }, query });
    return answer.ok
      ? { ok: true, value: null }
      : { ok: false, problem: problemOf(answer.error, "project") };
  },
  announce: async (id) =>
    pageFrom(
      await hub.put("/projects/{id}/publication", { path: { id }, query }),
      "project",
      ROLES,
      pageOf,
    ),
  callOff: async (id) =>
    pageFrom(
      await hub.delete("/projects/{id}/publication", { path: { id }, query }),
      "project",
      ROLES,
      pageOf,
    ),
});

/** The projects of `organisation`, for whoever acts for it. */
export function projectsOf(hub: ApiClient, organisation: string): OrganisationProjectsApi {
  const query = { organisation };
  return {
    ...pagesApi(hub, "project", ROLES, entryOf, pageOf, query),
    ...ownersActs(hub, query),
    readNamed: async (id) => {
      const answer = await hub.get("/projects/{id}/named", { path: { id }, query });
      return answer.ok
        ? { ok: true, value: answer.data.people }
        : { ok: false, problem: problemOf(answer.error, "project") };
    },
    setNamed: async (id, account, acts) => {
      const one = { path: { id, account }, query };
      const answer = acts
        ? await hub.put("/projects/{id}/named/{account}", one)
        : await hub.delete("/projects/{id}/named/{account}", one);
      return answer.ok
        ? { ok: true, value: null }
        : { ok: false, problem: problemOf(answer.error, "project") };
    },
  };
}

export function projectsApi(hub: ApiClient): ProjectsApi {
  return {
    ...pagesApi(hub, "project", ROLES, entryOf, pageOf),
    ...ownersActs(hub, {}),
    listNamed: async (cursor) => {
      const answer = await hub.get("/projects/named", {
        query: cursor === null ? {} : { cursor },
      });
      if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "project") };
      const items: NamedProject[] = [];
      for (const { organisation, ...sent } of answer.data.projects) {
        const role = ROLES.find((known) => known === sent.role);
        if (role === undefined) return { ok: false, problem: { kind: "unexpected" } };
        items.push({ ...entryOf(sent, role), organisation });
      }
      return { ok: true, value: { items, nextCursor: answer.data.next_cursor ?? null } };
    },
    readPublicPage: async (id) => {
      const gone = { ok: false, problem: { kind: "project", code: "not_found" } } as const;
      if (!isPageId(id)) return gone;
      const answer = await hub.get("/projects/{id}", { path: { id } });
      if (!answer.ok) return { ok: false, problem: problemOf(answer.error, "project") };
      const {
        name,
        description,
        links = [],
        picture = null,
        archived_at,
        is_private,
      } = answer.data;
      if (is_private) return gone;
      const archived = typeof archived_at === "number";
      const manages = managesPage(answer.data);
      return { ok: true, value: { name, description, links, picture, archived, manages } };
    },
    search: async (query, order, cursor, signal) => {
      const answer = await hub.get("/projects/search", {
        query: { q: query, sort: order, ...(cursor !== null && { cursor }) },
        signal,
      });
      if (!answer.ok) return { ok: false, problem: searchProblemOf(answer.error) };
      const { projects: items, next_cursor } = answer.data;
      return items.every(({ id, name }) => isPageId(id) && name)
        ? { ok: true, value: { items, nextCursor: next_cursor ?? null } }
        : { ok: false, problem: { kind: "unexpected" } };
    },
  };
}

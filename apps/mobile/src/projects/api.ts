import type { ApiClient } from "@whitespace/api-client";
import {
  type Entry,
  isPageId,
  isRemoved,
  type MembershipsApi,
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
export interface ProjectsApi extends PagesApi<Role, ProjectEntry, Project> {
  /** Archives a project for good. Doing it twice is safe. */
  archive(id: string): Promise<Outcome<null>>;
  /** Announces that the project goes public in 7 days, for good. Doing it twice is safe. */
  announce(id: string): Promise<Outcome<Project>>;
  /** Calls that off. Doing it twice is safe, until the project is public. */
  callOff(id: string): Promise<Outcome<Project>>;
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
});

/** The projects of `organisation`, which its owners and admins act for. */
export const projectsOf = (
  hub: ApiClient,
  organisation: string,
): MembershipsApi<Role, ProjectEntry> =>
  pagesApi(hub, "project", ROLES, entryOf, pageOf, { organisation });

export function projectsApi(hub: ApiClient): ProjectsApi {
  return {
    ...pagesApi(hub, "project", ROLES, entryOf, pageOf),
    archive: async (id) => {
      const answer = await hub.post("/projects/{id}/archive", { path: { id } });
      return answer.ok
        ? { ok: true, value: null }
        : { ok: false, problem: problemOf(answer.error, "project") };
    },
    announce: async (id) =>
      pageFrom(
        await hub.put("/projects/{id}/publication", { path: { id } }),
        "project",
        ROLES,
        pageOf,
      ),
    callOff: async (id) =>
      pageFrom(
        await hub.delete("/projects/{id}/publication", { path: { id } }),
        "project",
        ROLES,
        pageOf,
      ),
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

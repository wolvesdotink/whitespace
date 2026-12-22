import type { ApiClient } from "@whitespace/api-client";
import { type Entry, type PagesApi, pagesApi, type SentEntry } from "../members/api";
import type { Outcome } from "../session/controller";
import { problemOf } from "../session/problems";

/** The roles, each with the rights of the ones before it. A project has one owner. */
export const ROLES = ["contributor", "admin", "owner"] as const;
export type Role = (typeof ROLES)[number];

export type ProjectEntry = Entry<Role> & { readonly archived: boolean };
export type Project = ProjectEntry & { readonly description: string };
export interface ProjectsApi extends PagesApi<Role, ProjectEntry, Project> {
  /** Archives a project for good. Doing it twice is safe. */
  archive(id: string): Promise<Outcome<null>>;
}

const entryOf = ({ id, name, archived_at }: SentEntry, role: Role): ProjectEntry => ({
  id,
  name,
  role,
  archived: typeof archived_at === "number",
});

export function projectsApi(hub: ApiClient): ProjectsApi {
  return {
    ...pagesApi(hub, "project", ROLES, entryOf, (sent, role) => ({
      ...entryOf(sent, role),
      description: sent.description,
    })),
    archive: async (id) => {
      const answer = await hub.post("/projects/{id}/archive", { path: { id } });
      return answer.ok
        ? { ok: true, value: null }
        : { ok: false, problem: problemOf(answer.error, "project") };
    },
  };
}

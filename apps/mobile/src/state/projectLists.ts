import type { EntryLists } from "../members/api";
import type { ProjectEntry, Role } from "../projects/api";
import type { AccountApi } from "../session/controller";
import { PagedList } from "./pagedList";

/** A project in which an organisation named the account, with the name of that organisation if it could be read. */
export type ActingEntry = Omit<ProjectEntry, "id"> & {
  /** Two organisations can name the account in one project. */
  readonly id: string;
  readonly project: string;
  readonly organisation: string;
  readonly of: string | null;
};

const rowOf = (project: string, organisation: string) => `${organisation}/${project}`;

/**
 * Every list of projects this tab holds: the account's own, those of the
 * organisations it acts for, and where one named it. One project can be in
 * several, with a role for each member, so a change goes to all of them here
 * and to none by itself.
 */
export class ProjectLists implements EntryLists<Role, ProjectEntry> {
  readonly own: PagedList<ProjectEntry>;
  readonly named: PagedList<ActingEntry>;
  readonly #of = new Map<string, PagedList<ProjectEntry>>();
  readonly #api: AccountApi;

  constructor(api: AccountApi) {
    this.#api = api;
    this.own = new PagedList((cursor) => api.projects.list(cursor));
    this.named = new PagedList(async (cursor) => {
      const answer = await api.projects.listNamed(cursor);
      if (!answer.ok) return answer;
      const { items, nextCursor } = answer.value;
      const ids = [...new Set(items.map(({ organisation }) => organisation))];
      const pages = await Promise.all(ids.map((id) => api.organisations.read(id)));
      const names = new Map(
        pages.flatMap((page) => (page.ok ? [[page.value.id, page.value.name]] : [])),
      );
      const named = items.map(({ id: project, ...item }) => ({
        ...item,
        id: rowOf(project, item.organisation),
        project,
        of: names.get(item.organisation) ?? null,
      }));
      return { ok: true, value: { items: named, nextCursor } };
    });
  }

  /** The projects of an organisation that the account acts for. */
  of(organisation: string): PagedList<ProjectEntry> {
    const list =
      this.#of.get(organisation) ?? new PagedList(this.#api.projectsOf(organisation).list);
    this.#of.set(organisation, list);
    return list;
  }

  saw(account: string, { id, name, archived, role }: ProjectEntry): void {
    const same = { name, archived };
    for (const list of [this.own, ...this.#of.values()])
      list.update(id, (entry) => ({ ...entry, ...same }));
    for (const { id: row, project } of this.named.getSnapshot().items)
      if (project === id) this.named.update(row, (entry) => ({ ...entry, ...same }));
    this.member(id, account, role);
  }

  member(id: string, account: string, role: Role | null): void {
    const list = account === this.#api.account ? this.own : this.#of.get(account);
    if (role === null) {
      list?.filter((entry) => entry.id !== id);
      this.stopped(id, account);
      return;
    }
    list?.update(id, (entry) => ({ ...entry, role }));
    // Whoever is named does at most what an admin does.
    const acts = role === "owner" ? "admin" : role;
    this.named.update(rowOf(id, account), (entry) => ({ ...entry, role: acts }));
  }

  /** The account no longer acts for `organisation` in the project. */
  stopped(project: string, organisation: string): void {
    this.named.filter((entry) => entry.id !== rowOf(project, organisation));
  }

  afterBlock(): void {
    for (const list of [this.own, this.named, ...this.#of.values()]) list.afterBlock();
  }
}

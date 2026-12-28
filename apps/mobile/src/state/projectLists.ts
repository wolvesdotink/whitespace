import { type EntryLists, managesPage } from "../members/api";
import type { OrganisationEntry } from "../organisations/api";
import type { ProjectEntry, Role } from "../projects/api";
import type { AccountApi } from "../session/controller";
import { PagedList, readAll } from "./pagedList";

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
  /** The ids of all those projects, until one of the lists changes. */
  #all: Promise<ReadonlySet<string> | null> | null = null;

  constructor(api: AccountApi, organisations: PagedList<OrganisationEntry>) {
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
    for (const list of [this.own, this.named, organisations]) list.subscribe(this.changed);
  }

  /**
   * The account may be in other projects now. A list that nobody opened says
   * nothing of a change, so whoever makes one calls this.
   */
  readonly changed = (): void => {
    this.#all = null;
  };

  /**
   * Whether the account is in `project`, itself or for an organisation. A list
   * that cannot be read is asked again the next time, and is a no until then.
   */
  async includes(project: string): Promise<boolean> {
    this.#all ??= this.#readAll();
    const all = await this.#all;
    if (all === null) this.#all = null;
    return all?.has(project) === true;
  }

  async #readAll(): Promise<ReadonlySet<string> | null> {
    const { projects, organisations, projectsOf } = this.#api;
    const [own, named, pages] = await Promise.all([
      readAll(projects.list),
      readAll(projects.listNamed),
      readAll(organisations.list),
    ]);
    const managed = pages?.filter(managesPage) ?? [];
    const theirs = await Promise.all(managed.map(({ id }) => readAll(projectsOf(id).list)));
    const all = [own, named, pages && [], ...theirs];
    if (all.includes(null)) return null;
    return new Set(all.flatMap((entries) => entries ?? []).map(({ id }) => id));
  }

  /** The projects of an organisation that the account acts for. */
  of(organisation: string): PagedList<ProjectEntry> {
    const held = this.#of.get(organisation);
    if (held !== undefined) return held;
    const list = new PagedList(this.#api.projectsOf(organisation).list);
    list.subscribe(this.changed);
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
    this.changed();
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
    this.changed();
    this.named.filter((entry) => entry.id !== rowOf(project, organisation));
  }
}

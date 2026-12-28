import type { IntlShape } from "react-intl";
import { isolate } from "../i18n/isolate";
import { nameOf } from "../people/PeopleList";
import type { AccountApi } from "../session/controller";
import { type Byline, bylinesOf, inBatches, LOOKUPS_AT_ONCE } from "../state/accountStores";
import type { GivenPayment } from "./api";

/**
 * Who is on the other side of a payment, by an account or a project's id, or
 * `null` if the hub names nobody. A project has a name while its page is
 * public, and `undefined` if its name could not be read.
 */
export type Other =
  | { readonly kind: "account"; readonly id: string; readonly byline: Byline }
  | { readonly kind: "project"; readonly id: string; readonly name: string | null | undefined }
  | null;

/** The people and organisations with these accounts, by account. */
export async function othersOf(api: AccountApi, accounts: readonly string[]) {
  const others = new Map<string, Other>();
  for (const [id, byline] of await bylinesOf(api, accounts, undefined, true)) {
    others.set(id, { kind: "account", id, byline });
  }
  return others;
}

/** The projects with these ids. */
export async function projectsOf(api: AccountApi, ids: readonly string[]) {
  const projects = new Map<string, Other>();
  await inBatches([...new Set(ids)], LOOKUPS_AT_ONCE, async (id) => {
    const page = await api.projects.readPublicPage(id);
    const isGone = !page.ok && page.problem.kind === "project" && page.problem.code === "not_found";
    const name = page.ok ? page.value.name : isGone ? null : undefined;
    projects.set(id, { kind: "project", id, name });
  });
  return projects;
}

/** What to call them in a sentence, not isolated. */
export function otherName(other: NonNullable<Other>, intl: IntlShape): string {
  if (other.kind === "account") return nameOf(other.byline, intl);
  const nameless = other.name === null ? "money.list.project" : "money.list.unreadProject";
  return other.name ?? intl.formatMessage({ id: nameless });
}

/** The same with their handle, or their id where no profile says who it was. */
export function fullName(intl: IntlShape, other: NonNullable<Other>): string {
  const profile =
    other.kind === "account" && other.byline.kind === "profile" ? other.byline.profile : null;
  return isolate(`${otherName(other, intl)} (${profile ? `@${profile.handle}` : other.id})`);
}

/** Who is on the other side of one payment that this account gave. */
export async function otherOf(api: AccountApi, { recipient, project }: GivenPayment) {
  const [others, projects] = await Promise.all([
    othersOf(api, recipient != null ? [recipient] : []),
    projectsOf(api, project != null ? [project] : []),
  ]);
  return others.get(recipient ?? "") ?? projects.get(project ?? "") ?? null;
}

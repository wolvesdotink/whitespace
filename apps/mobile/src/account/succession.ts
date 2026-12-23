import type { MessageId } from "@whitespace/i18n";
import { isolate } from "../i18n/isolate";
import type { AccountApi, Outcome } from "../session/controller";
import type { Page } from "../state/pagedList";
import type { Line } from "../statements/sentences";

const ORGANISATIONS_RULE: Line = { id: "deleteAccount.organisationsRule" };
const PROJECTS_RULE: Line = { id: "deleteAccount.projectsRule" };
/** What holds for everybody, said until the names are read. */
export const SUCCESSION_RULES: readonly Line[] = [ORGANISATIONS_RULE, PROJECTS_RULE];

/** Every page of `list`, or null when one of them cannot be read. */
async function readAll<T>(list: (cursor: string | null) => Promise<Outcome<Page<T>>>) {
  const all: T[] = [];
  let cursor: string | null = null;
  do {
    const page: Outcome<Page<T>> = await list(cursor);
    if (!page.ok) return null;
    all.push(...page.value.items);
    cursor = page.value.nextCursor;
  } while (cursor !== null);
  return all;
}

const naming = (id: MessageId, all: readonly { readonly name: string }[]): readonly Line[] => {
  const names = all.map(({ name }) => isolate(name)).join(", ");
  return all.length === 0 ? [] : [{ id, values: { count: all.length, names } }];
};

/**
 * Which organisations and projects of the account close or go to somebody
 * else when it is deleted, or the rule for a list that cannot be read.
 */
export async function readSuccession(api: AccountApi): Promise<readonly Line[]> {
  const [organisations, projects] = await Promise.all([
    readAll(api.organisations.list),
    readAll(api.projects.list),
  ]);
  const becoming = (fate: string) =>
    organisations?.filter((one) => one.onAccountDeletion === fate) ?? [];
  // Nobody takes over an archived project.
  const owned = projects?.filter((one) => one.role === "owner" && !one.archived);
  return [
    ...(organisations === null ? [ORGANISATIONS_RULE] : []),
    ...naming("deleteAccount.organisationsClose", becoming("closes")),
    ...naming("deleteAccount.organisationsPass", becoming("passes_to_admin")),
    ...(owned === undefined ? [PROJECTS_RULE] : naming("deleteAccount.projectsPass", owned)),
  ];
}

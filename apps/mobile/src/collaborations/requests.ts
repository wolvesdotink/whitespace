import type { AccountApi, Outcome } from "../session/controller";
import { type Person, peopleOf } from "../state/accountStores";
import { type Page, PagedList } from "../state/pagedList";
import type { CollaborationRequest, EndedRequest } from "./api";

/** What names the other side of a request, `null` once the hub deleted that. */
type Named = { readonly other: Person | null };
export type RequestEntry = CollaborationRequest & Named;
export type EndedEntry = EndedRequest & Named;

/** The requests of one side. An answer edits them. */
export type Requests = {
  readonly received: PagedList<RequestEntry>;
  readonly sent: PagedList<RequestEntry>;
  /** The requests to it that it can answer no more. */
  readonly ended: PagedList<EndedEntry>;
};

/** The requests of `api`'s account, and those of each organisation it acts for, made on first use. */
export class RequestLists {
  readonly #api: AccountApi;
  readonly #made = new Map<string | null, Requests>();

  constructor(api: AccountApi) {
    this.#api = api;
  }

  /** Those of `organisation`, or with `null` the account's own. */
  of(organisation: string | null): Requests {
    const existing = this.#made.get(organisation);
    if (existing !== undefined) return existing;
    const api = this.#api;
    const requests = api.collaborations.of(organisation);
    const made = {
      received: named(api, (cursor) => requests.readRequests("received", cursor)),
      sent: named(api, (cursor) => requests.readRequests("sent", cursor)),
      ended: named(api, (cursor) => requests.readEndedRequests(cursor)),
    };
    this.#made.set(organisation, made);
    return made;
  }

  all() {
    return [...this.#made.values()].flatMap(({ received, sent, ended }) => [received, sent, ended]);
  }
}

type Sided = {
  readonly id: string;
  readonly account?: string | null;
  readonly is_organisation?: boolean;
};

function named<T extends Sided>(
  api: AccountApi,
  read: (cursor: string | null) => Promise<Outcome<Page<T>>>,
): PagedList<T & Named> {
  return new PagedList(async (cursor) => {
    const page = await read(cursor);
    if (!page.ok) return page;
    const { items, nextCursor } = page.value;
    const others = await sidesOf(
      api,
      items.flatMap(({ account, is_organisation }) =>
        account == null ? [] : [{ account, isOrganisation: is_organisation === true }],
      ),
    );
    const entries = items.map((request) => ({
      ...request,
      other: others.get(request.account ?? "") ?? null,
    }));
    return { ok: true, value: { items: entries, nextCursor } };
  });
}

/** What names each of `sides`, by its account. */
export async function sidesOf(
  api: AccountApi,
  sides: readonly { readonly account: string; readonly isOrganisation: boolean }[],
): Promise<ReadonlyMap<string, Person>> {
  const organisations = sides.filter(({ isOrganisation }) => isOrganisation);
  const people = await peopleOf(
    api,
    [...new Set(sides.map(({ account }) => account))],
    new Map(organisations.map(({ account }) => [account, "organisation"] as const)),
  );
  return new Map(people.map((person) => [person.id, person]));
}

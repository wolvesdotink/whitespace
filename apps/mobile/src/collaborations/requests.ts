import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf } from "../state/accountStores";
import { type Page, PagedList } from "../state/pagedList";
import type { CollaborationRequest, EndedRequest, RequestList } from "./api";

/** What names the account on the other side of a request, `null` once the hub deleted that. */
type Named = { readonly other: Byline | null };
export type RequestEntry = CollaborationRequest & Named;
export type EndedEntry = EndedRequest & Named;

/** One of the two lists of requests of `api`'s account, with the names it shows. */
export function requestsOf(api: AccountApi, list: RequestList): PagedList<RequestEntry> {
  return named(api, (cursor) => api.collaborations.readRequests(list, cursor));
}

/** The requests to `api`'s account that ended, with the names they show. */
export function endedRequestsOf(api: AccountApi): PagedList<EndedEntry> {
  return named(api, (cursor) => api.collaborations.readEndedRequests(cursor));
}

function named<T extends { readonly id: string; readonly account?: string | null }>(
  api: AccountApi,
  read: (cursor: string | null) => Promise<Outcome<Page<T>>>,
): PagedList<T & Named> {
  return new PagedList(async (cursor) => {
    const page = await read(cursor);
    if (!page.ok) return page;
    const { items, nextCursor } = page.value;
    const bylines = await bylinesOf(
      api,
      items.flatMap(({ account }) => account ?? []),
    );
    const entries = items.map((request) => ({
      ...request,
      other: bylines.get(request.account ?? "") ?? null,
    }));
    return { ok: true, value: { items: entries, nextCursor } };
  });
}

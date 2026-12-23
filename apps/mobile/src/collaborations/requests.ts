import type { AccountApi } from "../session/controller";
import { type Byline, bylinesOf } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import type { CollaborationRequest, RequestList } from "./api";

/** A request with what names the account on its other side, `null` once the hub deleted that. */
export type RequestEntry = CollaborationRequest & { readonly other: Byline | null };

/** One of the two lists of requests of `api`'s account, with the names it shows. */
export function requestsOf(api: AccountApi, list: RequestList): PagedList<RequestEntry> {
  return new PagedList(async (cursor) => {
    const page = await api.collaborations.readRequests(list, cursor);
    if (!page.ok) return page;
    const { items, nextCursor } = page.value;
    const bylines = await bylinesOf(
      api,
      items.flatMap(({ account }) => account ?? []),
    );
    const named = items.map((request) => ({
      ...request,
      other: bylines.get(request.account ?? "") ?? null,
    }));
    return { ok: true, value: { items: named, nextCursor } };
  });
}

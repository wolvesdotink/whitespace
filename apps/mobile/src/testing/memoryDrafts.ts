// The shared drafts of the memory API, with the hub's rules on versions.

import type { PendingPost, Refusal, SharedDraftOf } from "@whitespace/crypto";
import type { SharedDraft, SharedDraftsApi } from "../organisations/drafts";
import type { Outcome } from "../session/controller";

/** The drafts of each organisation, by the id of both. */
export type StoredDrafts = Map<string, Map<string, SharedDraft>>;

const DAY = 86_400;
const gone = { ok: false, problem: { kind: "organisation", code: "draft_not_found" } } as const;

export function memorySharedDrafts(
  held: StoredDrafts,
  hub: {
    readonly own: string;
    readonly requests: Pick<string[], "push">;
    readonly queued: <T>(
      method: `sharedDrafts.${keyof SharedDraftsApi}`,
    ) => Promise<Outcome<T>> | undefined;
  },
) {
  const of = (organisation: string) => held.get(organisation) ?? new Map<string, SharedDraft>();
  const api: SharedDraftsApi = {
    list: async (organisation) => {
      hub.requests.push(`GET /organisations/${organisation}/drafts`);
      const value = [...of(organisation).values()].map(({ shows, ...draft }) => ({
        ...draft,
        text: shows.parts.flatMap((part) => (part.kind === "text" ? part.text : [])).join(""),
        paidPartnership: shows.paidPartnership,
        photos: shows.parts.filter(({ kind }) => kind === "image").length,
        recording:
          shows.parts.flatMap((part) =>
            part.kind === "recording" ? part.recording.medium : [],
          )[0] ?? null,
      }));
      return (await hub.queued("sharedDrafts.list")) ?? { ok: true, value };
    },
    read: async (organisation, id) => {
      hub.requests.push(`GET /organisations/${organisation}/drafts/${id}`);
      const draft = of(organisation).get(id);
      return (await hub.queued("sharedDrafts.read")) ?? (draft ? { ok: true, value: draft } : gone);
    },
    delete: async (organisation, id, version) => {
      hub.requests.push(`DELETE /organisations/${organisation}/drafts/${id}?version=${version}`);
      const answer = await hub.queued<null>("sharedDrafts.delete");
      if (answer !== undefined) return answer;
      const draft = of(organisation).get(id);
      if (draft !== undefined && draft.version !== version)
        return { ok: false, problem: { kind: "organisation", code: "draft_changed" } };
      of(organisation).delete(id);
      return { ok: true, value: null };
    },
  };
  /** Why the hub does not take a post made of `shared` over the version that it holds, or `null`. */
  const refusal = (organisation: string, shared: SharedDraftOf): Refusal["code"] | null => {
    const version = of(organisation).get(shared.id)?.version ?? null;
    if (version === shared.version) return null;
    if (version === null) return shared.saves ? "draft_not_found" : "shared_draft_gone";
    return shared.saves ? "draft_changed" : "shared_draft_changed";
  };
  /** Saves what `pending` holds, by the own account, or says why not. What stands already changes nothing. */
  const save = (
    organisation: string,
    shared: SharedDraftOf,
    { language, paidPartnership, uploads }: PendingPost,
    parts: SharedDraft["shows"]["parts"],
  ): { readonly version: number; readonly list: string | null } | Refusal["code"] => {
    const now = of(organisation).get(shared.id);
    const refused = refusal(organisation, shared);
    if (refused !== null) {
      const { shows } = now ?? {};
      const held = [shows?.parts, shows?.language, shows?.paidPartnership];
      const same = JSON.stringify(held) === JSON.stringify([parts, language, paidPartnership]);
      return now !== undefined && same ? { version: now.version, list: now.list } : refused;
    }
    const version = (shared.version ?? 0) + 1;
    const files = Object.keys(uploads);
    const hasFiles = files.length > 0;
    const list = hasFiles ? (shared.list ?? `list-${shared.id}-${version}`) : null;
    const savedAt = 1_800_000_000;
    const drafts = of(organisation);
    held.set(organisation, drafts);
    drafts.set(shared.id, {
      ...{ id: shared.id, version, list, files },
      ...{ savedBy: hub.own, savedAt, endsAt: savedAt + 184 * DAY },
      shows: {
        ...{ id: `${shared.id}/${version}`, kind: "text", author: organisation, parts },
        ...{ language, paidPartnership, cameBackAt: null, publishedAt: savedAt },
        held: hasFiles ? { provider: "b".repeat(64), signer: "", blocks: [] } : null,
      },
    });
    return { version, list };
  };
  const end = (organisation: string, id: string) => void of(organisation).delete(id);
  return { api, refusal, save, end };
}

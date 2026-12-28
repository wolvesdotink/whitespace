// The drafts that the members of an organisation share, as the hub answers
// them. Nobody signed one, so what they hold is the hub's word.

import type { ApiClient, components } from "@whitespace/api-client";
import type { ProviderAddresses } from "@whitespace/crypto";
import { ratioOf } from "@whitespace/crypto/image-ratio";
import type { HeldFiles } from "../collaborations/api";
import type { PostImage } from "../images/read";
import { isPageId } from "../members/api";
import type { Outcome, Post } from "../session/controller";
import { problemOf } from "../session/problems";

/** Who saved a draft last, or null if they left the organisation or their account, and until when the hub keeps it. */
type Saved = {
  readonly savedBy: string | null;
  /** In seconds since the Unix epoch, as `endsAt`. */
  readonly savedAt: number;
  readonly endsAt: number;
};
export type SharedDraftEntry = Saved & {
  readonly id: string;
  /** The start of its text. */
  readonly text: string;
  readonly paidPartnership: boolean;
  readonly photos: number;
};
export type SharedDraft = Saved & {
  readonly id: string;
  readonly version: number;
  /** The upload list with its photos, or null without photos. */
  readonly list: string | null;
  /** What a post made of it would show, with where its files are. */
  readonly shows: Extract<Post, { kind: "text" }> & { readonly held: HeldFiles | null };
};

export interface SharedDraftsApi {
  /** Every draft of the organisation, the one saved last first. */
  list(organisation: string): Promise<Outcome<readonly SharedDraftEntry[]>>;
  read(organisation: string, draft: string): Promise<Outcome<SharedDraft>>;
  /** Deletes the draft for everybody, unless somebody saved it after `version`. Doing it twice is safe. */
  delete(organisation: string, draft: string, version: number): Promise<Outcome<null>>;
}

type Sent = Pick<
  components["schemas"]["SharedDraftEntry"],
  "saved_by" | "saved_at" | "ends_at" | "id"
>;
const savedOf = ({ id, saved_by, saved_at, ends_at }: Sent) => ({
  id,
  savedBy: saved_by ?? null,
  savedAt: saved_at,
  endsAt: ends_at,
});

const gone = { ok: false, problem: { kind: "organisation", code: "draft_not_found" } } as const;
const failed = (error: Parameters<typeof problemOf>[0]) =>
  ({ ok: false, problem: problemOf(error, "organisation") }) as const;

/**
 * `addresses` finds the providers of the photos. No signed post brings the
 * certificates that verify them here, so it reads those from the directory.
 */
export function sharedDraftsApi(
  hub: ApiClient,
  addresses: () => Promise<Outcome<ProviderAddresses>>,
): SharedDraftsApi {
  return {
    list: async (organisation) => {
      const answer = await hub.get("/organisations/{id}/drafts", { path: { id: organisation } });
      if (!answer.ok) return failed(answer.error);
      const value = answer.data.drafts.map((entry) => ({
        ...savedOf(entry),
        text: entry.text,
        paidPartnership: entry.paid_partnership,
        photos: entry.photos,
      }));
      return { ok: true, value };
    },
    read: async (organisation, draft) => {
      if (!isPageId(draft)) return gone;
      const answer = await hub.get("/organisations/{id}/drafts/{draft}", {
        path: { id: organisation, draft },
      });
      if (!answer.ok) return failed(answer.error);
      const { version, content, files } = answer.data;
      const from = content.photos.length === 0 ? null : await addresses();
      if (from?.ok === false) return from;
      const images = content.photos.flatMap(({ original, aspect_ratio, alt_text }) => {
        const file = files.find((one) => one.original === original);
        if (from === null) return [];
        const image: PostImage = {
          account: organisation,
          original,
          size: file?.size ?? 0,
          mediaType: file?.media_type ?? null,
          // Without a file the hub does not serve it: its place says that it does not show.
          locations: file?.locations.map(({ provider_id }) => provider_id) ?? [],
          ratio: ratioOf(aspect_ratio),
          altText: alt_text,
          hints: null,
          addresses: from.value,
          removed: file?.removed ?? false,
          // The relay gives out what a post or a story shows.
          shownBy: null,
        };
        return [{ kind: "image", image } as const];
      });
      // Every photo of a draft is in one upload list, so at one provider. Without one none loads.
      const [provider] = files.flatMap(({ locations }) => locations);
      const shows = {
        id: `${draft}/${version}`,
        kind: "text",
        author: organisation,
        parts: [
          ...images,
          ...(content.text === "" ? [] : [{ kind: "text", text: content.text } as const]),
        ],
        language: content.language ?? null,
        paidPartnership: content.paid_partnership,
        publishedAt: answer.data.saved_at,
        held:
          content.photos.length === 0
            ? null
            : {
                provider: provider?.provider_id ?? "",
                signer: "",
                blocks: content.photos.map(({ original, aspect_ratio }) => ({
                  imageOriginal: original,
                  aspectRatio: aspect_ratio,
                })),
              },
      } as const;
      return {
        ok: true,
        value: { ...savedOf(answer.data), version, list: content.manifest ?? null, shows },
      };
    },
    delete: async (organisation, draft, version) => {
      const answer = await hub.delete("/organisations/{id}/drafts/{draft}", {
        path: { id: organisation, draft },
        query: { version },
      });
      return answer.ok ? { ok: true, value: null } : failed(answer.error);
    },
  };
}

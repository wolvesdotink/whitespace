// The drafts that the members of an organisation share, as the hub answers
// them. Nobody signed one, so what they hold is the hub's word. Only that the
// organisation listed the file of a video or a sound is verified (storage
// protocol section 9.2): without it nothing plays, and no form takes it over.

import type { ApiClient, components } from "@whitespace/api-client";
import type { ProviderAddresses } from "@whitespace/crypto";
import type { RecordingRead } from "@whitespace/crypto/feed";
import { ratioOf } from "@whitespace/crypto/image-ratio";
import type { HeldFiles } from "../collaborations/api";
import type { PostImage } from "../images/read";
import { isPageId } from "../members/api";
import { type PostRecording, videoRatio } from "../player/read";
import type { Outcome, Post, PostPart } from "../session/controller";
import { problemOf } from "../session/problems";
import type { RecordingWay } from "../state/images";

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
  readonly recording: "video" | "sound" | null;
};
export type SharedDraft = Saved & {
  readonly id: string;
  readonly version: number;
  /** The upload list with its files, or null without files. */
  readonly list: string | null;
  /** The content ids of all files in `list`, also of one that the hub took down and that does not show. */
  readonly files: readonly string[];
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

type Playback = components["schemas"]["DraftPlayback"];
/** What of a draft a player reads: the original, and whether it is a file of sound. */
export type SharedOriginal = { readonly original: string; readonly isSound: boolean };
type ReadPlayback = (signal: AbortSignal, way: RecordingWay) => Promise<RecordingRead>;

/** What the drafts need of the session, since no signed post brings it. */
export type SharedFiles = {
  /** Finds the providers of the files, with the certificates that verify them from the directory. */
  addresses(): Promise<Outcome<ProviderAddresses>>;
  /**
   * Verifies that `organisation` listed the file and what the hub derived from
   * it, and answers what plays it, or why nothing does.
   */
  verify(
    organisation: string,
    file: SharedOriginal,
    playback: Playback,
  ): Promise<ReadPlayback | "altered" | "unreachable">;
};

const kindOf = (sent: string | null | undefined): SharedDraftEntry["recording"] =>
  sent === "video" || sent === "sound" ? sent : null;

type Read = components["schemas"]["SharedDraftView"];
/** Whether the hub took down the video or the sound, a piece of it, or the poster, without which it plays no video. */
const isOff = ({ content: { recording }, files, playback }: Read): boolean =>
  (playback?.derivation.delisted ?? []).length > 0 ||
  files.some(
    ({ original, removed }) =>
      removed &&
      (original === recording?.original ||
        (recording?.kind === "video" && original === recording.poster)),
  );

const gone = { ok: false, problem: { kind: "organisation", code: "draft_not_found" } } as const;
const failed = (error: Parameters<typeof problemOf>[0]) =>
  ({ ok: false, problem: problemOf(error, "organisation") }) as const;

export function sharedDraftsApi(hub: ApiClient, session: SharedFiles): SharedDraftsApi {
  const get = (organisation: string, draft: string, signal?: AbortSignal) =>
    hub.get("/organisations/{id}/drafts/{draft}", {
      path: { id: organisation, draft },
      ...(signal !== undefined && { signal }),
    });
  /** Reads the draft again for a person who presses play, as a post is read again. */
  const play =
    (organisation: string, draft: string, file: SharedOriginal): ReadPlayback =>
    async (signal, way) => {
      const failed = (failure: Extract<RecordingRead, { kind: "failed" }>["failure"]) =>
        ({ kind: "failed", failure }) as const;
      const answer = await get(organisation, draft, signal);
      if (!answer.ok)
        return failed(
          problemOf(answer.error, "organisation").kind === "organisation"
            ? "removed"
            : "unreachable",
        );
      const { content, files, playback } = answer.data;
      if (content.recording?.original !== file.original) return failed("removed");
      if (isOff(answer.data)) return failed("removed");
      // The hub serves no file of a list that it does not take as the organisation's any more.
      if (!files.some(({ original }) => original === file.original)) return failed("missing");
      if (playback == null) return failed("unreachable");
      const start = await session.verify(organisation, file, playback);
      return typeof start === "string" ? failed(start) : start(signal, way);
    };
  return {
    list: async (organisation) => {
      const answer = await hub.get("/organisations/{id}/drafts", { path: { id: organisation } });
      if (!answer.ok) return failed(answer.error);
      const value = answer.data.drafts.map((entry) => ({
        ...savedOf(entry),
        text: entry.text,
        paidPartnership: entry.paid_partnership,
        photos: entry.photos,
        recording: kindOf(entry.recording),
      }));
      return { ok: true, value };
    },
    read: async (organisation, draft) => {
      if (!isPageId(draft)) return gone;
      const answer = await get(organisation, draft);
      if (!answer.ok) return failed(answer.error);
      const { version, content, files, playback } = answer.data;
      const from = content.manifest == null ? null : await session.addresses();
      if (from?.ok === false) return from;
      const images = from === null ? [] : content.photos;
      const picture = (original: string, ratio: number, altText: string): PostImage | null => {
        const file = files.find((one) => one.original === original);
        if (from === null) return null;
        return {
          account: organisation,
          original,
          size: file?.size ?? 0,
          mediaType: file?.media_type ?? null,
          // Without a file the hub does not serve it: its place says that it does not show.
          locations: file?.locations.map(({ provider_id }) => provider_id) ?? [],
          ratio,
          altText,
          hints: null,
          addresses: from.value,
          removed: file?.removed ?? false,
          // The relay gives out what a post or a story shows.
          shownBy: null,
        };
      };
      const photos = images.flatMap(({ original, aspect_ratio, alt_text }): PostPart[] => {
        const image = picture(original, ratioOf(aspect_ratio), alt_text);
        return image === null ? [] : [{ kind: "image", image }];
      });
      const { recording = null } = content;
      const file = recording && {
        original: recording.original,
        isSound: recording.kind === "sound",
      };
      /** The poster of the video or the cover of the sound. */
      const beside = (recording?.kind === "video" ? recording.poster : recording?.cover) ?? null;
      let shown: (PostRecording & { readonly picture: PostImage | null }) | null = null;
      if (recording !== null && file !== null) {
        const isVideo = recording.kind === "video";
        const ratio = isVideo ? videoRatio(recording.width, recording.height) : 1;
        const altText = isVideo ? recording.alt_text : recording.cover_alt_text;
        const still = beside === null ? null : picture(beside, ratio, altText);
        shown = {
          medium: recording.kind,
          original: recording.original,
          title: isVideo ? "" : recording.title,
          altText,
          picture: still?.removed ? null : still,
          ratio,
          seconds: recording.duration_ms / 1000,
          removed: isOff(answer.data),
          open: { account: organisation, read: play(organisation, draft, file) },
        };
      }
      // A form signs for the file with the key of the organisation, which has to have listed it.
      const verified =
        file !== null &&
        playback != null &&
        !isOff(answer.data) &&
        typeof (await session.verify(organisation, file, playback)) !== "string";
      // Every file of a draft is in one upload list, so at one provider. Without one none loads.
      const [provider] = files.flatMap(({ locations }) => locations);
      const shows = {
        id: `${draft}/${version}`,
        kind: "text",
        author: organisation,
        // Nobody signed it.
        cameBackAt: null,
        parts: [
          ...(shown === null ? [] : [{ kind: "recording", recording: shown } as const]),
          ...photos,
          ...(content.text === "" ? [] : [{ kind: "text", text: content.text } as const]),
        ],
        language: content.language ?? null,
        paidPartnership: content.paid_partnership,
        publishedAt: answer.data.saved_at,
        held:
          from === null
            ? null
            : {
                provider: provider?.provider_id ?? "",
                signer: "",
                blocks: [
                  ...content.photos.map(({ original, aspect_ratio }) => ({
                    imageOriginal: original,
                    aspectRatio: aspect_ratio,
                  })),
                  ...(shown !== null && recording !== null && verified
                    ? [
                        {
                          imageOriginal: shown.picture?.original ?? null,
                          aspectRatio: null,
                          recordingOriginal: recording.original,
                          recordingSize:
                            files.find((one) => one.original === recording.original)?.size ?? 0,
                          durationMs: recording.duration_ms,
                        },
                      ]
                    : []),
                ],
              },
      } as const;
      return {
        ok: true,
        value: {
          ...{ ...savedOf(answer.data), version, list: content.manifest ?? null },
          files: [
            ...content.photos.map(({ original }) => original),
            ...(recording === null ? [] : [recording.original]),
            ...(beside === null ? [] : [beside]),
          ],
          shows,
        },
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

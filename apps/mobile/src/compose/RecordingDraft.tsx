// The video or the sound of the post or the story being written: its copy, played as the
// post will play it, and right after it the words that belong to it.

import type { MessageId } from "@whitespace/i18n";
import { Checkbox, Notice, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { type ComponentProps, type ComponentRef, type Ref, useMemo } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { formatBytes } from "../footprint/format";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { RecordingPlayer, type RecordingPlayerProps } from "../player/RecordingPlayer";
import type { PostRecording } from "../player/read";
import {
  CURED_BY_BROWSER,
  MAX_SECONDS,
  type RecordingRefusal,
  type RecordingUse,
  roomFor,
} from "../recordings/prepare";

import type { ImageStore } from "../state/images";
import { type DraftRecording, isHere } from "../state/recording";
import { altRoomOf, titleRoomOf } from "./rules";

const REFUSALS: Record<RecordingRefusal, MessageId> = {
  format: "compose.recording.refused.format",
  codec: "compose.recording.refused.codec",
  hdr: "compose.recording.refused.hdr",
  sound: "compose.recording.refused.sound",
  too_long: "compose.recording.refused.tooLong",
  too_large: "compose.recording.refused.tooLarge",
  quality: "compose.recording.refused.quality",
  shape: "compose.recording.refused.shape",
  layout: "compose.recording.refused.layout",
  damaged: "compose.recording.refused.damaged",
  no_room: "compose.recording.refused.noRoom",
  not_on_phone: "compose.recording.refused.notOnPhone",
  no_picture: "compose.recording.refused.noPicture",
  too_slow: "compose.recording.refused.tooSlow",
  no_parts: "compose.recording.refused.noParts",
  gone: "compose.recording.notHere",
};

/** Where a story takes less than a post. */
const STORY_REFUSALS: Partial<Record<RecordingRefusal, MessageId>> = {
  format: "storyWriter.video.format",
  too_long: "storyWriter.video.tooLong",
  shape: "storyWriter.video.shape",
};

/** Why the file `name` of `size` bytes is not published as `use`, and what to do instead. */
export function recordingRefusalText(
  intl: IntlShape,
  name: string,
  refusal: RecordingRefusal,
  use: RecordingUse = "post",
  size = 0,
): string {
  if (refusal === "no_room" && Platform.OS !== "web") {
    const needed = formatBytes(intl, BigInt(roomFor(size)));
    return intl.formatMessage({ id: "compose.recording.refused.noRoomPhone" }, { name, needed });
  }
  const id = (use === "story" && STORY_REFUSALS[refusal]) || REFUSALS[refusal];
  const limits = { minutes: MAX_SECONDS.post / 60, seconds: MAX_SECONDS.story };
  const why = intl.formatMessage({ id }, { name, ...limits });
  if (Platform.OS !== "web" || !CURED_BY_BROWSER.has(refusal)) return why;
  // The phone apps take no larger file either.
  const phone = refusal === "too_large" ? "no" : "yes";
  return `${why} ${intl.formatMessage({ id: "compose.recording.refused.elsewhere" }, { phone })}`;
}

/** Why the words of a recording keep its post back, or `null`. A sound needs a title. */
export function wordsProblem({ copy, words, cover }: DraftRecording): "over" | "title" | null {
  if (copy.kind === "making") return null;
  if (cover !== null && altRoomOf(cover.altText).kind === "over") return "over";
  if (copy.poster !== null) return altRoomOf(words).kind === "over" ? "over" : null;
  const room = titleRoomOf(words).kind;
  return room === "over" || room === "empty" ? "title" : null;
}

export type RecordingDraftProps = {
  recording: DraftRecording;
  /** Whether the person may change it: nothing runs, waits or is kept. */
  editable: boolean;
  store: ImageStore;
  /** What lies over its picture, for a story. */
  over?: RecordingPlayerProps["over"];
  /** Why the hub refused its words, if it did, as the person reads it. */
  refused: string | null;
  onWords: (words: string) => void;
  /** Whether the person says that they may publish the file. */
  onRights: (rights: boolean) => void;
  /** Takes the picture at this position, in seconds, as the video's. */
  onMoment: (seconds: number) => void;
  onRemove: () => void;
  /** What a sound can do with a cover, on a draft that can have one. */
  cover?: {
    readonly onAdd: () => void;
    readonly onAlt: (altText: string) => void;
    readonly onRemove: () => void;
  };
  /** The whole card, which takes focus once the file is picked. */
  cardRef: Ref<ComponentRef<typeof View>>;
};

export function RecordingDraft({
  recording,
  editable,
  store,
  over,
  refused,
  onWords,
  onRights,
  onMoment,
  onRemove,
  cover: covering,
  cardRef,
}: RecordingDraftProps) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const { name, words, converted, copy, cover } = recording;
  const ready = copy.kind === "ready" ? copy : null;
  const poster = ready?.poster ?? null;
  const here = isHere(recording);
  const shown = useMemo(
    (): PostRecording | null =>
      ready && {
        medium: poster === null ? "sound" : "video",
        original: null,
        title: poster === null ? words : "",
        altText: poster === null ? (cover?.altText ?? "") : words,
        picture: poster?.uri ?? cover?.uri ?? null,
        ratio: poster === null ? 1 : poster.width / poster.height,
        seconds: ready.durationMillis / 1000,
        removed: false,
        open: ready.open,
      },
    [ready, poster, words, cover],
  );
  const room = poster === null ? titleRoomOf(words) : altRoomOf(words);
  const error =
    refused ??
    (room.kind === "over"
      ? intl.formatMessage(
          { id: poster === null ? "compose.recording.titleOver" : "compose.alt.over" },
          { over: room.over },
        )
      : undefined);
  const field: Pick<ComponentProps<typeof TextField>, "label" | "hint" | "multiline"> = poster ===
  null
    ? {
        label: intl.formatMessage({ id: "compose.recording.title" }),
        hint: intl.formatMessage({ id: "compose.recording.titleHint" }),
      }
    : {
        label: intl.formatMessage({ id: "compose.recording.description" }),
        hint: intl.formatMessage({ id: "compose.recording.descriptionHint" }),
        multiline: true,
      };
  return (
    <View
      ref={cardRef}
      testID="compose-recording"
      role="group"
      aria-label={name}
      tabIndex={-1}
      style={{ gap: theme.space.md, outlineOffset: theme.space.xs }}
    >
      {shown !== null && (
        <RecordingPlayer
          recording={shown}
          store={store}
          near={focused}
          testID="compose-recording-player"
          {...(over !== undefined && { over })}
          {...(poster !== null && editable && here && { onMoment })}
        />
      )}
      {!here && editable && (
        <Text testID="compose-recording-not-here">
          {intl.formatMessage({ id: "compose.recording.notHere" })}
        </Text>
      )}
      {poster !== null && editable && here && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "compose.recording.pictureHint" })}
        </Text>
      )}
      {here && (
        <Text testID="compose-recording-file" variant="caption" tone="muted">
          {copy.kind === "making"
            ? intl.formatMessage(
                { id: converted ? "compose.recording.converting" : "compose.recording.making" },
                { name, share: intl.formatNumber(copy.percent / 100, { style: "percent" }) },
              )
            : intl.formatMessage(
                { id: "compose.recording.file" },
                { name, size: formatBytes(intl, BigInt(copy.size)) },
              )}
        </Text>
      )}
      {converted && (
        <Text testID="compose-recording-converted" variant="caption" tone="muted">
          {intl.formatMessage({ id: "compose.recording.converted" })}
        </Text>
      )}
      {ready?.hiddenStart === true && (
        <Notice
          testID="compose-recording-trimmed"
          size="caption"
          text={intl.formatMessage({ id: "compose.recording.trimmed" })}
        />
      )}
      {ready !== null && (
        <TextField
          testID="compose-recording-words"
          {...field}
          value={words}
          onChangeText={onWords}
          disabled={!editable}
          {...(error !== undefined && { error })}
        />
      )}
      {ready !== null && (
        <Checkbox
          testID="compose-recording-rights"
          label={intl.formatMessage({ id: "compose.recording.rights" })}
          hint={intl.formatMessage({ id: "compose.recording.rightsWhy" })}
          checked={recording.rights}
          onChange={onRights}
          disabled={!editable}
        />
      )}
      {cover !== null && covering !== undefined && (
        <CoverWords altText={cover.altText} editable={editable} {...covering} />
      )}
      {ready !== null &&
        poster === null &&
        cover === null &&
        covering !== undefined &&
        editable && (
          <View style={{ gap: theme.space.sm }}>
            <View style={{ flexDirection: "row" }}>
              <PillButton
                testID="compose-add-cover"
                label={intl.formatMessage({ id: "compose.recording.addCover" })}
                onPress={covering.onAdd}
              />
            </View>
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: "compose.recording.coverPrivacy" })}
            </Text>
          </View>
        )}
      {editable && (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            label={intl.formatMessage({ id: NAMED_LABELS.recordingRemove.label })}
            name={intl.formatMessage({ id: NAMED_LABELS.recordingRemove.name }, { name })}
            onPress={onRemove}
          />
        </View>
      )}
    </View>
  );
}

/** The description of the cover, and what takes the cover away. */
function CoverWords({
  altText,
  editable,
  onAlt,
  onRemove,
}: {
  altText: string;
  editable: boolean;
  onAlt: (altText: string) => void;
  onRemove: () => void;
}) {
  const intl = useIntl();
  const room = altRoomOf(altText);
  return (
    <>
      <TextField
        testID="compose-cover-alt"
        label={intl.formatMessage({ id: "compose.recording.coverAlt" })}
        hint={intl.formatMessage({ id: "compose.recording.coverAltHint" })}
        multiline
        value={altText}
        onChangeText={onAlt}
        disabled={!editable}
        {...(room.kind === "over" && {
          error: intl.formatMessage({ id: "compose.alt.over" }, { over: room.over }),
        })}
      />
      {editable && (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            label={intl.formatMessage({ id: "compose.recording.removeCover" })}
            onPress={onRemove}
          />
        </View>
      )}
    </>
  );
}

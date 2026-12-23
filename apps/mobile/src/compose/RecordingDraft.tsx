// The video or the sound of the post being written: its copy, played as the
// post will play it, and right after it the words that belong to it.

import type { MessageId } from "@whitespace/i18n";
import { Notice, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { type ComponentProps, type ComponentRef, type Ref, useMemo } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { formatBytes } from "../footprint/format";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { RecordingPlayer } from "../player/RecordingPlayer";
import type { PostRecording } from "../player/read";
import { MAX_SECONDS, type RecordingRefusal } from "../recordings/prepare";
import { postTextMessage } from "../session/problems";
import type { DraftRecording } from "../state/draft";
import type { ImageStore } from "../state/images";
import type { ComposeProblem } from "./refusals";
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
  no_picture: "compose.recording.refused.noPicture",
  too_slow: "compose.recording.refused.tooSlow",
};

/** Why the file `name` is not published, and what to do instead. */
export function recordingRefusalText(
  intl: IntlShape,
  name: string,
  refusal: RecordingRefusal,
): string {
  return intl.formatMessage({ id: REFUSALS[refusal] }, { name, minutes: MAX_SECONDS / 60 });
}

/** Why the words of a recording keep its post back, or `null`. A sound needs a title. */
export function wordsProblem({ copy, words }: DraftRecording): "over" | "title" | null {
  if (copy.kind === "making") return null;
  if (copy.poster !== null) return altRoomOf(words).kind === "over" ? "over" : null;
  const room = titleRoomOf(words).kind;
  return room === "over" || room === "empty" ? "title" : null;
}

export type RecordingDraftProps = {
  recording: DraftRecording;
  /** Whether the person may change it: nothing runs, waits or is kept. */
  editable: boolean;
  store: ImageStore;
  /** The refusal that names its words, if any. */
  problem: ComposeProblem | null;
  onWords: (words: string) => void;
  /** Takes the picture at this position, in seconds, as the video's. */
  onMoment: (seconds: number) => void;
  onRemove: () => void;
  /** The whole card, which takes focus once the file is picked. */
  cardRef: Ref<ComponentRef<typeof View>>;
};

export function RecordingDraft({
  recording,
  editable,
  store,
  problem,
  onWords,
  onMoment,
  onRemove,
  cardRef,
}: RecordingDraftProps) {
  const intl = useIntl();
  const theme = useTheme();
  const focused = useIsFocused();
  const { name, words, copy } = recording;
  const ready = copy.kind === "ready" ? copy : null;
  const poster = ready?.poster ?? null;
  const shown = useMemo(
    (): PostRecording | null =>
      ready && {
        medium: poster === null ? "sound" : "video",
        title: poster === null ? words : "",
        altText: poster === null ? "" : words,
        picture: poster?.uri ?? null,
        ratio: poster === null ? 1 : poster.width / poster.height,
        seconds: ready.durationMillis / 1000,
        removed: false,
        open: ready.uri,
      },
    [ready, poster, words],
  );
  const room = poster === null ? titleRoomOf(words) : altRoomOf(words);
  const error =
    problem?.at === "alt"
      ? intl.formatMessage(postTextMessage(problem.code))
      : room.kind === "over"
        ? intl.formatMessage(
            { id: poster === null ? "compose.recording.titleOver" : "compose.alt.over" },
            { over: room.over },
          )
        : undefined;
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
          {...(poster !== null && editable && { onMoment })}
        />
      )}
      {poster !== null && editable && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "compose.recording.pictureHint" })}
        </Text>
      )}
      <Text testID="compose-recording-file" variant="caption" tone="muted">
        {copy.kind === "making"
          ? intl.formatMessage(
              { id: "compose.recording.making" },
              { name, share: intl.formatNumber(copy.percent / 100, { style: "percent" }) },
            )
          : intl.formatMessage(
              { id: "compose.recording.file" },
              { name, size: formatBytes(intl, BigInt(copy.size)) },
            )}
      </Text>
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

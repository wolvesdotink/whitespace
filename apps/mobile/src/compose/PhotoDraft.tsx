// One photo of the post being written: the copy as the post will show it,
// its alt text right after it, the frame, and the buttons that move it or
// take it out. The DOM order is the reading order, so a keyboard and a
// screen reader meet each photo's description before the next photo.

import type { AspectRatioCode } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Notice, Photo, PillButton, TextField, useTheme } from "@whitespace/ui";
import { type ComponentRef, type Ref, useState } from "react";
import { useIntl } from "react-intl";
import type { Pressable } from "react-native";
import { View } from "react-native";
import { ASPECT_CODES, ASPECTS } from "../photos/plan";
import { ratioOf } from "../session/controller";
import { postTextMessage } from "../session/problems";
import type { DraftPhoto } from "../state/draft";
import type { ComposeProblem, PhotoFault } from "./refusals";
import { altRoomOf } from "./rules";

const FAULTS: Record<PhotoFault, MessageId> = {
  metadata: "compose.photo.fault.metadata",
  unreadable: "compose.photo.fault.unreadable",
  too_large: "compose.photo.fault.tooLarge",
  shape: "compose.photo.fault.shape",
};

export type PhotoDraftProps = {
  photo: DraftPhoto;
  /** Counted from 1, in the post's order. */
  place: number;
  /** How many photos the post has. */
  of: number;
  /** Whether the person may change the photo: nothing runs, waits or is kept. */
  editable: boolean;
  maxHeight: number;
  /** The refusal that names this photo or its alt text, if any. */
  problem: ComposeProblem | null;
  onAltText: (text: string) => void;
  onAspect: (aspect: AspectRatioCode) => void;
  onMove: (step: -1 | 1) => void;
  onRemove: () => void;
  /** The "Earlier" and "Later" buttons, for a screen that keeps focus on them after a move. */
  earlierRef?: Ref<ComponentRef<typeof Pressable>>;
  laterRef?: Ref<ComponentRef<typeof Pressable>>;
};

export function PhotoDraft({
  photo,
  place,
  of,
  editable,
  maxHeight,
  problem,
  onAltText,
  onAspect,
  onMove,
  onRemove,
  earlierRef,
  laterRef,
}: PhotoDraftProps) {
  const intl = useIntl();
  const theme = useTheme();
  const [framing, setFraming] = useState(false);
  const { copy } = photo;
  const position = intl.formatMessage({ id: "compose.photo.position" }, { place, photos: of });
  const ratio = copy.kind === "ready" ? ratioOf(copy.aspect) : 1;
  const label =
    photo.altText.trim() === ""
      ? intl.formatMessage({ id: "compose.photo.labelNoAlt" }, { position })
      : intl.formatMessage({ id: "compose.photo.label" }, { position, alt: photo.altText });
  const room = altRoomOf(photo.altText);
  const altError =
    problem?.at === "alt"
      ? intl.formatMessage(postTextMessage(problem.code))
      : room.kind === "over"
        ? intl.formatMessage({ id: "compose.alt.over" }, { over: room.over })
        : undefined;
  const fault = problem?.at === "photo" ? problem.fault : null;

  return (
    <View testID={`compose-photo-${place}`} style={{ gap: theme.space.md }}>
      <Photo
        ratio={ratio}
        maxHeight={maxHeight}
        label={label}
        fit="cover"
        {...(copy.kind === "ready" && {
          uri: copy.uri,
          size: { width: copy.width, height: copy.height },
        })}
        {...(copy.kind === "making" && {
          message: { text: intl.formatMessage({ id: "compose.photo.making" }) },
        })}
      />
      {fault !== null && <Notice text={intl.formatMessage({ id: FAULTS[fault] })} />}
      <TextField
        testID={`compose-alt-${place}`}
        label={intl.formatMessage({ id: "compose.alt.label" }, { position })}
        hint={intl.formatMessage({ id: "compose.alt.hint" })}
        value={photo.altText}
        onChangeText={onAltText}
        multiline
        disabled={!editable}
        {...(altError !== undefined && { error: altError })}
      />
      {editable && (
        <View style={{ gap: theme.space.sm }}>
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            <PillButton
              label={intl.formatMessage({ id: "compose.photo.frame" })}
              expanded={framing}
              disabled={copy.kind !== "ready"}
              onPress={() => setFraming((open) => !open)}
            />
            {place > 1 && (
              <PillButton
                {...(earlierRef !== undefined && { ref: earlierRef })}
                label={intl.formatMessage({ id: "compose.photo.earlier" })}
                onPress={() => onMove(-1)}
              />
            )}
            {place < of && (
              <PillButton
                {...(laterRef !== undefined && { ref: laterRef })}
                label={intl.formatMessage({ id: "compose.photo.later" })}
                onPress={() => onMove(1)}
              />
            )}
            <PillButton
              label={intl.formatMessage({ id: "compose.photo.remove" })}
              onPress={onRemove}
            />
          </View>
          {framing && copy.kind === "ready" && (
            <View
              testID={`compose-frames-${place}`}
              role="group"
              aria-label={intl.formatMessage({ id: "compose.photo.frameGroup" }, { position })}
              style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
            >
              {ASPECT_CODES.map((code) => {
                const [a, b] = ASPECTS[code];
                return (
                  <PillButton
                    key={code}
                    variant={code === copy.aspect ? "primary" : "outline"}
                    label={intl.formatMessage(
                      {
                        id:
                          code === copy.aspect
                            ? "compose.photo.ratioChosen"
                            : "compose.photo.ratio",
                      },
                      { a, b },
                    )}
                    onPress={() => {
                      setFraming(false);
                      onAspect(code);
                    }}
                  />
                );
              })}
            </View>
          )}
        </View>
      )}
    </View>
  );
}

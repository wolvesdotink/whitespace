// One photo of the post being written: the copy as the post will show it,
// its alt text right after it, the frame, and the buttons that move it or
// take it out, each named with the photo's place for screen readers. The DOM order is the reading order, so a keyboard and a
// screen reader meet each photo's description before the next photo.

import type { AspectRatioCode } from "@whitespace/crypto";
import { ratioOf } from "@whitespace/crypto/image-ratio";
import type { MessageId } from "@whitespace/i18n";
import { Notice, Photo, PillButton, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, type Ref, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import type { Pressable, TextInput } from "react-native";
import { View } from "react-native";
import { focus } from "../components/focus";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { ASPECT_CODES, ASPECTS } from "../photos/plan";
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
  /** The description's input, for a screen that moves focus to it. */
  altRef?: Ref<ComponentRef<typeof TextInput>>;
  /** The whole card, for a screen that tells whether focus is inside it. */
  cardRef?: Ref<ComponentRef<typeof View>>;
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
  altRef,
  cardRef,
}: PhotoDraftProps) {
  const intl = useIntl();
  const theme = useTheme();
  const [framing, setFraming] = useState(false);
  const frameRef = useRef<ComponentRef<typeof Pressable>>(null);
  const controlsRef = useRef<ComponentRef<typeof View>>(null);
  // Closes the choices and gives focus back to "Frame", which opened them.
  const closeFrames = useCallback(() => {
    setFraming(false);
    focus(frameRef.current);
  }, []);
  // The choices close when the photo stops being editable, as on "Post",
  // so the controls always come back with them closed.
  useEffect(() => {
    if (!editable) setFraming(false);
  }, [editable]);
  // On the web, Escape closes the choices, as it closes any disclosure,
  // with focus on "Frame" or on a choice.
  useEffect(() => {
    const group = webElement(controlsRef.current);
    if (!framing || group === null) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      closeFrames();
    };
    group.addEventListener("keydown", onKey);
    return () => group.removeEventListener("keydown", onKey);
  }, [framing, closeFrames]);
  const { copy } = photo;
  // The choices show once a copy is ready; until then "Frame" is not expanded.
  const framesShown = framing && copy.kind === "ready";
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
    <View
      {...(cardRef !== undefined && { ref: cardRef })}
      testID={`compose-photo-${place}`}
      style={{ gap: theme.space.md }}
    >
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
        {...(altRef !== undefined && { ref: altRef })}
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
        <View ref={controlsRef} style={{ gap: theme.space.sm }}>
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            <PillButton
              ref={frameRef}
              label={intl.formatMessage({ id: NAMED_LABELS.photoFrame.label })}
              name={intl.formatMessage({ id: NAMED_LABELS.photoFrame.name }, { place })}
              expanded={framesShown}
              // Never disabled: focus comes back here after a choice, while
              // the new copy is made, and a disabled button loses it on the
              // web. The choices show once a copy is ready.
              onPress={() => setFraming((open) => !open)}
            />
            {place > 1 && (
              <PillButton
                {...(earlierRef !== undefined && { ref: earlierRef })}
                label={intl.formatMessage({ id: NAMED_LABELS.photoEarlier.label })}
                name={intl.formatMessage({ id: NAMED_LABELS.photoEarlier.name }, { place })}
                onPress={() => onMove(-1)}
              />
            )}
            {place < of && (
              <PillButton
                {...(laterRef !== undefined && { ref: laterRef })}
                label={intl.formatMessage({ id: NAMED_LABELS.photoLater.label })}
                name={intl.formatMessage({ id: NAMED_LABELS.photoLater.name }, { place })}
                onPress={() => onMove(1)}
              />
            )}
            <PillButton
              label={intl.formatMessage({ id: NAMED_LABELS.photoRemove.label })}
              name={intl.formatMessage({ id: NAMED_LABELS.photoRemove.name }, { place })}
              onPress={onRemove}
            />
          </View>
          {framesShown && (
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
                    active={code === copy.aspect}
                    label={intl.formatMessage({ id: "compose.photo.ratio" }, { a, b })}
                    onPress={() => {
                      closeFrames();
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

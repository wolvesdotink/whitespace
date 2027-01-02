// The photo of a message: the one that goes with the next message, and the
// one of a line. The image store of the posts loads and holds the latter, so
// its address goes with a sign-out as theirs do.

import type { MessageLine } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { IconButton, Notice, Photo, PillButton, Text, useTheme } from "@whitespace/ui";
import { type RefObject, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";
import { refusalText, WAIT_REASONS } from "../compose/ComposeScreen";
import { placeOf } from "../compose/refusals";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { PostImages, usePhotoMaxHeight } from "../page/PostImages";
import type { AccountApi } from "../session/controller";
import { messageOf } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { MessageField } from "./MessageField";
import type { ConversationStore, Picture, Upload } from "./store";

/** The flattest and the tallest frame of a photo. A changed client can send a line of pixels. */
const [TALL, FLAT] = [0.5, 2];

/** The field of a message to `place`, a person or a group, whose words describe the photo once one is chosen. */
export function MessageWriter({
  ref,
  api,
  store,
  place,
  name,
  open,
}: {
  ref?: RefObject<FocusTarget | null>;
  api: AccountApi;
  store: ConversationStore;
  place: string;
  /** What the person is called, or `null` for a group. */
  name: string | null;
  /** The conversation that takes the message. */
  open: string;
}) {
  const intl = useIntl();
  const maxHeight = usePhotoMaxHeight();
  const get = () => store.photoOf(place);
  const chosen = useSyncExternalStore(store.subscribe, get, get);
  const photo = chosen?.kind === "ready" ? chosen.file.shown : null;
  useUnloadGuard(chosen !== null && chosen.kind !== "refused");
  const { photos: kit } = api;
  const picking = useRef(false);
  const pick = async () => {
    // The button stays on meanwhile: one that turns off loses focus on the web.
    if (picking.current || chosen?.kind === "making") return;
    picking.current = true;
    try {
      const [file] = (await kit?.pick(false)) ?? [];
      if (file !== undefined) await store.choosePhoto(place, file);
    } finally {
      picking.current = false;
    }
  };
  const under =
    chosen?.kind === "making"
      ? intl.formatMessage({ id: "compose.photo.making" }, { photos: 1 })
      : photo !== null
        ? intl.formatMessage(
            { id: name === null ? "messages.group.photo.about" : "messages.photo.about" },
            { name },
          )
        : null;
  return (
    <>
      {photo !== null && (
        <View testID="chosen-photo">
          <Photo
            ratio={photo.width / photo.height}
            maxHeight={maxHeight / 3}
            label={intl.formatMessage({ id: "messages.photo.chosen" })}
            uri={photo.uri}
            size={photo}
          />
        </View>
      )}
      {under !== null && (
        <Text variant="caption" tone="muted" aria-live="polite">
          {under}
        </Text>
      )}
      {chosen?.kind === "refused" && (
        <Notice testID="photo-refused" size="caption" text={refusalText(intl, chosen)} />
      )}
      <MessageField
        ref={ref}
        label={intl.formatMessage({
          id: photo === null ? "messages.label" : "messages.photo.label",
        })}
        draft={place}
        store={store}
        ready={chosen?.kind !== "making"}
        mayBeEmpty={photo !== null}
        send={(text) =>
          photo === null ? store.send(open, place, text) : store.sendPhoto(open, place, text)
        }
        beside={(busy) =>
          kit !== undefined && (
            <IconButton
              variant="soft"
              icon={photo === null ? "photo" : "close"}
              label={intl.formatMessage({
                id: photo === null ? "storyWriter.addPhoto" : "storyWriter.removePhoto",
              })}
              disabled={busy}
              onPress={() => (photo === null ? void pick() : store.dropPhoto(place))}
            />
          )
        }
      />
    </>
  );
}

/**
 * The photo of a line while the page is in `front`, or, before this account
 * wrote in the conversation, a button that loads it. A tap opens it large.
 */
export function LinePhoto({
  api,
  picture: { image, loads },
  front,
}: {
  api: AccountApi;
  picture: Picture;
  front: boolean;
}) {
  const intl = useIntl();
  const { images } = storesFor(api);
  const [asked, setAsked] = useState(false);
  const frame = useRef<FocusTarget>(null);
  // Each look for messages reads the line anew, and another object would start
  // the download again. The upload gives an own photo its place: one that shows
  // already stays.
  const [held, setHeld] = useState(image);
  const get = () => images.stateOf(held);
  const state = useSyncExternalStore(images.subscribe, get, get);
  if (held.locations.length !== image.locations.length && state.kind !== "shown") setHeld(image);
  const ratio =
    state.kind === "shown" ? Math.min(Math.max(state.width / state.height, TALL), FLAT) : 1;
  const shown = useMemo(() => [{ ...held, ratio }], [held, ratio]);
  if (!loads && !asked) {
    return (
      <Photo
        ratio={FLAT}
        label={image.altText || intl.formatMessage({ id: "timeline.imageWithoutAlt" })}
        frameRef={frame}
        message={{
          text: intl.formatMessage({ id: "messages.photo.asks" }),
          action: {
            label: intl.formatMessage({ id: "node.show" }),
            onPress: () => setAsked(true),
          },
        }}
        testID="line-photo"
      />
    );
  }
  return <PostImages store={images} images={shown} near={front} testID="line-photo" />;
}

type Said = ReturnType<typeof messageOf> | null;

const WAITS: Partial<Record<string, MessageId>> = WAIT_REASONS;

/** Why a photo is not at the storage, or `null` where the state of its line says all there is. */
function haltOf(reason: Exclude<Upload, "running">): Said {
  const id = reason === "storage_full" ? "messages.photo.noRoom" : WAITS[reason];
  if (id !== undefined) return { id };
  const placed = placeOf(reason, null, [], []);
  if (placed.at !== "screen" || placed.problem.kind === "unexpected") return null;
  return messageOf(placed.problem);
}

/** What becomes of an own photo that is not at the storage, or `null` for any other line. */
export function UploadState({
  line,
  upload,
  store,
}: {
  line: Extract<MessageLine, { kind: "message" }>;
  upload: Upload | undefined;
  store: ConversationStore;
}) {
  const intl = useIntl();
  const theme = useTheme();
  if (upload === undefined || line.photo?.locations.length !== 0) return null;
  const why: Said = upload === "running" ? { id: "messages.photo.uploading" } : haltOf(upload);
  return (
    <View testID="photo-upload" style={{ gap: theme.space.xs, alignItems: "flex-start" }}>
      {why !== null && (
        <Text variant="caption" aria-live="polite">
          {intl.formatMessage({ id: why.id }, why.values)}
        </Text>
      )}
      {upload !== "running" && line.state === "waiting" && (
        <PillButton
          label={intl.formatMessage({ id: "common.tryAgain" })}
          onPress={() => void store.look()}
        />
      )}
    </View>
  );
}

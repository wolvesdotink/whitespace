import type { MessageId } from "@whitespace/i18n";
import { Text } from "@whitespace/ui";
import { useEffect } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { VOICES_OFFERED } from "../members/offered";
import { PagePick } from "../places/PagePick";
import type { AccountApi, Post } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { type DraftPhoto, filesOf } from "../state/draft";
import type { ListSnapshot } from "../state/pagedList";
import type { DraftRecording } from "../state/recording";
import { readSpeaker, type Speaker } from "./voices";

const NO_PHOTOS: readonly DraftPhoto[] = [];

/**
 * Who the post or the story being written is from: the person, or an organisation in which
 * they are an editor or more. Under it stands who learns that they published
 * it, before anything is sent, and which of its photos, or that its video or
 * sound, can give them away.
 * Shows nothing for a member of none.
 */
export function VoiceChoice({
  api,
  voice,
  unread,
  means,
  photos = NO_PHOTOS,
  recording = null,
  editable,
  onPick,
  onChoose,
  blockRef,
}: {
  api: AccountApi;
  voice: Speaker | null;
  /** The id of the organisation picked, now or before the app ended, until it is read. */
  unread: string | null;
  /** Who reads it as whose, and who learns who published it. */
  means: "compose.voiceMeans" | "compose.voiceMeansMembers" | "storyWriter.voiceMeans";
  /** Those of a post. The copy for a story is cut anew, so it is no photo posted before. */
  photos?: readonly DraftPhoto[];
  /** The video or the sound of a post. */
  recording?: DraftRecording | null;
  editable: boolean;
  onPick: (id: string) => void;
  onChoose: (voice: Speaker | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  const { organisations, ownPosts } = storesFor(api);
  const own = useSnapshot<ListSnapshot<Post>>(ownPosts).items;
  const compares = voice !== null && (photos.length > 0 || recording !== null);
  useEffect(() => {
    if (compares) void ownPosts.load();
  }, [compares, ownPosts]);
  const say = (id: MessageId, values?: Record<string, string>) =>
    intl.formatMessage({ id }, values);
  const posted = photos.flatMap(({ copy }, index) =>
    copy.kind === "ready" && filesOf(copy).some((file) => shows(own, file))
      ? [String(index + 1)]
      : [],
  );
  const again = recording?.copy.kind === "ready" && shows(own, recording.copy.contentId);
  return (
    <PagePick
      list={organisations}
      offered={VOICES_OFFERED}
      shows={({ role }) => role !== "member"}
      words={{
        chosen: (name) => say("compose.voice", { name }),
        change: say("compose.changeVoice"),
        none: say("compose.voiceYou"),
        unnamed: say("places.unnamed"),
        loading: say("compose.voiceLoading"),
      }}
      page={voice}
      unread={unread}
      needed={false}
      read={(id) => readSpeaker(api, id)}
      editable={editable}
      onOpen={(id) => id !== null && onPick(id)}
      onChoose={onChoose}
      testID="choose-voice"
      {...(blockRef && { blockRef })}
    >
      {voice !== null && (
        <View testID="meaning-voice" aria-live="polite">
          <Text variant="caption" tone="muted">
            {say(means, { name: isolate(voice.name) })}
          </Text>
          {posted.length > 0 && (
            <Text variant="caption">
              {say("compose.voicePhotos", { photos: intl.formatList(posted) })}
            </Text>
          )}
          {again && (
            <Text variant="caption">
              {say(recording.copy.poster === null ? "compose.voiceSound" : "compose.voiceVideo")}
            </Text>
          )}
        </View>
      )}
    </PagePick>
  );
}

/** Whether one of `posts` shows the photo or plays the file `original`. */
const shows = (posts: readonly Post[], original: string) =>
  posts.some(
    (post) =>
      post.kind === "text" &&
      post.parts.some(
        (part) =>
          (part.kind === "image" && part.image.original === original) ||
          (part.kind === "recording" && part.recording.original === original),
      ),
  );

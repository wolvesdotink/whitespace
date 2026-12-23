// The player of the web build: a video or a recording of a post in the page.

import { attach } from "@whitespace/crypto/feed";
import type { MessageId } from "@whitespace/i18n";
import { Photo } from "@whitespace/ui";
import { Player, type PlayerFailure } from "@whitespace/ui/player";
import { useIntl } from "react-intl";
import { PostPhoto, usePhotoMaxHeight, Wanted } from "../page/PostImages";
import type { ImageStore } from "../state/images";
import type { PostRecording } from "./read";

const FAILURES: Record<PlayerFailure, MessageId> = {
  unreachable: "recording.failed.unreachable",
  missing: "recording.failed.missing",
  altered: "recording.failed.altered",
  removed: "recording.failed.removed",
  signed_in_only: "recording.failed.signedInOnly",
  platform: "recording.failed.platform",
};

export type RecordingPlayerProps = {
  recording: PostRecording;
  store: ImageStore;
  /** Whether the post is on screen or near it, on a screen that is open. */
  near: boolean;
  /** Offers the picture on screen for a choice, and hears its position in seconds. */
  onMoment?: (seconds: number) => void;
  testID?: string;
};

/**
 * A video or a recording in its post. Until a person presses play, only the
 * picture is fetched. Once its post is no longer near, it neither plays nor
 * loads.
 */
export function RecordingPlayer({
  recording,
  store,
  near,
  onMoment,
  testID,
}: RecordingPlayerProps) {
  const intl = useIntl();
  const maxHeight = usePhotoMaxHeight();
  const { medium, title, altText, ratio, picture, open } = recording;
  const video = medium === "video";
  const say = (id: MessageId, values?: Record<string, string>) =>
    intl.formatMessage({ id }, values);
  const nameless = say(video ? "recording.videoWithoutAlt" : "recording.coverWithoutAlt");
  return (
    <Player
      video={video}
      name={video ? altText || nameless : title}
      {...(video ? { description: altText } : { title })}
      ratio={ratio}
      maxHeight={maxHeight}
      seconds={recording.seconds}
      removed={recording.removed}
      near={near}
      attach={(element, ...hears) => attach(element, open, ...hears)}
      words={{
        start: say("recording.play"),
        pause: say("recording.pause"),
        position: say("recording.position"),
        loading: say("recording.loading"),
        soundOn: say("recording.soundOn"),
        soundOff: say("recording.soundOff"),
        fullScreen: say("recording.fullScreen"),
        fullScreenExit: say("recording.fullScreenExit"),
        retry: say("common.tryAgain"),
        length: (length) => say(video ? "recording.video" : "recording.sound", { length }),
        at: (at, length) => say("recording.at", { at, length }),
        failed: (failure) => say(FAILURES[failure], { medium }),
      }}
      picture={
        !video && picture === null
          ? null
          : (start) => {
              const frame = {
                label: altText || nameless,
                maxHeight,
                ...(start !== undefined && {
                  press: { label: "", icon: "play" as const, onPress: start },
                }),
                ...(testID !== undefined && { testID: `${testID}-picture` }),
              };
              return picture === null || typeof picture === "string" ? (
                <Photo
                  ratio={ratio}
                  fit="cover"
                  {...(picture !== null && { uri: picture })}
                  {...frame}
                />
              ) : (
                <Wanted store={store} image={picture} wanted={near}>
                  <PostPhoto store={store} image={picture} {...frame} />
                </Wanted>
              );
            }
      }
      {...(onMoment !== undefined && {
        moment: { label: say("recording.choosePicture"), onPress: onMoment },
      })}
      {...(testID !== undefined && { testID })}
    />
  );
}

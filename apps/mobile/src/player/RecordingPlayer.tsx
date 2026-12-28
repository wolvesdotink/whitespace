// The player of the web build: a video or a recording of a post in the page.

import { attach } from "@whitespace/crypto/feed";
import type { MessageId } from "@whitespace/i18n";
import { Photo } from "@whitespace/ui";
import { Player, type PlayerFailure, type PlayerProps } from "@whitespace/ui/player";
import { useRef, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import type { FocusTarget } from "../components/focus";
import { NodeQuestion } from "../page/NodeQuestion";
import { PostPhoto, usePhotoMaxHeight, Wanted } from "../page/PostImages";
import type { ImageState, ImageStore } from "../state/images";
import type { PostRecording } from "./read";

const FAILURES: Record<PlayerFailure, MessageId> = {
  unreachable: "recording.failed.unreachable",
  missing: "recording.failed.missing",
  altered: "recording.failed.altered",
  removed: "recording.failed.removed",
  signed_in_only: "recording.failed.signedInOnly",
  platform: "recording.failed.platform",
};

/** Whether this build plays videos and sounds. */
export const PLAYS = true;

type Refused = { readonly state: ImageState; readonly relayed: boolean };

export type RecordingPlayerProps = {
  recording: PostRecording;
  store: ImageStore;
  /** Whether the post is on screen or near it, on a screen that is open. */
  near: boolean;
  /** Offers the picture on screen for a choice, and hears its position in seconds. */
  onMoment?: (seconds: number) => void;
  /** Hands it to the viewer of stories: it starts without sound and leaves out what the viewer has. */
  drive?: PlayerProps["drive"];
  /** Lies over the picture and the video. */
  over?: PlayerProps["over"];
  /** The most it takes from top to bottom, without its controls. */
  maxHeight?: number;
  testID?: string;
};

/** Plays a file of this device by `play`, which gets an address in this page for as long as it is attached. */
function attachKept(
  file: () => Promise<Blob | null>,
  play: (address: string) => () => void,
  failed: () => void,
): () => void {
  let ended = false;
  let end = () => {};
  void file()
    .catch(() => null)
    .then((blob) => {
      if (ended) return;
      if (blob === null) return failed();
      const address = URL.createObjectURL(blob);
      const detach = play(address);
      end = () => {
        detach();
        URL.revokeObjectURL(address);
      };
    });
  return () => {
    ended = true;
    end();
  };
}

/**
 * A video or a recording in its post, or the video of a story. Until a
 * person presses play, or `drive` says so, only the picture is fetched. Once
 * its post is no longer near, it neither plays nor loads.
 * What lies on somebody's own computer comes through the hub's relay. Where
 * the hub has none, or the relay fails, play asks before it goes there.
 */
export function RecordingPlayer({
  recording,
  store,
  near,
  onMoment,
  drive,
  over,
  maxHeight: most,
  testID,
}: RecordingPlayerProps) {
  const intl = useIntl();
  const inPage = usePhotoMaxHeight();
  const maxHeight = most ?? inPage;
  const { medium, title, altText, ratio, picture, open } = recording;
  const video = medium === "video";
  const frameRef = useRef<FocusTarget>(null);
  /** Why the image store let the last play ask no node, if that ended it, and whether the hub's relay failed. */
  const [refused, setRefused] = useState<Refused | null>(null);
  const [peaks, setPeaks] = useState<Uint8Array | null>(null);
  const question =
    typeof open !== "string" && "account" in open && refused?.state.kind === "asks"
      ? { account: open.account, provider: refused.state.provider }
      : null;
  // A yes may also come from elsewhere.
  const asks = () => question !== null && !store.nodes.allows(question.account, question.provider);
  const asking = useSyncExternalStore(store.nodes.subscribe, asks, asks);
  const say = (id: MessageId, values?: Record<string, string>) =>
    intl.formatMessage({ id }, values);
  const nameless = say(video ? "recording.videoWithoutAlt" : "recording.coverWithoutAlt");
  return (
    <Player
      video={video}
      name={video ? altText || nameless : title}
      {...(!video ? { title } : drive === undefined && { description: altText })}
      {...(drive !== undefined && { drive, muted: true })}
      {...(over !== undefined && { over })}
      ratio={ratio}
      maxHeight={maxHeight}
      seconds={recording.seconds}
      peaks={peaks}
      removed={recording.removed}
      near={near}
      attach={(element, from, begins, failed) => {
        setRefused(null);
        const play = (address: string) => attach(element, address, from, begins, failed);
        if (typeof open === "string") return play(open);
        if ("file" in open) return attachKept(open.file, play, () => failed("unreachable"));
        let last: Refused | null = null;
        const way = store.recordingWay(open.account, (state, relayed) => {
          last = { state, relayed: relayed === true };
        });
        const heard = (reason: PlayerFailure, why: Refused | null) => {
          setRefused(why);
          failed(why?.state.kind === "asks" ? null : reason);
        };
        return attach(
          element,
          async (signal) => {
            const read = await open.read(signal, way);
            if (read.kind === "ready") setPeaks(read.peaks);
            return read;
          },
          from,
          begins,
          (reason) => heard(reason, reason === "unreachable" ? last : null),
        );
      }}
      {...(question !== null &&
        asking && {
          instead: (start) => (
            <NodeQuestion
              store={store}
              {...question}
              {...(refused?.relayed === true && {
                relayed: say("recording.failed.notRelayed", { medium }),
              })}
              onYes={start}
              onNo={() => {
                setRefused(null);
                // A story would start again at once, and ask again.
                drive?.onPlaying(false);
              }}
            />
          ),
        })}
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
        failed: (failure) =>
          say(refused === null ? FAILURES[failure] : "recording.failed.away", { medium }),
      }}
      picture={
        !video && picture === null
          ? null
          : (start) => {
              const frame = {
                label: altText || nameless,
                maxHeight,
                ...(start !== undefined && {
                  // Words over the picture would cover the sign.
                  press: { label: "", icon: over ? null : ("play" as const), onPress: start },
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
                <Wanted store={store} image={picture} maxHeight={maxHeight} wanted={near}>
                  {(file) => (
                    <PostPhoto
                      store={store}
                      image={file}
                      onAsk={null}
                      frameRef={frameRef}
                      {...frame}
                    />
                  )}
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

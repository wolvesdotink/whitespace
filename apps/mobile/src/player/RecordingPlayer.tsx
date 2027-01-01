// The player of a post: a video or a recording in the page. What shows and
// plays it is `media.tsx` in a browser and `media.native.tsx` on a phone.

import { type Feed, linesOf } from "@whitespace/crypto/feed";
import type { MessageId } from "@whitespace/i18n";
import { Photo } from "@whitespace/ui";
import type { PlayerProps } from "@whitespace/ui/player";
import type { PlayerFailure } from "@whitespace/ui/player-controls";
import { useRef, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import type { FocusTarget } from "../components/focus";
import { NodeQuestion } from "../page/NodeQuestion";
import { PostPhoto, usePhotoMaxHeight, Wanted } from "../page/PostImages";
import { UnsupportedCard } from "../page/UnsupportedCard";
import type { ImageState, ImageStore } from "../state/images";
import { QUALITY_NAMES } from "../state/quality";
import { attachKept } from "./kept";
import { attach, PLAYS, Player } from "./media";
import type { PostRecording } from "./read";

const FAILURES: Record<PlayerFailure, MessageId> = {
  unreachable: "recording.failed.unreachable",
  missing: "recording.failed.missing",
  altered: "recording.failed.altered",
  removed: "recording.failed.removed",
  signed_in_only: "recording.failed.signedInOnly",
  platform: "recording.failed.platform",
};

type Refused = { readonly state: ImageState; readonly relayed: boolean };

export type RecordingPlayerProps = {
  recording: PostRecording;
  store: ImageStore;
  /** Whether the post is on screen or near it, on a screen that is open. */
  near: boolean;
  /** Offers the picture on screen for a choice, and hears its position in seconds. */
  onMoment?: (seconds: number) => void;
  /** Hears that it was taken down since the page was read, and that its picture went. */
  onRemoved?: () => void;
  /** Hands it to the viewer of stories: it starts without sound and leaves out what the viewer has. */
  drive?: PlayerProps["drive"];
  /** Lies over the picture and the video. */
  over?: PlayerProps["over"];
  /** The most it takes from top to bottom, without its controls. */
  maxHeight?: number;
  testID?: string;
};

/**
 * A video or a recording in its post, or the video of a story. Until a
 * person presses play, or `drive` says so, only the picture is fetched. Once
 * its post is no longer near, it neither plays nor loads.
 * What lies on somebody's own computer comes through the hub's relay. Where
 * the hub has none, or the relay fails, play asks before it goes there. A
 * build without a player shows the card of a block it cannot show.
 */
export function RecordingPlayer(props: RecordingPlayerProps) {
  const intl = useIntl();
  if (PLAYS) return <Playing {...props} />;
  return <UnsupportedCard text={intl.formatMessage({ id: "timeline.unsupported" })} />;
}

function Playing({
  recording,
  store,
  near,
  onMoment,
  onRemoved,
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
  const { subscribe, inForce } = store.quality;
  const wish = useSyncExternalStore(subscribe, inForce, inForce);
  /** The lines of each version, the most first, once it was read. */
  const [offered, setOffered] = useState<readonly number[]>([]);
  /** The lines that somebody chose for this video alone. */
  const [lines, setLines] = useState<number | null>(null);
  const feed = useRef<Feed | null>(null);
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
      {...(!video && { title })}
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
        const play = (address: string) => attach(element, address, from, begins, failed).detach;
        if (typeof open === "string") return play(open);
        if ("file" in open) return attachKept(open.file, play, () => failed("unreachable"));
        let last: Refused | null = null;
        const way = store.recordingWay(open.account, (state, relayed) => {
          last = { state, relayed: relayed === true };
        });
        const heard = (reason: PlayerFailure, why: Refused | null) => {
          setRefused(why);
          if (reason === "removed") onRemoved?.();
          failed(why?.state.kind === "asks" ? null : reason);
        };
        const fed = attach(
          element,
          async (signal) => {
            const read = await open.read(signal, way);
            if (read.kind === "ready") {
              setPeaks(read.peaks);
              setOffered([...new Set(read.versions.map(linesOf))].sort((a, b) => b - a));
            }
            return read;
          },
          from,
          begins,
          (reason) => heard(reason, reason === "unreachable" ? last : null),
          lines ?? inForce(),
        );
        feed.current = fed;
        return fed.detach;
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
                  // The button on the picture says it, and has the sign. A story has its button in
                  // the header, so the picture has the sign, unless words would lie on it.
                  press: {
                    label: "",
                    icon: drive === undefined || over ? null : ("play" as const),
                    onPress: start,
                  },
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
      {...(video &&
        drive === undefined &&
        offered.length > 1 && {
          quality: {
            label: say("recording.quality"),
            choices: [
              { key: wish, label: say(QUALITY_NAMES[wish]) },
              ...offered.map((one) => ({
                key: String(one),
                label: say("recording.lines", { lines: String(one) }),
              })),
            ],
            chosen: String(lines ?? wish),
            onChoose: (key) => {
              const chosen = key === wish ? null : Number(key);
              setLines(chosen);
              feed.current?.choose(chosen ?? wish);
            },
          },
        })}
      {...(onMoment !== undefined && {
        moment: { label: say("recording.choosePicture"), onPress: onMoment },
      })}
      {...(testID !== undefined && { testID })}
    />
  );
}

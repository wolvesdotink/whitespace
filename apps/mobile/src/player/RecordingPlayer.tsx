// The player of the web build: a video or a recording of a post in the
// page, with the browser's own media element and our controls below it.

import type { MessageId } from "@whitespace/i18n";
import {
  IconButton,
  Notice,
  Photo,
  PillButton,
  SurfaceProvider,
  Text,
  useTheme,
} from "@whitespace/ui";
import {
  type ComponentRef,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { focus, refocus } from "../components/focus";
import { PostPhoto, usePhotoMaxHeight, Wanted } from "../page/PostImages";
import type { ImageStore } from "../state/images";
import { attach } from "./feed";
import type { PostRecording, RecordingFailure } from "./read";

const FAILURES: Record<RecordingFailure, MessageId> = {
  unreachable: "recording.failed.unreachable",
  altered: "recording.failed.altered",
  removed: "recording.failed.removed",
  signed_in_only: "recording.failed.signedInOnly",
  platform: "recording.failed.platform",
};

/** The one element of the page that plays. Another that starts pauses it. */
let playing: HTMLVideoElement | null = null;

/** What the controls show of the element, which alone knows it. */
type Now = {
  readonly paused: boolean;
  /** Whether it plays but waits for bytes. */
  readonly waiting: boolean;
  readonly muted: boolean;
  /** The position and the length in seconds. */
  readonly at: number;
  readonly length: number;
};

/** Minutes and seconds as `1:05`, with hours from an hour on. */
function clock(seconds: number): string {
  const whole = Math.floor(seconds);
  const [hours, minutes, rest] = [whole / 3600, (whole % 3600) / 60, whole % 60].map(Math.floor);
  const two = (value = 0) => String(value).padStart(2, "0");
  return hours ? `${hours}:${two(minutes)}:${two(rest)}` : `${minutes}:${two(rest)}`;
}

const onFullScreen = (change: () => void) => {
  document.addEventListener("fullscreenchange", change);
  return () => document.removeEventListener("fullscreenchange", change);
};
const fullScreenElement = () => document.fullscreenElement;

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
 * A video or a recording in its post. Until a person presses play it is a
 * picture, its words and its length, and only the picture is fetched.
 * Another one that starts pauses it. Once its post is no longer near, it
 * neither plays nor loads, and goes on from there at the next press.
 */
export function RecordingPlayer({
  recording,
  store,
  near,
  onMoment,
  testID,
}: RecordingPlayerProps) {
  const theme = useTheme();
  const intl = useIntl();
  const { medium, title, altText, ratio, picture } = recording;
  const video = medium === "video";
  const maxHeight = usePhotoMaxHeight();
  const element = useRef<HTMLVideoElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  const detach = useRef<(() => void) | null>(null);
  /** Where playing begins on the element's timeline, or `null` until the feed says so. */
  const begin = useRef<number | null>(null);
  /** The position in seconds at which the next press goes on. */
  const resume = useRef(0);
  const [now, setNow] = useState<Now | null>(null);
  /** Whether the element has a picture to show, in place of the poster. */
  const [drawn, setDrawn] = useState(false);
  const [failure, setFailure] = useState<RecordingFailure | null>(
    recording.removed ? "removed" : null,
  );
  const full =
    useSyncExternalStore(onFullScreen, fullScreenElement) === box.current && now !== null;

  const read = () => {
    const media = element.current;
    if (media === null || detach.current === null) return;
    setNow({
      paused: media.paused,
      waiting: !media.paused && media.readyState < media.HAVE_FUTURE_DATA,
      muted: media.muted,
      at: begin.current === null ? resume.current : Math.max(0, media.currentTime - begin.current),
      length:
        begin.current !== null && Number.isFinite(media.duration)
          ? media.duration - begin.current
          : recording.seconds,
    });
  };
  /** Takes the recording off the element, which then neither plays nor loads, and keeps the place. */
  const stop = () => {
    if (detach.current === null) return;
    const media = element.current;
    if (media !== null && begin.current !== null) {
      resume.current = media.ended ? 0 : media.currentTime - begin.current;
    }
    begin.current = null;
    detach.current();
    detach.current = null;
    // The document knows it, and not the render whose press started this.
    const full = document.fullscreenElement;
    if (full !== null && full === box.current) void document.exitFullscreen();
    setNow(null);
    setDrawn(false);
  };
  const toggle = () => {
    const media = element.current;
    if (media === null) return;
    if (!media.paused) {
      media.pause();
      return;
    }
    if (media.ended) media.currentTime = begin.current ?? 0;
    // In the press itself, or Safari takes the play for one of the page's own.
    detach.current ??= attach(
      media,
      recording.open,
      () => resume.current,
      (at) => {
        begin.current = at;
      },
      (reason) => {
        stop();
        setFailure(reason);
      },
    );
    media.play().catch(() => undefined);
  };
  const left = useEffectEvent(stop);
  // Runs as the post stops being near, and as it goes from the page.
  useEffect(() => (near ? () => left() : undefined), [near]);
  const failed = useRef(failure);
  useEffect(() => {
    // The control that held focus gave way to the message, or the other way round.
    if (failed.current !== failure) refocus(button.current);
    failed.current = failure;
  }, [failure]);

  const retry = () => {
    setFailure(null);
    toggle();
  };
  const length = clock(now?.length ?? recording.seconds);
  const time = intl.formatMessage({ id: "recording.at" }, { at: clock(now?.at ?? 0), length });
  return (
    <div
      ref={box}
      data-testid={testID}
      style={{
        display: "flex",
        flexDirection: "column",
        justifyContent: "center",
        gap: theme.space.sm,
        ...(full && { backgroundColor: theme.colors.frame, padding: theme.layout.gutter }),
      }}
    >
      <SurfaceProvider surface={full ? "frame" : "panel"}>
        <View
          style={{
            // Without a picture, sound shows its title and no empty box.
            ...((failure === "removed" || (!video && picture === null)) && { display: "none" }),
            ...(full && { flex: 1, justifyContent: "center" }),
          }}
        >
          {!drawn && (
            <Picture
              recording={recording}
              store={store}
              near={near}
              maxHeight={maxHeight}
              {...(failure === null && now === null && { play: toggle })}
              {...(testID !== undefined && { testID: `${testID}-picture` })}
            />
          )}
          {/* biome-ignore lint/a11y/useMediaCaption: no post carries captions yet, and its creator's words describe it. */}
          <video
            ref={element}
            playsInline
            preload="none"
            aria-label={
              video ? altText || intl.formatMessage({ id: "recording.videoWithoutAlt" }) : title
            }
            onClick={toggle}
            onPlay={(event) => {
              if (playing !== event.currentTarget) playing?.pause();
              playing = event.currentTarget;
              read();
            }}
            onPause={read}
            onPlaying={read}
            onWaiting={read}
            onTimeUpdate={read}
            onDurationChange={read}
            onVolumeChange={read}
            onLoadedData={() => setDrawn(video)}
            style={{
              display: drawn ? "block" : "none",
              alignSelf: "center",
              width: "100%",
              objectFit: "contain",
              backgroundColor: theme.colors.frame,
              ...(full
                ? { height: "100%" }
                : {
                    aspectRatio: ratio,
                    maxWidth: maxHeight * ratio,
                    borderRadius: theme.radius.card,
                  }),
            }}
          />
        </View>
        <View
          style={{
            paddingHorizontal: full ? 0 : theme.space.xl - theme.space.sm,
            gap: theme.space.sm,
          }}
        >
          {!video && <Text variant="label">{title}</Text>}
          {failure !== null ? (
            <Notice
              text={intl.formatMessage({ id: FAILURES[failure] }, { medium })}
              {...(failure === "unreachable" && {
                action: {
                  label: intl.formatMessage({ id: "common.tryAgain" }),
                  onPress: retry,
                  ref: button,
                },
              })}
            />
          ) : (
            <View
              style={{
                flexDirection: "row",
                alignItems: "center",
                gap: theme.space.xs,
                // The glyphs of the outer buttons line up with the text.
                marginHorizontal: (theme.iconSize.medium - theme.touch.min) / 2,
              }}
            >
              <IconButton
                ref={button}
                icon={now?.paused === false ? "pause" : "play"}
                label={intl.formatMessage({
                  id: now?.paused === false ? "recording.pause" : "recording.play",
                })}
                onPress={toggle}
              />
              {now === null ? (
                <Text variant="caption" tone="muted">
                  {intl.formatMessage(
                    { id: video ? "recording.video" : "recording.sound" },
                    { length },
                  )}
                </Text>
              ) : (
                <>
                  <input
                    type="range"
                    aria-label={intl.formatMessage({ id: "recording.position" })}
                    aria-valuetext={time}
                    min={0}
                    max={now.length}
                    // An arrow key moves by one step.
                    step={now.length < 20 ? 0.1 : 1}
                    value={now.at}
                    onChange={({ currentTarget }) => {
                      const to = Number(currentTarget.value);
                      if (begin.current === null) resume.current = to;
                      else if (element.current !== null) {
                        element.current.currentTime = begin.current + to;
                      }
                      read();
                    }}
                    // The feed takes Page Down for itself, and the browser moves the slider with it.
                    onKeyDown={(event) => event.stopPropagation()}
                    style={{
                      flex: 1,
                      minWidth: 0,
                      height: theme.touch.min,
                      margin: 0,
                      accentColor: full ? theme.colors.onFrame : theme.colors.onPanel,
                    }}
                  />
                  <Text variant="caption" tone="muted" aria-live={now.waiting ? "polite" : "off"}>
                    {now.waiting ? intl.formatMessage({ id: "recording.loading" }) : time}
                  </Text>
                  <IconButton
                    icon={now.muted ? "soundOff" : "soundOn"}
                    label={intl.formatMessage({
                      id: now.muted ? "recording.soundOn" : "recording.soundOff",
                    })}
                    onPress={() => {
                      if (element.current !== null) element.current.muted = !now.muted;
                    }}
                  />
                  {video && (
                    <IconButton
                      icon={full ? "fullScreenExit" : "fullScreen"}
                      label={intl.formatMessage({
                        id: full ? "recording.fullScreenExit" : "recording.fullScreen",
                      })}
                      onPress={() => {
                        if (full) void document.exitFullscreen();
                        else enterFullScreen(box.current, element.current);
                      }}
                    />
                  )}
                </>
              )}
            </View>
          )}
          {onMoment !== undefined && now !== null && !full && (
            <View style={{ flexDirection: "row" }}>
              <PillButton
                label={intl.formatMessage({ id: "recording.choosePicture" })}
                onPress={() => {
                  onMoment(now.at);
                  // The picture shows again, and this button goes.
                  stop();
                  focus(button.current);
                }}
              />
            </View>
          )}
          {video && altText !== "" && failure !== "removed" && (
            // The picture carries the same words as its name.
            <Text variant="caption" tone="muted" numberOfLines={3} aria-hidden>
              {altText}
            </Text>
          )}
        </View>
      </SurfaceProvider>
    </div>
  );
}

/** Puts the video with its controls on the whole screen, or on an iPhone the video with the system's. */
function enterFullScreen(box: HTMLElement | null, media: HTMLVideoElement | null): void {
  if (box !== null && document.fullscreenEnabled) box.requestFullscreen().catch(() => undefined);
  else if (media !== null && "webkitEnterFullscreen" in media) {
    const { webkitEnterFullscreen: enter } = media;
    if (typeof enter === "function") enter.call(media);
  }
}

type PictureProps = Omit<RecordingPlayerProps, "recording" | "onMoment"> & {
  recording: PostRecording;
  maxHeight: number;
  /** Starts it, before it plays for the first time. */
  play?: () => void;
};

/** The poster or the cover in its box, or the box alone, with play in the middle. */
function Picture({ recording, store, near, maxHeight, play, testID }: PictureProps) {
  const intl = useIntl();
  const { picture, ratio, altText, medium } = recording;
  const nameless = medium === "video" ? "recording.videoWithoutAlt" : "recording.coverWithoutAlt";
  const frame = {
    label: altText === "" ? intl.formatMessage({ id: nameless }) : altText,
    maxHeight,
    ...(play !== undefined && { press: { label: "", icon: "play" as const, onPress: play } }),
    ...(testID !== undefined && { testID }),
  };
  return picture === null || typeof picture === "string" ? (
    <Photo ratio={ratio} fit="cover" {...(picture !== null && { uri: picture })} {...frame} />
  ) : (
    <Wanted store={store} image={picture} wanted={near}>
      <PostPhoto store={store} image={picture} {...frame} />
    </Wanted>
  );
}

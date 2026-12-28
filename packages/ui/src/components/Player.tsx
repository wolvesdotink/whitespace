// The player of the web builds: a video or a recording in the page, with the
// browser's own media element and our controls below it. It is a subpath of
// its own, since the phone builds have no such element. The app gives the
// words, the picture and what feeds the element.

import {
  type ComponentRef,
  type ReactNode,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { type Pressable, View } from "react-native";
import { SurfaceProvider } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { webElement } from "../web";
import { IconButton } from "./IconButton";
import { Notice } from "./Notice";
import { PillButton } from "./PillButton";
import { Text } from "./Text";
import { Waveform } from "./Waveform";

/** Why nothing plays. Only `unreachable` offers another try, and `removed` takes the picture away. */
export type PlayerFailure =
  | "unreachable"
  | "missing"
  | "altered"
  | "removed"
  | "signed_in_only"
  | "platform";

/** The words of the player, already translated. */
export type PlayerWords = {
  readonly start: string;
  readonly pause: string;
  readonly position: string;
  readonly loading: string;
  readonly soundOn: string;
  readonly soundOff: string;
  readonly fullScreen: string;
  readonly fullScreenExit: string;
  readonly retry: string;
  /** What it is and how long it lasts, before it plays. */
  readonly length: (length: string) => string;
  /** The position and the length. */
  readonly at: (at: string, length: string) => string;
  readonly failed: (failure: PlayerFailure) => string;
  /** Buttons that go from picture to picture and slow it down. Left out, the player has none. */
  readonly closer?: {
    readonly back: string;
    readonly forward: string;
    readonly slow: string;
    readonly normal: string;
  };
};

/** The one element of the page that plays. Another that starts pauses it. */
let playing: HTMLVideoElement | null = null;

/** What the controls show of the element, which alone knows it. */
type Now = {
  readonly paused: boolean;
  /** Whether it plays but waits for bytes. */
  readonly waiting: boolean;
  readonly muted: boolean;
  /** Whether it plays slower than it was made. */
  readonly slow: boolean;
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

export type PlayerProps = {
  /** Whether it has moving pictures, and no sound alone. */
  video: boolean;
  /** The name of the media element for screen readers. */
  name: string;
  /** Text above the controls, such as the title of a recording. */
  title?: string;
  /** What the video shows, in the words its picture carries as its name. */
  description?: string;
  /** Width over height of the video's box. */
  ratio: number;
  maxHeight: number;
  /** How long it plays, until the element knows. */
  seconds: number;
  /** How loud each part of a sound is, from 0 to 255, drawn in place of the plain bar. */
  peaks?: Uint8Array | null;
  words: PlayerWords;
  /** The poster or the cover, with what starts it until it plays, or `null` for none. */
  picture: ((start?: () => void) => ReactNode) | null;
  /**
   * Feeds `element` from `from` seconds after the beginning, and answers how
   * to take it off again: `attach` of `@whitespace/crypto/feed`. `failed`
   * hears `null` when the app says why with `instead`.
   */
  attach: (
    element: HTMLVideoElement,
    from: () => number,
    begins: (at: number) => void,
    failed: (failure: PlayerFailure | null) => void,
  ) => () => void;
  /** Lies over the picture and the video, which stay what a tap reaches where it takes none. */
  over?: ReactNode;
  /** Stands in place of the controls until the app takes it away, such as a question, with what starts it. */
  instead?: (start: () => void) => ReactNode;
  /** Whether it may play. Once it may not, it neither plays nor loads. */
  near: boolean;
  /** Whether it was taken down before the page was read. */
  removed?: boolean;
  /** Whether it starts without sound. */
  muted?: boolean;
  /** Offers the picture on screen for a choice, and hears its position in seconds. */
  moment?: { readonly label: string; readonly onPress: (seconds: number) => void };
  /**
   * Hands the player to a screen that decides when it plays and has the
   * button for it. It then starts without a press, so it has to be `muted`,
   * and a tap on the picture is the screen's.
   */
  drive?: {
    readonly playing: boolean;
    /** Hears that a person or the browser started or stopped it by another way. */
    readonly onPlaying: (plays: boolean) => void;
    readonly onEnd: () => void;
    /** Hears how far across the picture the tap was, from 0 to 1. */
    readonly onTap: (across: number) => void;
  };
  testID?: string;
};

/** How far one press goes from picture to picture, in seconds: one of thirty a second. */
const PICTURE = 1 / 30;

/**
 * A video or a recording. Until a person presses play, or `drive` says so,
 * it is a picture, its words and its length. Another one that starts pauses
 * it. Once it is no longer `near`, it neither plays nor loads, and goes on
 * from there at the next press.
 */
export function Player({
  video,
  name,
  title,
  description = "",
  ratio,
  maxHeight,
  seconds,
  peaks = null,
  words,
  picture,
  attach,
  over,
  instead,
  near,
  removed = false,
  muted = false,
  moment,
  drive,
  testID,
}: PlayerProps) {
  const theme = useTheme();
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
  const [failure, setFailure] = useState<PlayerFailure | null>(removed ? "removed" : null);
  const full =
    useSyncExternalStore(onFullScreen, fullScreenElement) === box.current && now !== null;

  const read = () => {
    const media = element.current;
    if (media === null || detach.current === null) return;
    setNow({
      paused: media.paused,
      waiting: !media.paused && media.readyState < media.HAVE_FUTURE_DATA,
      muted: media.muted,
      slow: media.playbackRate < 1,
      at: begin.current === null ? resume.current : Math.max(0, media.currentTime - begin.current),
      length:
        begin.current !== null && Number.isFinite(media.duration)
          ? media.duration - begin.current
          : seconds,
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
  const play = () => {
    const media = element.current;
    if (media === null) return;
    if (media.ended) media.currentTime = begin.current ?? 0;
    // In the press itself, or Safari takes the play for one of the page's own.
    detach.current ??= attach(
      media,
      () => resume.current,
      (at) => {
        begin.current = at;
      },
      (reason) => {
        stop();
        setFailure(reason);
      },
    );
    media.play().catch((error: unknown) => {
      if (error instanceof DOMException && error.name === "NotAllowedError")
        drive?.onPlaying(false);
    });
  };
  const toggle = () => {
    if (drive !== undefined) drive.onPlaying(!drive.playing);
    else if (element.current?.paused === false) element.current.pause();
    else play();
  };
  const driven = drive !== undefined;
  const shown = instead === undefined ? failure : "instead";
  const plays = driven && near && drive.playing && shown === null;
  const follow = useEffectEvent(() => (plays ? play() : element.current?.pause()));
  // biome-ignore lint/correctness/useExhaustiveDependencies: `plays` starts and stops it.
  useEffect(() => {
    if (driven) follow();
  }, [driven, plays]);
  const left = useEffectEvent(stop);
  // Runs as the post stops being near, and as it goes from the page.
  useEffect(() => (near ? () => left() : undefined), [near]);
  const before = useRef(shown);
  useEffect(() => {
    // The control that held focus gave way to the message or to `instead`, or the other way round.
    const active = document.activeElement;
    if (before.current !== shown && (active === null || active === document.body)) {
      (webElement(button.current) ?? box.current)?.focus();
    }
    before.current = shown;
  }, [shown]);

  const retry = () => {
    setFailure(null);
    if (drive === undefined) play();
    else drive.onPlaying(true);
  };
  /** Goes `by` pictures on, and stands there. */
  const step = (by: number) => {
    const media = element.current;
    if (media === null) return;
    media.pause();
    media.currentTime = Math.max(begin.current ?? 0, media.currentTime + by * PICTURE);
  };
  const tapped = ({ clientX }: { clientX: number }) => {
    const area = box.current?.getBoundingClientRect();
    if (area !== undefined) drive?.onTap((clientX - area.left) / area.width);
  };
  const length = clock(now?.length ?? seconds);
  const time = words.at(clock(now?.at ?? 0), length);
  return (
    <div
      ref={box}
      data-testid={testID}
      tabIndex={-1}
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
          {/* Takes the tap also while the video is not drawn, and after it failed. */}
          {/* biome-ignore lint/a11y/noStaticElementInteractions: the screen that drives it has buttons for the same. */}
          {/* biome-ignore lint/a11y/useKeyWithClickEvents: as above. */}
          <div style={{ display: "contents" }} onClick={tapped}>
            {!drawn && picture?.(shown === null && now === null ? toggle : undefined)}
            <video
              ref={element}
              playsInline
              preload="none"
              muted={muted}
              aria-label={name}
              onClick={drive === undefined ? toggle : undefined}
              onPlay={(event) => {
                if (playing !== event.currentTarget) playing?.pause();
                playing = event.currentTarget;
                read();
                if (drive?.playing === false && !event.currentTarget.paused) drive.onPlaying(true);
              }}
              onPause={({ currentTarget: media }) => {
                read();
                // Nor at its end, nor as it leaves the page.
                const stopped = media.paused && !media.ended && detach.current !== null;
                if (plays && stopped) drive.onPlaying(false);
              }}
              onEnded={drive?.onEnd}
              onPlaying={read}
              onWaiting={read}
              onTimeUpdate={read}
              onDurationChange={read}
              onVolumeChange={read}
              onRateChange={read}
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
          </div>
          {over !== undefined && (
            <View
              style={{
                position: "absolute",
                top: 0,
                bottom: 0,
                left: 0,
                right: 0,
                // `alignSelf` centres such a box from top to bottom, without a height.
                marginHorizontal: "auto",
                ...(!full && { maxWidth: maxHeight * ratio }),
                pointerEvents: "box-none",
              }}
            >
              {over}
            </View>
          )}
        </View>
        <View
          style={{
            paddingHorizontal: full ? 0 : theme.space.xl - theme.space.sm,
            gap: theme.space.sm,
          }}
        >
          {title !== undefined && <Text variant="label">{title}</Text>}
          {instead !== undefined ? (
            instead(retry)
          ) : failure !== null ? (
            <Notice
              text={words.failed(failure)}
              {...(failure === "unreachable" && {
                action: {
                  label: words.retry,
                  onPress: retry,
                  ref: button,
                },
              })}
            />
          ) : (
            <View
              style={{
                flexDirection: "row",
                // On a narrow page the time and the buttons go under the slider.
                flexWrap: "wrap",
                alignItems: "center",
                gap: theme.space.xs,
                // The glyphs of the outer buttons line up with the text.
                marginHorizontal: (theme.iconSize.medium - theme.touch.min) / 2,
              }}
            >
              {!driven && (
                <IconButton
                  ref={button}
                  icon={now?.paused === false ? "pause" : "play"}
                  label={now?.paused === false ? words.pause : words.start}
                  onPress={toggle}
                />
              )}
              {now === null ? (
                <Text variant="caption" tone="muted">
                  {words.length(length)}
                </Text>
              ) : (
                <>
                  <div
                    style={{ position: "relative", flex: `1 1 ${theme.touch.min}px`, minWidth: 0 }}
                  >
                    {peaks !== null && <Waveform peaks={peaks} played={now.at / now.length} />}
                    <input
                      type="range"
                      aria-label={words.position}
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
                        display: "block",
                        width: "100%",
                        height: theme.touch.min,
                        margin: 0,
                        // Over the peaks, the handle and the focus ring alone show.
                        ...(peaks !== null && {
                          position: "relative",
                          appearance: "none",
                          background: "none",
                        }),
                        accentColor: full ? theme.colors.onFrame : theme.colors.onPanel,
                      }}
                    />
                  </div>
                  {/* Under the slider it starts where the text does. */}
                  <View style={{ paddingStart: (theme.touch.min - theme.iconSize.medium) / 2 }}>
                    <Text variant="caption" tone="muted" aria-live={now.waiting ? "polite" : "off"}>
                      {now.waiting ? words.loading : time}
                    </Text>
                  </View>
                  <IconButton
                    icon={now.muted ? "soundOff" : "soundOn"}
                    label={now.muted ? words.soundOn : words.soundOff}
                    onPress={() => {
                      if (element.current !== null) element.current.muted = !now.muted;
                    }}
                  />
                  {video && !driven && (
                    <IconButton
                      icon={full ? "fullScreenExit" : "fullScreen"}
                      label={full ? words.fullScreenExit : words.fullScreen}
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
          {words.closer !== undefined && now !== null && (
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              {video && (
                <>
                  <PillButton label={words.closer.back} onPress={() => step(-1)} />
                  <PillButton label={words.closer.forward} onPress={() => step(1)} />
                </>
              )}
              <PillButton
                label={now.slow ? words.closer.normal : words.closer.slow}
                onPress={() => {
                  if (element.current !== null) element.current.playbackRate = now.slow ? 1 : 0.5;
                }}
              />
            </View>
          )}
          {moment !== undefined && now !== null && !full && (
            <View style={{ flexDirection: "row" }}>
              <PillButton
                label={moment.label}
                onPress={() => {
                  moment.onPress(now.at);
                  // The picture shows again, and this button goes.
                  stop();
                  webElement(button.current)?.focus();
                }}
              />
            </View>
          )}
          {description !== "" && failure !== "removed" && (
            // The picture carries the same words as its name.
            <Text variant="caption" tone="muted" numberOfLines={3} aria-hidden>
              {description}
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

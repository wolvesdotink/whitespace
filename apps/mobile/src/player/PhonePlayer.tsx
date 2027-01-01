// The player of the phone builds: a video or a recording in the page, played
// by the system, with our controls below it. The app gives the words, the
// picture and what feeds it, as to the web's `Player` of packages/ui.

import { SPARING_AHEAD } from "@whitespace/crypto/feed";
import type { Size } from "@whitespace/crypto/phone-feed";
import { SurfaceProvider, through, useAccessibilitySetting, useTheme } from "@whitespace/ui";
import type { PlayerProps } from "@whitespace/ui/player";
import {
  holdsControls,
  PictureControls,
  PlayerControls,
  type PlayerControlsProps,
  type PlayerFailure,
  type PlayerNow,
  pictureRoom,
  timeOf,
  useQualityMenu,
  useQuiet,
} from "@whitespace/ui/player-controls";
import { createVideoPlayer, type VideoPlayer, type VideoSource, VideoView } from "expo-video";
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { AppState, Modal, PixelRatio, Pressable, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useLatest } from "../page/LikeControl";
import { Slider } from "./Slider";

/** What a feed gives a recording to. */
export type Seat = {
  /**
   * Plays `source` from where the last one was. `gaveUp` hears the position
   * in seconds each time the system's player ends with an error, and whether
   * the person jumped since the last time. With `spares` it loads only a few
   * seconds ahead.
   */
  readonly start: (
    source: VideoSource,
    gaveUp: (at: number, jumped: boolean) => void,
    spares: boolean,
  ) => void;
  /** The pixels a video can use. */
  readonly box: () => Size;
};

export type PhonePlayerProps = Omit<PlayerProps, "attach"> & {
  /** As for the web's player, with the seat in place of the element. */
  attach: (
    seat: Seat,
    from: () => number,
    begins: (at: number) => void,
    failed: (failure: PlayerFailure | null) => void,
  ) => () => void;
};

/** Over the whole picture, however wide that is. */
const lies = {
  // With `left` or `right`, `alignSelf` would do nothing.
  position: "absolute",
  top: 0,
  bottom: 0,
  alignSelf: "center",
  width: "100%",
} as const;

/** The one of the app that plays. Another that starts pauses it. */
let playing: { readonly pause: () => void } | null = null;

/** How often the time moves on, in seconds. */
const OFTEN = 0.25;

/**
 * How long a player has to stand still before somebody else stopped it. One
 * that ran out of bytes for a moment says so late, and looks the same then.
 */
const STILL_MS = 400;

/**
 * A video or a recording. Until a person presses play, or `drive` says so, it
 * is a picture, its words and its length. Another one that starts pauses it, and so does the
 * app as it leaves the screen. Once it is no longer `near`, it neither plays
 * nor loads, and goes on from there at the next press.
 *
 * On the whole screen it stays in this app, with the same controls: on
 * Android the system's own full screen halts JavaScript, which brings the
 * pieces.
 */
export function PhonePlayer({
  video,
  name,
  title,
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
  muted: silent = false,
  moment,
  quality,
  drive,
  testID,
}: PhonePlayerProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const detach = useRef<(() => void) | null>(null);
  /** What plays now. The state is for what shows it, and gives it back. */
  const media = useRef<VideoPlayer | null>(null);
  const [player, setPlayer] = useState<VideoPlayer | null>(null);
  /** Whether it is meant to play, also while it waits for bytes. */
  const plays = useRef(false);
  const muted = useRef(silent);
  const ended = useRef(false);
  /** Whether `media` knows its position. Before, `resume` holds it. */
  const ready = useRef(false);
  /** Stands for the source that takes the place of another one, until it did. */
  const replacing = useRef<object | null>(null);
  /** Where playing begins on the timeline of `media`. */
  const begin = useRef(0);
  const resume = useRef(0);
  /** Whether the person jumped since the player last gave up. */
  const jumped = useRef(false);
  /** Runs out once it stood still for `STILL_MS`. What it does next, or is told, ends the wait. */
  const still = useRef<ReturnType<typeof setTimeout>>(undefined);
  const width = useRef(0);
  /** The same, for where the controls stand. */
  const [wide, setWide] = useState(0);
  const [now, setNow] = useState<PlayerNow | null>(null);
  /** Whether the video has a picture to show, in place of the poster. */
  const [drawn, setDrawn] = useState(false);
  const [full, setFull] = useState(false);
  const [failure, setFailure] = useState<PlayerFailure | null>(removed ? "removed" : null);

  const read = () => {
    if (detach.current === null) return;
    const one = ready.current ? media.current : null;
    if (one !== null) resume.current = Math.max(0, one.currentTime - begin.current);
    setNow({
      paused: !plays.current,
      waiting: plays.current && media.current?.playing !== true,
      muted: muted.current,
      at: resume.current,
      length: one !== null && one.duration > 0 ? one.duration - begin.current : seconds,
    });
  };
  const driven = drive !== undefined;
  /** As the last render has it: the system's player outlives the one that made it. */
  const driver = useLatest(drive);
  const pause = () => {
    clearTimeout(still.current);
    plays.current = false;
    media.current?.pause();
    read();
  };
  /** Pauses it for another reason than the wish of `drive`, which hears it. */
  const halt = () => {
    if (!plays.current) return;
    pause();
    driver.current?.onPlaying(false);
  };
  const self = useRef({ pause: halt });
  /** Says that this one plays, and pauses the other one. */
  const claim = () => {
    clearTimeout(still.current);
    if (playing !== self.current) playing?.pause();
    playing = self.current;
    plays.current = true;
  };
  /** Takes the recording away, which then neither plays nor loads, and keeps the place. */
  const stop = () => {
    clearTimeout(still.current);
    if (detach.current === null) return;
    read();
    if (ended.current) resume.current = 0;
    detach.current();
    detach.current = null;
    media.current = null;
    plays.current = false;
    ended.current = false;
    ready.current = false;
    replacing.current = null;
    setPlayer(null);
    setNow(null);
    setDrawn(false);
    setFull(false);
  };
  const seat: Seat = {
    start: (source, gaveUp, spares) => {
      // Without a number the system decides.
      const bufferOptions = spares ? { preferredForwardBufferDuration: SPARING_AHEAD } : {};
      const go = (one: VideoPlayer) => {
        if (media.current !== one) return;
        // The system goes there once it knows the recording.
        one.currentTime = begin.current + resume.current;
        if (plays.current) one.play();
        read();
      };
      ready.current = false;
      const before = media.current;
      if (before !== null) {
        before.bufferOptions = bufferOptions;
        // What it says meanwhile can be of the source before.
        const own = {};
        replacing.current = own;
        const replaced = () => {
          if (replacing.current !== own) return;
          replacing.current = null;
          go(before);
          ready.current = before.status === "readyToPlay";
        };
        before.replaceAsync(source).then(replaced, () => {
          if (replacing.current === own) replacing.current = null;
        });
        return;
      }
      // With its source at once: an empty one clears itself a moment later.
      const one = createVideoPlayer(source);
      const mine = (heard: () => void) => () => {
        if (media.current === one) heard();
      };
      one.bufferOptions = bufferOptions;
      one.muted = muted.current;
      one.timeUpdateEventInterval = OFTEN;
      // Another device cannot reach the address of this phone.
      one.allowsExternalPlayback = false;
      one.addListener(
        "sourceLoad",
        mine(() => {
          if (replacing.current !== null) return;
          ready.current = true;
          read();
        }),
      );
      one.addListener("timeUpdate", mine(read));
      one.addListener(
        "playingChange",
        mine(() => {
          clearTimeout(still.current);
          if (one.playing) {
            claim();
            // By the button of a headset.
            if (driver.current?.playing === false) driver.current.onPlaying(true);
          } else {
            still.current = setTimeout(() => {
              // Not while it waits for bytes: a call or a headset that was pulled out.
              if (!one.playing && one.status === "readyToPlay") halt();
            }, STILL_MS);
          }
          read();
        }),
      );
      one.addListener(
        "statusChange",
        mine(() => {
          if (one.status === "error") {
            ready.current = false;
            gaveUp(resume.current, jumped.current);
            jumped.current = false;
          } else if (one.status === "readyToPlay" && replacing.current === null) {
            // `sourceLoad` may have come while the source was replaced.
            ready.current = true;
          }
          read();
        }),
      );
      one.addListener(
        "playToEnd",
        mine(() => {
          ended.current = true;
          plays.current = false;
          read();
          driver.current?.onEnd();
        }),
      );
      media.current = one;
      setPlayer(one);
      go(one);
    },
    box: () => {
      const wide = Math.min(width.current, maxHeight * ratio);
      // More than two pixels for each point, nobody sees.
      const pixels = Math.min(PixelRatio.get(), 2);
      return { width: wide * pixels, height: (wide / ratio) * pixels };
    },
  };
  const seek = (to: number) => {
    ended.current = false;
    jumped.current = true;
    resume.current = to;
    if (media.current !== null) media.current.currentTime = begin.current + to;
    read();
  };
  const play = () => {
    claim();
    detach.current ??= attach(
      seat,
      () => resume.current,
      (at) => {
        begin.current = at;
      },
      (reason) => {
        stop();
        setFailure(reason);
      },
    );
    if (ended.current) seek(0);
    media.current?.play();
    read();
  };
  const toggle = () => {
    if (drive !== undefined) drive.onPlaying(!drive.playing);
    else if (plays.current) pause();
    else play();
  };
  const retry = () => {
    setFailure(null);
    if (drive === undefined) play();
    else drive.onPlaying(true);
  };
  const shown = instead === undefined ? failure : "instead";
  const wanted = driven && near && drive.playing && shown === null;
  const follow = useEffectEvent(() => (wanted ? play() : pause()));
  // biome-ignore lint/correctness/useExhaustiveDependencies: `wanted` starts and stops it.
  useEffect(() => {
    if (driven) follow();
  }, [driven, wanted]);
  const left = useEffectEvent(stop);
  // Runs as the post stops being near, and as it goes from the page.
  useEffect(() => (near ? () => left() : undefined), [near]);
  const hidden = useEffectEvent(halt);
  // `expo-video` halts only what a view shows, so a sound would play on, with nothing to stop it.
  useEffect(() => {
    const heard = AppState.addEventListener("change", (state) => {
      if (state === "background") hidden();
    });
    return () => heard.remove();
  }, []);
  // After the view that showed it is gone.
  useEffect(() => () => player?.release(), [player]);

  const onPicture = video && !full && (driven || holdsControls(wide, ratio, maxHeight));
  const menu = useQualityMenu(quality);
  const speaks = useAccessibilitySetting("screenReader");
  // Until the system says, somebody may listen.
  const touched = useRef(false);
  const { quiet, wake } = useQuiet(
    onPicture && !driven && drawn && now?.paused === false && !now.waiting,
    () => speaks !== false || touched.current || menu?.open === true,
  );
  const touch = (on: boolean) => () => {
    touched.current = on;
    wake();
  };
  const controls: PlayerControlsProps = {
    words,
    video,
    driven,
    full,
    now,
    seconds,
    failure,
    peaks,
    ...(title !== undefined && { title }),
    ...(instead !== undefined && { instead: instead(retry) }),
    onToggle: toggle,
    onRetry: retry,
    onMute: () => {
      muted.current = !muted.current;
      if (media.current !== null) media.current.muted = muted.current;
      read();
    },
    onFull: () => setFull(!full),
    slider: now !== null && (
      <Slider
        label={words.position}
        text={timeOf(words, now)}
        at={now.at}
        length={now.length}
        bare={peaks !== null}
        onSeek={seek}
      />
    ),
    ...(menu !== undefined && { quality: menu }),
    ...(moment !== undefined && {
      moment: {
        label: moment.label,
        onPress: (at) => {
          moment.onPress(at);
          // The picture shows again.
          stop();
        },
      },
    }),
  };
  const start = shown === null && now === null ? toggle : undefined;
  const screen = (
    <SurfaceProvider surface={full || !video ? "ink" : "panel"}>
      <View
        onLayout={({ nativeEvent }) => {
          if (full) return;
          width.current = nativeEvent.layout.width;
          setWide(nativeEvent.layout.width);
        }}
        style={[
          // Without a picture, sound shows its title and no empty box.
          (failure === "removed" || (!video && picture === null)) && { display: "none" },
          full && { flex: 1, justifyContent: "center" },
        ]}
      >
        <Pressable
          {...(testID !== undefined && { testID: `${testID}-tap` })}
          // A button of ours or of the screen that drives it does the same.
          accessible={false}
          focusable={false}
          disabled={!driven && !drawn}
          onPress={({ nativeEvent }) => {
            if (quiet) wake();
            else if (drive === undefined) toggle();
            else drive.onTap(nativeEvent.locationX / width.current);
          }}
          style={full && { flex: 1, justifyContent: "center" }}
        >
          <View
            // Then the place of a tap counts from the edge of the whole.
            style={[
              { pointerEvents: driven && start === undefined ? "none" : "auto" },
              full && { flex: 1, justifyContent: "center" },
            ]}
          >
            {video && player !== null && (
              <View
                style={
                  drawn
                    ? {
                        alignSelf: "center",
                        width: "100%",
                        overflow: "hidden",
                        backgroundColor: theme.colors.launch,
                        ...(full
                          ? { flex: 1 }
                          : {
                              aspectRatio: ratio,
                              maxWidth: maxHeight * ratio,
                              // As in `Photo`.
                              maxHeight,
                              borderRadius: theme.radius.card,
                            }),
                      }
                    : StyleSheet.absoluteFill
                }
              >
                <VideoView
                  player={player}
                  nativeControls={false}
                  contentFit="contain"
                  // The other kind ignores corners and lies above what scrolls.
                  surfaceType="textureView"
                  onFirstFrameRender={() => setDrawn(true)}
                  // The poster has the name until then.
                  accessible={drawn}
                  accessibilityLabel={name}
                  accessibilityRole="image"
                  style={{ flex: 1 }}
                />
              </View>
            )}
            {!drawn && picture?.(start)}
          </View>
        </Pressable>
        {onPicture && (
          <View
            onTouchStart={touch(true)}
            onTouchEnd={touch(false)}
            onTouchCancel={touch(false)}
            style={[{ ...lies, maxWidth: maxHeight * ratio }, through]}
          >
            <PictureControls {...controls} quiet={quiet} />
          </View>
        )}
        {over !== undefined && (
          <View
            style={[
              {
                ...lies,
                ...(!full && { maxWidth: maxHeight * ratio }),
                ...(onPicture && { bottom: pictureRoom(theme) }),
              },
              through,
            ]}
          >
            {over}
          </View>
        )}
      </View>
      <PlayerControls {...controls} row={!onPicture} />
    </SurfaceProvider>
  );
  return (
    <View
      testID={testID}
      style={{
        gap: theme.space.sm,
        // A sound has no picture of its own, so its player is a dark card.
        ...(!video && {
          backgroundColor: theme.colors.ink,
          borderRadius: theme.radius.card,
          paddingVertical: theme.space.md,
        }),
      }}
    >
      {full ? (
        <Modal
          aria-label={name}
          onRequestClose={() => setFull(false)}
          statusBarTranslucent
          navigationBarTranslucent
        >
          <View
            style={{
              flex: 1,
              gap: theme.space.sm,
              backgroundColor: theme.colors.launch,
              paddingTop: insets.top + theme.layout.gutter,
              paddingBottom: insets.bottom + theme.layout.gutter,
              paddingHorizontal: theme.layout.gutter,
            }}
          >
            {screen}
          </View>
        </Modal>
      ) : (
        screen
      )}
    </View>
  );
}

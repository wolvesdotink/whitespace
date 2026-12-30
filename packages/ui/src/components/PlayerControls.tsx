// The controls of a player: its title, its buttons and the slider, on the
// picture of a video or below it, or why nothing plays. The players of the web
// and of the phones share it, and each brings its own slider and what plays.

import {
  type ComponentRef,
  type ReactNode,
  type Ref,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { Platform, type Pressable, ScrollView, View } from "react-native";
import { SurfaceProvider, useSurface } from "../theme/surface";
import { type Theme, useTheme } from "../theme/ThemeProvider";
import { through } from "../theme/through";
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

/** What the controls show of what plays. */
export type PlayerNow = {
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

/** The position and the length in words. */
export const timeOf = (words: PlayerWords, { at, length }: Pick<PlayerNow, "at" | "length">) =>
  words.at(clock(at), clock(length));

export type PlayerControlsProps = {
  words: PlayerWords;
  /** Whether it has moving pictures, and no sound alone. */
  video: boolean;
  title?: string;
  /** What plays, or `null` before it does. */
  now: PlayerNow | null;
  /** How long it plays, until `now` says so. */
  seconds: number;
  failure: PlayerFailure | null;
  /** Stands in place of the buttons and the slider. */
  instead?: ReactNode;
  /** Whether a screen has the button that starts it. */
  driven?: boolean;
  /** Whether they stand on the whole screen, with the video. */
  full?: boolean;
  /** The slider, which fills the width it gets. */
  slider: ReactNode;
  /** The peaks behind the slider. */
  peaks: Uint8Array | null;
  /** The button that starts it, or tries again. */
  button?: Ref<ComponentRef<typeof Pressable>>;
  onToggle: () => void;
  onRetry: () => void;
  onMute: () => void;
  onFull: () => void;
  /** Offers the picture on screen for a choice, and hears its position in seconds. */
  moment?: { readonly label: string; readonly onPress: (seconds: number) => void };
  /** More buttons, below the others. */
  children?: ReactNode;
};

/** Less room than this leaves the slider a line of its own, in points. */
const LEAST_SLIDER = 72;

/**
 * What stands under a video, or on the dark card of a sound: its title, its
 * controls, and what went wrong or is asked in their place. The controls of a
 * video in a post lie on its picture (`PictureControls`), and `row` is off here.
 */
export function PlayerControls({
  row = true,
  ...controls
}: PlayerControlsProps & {
  /** Whether the controls stand here, and not on the picture. */
  row?: boolean;
}) {
  const theme = useTheme();
  const { video, title, now, full = false, moment, children } = controls;
  const told = !row && tellsOnPicture(controls) ? null : toldOf(controls);
  const chooses = moment !== undefined && now !== null && !full;
  if (told === null && !row && !chooses && (children === undefined || children === false)) {
    return null;
  }
  return (
    <View
      style={{
        paddingHorizontal: full ? 0 : theme.space.xl - theme.space.sm,
        gap: theme.space.sm,
      }}
    >
      {(told !== null || video) && title !== undefined && <Text variant="label">{title}</Text>}
      {told ?? (row && (video ? <Row {...controls} /> : <SoundRows {...controls} />))}
      {children}
      {chooses && (
        <View style={{ flexDirection: "row" }}>
          <PillButton label={moment.label} onPress={() => moment.onPress(now.at)} />
        </View>
      )}
    </View>
  );
}

/** What is asked or went wrong, in the place of the controls, or `null`. */
function toldOf({ words, failure, instead, button, onRetry }: PlayerControlsProps): ReactNode {
  if (instead !== undefined) return instead;
  if (failure === null) return null;
  return (
    <Notice
      text={words.failed(failure)}
      {...(failure === "unreachable" && {
        action: {
          label: words.retry,
          onPress: onRetry,
          ...(button !== undefined && { ref: button }),
        },
      })}
    />
  );
}

/** Whether that lies on the picture too: a story fills its card, with no room under it. A removed video has no picture. */
const tellsOnPicture = ({ driven = false, failure }: PlayerControlsProps) =>
  driven && failure !== "removed";

/** The lowest picture that holds its controls, in points: on a narrow page they take three lines. */
const LEAST_PICTURE = 160;

/** Whether a video of `width` holds its controls. Under a lower one they stand below. Until it is measured, it does. */
export const holdsControls = (width: number, ratio: number, maxHeight: number) =>
  width === 0 || Math.min(width / ratio, maxHeight) >= LEAST_PICTURE;

/** How much of the foot of a picture its controls take, in points. */
export const pictureRoom = ({ space, touch }: Theme) => touch.min + 2 * space.xs + space.sm;

/**
 * The controls of a video on its picture: a play button with the length, which
 * widens to the whole row once it plays. `quiet` takes them off the picture
 * and leaves them to the keyboard and to screen readers.
 */
export function PictureControls({ quiet, ...controls }: PlayerControlsProps & { quiet: boolean }) {
  const theme = useTheme();
  const told = toldOf(controls);
  if (told !== null) {
    return !tellsOnPicture(controls) ? null : (
      <View
        style={[
          { position: "absolute", top: 0, bottom: 0, left: 0, right: 0, padding: theme.space.sm },
          { justifyContent: "flex-end" },
          through,
        ]}
      >
        <SurfaceProvider surface="ink">
          <ScrollView
            style={{
              flexGrow: 0,
              borderRadius: theme.radius.card,
              backgroundColor: theme.colors.ink,
            }}
            contentContainerStyle={{ padding: theme.space.lg }}
          >
            {told}
          </ScrollView>
        </SurfaceProvider>
      </View>
    );
  }
  const rests = controls.now === null;
  return (
    <View
      style={[
        {
          position: "absolute",
          bottom: theme.space.sm,
          left: theme.space.sm,
          right: theme.space.sm,
          flexDirection: "row",
          opacity: quiet ? 0 : 1,
          ...(Platform.OS === "web" && { transition: "opacity 200ms" }),
        },
        quiet ? { pointerEvents: "none" } : through,
      ]}
    >
      <View
        style={{
          ...(!rests && { flex: 1 }),
          padding: theme.space.xs,
          borderRadius: theme.radius.card,
          backgroundColor: theme.colors.glassTint,
        }}
      >
        <SurfaceProvider surface="ink">
          <Row {...controls} on />
        </SurfaceProvider>
      </View>
    </View>
  );
}

/** How long the controls stay on a picture that plays, in milliseconds. */
const STAY_MS = 3000;

/**
 * Whether the controls on a picture have gone: some seconds after it began to
 * play or after `wake`, unless `held` says that somebody still uses them.
 */
export function useQuiet(plays: boolean, held: () => boolean) {
  const [quiet, setQuiet] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const busy = useRef(held);
  busy.current = held;
  const wake = useCallback(() => {
    clearTimeout(timer.current);
    setQuiet(false);
    if (!plays) return;
    const look = () => {
      if (!busy.current()) return setQuiet(true);
      timer.current = setTimeout(look, STAY_MS);
    };
    timer.current = setTimeout(look, STAY_MS);
  }, [plays]);
  useEffect(() => {
    wake();
    return () => clearTimeout(timer.current);
  }, [wake]);
  return { quiet: quiet && plays, wake };
}

/** The controls of a video in one row. `on` its picture the play button is the one light thing. */
function Row({
  words,
  video,
  now,
  seconds,
  driven = false,
  full = false,
  slider,
  button,
  onToggle,
  onMute,
  onFull,
  on = false,
}: PlayerControlsProps & { on?: boolean }) {
  const theme = useTheme();
  const outer = on ? 0 : (theme.iconSize.medium - theme.touch.min) / 2;
  return (
    <View
      style={{
        flexDirection: "row",
        // On a narrow page the time and the buttons go under the slider.
        flexWrap: "wrap",
        alignItems: "center",
        gap: theme.space.xs,
        // The glyphs of the outer buttons line up with the text.
        marginHorizontal: outer,
      }}
    >
      {!driven && (
        <IconButton
          {...(button !== undefined && { ref: button })}
          {...(on && { variant: "primary" as const })}
          icon={now?.paused === false ? "pause" : "play"}
          label={now?.paused === false ? words.pause : words.start}
          onPress={onToggle}
        />
      )}
      {now === null ? (
        <View style={{ paddingStart: theme.space.xs, paddingEnd: on ? theme.space.md : 0 }}>
          <Text
            variant={on ? "label" : "caption"}
            {...(on ? {} : { tone: "muted" })}
            spoken={words.length(clock(seconds))}
          >
            {on ? clock(seconds) : words.length(clock(seconds))}
          </Text>
        </View>
      ) : (
        <>
          <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: LEAST_SLIDER, minWidth: 0 }}>
            {slider}
          </View>
          <Time words={words} now={now} short={on} />
          <IconButton
            icon={now.muted ? "soundOff" : "soundOn"}
            label={now.muted ? words.soundOn : words.soundOff}
            onPress={onMute}
          />
          {video && !driven && (
            <IconButton
              icon={full ? "fullScreenExit" : "fullScreen"}
              label={full ? words.fullScreenExit : words.fullScreen}
              onPress={onFull}
            />
          )}
        </>
      )}
    </View>
  );
}

/** The position and the length, or on a picture, where room is scarce, the position alone. */
function Time({ words, now, short }: { words: PlayerWords; now: PlayerNow; short: boolean }) {
  const theme = useTheme();
  return (
    // Under the slider it starts where the text does.
    <View style={{ paddingStart: short ? 0 : (theme.touch.min - theme.iconSize.medium) / 2 }}>
      <Text
        variant="caption"
        tone={short ? "default" : "muted"}
        aria-live={now.waiting ? "polite" : "off"}
        {...(short && !now.waiting && { spoken: timeOf(words, now) })}
      >
        {now.waiting ? words.loading : short ? clock(now.at) : timeOf(words, now)}
      </Text>
    </View>
  );
}

/** A sound: its title and its time beside the play button, and under them its waveform with the slider. */
function SoundRows({
  words,
  title,
  now,
  seconds,
  driven = false,
  slider,
  peaks,
  button,
  onToggle,
  onMute,
}: PlayerControlsProps) {
  const theme = useTheme();
  const surface = useSurface();
  return (
    <>
      <View
        style={{
          flexDirection: "row",
          flexWrap: "wrap",
          alignItems: "center",
          gap: theme.space.sm,
        }}
      >
        <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: LEAST_TITLE, minWidth: 0 }}>
          {title !== undefined && <Text variant="label">{title}</Text>}
          {now === null ? (
            <Text variant="caption" tone="muted">
              {words.length(clock(seconds))}
            </Text>
          ) : (
            <Text variant="caption" tone="muted" aria-live={now.waiting ? "polite" : "off"}>
              {now.waiting ? words.loading : timeOf(words, now)}
            </Text>
          )}
        </View>
        {now !== null && (
          <IconButton
            icon={now.muted ? "soundOff" : "soundOn"}
            label={now.muted ? words.soundOn : words.soundOff}
            onPress={onMute}
          />
        )}
        {!driven && (
          <IconButton
            {...(button !== undefined && { ref: button })}
            // On the dark card of a sound it is the one light thing.
            variant="primary"
            icon={now?.paused === false ? "pause" : "play"}
            label={now?.paused === false ? words.pause : words.start}
            onPress={onToggle}
          />
        )}
      </View>
      <View style={{ minHeight: theme.touch.min, justifyContent: "center" }}>
        {now === null ? (
          // Its peaks come with its bytes. Until then a flat line keeps their place.
          <View
            aria-hidden
            style={{
              height: 2,
              borderRadius: theme.radius.pill,
              backgroundColor: surface.hairline,
            }}
          />
        ) : (
          <>
            {peaks !== null && <Waveform peaks={peaks} played={now.at / now.length} />}
            {slider}
          </>
        )}
      </View>
    </>
  );
}

/** With less room than this for a title, in points, the buttons go under it. */
const LEAST_TITLE = 120;

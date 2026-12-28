// What stands below the picture of a player: its title, its buttons and the
// slider, or why nothing plays. The players of the web and of the phones
// share it, and each brings its own slider and what plays.

import type { ComponentRef, ReactNode, Ref } from "react";
import { type Pressable, View } from "react-native";
import { useTheme } from "../theme/ThemeProvider";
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
  /** What the picture carries as its name, so no screen reader hears it twice. */
  description: string;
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

export function PlayerControls({
  words,
  video,
  title,
  description,
  now,
  seconds,
  failure,
  instead,
  driven = false,
  full = false,
  slider,
  peaks,
  button,
  onToggle,
  onRetry,
  onMute,
  onFull,
  moment,
  children,
}: PlayerControlsProps) {
  const theme = useTheme();
  const ref = button !== undefined && { ref: button };
  return (
    <View
      style={{
        paddingHorizontal: full ? 0 : theme.space.xl - theme.space.sm,
        gap: theme.space.sm,
      }}
    >
      {title !== undefined && <Text variant="label">{title}</Text>}
      {instead !== undefined ? (
        instead
      ) : failure !== null ? (
        <Notice
          text={words.failed(failure)}
          {...(failure === "unreachable" && {
            action: { label: words.retry, onPress: onRetry, ...ref },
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
              {...ref}
              icon={now?.paused === false ? "pause" : "play"}
              label={now?.paused === false ? words.pause : words.start}
              onPress={onToggle}
            />
          )}
          {now === null ? (
            <Text variant="caption" tone="muted">
              {words.length(clock(seconds))}
            </Text>
          ) : (
            <>
              <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: theme.touch.min, minWidth: 0 }}>
                {peaks !== null && <Waveform peaks={peaks} played={now.at / now.length} />}
                {slider}
              </View>
              {/* Under the slider it starts where the text does. */}
              <View style={{ paddingStart: (theme.touch.min - theme.iconSize.medium) / 2 }}>
                <Text variant="caption" tone="muted" aria-live={now.waiting ? "polite" : "off"}>
                  {now.waiting ? words.loading : timeOf(words, now)}
                </Text>
              </View>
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
      )}
      {children}
      {moment !== undefined && now !== null && !full && (
        <View style={{ flexDirection: "row" }}>
          <PillButton label={moment.label} onPress={() => moment.onPress(now.at)} />
        </View>
      )}
      {description !== "" && failure !== "removed" && (
        <Text variant="caption" tone="muted" numberOfLines={3} aria-hidden>
          {description}
        </Text>
      )}
    </View>
  );
}

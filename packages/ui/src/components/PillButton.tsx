import { type ComponentRef, type Ref, useCallback } from "react";
import { Platform, Pressable, View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { SURFACES } from "../tokens/colors";
import { webElement } from "../web";
import { type LinkTarget, linkPressable } from "./link";
import { Text } from "./Text";

type PillButtonCommon = {
  /** What the button does, already translated. */
  label: string;
  /**
   * What screen readers hear, when it says more than the label, such as
   * which month a toggle opens. It holds the label's words as they show,
   * so speech input finds the button by what it shows. The app checks its
   * pairs of messages in its tests; a name without the label's words only
   * warns, in development, and never stops the screen.
   */
  name?: string;
  /**
   * `primary` fills the pill with the surface's foreground colour, for the
   * one main action of a screen. `soft` fills it quietly, for the
   * rest. A screen has at most one primary button.
   */
  variant?: "soft" | "primary";
  /** An icon before the label. It repeats the label, so screen readers skip it. */
  icon?: IconName;
  /**
   * Ends the pill in a disc with an arrow, for the one button that leads on,
   * such as from an empty list or a card.
   */
  arrow?: boolean;
  /**
   * Turns the button off, for example while its action runs. Screen readers
   * hear it as unavailable, and it draws an edge in place of its fill and
   * its label in the muted colour.
   */
  disabled?: boolean;
  /**
   * The `nativeID` of the text that says more about the button, read after
   * its name on the web. Native platforms ignore it. With it, a button that
   * is off still takes focus on the web, so that the reason is heard there.
   */
  describedBy?: string;
  testID?: string;
  /** The pressable view, for a screen that moves focus back to the button. */
  ref?: Ref<ComponentRef<typeof Pressable>>;
};

export type PillButtonProps = PillButtonCommon &
  (
    | {
        role?: "button";
        onPress: () => void;
        /** Whether the content it controls is open, for a button that toggles it. */
        expanded?: boolean;
        /**
         * Whether the button is on, for a toggle or for the chosen one of a
         * set of choices: pressed on the web, selected on iOS and Android.
         * Draw a chosen button as `primary` too, so the state shows.
         */
        active?: boolean;
      }
    | ({
        /** A control that goes somewhere else. */
        role: "link";
      } & LinkTarget)
  );

/**
 * A button with a text label in a pill. It is one target of at least 44 by
 * 48 pt, and its label wraps instead of being cut off. The ends stay as round
 * as those of one line: a rounder box would cut into the first and last lines.
 */
export function PillButton(props: PillButtonProps) {
  const {
    label,
    name = label,
    onPress,
    variant = "soft",
    icon,
    arrow = false,
    disabled = false,
    describedBy,
    testID,
    ref,
  } = props;
  if (__DEV__ && !name.includes(label)) {
    console.warn(`PillButton "${label}" has a name without its label's words.`);
  }
  const theme = useTheme();
  const surface = useSurface();
  const roles = SURFACES[surface.surface];
  // A main action that is not possible yet waits as a quiet button does. The
  // dark fill in grey read as broken.
  const primary = variant === "primary" && !disabled;
  const ink = primary ? roles.background : disabled ? roles.muted : roles.foreground;
  const expanded = props.role === "link" ? undefined : props.expanded;
  const active = props.role === "link" ? undefined : props.active;
  const explained = Platform.OS === "web" && disabled && describedBy !== undefined;
  const hold = useCallback(
    (view: ComponentRef<typeof Pressable> | null) => {
      if (typeof ref === "function") ref(view);
      else if (ref) ref.current = view;
      // The browser focuses no button with this attribute. `aria-disabled`
      // stays, and `Pressable` takes no press.
      if (explained) webElement(view)?.removeAttribute("disabled");
    },
    [ref, explained],
  );
  // As in `IconButton`: the button role allows `aria-pressed` on the web,
  // and React Native has no pressed state, so native gets selected.
  const toggleState =
    active === undefined
      ? {}
      : Platform.OS === "web"
        ? { "aria-pressed": active }
        : { "aria-selected": active };
  return (
    <Pressable
      ref={hold}
      testID={testID}
      {...(props.role === "link" ? linkPressable(props) : { role: "button" as const, onPress })}
      aria-label={name}
      {...toggleState}
      {...(expanded !== undefined && { "aria-expanded": expanded })}
      {...(describedBy !== undefined &&
        Platform.OS === "web" && { "aria-describedby": describedBy })}
      aria-disabled={disabled}
      disabled={disabled}
      {...(explained && { tabIndex: 0 as const })}
      style={({ pressed }) => ({
        maxWidth: "100%",
        minHeight: theme.touch.control,
        minWidth: theme.touch.control,
        flexDirection: "row",
        justifyContent: "center",
        alignItems: "center",
        gap: theme.space.sm,
        paddingStart: theme.space.xl - theme.space.xs,
        paddingEnd: arrow ? theme.space.xs : theme.space.xl - theme.space.xs,
        paddingVertical: arrow ? theme.space.xs - theme.borderWidth.thin : theme.space.sm,
        borderRadius: theme.touch.control / 2,
        borderWidth: theme.borderWidth.thin,
        // A press darkens the primary fill towards the muted colour, and lays
        // the pressed layer in place of a quiet fill.
        borderColor: primary
          ? pressed
            ? surface.muted
            : surface.foreground
          : disabled
            ? surface.hairline
            : "transparent",
        backgroundColor: primary
          ? pressed
            ? surface.muted
            : surface.foreground
          : pressed
            ? surface.pressed
            : disabled && variant !== "primary"
              ? undefined
              : surface.control,
      })}
    >
      {icon !== undefined && <Icon name={icon} size="small" color={ink} decorative />}
      {/* A word wider than the button, such as an address, breaks only inside a box with a width. */}
      <View style={{ maxWidth: "100%", flexShrink: 1, ...(arrow && { flexGrow: 1 }) }}>
        <Text
          variant="label"
          align="center"
          tone={primary ? "inverse" : disabled ? "muted" : "default"}
        >
          {label}
        </Text>
      </View>
      {arrow && (
        <View
          style={{
            width: theme.touch.control - 2 * theme.space.xs,
            height: theme.touch.control - 2 * theme.space.xs,
            borderRadius: theme.radius.pill,
            alignItems: "center",
            justifyContent: "center",
            backgroundColor: primary ? surface.background : surface.foreground,
          }}
        >
          <Icon
            name="arrow"
            size="small"
            color={primary ? roles.foreground : roles.background}
            decorative
          />
        </View>
      )}
    </Pressable>
  );
}

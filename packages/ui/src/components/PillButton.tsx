import type { ComponentRef, Ref } from "react";
import { type GestureResponderEvent, Platform, Pressable } from "react-native";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";

type PillButtonCommon = {
  /** What the button does, already translated. */
  label: string;
  /**
   * `primary` fills the pill with the surface's foreground colour, for the
   * one main action of a screen. `outline` draws only its edge, for the
   * rest. A screen has at most one primary button.
   */
  variant?: "outline" | "primary";
  /**
   * Turns the button off, for example while its action runs. Screen readers
   * hear it as unavailable, and it draws its edge and label in the muted
   * colour.
   */
  disabled?: boolean;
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
      }
    | {
        /** A control that goes somewhere else. */
        role: "link";
        /**
         * Where it goes, as a path of the app. On the web the pill is an
         * anchor with this address, so Enter opens it, and a click with a
         * modifier key is left to the browser.
         */
        href: string;
        /**
         * Goes there in the app, with its router. On the web it runs instead
         * of the browser's own page load.
         */
        onPress: () => void;
      }
  );

/** Whether a click asks the browser for something of its own, such as a new tab. */
function asksTheBrowser(event: object): boolean {
  return (
    ("metaKey" in event && event.metaKey === true) ||
    ("ctrlKey" in event && event.ctrlKey === true) ||
    ("shiftKey" in event && event.shiftKey === true) ||
    ("button" in event && typeof event.button === "number" && event.button !== 0)
  );
}

/**
 * A button with a text label in a pill. It is one target of at least 44 by
 * 44 pt, and its label wraps instead of being cut off.
 */
export function PillButton(props: PillButtonProps) {
  const { label, onPress, variant = "outline", disabled = false, testID, ref } = props;
  const theme = useTheme();
  const surface = useSurface();
  const primary = variant === "primary";
  const web = Platform.OS === "web";
  const role = props.role ?? "button";
  const expanded = props.role === "link" ? undefined : props.expanded;
  const press =
    props.role === "link" && web
      ? (event: GestureResponderEvent) => {
          if (asksTheBrowser(event)) return;
          event.preventDefault();
          onPress();
        }
      : onPress;
  return (
    <Pressable
      ref={ref}
      testID={testID}
      role={role}
      // react-native-web renders a view with an address as an anchor.
      {...(props.role === "link" && web && { href: props.href })}
      aria-label={label}
      {...(expanded !== undefined && { "aria-expanded": expanded })}
      aria-disabled={disabled}
      disabled={disabled}
      onPress={press}
      style={({ pressed }) => ({
        maxWidth: "100%",
        minHeight: theme.touch.min,
        minWidth: theme.touch.min,
        justifyContent: "center",
        alignItems: "center",
        paddingHorizontal: theme.space.xl,
        paddingVertical: theme.space.sm,
        borderRadius: theme.radius.pill,
        borderWidth: theme.borderWidth.thin,
        borderColor: disabled || (primary && pressed) ? surface.muted : surface.foreground,
        // A press darkens the primary fill towards the muted colour, and lays
        // the pressed layer under an outline button.
        backgroundColor: primary
          ? pressed || disabled
            ? surface.muted
            : surface.foreground
          : pressed
            ? surface.pressed
            : undefined,
      })}
    >
      <Text
        variant="label"
        align="center"
        tone={primary ? "inverse" : disabled ? "muted" : "default"}
      >
        {label}
      </Text>
    </Pressable>
  );
}

import type { ComponentRef, Ref } from "react";
import { Platform, Pressable, View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { SURFACES } from "../tokens/colors";
import { type LinkTarget, linkPressable } from "./link";
import { Mark } from "./Mark";

type IconButtonCommon = {
  icon: IconName;
  /**
   * What the button does, read by screen readers, already translated. It is
   * required: a button with only an icon has no other name.
   */
  label: string;
  /**
   * Turns the button off, for example while what it acts on is not known
   * yet. Screen readers hear it as unavailable, and the icon takes the
   * muted colour.
   */
  disabled?: boolean;
  /**
   * `soft` fills the circle, for a button that stands alone at the edge of a
   * screen or over a photo. `primary` fills it with the foreground, for the
   * one main action beside a field. `plain` shows the icon only, for one of a
   * row.
   */
  variant?: "plain" | "soft" | "primary";
  /** Draws a dot on the icon: something is new there. `label` must say it too. */
  mark?: boolean;
  testID?: string;
  /** The pressable view, for a screen that moves focus back to the button. */
  ref?: Ref<ComponentRef<typeof Pressable>>;
};

export type IconButtonProps = IconButtonCommon &
  (
    | {
        role?: "button";
        onPress: () => void;
        /**
         * Makes the button a toggle and says whether it is switched on. Screen
         * readers then announce the state, and the icon is filled while it is on.
         * Leave it out for a button that only runs an action.
         */
        active?: boolean;
        /** Whether the content it controls is open, for a button that shows and hides it, such as a menu. */
        expanded?: boolean;
      }
    | ({
        /** A control that goes somewhere else. */
        role: "link";
      } & LinkTarget)
  );

/**
 * A round button with one icon and a touch target of at least 44 by 44 pt. The
 * icon and the pressed state take the colours of the surface it sits on.
 */
export function IconButton(props: IconButtonProps) {
  const { icon, label, disabled = false, mark = false, variant = "plain", testID, ref } = props;
  const active = props.role === "link" ? undefined : props.active;
  const expanded = props.role === "link" ? undefined : props.expanded;
  const theme = useTheme();
  const surface = useSurface();
  const roles = SURFACES[surface.surface];
  const primary = variant === "primary" && !disabled;
  const size = variant === "plain" ? theme.touch.min : theme.touch.control;
  if (label.trim() === "") {
    throw new Error(`IconButton "${icon}" needs a label for screen readers.`);
  }
  // A toggle button is `aria-pressed` on the web, where the button role does
  // not allow `aria-selected`. React Native has no pressed state, so iOS and
  // Android get the selected state. A plain action button gets neither.
  const toggleState =
    active === undefined
      ? {}
      : Platform.OS === "web"
        ? { "aria-pressed": active }
        : { "aria-selected": active };
  return (
    <Pressable
      ref={ref}
      testID={testID}
      {...(props.role === "link"
        ? linkPressable(props)
        : { role: "button" as const, onPress: props.onPress })}
      aria-label={label}
      {...toggleState}
      {...(expanded !== undefined && { "aria-expanded": expanded })}
      aria-disabled={disabled}
      disabled={disabled}
      style={({ pressed }) => ({
        minWidth: size,
        minHeight: size,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: theme.radius.pill,
        backgroundColor: primary
          ? pressed
            ? surface.muted
            : surface.foreground
          : pressed
            ? surface.pressed
            : variant !== "plain"
              ? surface.control
              : undefined,
      })}
    >
      <View>
        <Icon
          name={icon}
          active={active === true}
          {...(primary ? { color: roles.background } : disabled && { color: roles.muted })}
          decorative
        />
        {mark && <Mark {...(primary && { color: roles.background })} />}
      </View>
    </Pressable>
  );
}

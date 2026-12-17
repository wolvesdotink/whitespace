import type { ComponentRef, Ref } from "react";
import { Platform, Pressable } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { SURFACES } from "../tokens/colors";

export type IconButtonProps = {
  icon: IconName;
  /**
   * What the button does, read by screen readers, already translated. It is
   * required: a button with only an icon has no other name.
   */
  label: string;
  onPress: () => void;
  /**
   * Makes the button a toggle and says whether it is switched on. Screen
   * readers then announce the state, and the icon is filled while it is on.
   * Leave it out for a button that only runs an action.
   */
  active?: boolean;
  /** Whether the content it controls is open, for a button that shows and hides it, such as a menu. */
  expanded?: boolean;
  /**
   * Turns the button off, for example while what it acts on is not known
   * yet. Screen readers hear it as unavailable, and the icon takes the
   * muted colour.
   */
  disabled?: boolean;
  testID?: string;
  /** The pressable view, for a screen that moves focus back to the button. */
  ref?: Ref<ComponentRef<typeof Pressable>>;
};

/**
 * A round button with one icon and a touch target of at least 44 by 44 pt. The
 * icon and the pressed state take the colours of the surface it sits on.
 */
export function IconButton({
  icon,
  label,
  onPress,
  active,
  expanded,
  disabled = false,
  testID,
  ref,
}: IconButtonProps) {
  const theme = useTheme();
  const surface = useSurface();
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
      role="button"
      aria-label={label}
      {...toggleState}
      {...(expanded !== undefined && { "aria-expanded": expanded })}
      aria-disabled={disabled}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => ({
        minWidth: theme.touch.min,
        minHeight: theme.touch.min,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: theme.radius.pill,
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      <Icon
        name={icon}
        active={active === true}
        {...(disabled && { color: SURFACES[surface.surface].muted })}
        decorative
      />
    </Pressable>
  );
}

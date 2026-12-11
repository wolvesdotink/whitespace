import { Pressable } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useTheme } from "../theme/ThemeProvider";

export type IconButtonProps = {
  icon: IconName;
  /**
   * What the button does, read by screen readers, already translated. It is
   * required: a button with only an icon has no other name.
   */
  label: string;
  onPress: () => void;
  /** Shows the filled icon, for a control that is switched on. */
  active?: boolean;
  testID?: string;
};

/** A round button with one icon and a touch target of at least 44 by 44 pt. */
export function IconButton({ icon, label, onPress, active = false, testID }: IconButtonProps) {
  const theme = useTheme();
  if (label.trim() === "") {
    throw new Error(`IconButton "${icon}" needs a label for screen readers.`);
  }
  return (
    <Pressable
      testID={testID}
      role="button"
      aria-label={label}
      aria-selected={active}
      onPress={onPress}
      style={({ pressed }) => ({
        minWidth: theme.touch.min,
        minHeight: theme.touch.min,
        alignItems: "center",
        justifyContent: "center",
        borderRadius: theme.radius.pill,
        backgroundColor: pressed ? theme.colors.pressed : undefined,
      })}
    >
      <Icon name={icon} active={active} decorative />
    </Pressable>
  );
}

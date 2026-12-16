import { Platform, Pressable, type PressableProps, View } from "react-native";
import { Icon } from "../icons/Icon";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";

export type CheckboxProps = {
  /** What the person confirms, already translated. It is the whole target. */
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  testID?: string;
};

/**
 * A checkbox with its label as one target of at least 44 pt. The state
 * shows in the icon's shape, an empty or a ticked box, and screen readers
 * hear it as a checkbox with its state. It draws no box of its own behind
 * the row, so it stays one surface on a panel.
 */
export function Checkbox({ label, checked, onChange, testID }: CheckboxProps) {
  const theme = useTheme();
  const surface = useSurface();
  // react-native-web presses a pressable on Enter, but on Space only for
  // buttons, and Space is the key a checkbox answers to.
  const onKeyDown = (event: KeyEvent) => {
    const { key } = event.nativeEvent;
    if (key !== " " && key !== "Spacebar") return;
    event.preventDefault();
    onChange(!checked);
  };
  return (
    <Pressable
      testID={testID}
      role="checkbox"
      aria-checked={checked}
      aria-label={label}
      onPress={() => onChange(!checked)}
      {...(Platform.OS === "web" && { onKeyDown })}
      style={({ pressed }) => ({
        minHeight: theme.touch.min,
        flexDirection: "row",
        alignItems: "center",
        gap: theme.space.md,
        paddingVertical: theme.space.sm,
        paddingHorizontal: theme.space.sm,
        borderRadius: theme.radius.thumbnail,
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      <Icon name={checked ? "checked" : "checkbox"} decorative />
      <View style={{ flexShrink: 1 }}>
        <Text>{label}</Text>
      </View>
    </Pressable>
  );
}

type KeyEvent = Parameters<NonNullable<PressableProps["onKeyDown"]>>[0];

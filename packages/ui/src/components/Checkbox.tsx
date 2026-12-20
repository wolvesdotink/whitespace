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
  /**
   * Shows the state and takes no change, by press or by key. Screen
   * readers hear it as disabled, and it leaves the Tab order.
   */
  disabled?: boolean;
  testID?: string;
};

/**
 * A checkbox with its label as one target of at least 44 pt. The state
 * shows in the icon's shape, an empty or a ticked box, and screen readers
 * hear it as a checkbox with its state. It draws no box of its own behind
 * the row, so it stays one surface on a panel.
 */
export function Checkbox({ label, checked, onChange, disabled = false, testID }: CheckboxProps) {
  const theme = useTheme();
  const surface = useSurface();
  // A native checkbox toggles once per press of Space, also when the key is
  // held, and ignores Enter. react-native-web presses a pressable on Enter,
  // and on Space only for buttons. This runs in the capture phase, before its
  // press handling, which then never sees Enter.
  const onKeyDownCapture = (event: KeyEvent) => {
    const { key, repeat } = event.nativeEvent;
    if (key === "Enter") {
      // Stopped in the capture phase, Enter on the checkbox reaches only the
      // capture handlers of its React ancestors and DOM capture listeners on
      // the React root and above. No bubbling listener sees it, such as a
      // form's submit or a document's shortcut handler.
      event.stopPropagation();
      return;
    }
    if (key !== " " && key !== "Spacebar") return;
    event.preventDefault();
    if (repeat !== true) onChange(!checked);
  };
  return (
    <Pressable
      testID={testID}
      role="checkbox"
      aria-checked={checked}
      aria-label={label}
      aria-disabled={disabled}
      disabled={disabled}
      onPress={() => onChange(!checked)}
      {...(Platform.OS === "web" && !disabled && { onKeyDownCapture })}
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
        <Text tone={disabled ? "muted" : "default"}>{label}</Text>
      </View>
    </Pressable>
  );
}

type KeyEvent = Parameters<NonNullable<PressableProps["onKeyDownCapture"]>>[0];

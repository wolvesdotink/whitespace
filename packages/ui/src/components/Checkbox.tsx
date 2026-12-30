import { useId } from "react";
import { Platform, Pressable, type PressableProps, View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { IconTile } from "./LinkRow";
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
  /** What stands below the row and is heard after the label, already translated: one text, or several. */
  hint?: string | readonly string[];
  /** Draws it as a row of settings: this icon in a tile, then the label, and the box at the end. */
  icon?: IconName;
  testID?: string;
};

/**
 * A checkbox with its label as one target of at least 44 pt. The state
 * shows in the icon's shape, an empty or a ticked box, and screen readers
 * hear it as a checkbox with its state. It draws no box of its own behind
 * the row, so it stays one surface on a panel.
 */
export function Checkbox({
  label,
  checked,
  onChange,
  disabled = false,
  hint,
  icon,
  testID,
}: CheckboxProps) {
  const theme = useTheme();
  const surface = useSurface();
  const hintId = useId();
  const lines = typeof hint === "string" ? [hint] : (hint ?? []);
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
  const box = <Icon name={checked ? "checked" : "checkbox"} decorative />;
  const row = (
    <Pressable
      testID={testID}
      role="checkbox"
      aria-checked={checked}
      aria-label={label}
      aria-disabled={disabled}
      // React Native has no `aria-describedby`, and react-native-web ignores
      // the hint of iOS and Android.
      {...(lines.length > 0 &&
        (Platform.OS === "web"
          ? { "aria-describedby": hintId }
          : { accessibilityHint: lines.join("\n") }))}
      disabled={disabled}
      onPress={() => onChange(!checked)}
      {...(Platform.OS === "web" && !disabled && { onKeyDownCapture })}
      style={({ pressed }) => ({
        minHeight: theme.touch.min,
        flexDirection: "row",
        alignItems: "center",
        gap: theme.space.md,
        ...(icon === undefined && { padding: theme.space.sm }),
        borderRadius: theme.radius.thumbnail,
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      {icon === undefined ? box : <IconTile icon={icon} />}
      <View style={{ flexShrink: 1, ...(icon !== undefined && { flexGrow: 1 }) }}>
        <Text variant={icon === undefined ? "body" : "label"} tone={disabled ? "muted" : "default"}>
          {label}
        </Text>
      </View>
      {icon !== undefined && (
        // As wide as the button that ends the other rows.
        <View style={{ width: theme.touch.min, alignItems: "center" }}>{box}</View>
      )}
    </Pressable>
  );
  if (lines.length === 0) return row;
  return (
    <View style={{ gap: theme.space.sm }}>
      {row}
      <View nativeID={hintId} style={{ gap: theme.space.xs }}>
        {lines.map((line) => (
          <Text key={line} variant="caption" tone="muted">
            {line}
          </Text>
        ))}
      </View>
    </View>
  );
}

type KeyEvent = Parameters<NonNullable<PressableProps["onKeyDownCapture"]>>[0];

import { useId, useState } from "react";
import { Platform, TextInput, type TextInputProps, View } from "react-native";
import { Icon } from "../icons/Icon";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";

export type TextFieldProps = Pick<
  TextInputProps,
  | "autoCapitalize"
  | "autoComplete"
  | "autoCorrect"
  | "inputMode"
  | "onSubmitEditing"
  | "returnKeyType"
  | "spellCheck"
> & {
  /** What the field asks for, shown above it and read by screen readers. Already translated. */
  label: string;
  value: string;
  onChangeText: (text: string) => void;
  /** A sentence under the field that helps fill it in. */
  hint?: string;
  /**
   * What is wrong with the value, under the field. The field then gets a
   * stronger outline and the warning icon, so the error does not rest on
   * colour, which the monochrome UI does not have anyway.
   */
  error?: string;
  /** Several lines, for a bio or other running text. */
  multiline?: boolean;
  /** Turns the field off while a change is being saved. */
  disabled?: boolean;
  testID?: string;
};

/**
 * A labelled text input. It draws an outline and no fill, so on a panel it
 * stays one surface. The outline uses the surface's muted colour, which
 * meets 3:1 against the surface, and the foreground while the field has
 * focus or an error. The input grows with the system font size and, when
 * `multiline` is set, with its text: nothing caps its height.
 */
export function TextField({
  label,
  value,
  onChangeText,
  hint,
  error,
  multiline = false,
  disabled = false,
  testID,
  ...input
}: TextFieldProps) {
  const theme = useTheme();
  const surface = useSurface();
  const [focused, setFocused] = useState(false);
  const strong = focused || error !== undefined;
  // Screen readers hear the label as the name, then the error and the hint.
  // On the web the input points at both with `aria-describedby`, because
  // react-native-web drops `accessibilityHint`. Native platforms read
  // `accessibilityHint`, which does not reach the web.
  const id = useId();
  const errorId = `${id}-error`;
  const hintId = `${id}-hint`;
  const described = [error, hint].filter((part) => part !== undefined).join(" ");
  const describedBy = [error !== undefined && errorId, hint !== undefined && hintId]
    .filter((part) => part !== false)
    .join(" ");
  const description =
    Platform.OS === "web"
      ? describedBy === ""
        ? {}
        : // React Native's types do not list the attribute; react-native-web passes it on.
          ({ "aria-describedby": describedBy } as object)
      : described === ""
        ? {}
        : { accessibilityHint: described };
  return (
    <View style={{ gap: theme.space.xs }}>
      <Text variant="label">{label}</Text>
      <TextInput
        {...input}
        testID={testID}
        aria-label={label}
        {...description}
        aria-invalid={error !== undefined}
        aria-disabled={disabled}
        editable={!disabled}
        value={value}
        onChangeText={onChangeText}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        multiline={multiline}
        placeholderTextColor={surface.muted}
        cursorColor={surface.foreground}
        selectionColor={surface.muted}
        style={{
          ...theme.typeScale.body,
          fontFamily: theme.fontFamily,
          color: disabled ? surface.muted : surface.foreground,
          minHeight: multiline ? theme.touch.min * 2 : theme.touch.min,
          paddingHorizontal: theme.space.lg,
          paddingVertical: theme.space.md,
          borderRadius: theme.radius.thumbnail,
          borderWidth: strong ? theme.borderWidth.thin * 2 : theme.borderWidth.thin,
          borderColor: strong ? surface.foreground : surface.muted,
          textAlignVertical: multiline ? "top" : "center",
          // The border grows by one point on focus and on an error. The
          // margin shrinks by the same, so the text does not move.
          margin: strong ? 0 : theme.borderWidth.thin,
        }}
      />
      {error !== undefined && (
        <View style={{ flexDirection: "row", gap: theme.space.xs, alignItems: "flex-start" }}>
          <Icon name="warning" size="small" decorative />
          <View style={{ flexShrink: 1 }}>
            <Text variant="caption" role="alert" nativeID={errorId}>
              {error}
            </Text>
          </View>
        </View>
      )}
      {hint !== undefined && (
        <Text variant="caption" tone="muted" nativeID={hintId}>
          {hint}
        </Text>
      )}
    </View>
  );
}

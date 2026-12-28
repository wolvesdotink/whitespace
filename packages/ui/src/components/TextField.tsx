import { type ComponentRef, type Ref, useId, useState } from "react";
import { Platform, TextInput, type TextInputProps, View } from "react-native";
import { Icon } from "../icons/Icon";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";

export type TextFieldProps = Pick<
  TextInputProps,
  | "autoCapitalize"
  | "autoComplete"
  | "blurOnSubmit"
  | "autoCorrect"
  | "inputMode"
  | "keyboardType"
  | "onSubmitEditing"
  | "returnKeyType"
  | "rows"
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
  /** Another value says the same `error` anew, as after the same mistake twice. */
  errorKey?: number;
  /** Several lines, for a bio or other running text. */
  multiline?: boolean;
  /** Turns the field off while a change is being saved. */
  disabled?: boolean;
  testID?: string;
  /** The input, for a screen that moves focus to it. */
  ref?: Ref<ComponentRef<typeof TextInput>>;
};

type AutoComplete = NonNullable<TextInputProps["autoComplete"]>;

/**
 * Android's autofill hints that are no token of the web's `autocomplete`
 * attribute, and the web's token for each. react-native-web writes the prop
 * into the attribute as it is, where an Android hint is invalid. Hints with
 * no token here, such as `gender`, have none in React Native's list.
 */
const WEB_AUTOCOMPLETE: Partial<Record<AutoComplete, AutoComplete>> = {
  "username-new": "username",
  "password-new": "new-password",
  "name-family": "family-name",
  "name-given": "given-name",
  "name-middle": "additional-name",
  "name-prefix": "honorific-prefix",
  "name-suffix": "honorific-suffix",
  "sms-otp": "one-time-code",
  "tel-device": "tel",
};

/** The `autoComplete` a platform understands: on the web, the web's token for an Android hint. */
export function autoCompleteFor(platform: string, hint: AutoComplete): AutoComplete {
  return platform === "web" ? (WEB_AUTOCOMPLETE[hint] ?? hint) : hint;
}

/**
 * How many lines a field shows before its text scrolls inside it: about 270
 * pt, which a 667 pt phone still shows between its keyboard and its top.
 */
const MOST_LINES = 10;

/**
 * A labelled text input. It draws an outline and no fill, so on a panel it
 * stays one surface. The outline uses the surface's muted colour, which
 * meets 3:1 against the surface, and the foreground while the field has
 * focus or an error. The input grows with the system font size and, when
 * `multiline` is set, with its text up to `MOST_LINES`. The native inputs
 * grow by themselves; a browser's does with `field-sizing`.
 */
export function TextField({
  label,
  value,
  onChangeText,
  hint,
  error,
  errorKey,
  multiline = false,
  disabled = false,
  testID,
  autoComplete,
  ref,
  ...input
}: TextFieldProps) {
  const theme = useTheme();
  const surface = useSurface();
  const [focused, setFocused] = useState(false);
  const strong = focused || error !== undefined;
  // The border grows by one point on focus and on an error. The margin shrinks
  // by the same, and the limits of the height grow with both borders. So
  // neither the text nor what stands around the field moves, also under the
  // finger that takes the focus away.
  const grown = strong ? theme.borderWidth.thin * 2 : 0;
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
        : { "aria-describedby": describedBy }
      : described === ""
        ? {}
        : { accessibilityHint: described };
  return (
    <View style={{ gap: theme.space.xs }}>
      <Text variant="label">{label}</Text>
      <TextInput
        {...input}
        ref={ref}
        {...(autoComplete !== undefined && {
          autoComplete: autoCompleteFor(Platform.OS, autoComplete),
        })}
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
          minHeight: (multiline ? theme.touch.min * 2 : theme.touch.min) + grown,
          ...(multiline && {
            maxHeight: theme.typeScale.body.lineHeight * MOST_LINES + theme.space.md * 2 + grown,
          }),
          ...(multiline && Platform.OS === "web" && { fieldSizing: "content" }),
          paddingHorizontal: theme.space.lg,
          paddingVertical: theme.space.md,
          borderRadius: theme.radius.thumbnail,
          borderWidth: theme.borderWidth.thin + grown / 2,
          borderColor: strong ? surface.foreground : surface.muted,
          textAlignVertical: multiline ? "top" : "center",
          margin: theme.borderWidth.thin - grown / 2,
        }}
      />
      {error !== undefined && (
        <View style={{ flexDirection: "row", gap: theme.space.xs, alignItems: "flex-start" }}>
          <Icon name="warning" size="small" decorative />
          <View style={{ flexShrink: 1 }}>
            <Text key={errorKey} variant="caption" role="alert" nativeID={errorId}>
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

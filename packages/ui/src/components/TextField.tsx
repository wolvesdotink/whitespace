import { type ComponentRef, type ReactNode, type Ref, useId, useState } from "react";
import { Platform, TextInput, type TextInputProps, useWindowDimensions, View } from "react-native";
import { Icon } from "../icons/Icon";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { Text } from "./Text";
import { textPostLayout } from "./TextCard";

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
  /** A control beside the end of the field, such as the button that searches. */
  end?: ReactNode;
  /**
   * One filled capsule with `end` inside it, for the one field of a screen
   * whose button says what it does, such as a message, a comment or a search.
   * The label stands in the empty field, and is its name for screen readers
   * throughout. A field of a form keeps its label above it.
   */
  capsule?: boolean;
  /**
   * The words as they will stand once published: no box, and the type a text
   * post of this length gets. For the one text a screen is there to write, on
   * a panel of its own. The label stands in the empty field, as in a capsule.
   */
  page?: boolean;
  /** Hears that the person begins to write, for help that shows only then. */
  onFocus?: () => void;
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

/** The least lines of a page, how much of the window it fills before it scrolls, and how far its line stands from the words. */
const PAGE = { lines: 3, windowShare: 0.5, gap: 10 } as const;

/** The same of a capsule, which stands over what the person answers. */
const CAPSULE = { lines: 5, windowShare: 0.3 } as const;

/**
 * A labelled text input. It draws an outline, and no fill on a panel, so
 * there it stays one surface. On the frame it takes the fill of a control. The outline uses the surface's muted colour, which
 * meets 3:1 against the surface, and the foreground while the field has
 * focus or an error. The input grows with the system font size and, when
 * `multiline` is set, with its text up to `MOST_LINES`. The native inputs
 * grow by themselves; a browser's does with `field-sizing`.
 *
 * A `capsule` begins as one line, has an outline only while it has focus,
 * and is known by its placeholder and by the button in it. A `page` has
 * no outline: a line at its start shows the focus, and the warning an error.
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
  end,
  capsule = false,
  page = false,
  onFocus,
  testID,
  autoComplete,
  ref,
  ...native
}: TextFieldProps) {
  const theme = useTheme();
  const surface = useSurface();
  const window = useWindowDimensions();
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
  const grows = multiline && Platform.OS === "web" && { fieldSizing: "content" };
  // A browser draws its own ring, whatever the width, until the outline has another style.
  const bare = { outlineStyle: "solid", outlineWidth: 0 } as const;
  const { lineHeight } = theme.typeScale.body;
  const inCapsule = {
    ...grows,
    minHeight: theme.touch.control,
    ...(multiline && {
      maxHeight: Math.max(
        theme.touch.control,
        Math.min(
          lineHeight * window.fontScale * CAPSULE.lines + theme.space.md * 2,
          window.height * CAPSULE.windowShare,
        ),
      ),
    }),
    paddingStart: theme.space.lg,
    paddingEnd: theme.space.sm,
    paddingVertical: theme.space.md,
    borderRadius: theme.radius.field,
    // What is around the input shows the focus.
    ...bare,
    textAlignVertical: "center",
  } as const;
  const alone = {
    ...grows,
    minHeight: (multiline ? theme.touch.min * 2 : theme.touch.control) + grown,
    ...(multiline && { maxHeight: lineHeight * MOST_LINES + theme.space.md * 2 + grown }),
    paddingHorizontal: theme.space.lg,
    paddingVertical: theme.space.md,
    borderRadius: theme.radius.field,
    borderWidth: theme.borderWidth.thin + grown / 2,
    borderColor: strong ? surface.foreground : surface.muted,
    textAlignVertical: multiline ? "top" : "center",
    margin: theme.borderWidth.thin - grown / 2,
    backgroundColor: surface.surface === "frame" ? surface.control : undefined,
  } as const;
  const type = theme.typeScale[page && textPostLayout(value) === "display" ? "display" : "body"];
  const asPage = {
    ...grows,
    minHeight: theme.typeScale.display.lineHeight * PAGE.lines,
    maxHeight: Math.max(theme.touch.control, window.height * PAGE.windowShare),
    padding: 0,
    ...bare,
    textAlignVertical: "top",
  } as const;
  const labelled = !capsule && !page;
  const input = (
    <TextInput
      {...native}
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
      onFocus={() => {
        setFocused(true);
        onFocus?.();
      }}
      onBlur={() => setFocused(false)}
      multiline={multiline}
      {...(!labelled && { placeholder: label })}
      placeholderTextColor={surface.muted}
      cursorColor={surface.foreground}
      selectionColor={surface.muted}
      style={{
        ...type,
        fontFamily: theme.fontFamily,
        color: disabled ? surface.muted : surface.foreground,
        ...(capsule ? inCapsule : page ? asPage : alone),
      }}
    />
  );
  return (
    <View style={{ gap: theme.space.xs }}>
      {labelled && <Text variant="label">{label}</Text>}
      {capsule ? (
        <View
          style={{
            flexDirection: "row",
            alignItems: multiline ? "flex-end" : "center",
            padding: theme.space.xs - theme.borderWidth.thin,
            borderRadius: theme.radius.card,
            borderWidth: theme.borderWidth.thin,
            borderColor: focused ? surface.foreground : "transparent",
            backgroundColor: surface.control,
          }}
        >
          <View style={{ flex: 1, minWidth: 0 }}>{input}</View>
          {end}
        </View>
      ) : page ? (
        <View
          style={{
            borderStartWidth: theme.borderWidth.thin * 2,
            borderColor: focused ? surface.foreground : "transparent",
            // The words stay in line with what is under them.
            paddingStart: PAGE.gap,
            marginStart: -PAGE.gap - theme.borderWidth.thin * 2,
          }}
        >
          {input}
        </View>
      ) : end === undefined ? (
        input
      ) : (
        <View
          style={{
            flexDirection: "row",
            alignItems: multiline ? "flex-end" : "center",
            gap: theme.space.sm,
          }}
        >
          <View style={{ flex: 1, minWidth: 0 }}>{input}</View>
          {end}
        </View>
      )}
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

import { PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { languageName } from "./rules";

/**
 * The language a text is published in, and the choices to change it: the
 * device's languages, then "Not stated". Choosing one closes the choices
 * and gives focus back to "Change language", which opened them. On the
 * web, Escape closes them too. `buttonRef` and `blockRef` hand the button
 * and the whole block to a screen that moves focus itself.
 */
export function LanguageChoice({
  language,
  offered,
  editable,
  why,
  onChoose,
  buttonRef,
  blockRef,
}: {
  language: string | null;
  offered: readonly string[];
  editable: boolean;
  /** Why the language matters, in words for the screen it is on. */
  why: string;
  onChoose: (language: string | null) => void;
  buttonRef?: (view: FocusTarget | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [choosing, setChoosing] = useState(false);
  const button = useRef<FocusTarget | null>(null);
  const block = useRef<FocusTarget | null>(null);
  const close = useCallback(() => {
    setChoosing(false);
    focus(button.current);
  }, []);
  useEffect(() => {
    const element = webElement(block.current);
    if (!choosing || element === null) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      close();
    };
    element.addEventListener("keydown", onKey);
    return () => element.removeEventListener("keydown", onKey);
  }, [choosing, close]);
  const nameOf = (choice: string | null) =>
    choice === null
      ? intl.formatMessage({ id: "compose.languageNone" })
      : languageName(choice, intl.locale);

  return (
    <View
      ref={(view) => {
        block.current = view;
        blockRef?.(view);
      }}
      style={{ gap: theme.space.sm }}
    >
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          flexWrap: "wrap",
          gap: theme.space.sm,
        }}
      >
        <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
          <Text tone="muted">
            {intl.formatMessage({ id: "compose.language" }, { language: nameOf(language) })}
          </Text>
        </View>
        {editable && (
          <PillButton
            ref={(view) => {
              button.current = view;
              buttonRef?.(view);
            }}
            label={intl.formatMessage({ id: "compose.changeLanguage" })}
            expanded={choosing}
            onPress={() => setChoosing((open) => !open)}
          />
        )}
      </View>
      {choosing && editable && (
        <View
          testID="compose-languages"
          style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
        >
          {[...offered, null].map((choice) => (
            <PillButton
              key={choice ?? "none"}
              label={nameOf(choice)}
              onPress={() => {
                onChoose(choice);
                close();
              }}
            />
          ))}
        </View>
      )}
      <Text variant="caption" tone="muted">
        {why}
      </Text>
    </View>
  );
}

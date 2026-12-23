import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { Choice } from "../components/Choice";
import type { FocusTarget } from "../components/focus";
import { languageName } from "./rules";

/**
 * The language a text is published in, and the choices to change it: the
 * device's languages, then "Not stated".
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
  const nameOf = (choice: string | null) =>
    choice === null
      ? intl.formatMessage({ id: "compose.languageNone" })
      : languageName(choice, intl.locale);
  return (
    <Choice
      chosen={intl.formatMessage({ id: "compose.language" }, { language: nameOf(language) })}
      change={intl.formatMessage({ id: "compose.changeLanguage" })}
      choices={[...offered, null].map((key) => ({ key, label: nameOf(key) }))}
      editable={editable}
      onChoose={onChoose}
      testID="compose-languages"
      {...(buttonRef !== undefined && { buttonRef })}
      {...(blockRef !== undefined && { blockRef })}
    >
      <Text variant="caption" tone="muted">
        {why}
      </Text>
    </Choice>
  );
}

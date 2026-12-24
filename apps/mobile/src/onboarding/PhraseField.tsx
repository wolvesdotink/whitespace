import { TextField, type TextFieldProps } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { Platform } from "react-native";
import { useHiddenInSwitcher } from "./switcher";

/**
 * Where a person types their recovery phrase. It asks the browser and the
 * keyboard not to remember, correct, check or fill it: a spelling service
 * would get the words. The screen keeps the text only while it is open.
 * Android's keyboards still suggest and learn words after all that, but not
 * in a field of the kind that shows a password.
 */
export function PhraseField({
  label,
  ...props
}: Pick<TextFieldProps, "value" | "onChangeText" | "error" | "errorKey" | "disabled" | "ref"> & {
  /** Which words, where a page asks for two phrases. */
  label?: string;
}) {
  const intl = useIntl();
  useHiddenInSwitcher();
  return (
    <TextField
      {...props}
      testID="phrase"
      label={label ?? intl.formatMessage({ id: "phrase.field" })}
      hint={intl.formatMessage({ id: "phrase.hint" })}
      multiline
      // All 24 words show at 360 wide, to compare with the note.
      rows={7}
      autoCapitalize="none"
      autoComplete="off"
      autoCorrect={false}
      spellCheck={false}
      {...(Platform.OS === "android" && { keyboardType: "visible-password" })}
    />
  );
}

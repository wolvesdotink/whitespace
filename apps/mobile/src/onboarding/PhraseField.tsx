import { TextField, type TextFieldProps } from "@whitespace/ui";
import { useIntl } from "react-intl";

/**
 * Where a person types their recovery phrase. It asks the browser and the
 * keyboard not to remember, correct, check or fill it: a spelling service
 * would get the words. The screen keeps the text only while it is open.
 */
export function PhraseField(
  props: Pick<TextFieldProps, "value" | "onChangeText" | "error" | "disabled" | "ref">,
) {
  const intl = useIntl();
  return (
    <TextField
      {...props}
      testID="phrase"
      label={intl.formatMessage({ id: "phrase.field" })}
      hint={intl.formatMessage({ id: "phrase.hint" })}
      multiline
      // All 24 words show at 360 wide, to compare with the note.
      rows={7}
      autoCapitalize="none"
      autoComplete="off"
      autoCorrect={false}
      spellCheck={false}
    />
  );
}

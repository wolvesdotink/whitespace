import { TextField } from "@whitespace/ui";
import { useIntl } from "react-intl";
import type { PageKind } from "../session/problems";
import type { NameWords } from "./api";
import { type Change, DESCRIPTION_REFUSALS, NAME_REFUSALS, useRefusedField } from "./useChange";

/**
 * The fields for the name and the description of an organisation or a
 * project. The hub alone checks them; its refusal shows under the field.
 */
export function WordsFields({
  kind,
  words,
  setWords,
  change,
  locked = false,
}: {
  kind: PageKind;
  words: NameWords;
  setWords: (words: NameWords) => void;
  change: Change;
  /** Whether the fields stay closed, also between two requests. */
  locked?: boolean;
}) {
  const intl = useIntl();
  const name = useRefusedField(change, NAME_REFUSALS);
  const description = useRefusedField(change, DESCRIPTION_REFUSALS);
  return (
    <>
      <TextField
        {...name}
        testID={`${kind}-name`}
        label={intl.formatMessage({ id: "newOrganisation.name" })}
        hint={intl.formatMessage({ id: "newOrganisation.nameHint" })}
        value={words.name}
        onChangeText={(text) => setWords({ ...words, name: text })}
        autoComplete="off"
        disabled={change.busy || locked}
      />
      <TextField
        {...description}
        testID={`${kind}-description`}
        label={intl.formatMessage({ id: "newOrganisation.description" })}
        hint={intl.formatMessage({ id: "newOrganisation.descriptionHint" })}
        value={words.description}
        onChangeText={(text) => setWords({ ...words, description: text })}
        multiline
        disabled={change.busy || locked}
      />
    </>
  );
}

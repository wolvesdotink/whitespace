import type { MessageId } from "@whitespace/i18n";
import { PillButton, TextField } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { typedMatches } from "../account/DeleteScreen";
import { isolate } from "../i18n/isolate";
import { Confirm, type ConfirmProps, useConfirmation } from "../onboarding/Confirm";
import type { Change } from "./useChange";

/** A button of the action bar that asks before it acts. */
export type AskedAction = {
  readonly label: MessageId;
  /** Takes the name of what the action is about. */
  readonly question: MessageId;
  /** One more sentence for the question, which takes the name as `from`, or null. */
  readonly further?: () => Promise<MessageId | null>;
  /** Where the question only says what comes first: the button that goes there, and closes it. */
  readonly goTo?: MessageId;
  /** For what nobody can undo: the action waits until the person typed the name. */
  readonly typeName?: true;
  readonly act: () => unknown;
};

/** The buttons, each with its question in its place, one question at a time. */
export function AskedActions({
  change: { failed, busy },
  name,
  actions,
}: {
  change: Change;
  name: string;
  actions: readonly AskedAction[];
}) {
  const intl = useIntl();
  const [asked, setAsked] = useState<MessageId | null>(null);
  const { confirming, askAfter, further, cancel, trigger } = useConfirmation(failed);
  const values = { name: isolate(name), from: isolate(name) };
  return actions.map(({ label, question, further: read, goTo, typeName, act }) =>
    confirming && asked === question ? (
      <Question
        key={question}
        nameToType={typeName ? name : null}
        question={(further === null ? [question] : [question, further])
          .map((id) => intl.formatMessage({ id }, values))
          .join(" ")}
        confirmLabel={intl.formatMessage({ id: goTo ?? label })}
        cancelLabel={intl.formatMessage({ id: "common.cancel" })}
        onConfirm={() => {
          if (goTo !== undefined) setAsked(null);
          void act();
        }}
        onCancel={cancel}
        busy={busy}
      />
    ) : (
      <PillButton
        key={question}
        ref={asked === question ? trigger : null}
        label={intl.formatMessage({ id: label })}
        onPress={() => {
          setAsked(question);
          void askAfter(read);
        }}
        disabled={busy}
      />
    ),
  );
}

/** A question, which for `nameToType` has a field for it and no way on before it is typed. */
function Question({
  nameToType,
  ...asked
}: Omit<ConfirmProps, "gate"> & { nameToType: string | null }) {
  const intl = useIntl();
  const [typed, setTyped] = useState("");
  if (nameToType === null) return <Confirm {...asked} />;
  const field = (
    <TextField
      testID="type-name"
      label={intl.formatMessage({ id: "organisation.typeName" }, { name: isolate(nameToType) })}
      value={typed}
      onChangeText={setTyped}
      autoCapitalize="none"
      autoComplete="off"
      autoCorrect={false}
      spellCheck={false}
      // Enter deletes nothing: only the button does. The field keeps the focus.
      blurOnSubmit={false}
      disabled={asked.busy ?? false}
    />
  );
  return <Confirm {...asked} gate={{ field, ready: typedMatches(typed, nameToType, false) }} />;
}

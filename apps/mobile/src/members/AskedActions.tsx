import type { MessageId } from "@whitespace/i18n";
import { PillButton } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Change } from "./useChange";

/** A button of the action bar that asks before it acts. */
export type AskedAction = {
  readonly label: MessageId;
  /** Takes the name of what the action is about. */
  readonly question: MessageId;
  /** Where the question only says what comes first: the button that goes there, and closes it. */
  readonly goTo?: MessageId;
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
  const { confirming, ask, cancel, trigger } = useConfirmation(failed);
  return actions.map(({ label, question, goTo, act }) =>
    confirming && asked === question ? (
      <Confirm
        key={question}
        question={intl.formatMessage({ id: question }, { name: isolate(name) })}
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
          ask();
        }}
        disabled={busy}
      />
    ),
  );
}

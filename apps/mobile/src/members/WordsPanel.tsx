import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { useConfirmation } from "../onboarding/Confirm";
import type { Outcome } from "../session/controller";
import { type PageKind, pageRefusal } from "../session/problems";
import type { Words } from "./api";
import { FormButtons, Warning } from "./form";
import { type Change, useEntered } from "./useChange";
import { WordsFields } from "./WordsFields";

/** Where the name and the description that stand above it are changed. */
export function WordsPanel<P extends Words>({
  kind,
  page,
  warning,
  change,
  send,
  saved,
}: {
  kind: PageKind;
  page: P;
  /** Who will see the new words. */
  warning: MessageId;
  change: Change;
  send: (words: Words, replaced: Words) => Promise<Outcome<P>>;
  /** Shows what the change made of the page. */
  saved: (page: P) => void;
}) {
  const intl = useIntl();
  // The form takes the place of its button, as a question does.
  const { confirming: editing, ask, cancel, trigger } = useConfirmation();
  const [words, setWords] = useEntered<Words>(change, page);
  const [replaced, setReplaced] = useState<Words>(page);
  useUnloadGuard(
    editing && (words.name !== replaced.name || words.description !== replaced.description),
  );
  if (!editing) {
    const open = () => {
      setWords(page);
      setReplaced(page);
      ask();
    };
    const label = intl.formatMessage({ id: "organisation.changeWords" });
    return <PillButton ref={trigger} label={label} onPress={open} disabled={change.busy} />;
  }
  // The form replaces what it opened with, or what the page shows since the
  // person was told that somebody changed it.
  const told = change.failed !== null && pageRefusal(change.failed.problem) === "words_changed";
  const old = told ? page : replaced;
  const save = () => {
    setReplaced(old);
    return change.run(
      () => send(words, old),
      (now) => {
        saved(now);
        cancel();
      },
    );
  };
  return (
    <Panel gap="lg" testID={`${kind}-words`}>
      <Warning testID="words-warning" id={warning} />
      <WordsFields
        kind={kind}
        words={words}
        setWords={(next) => {
          setReplaced(old);
          setWords(next);
        }}
        change={change}
      />
      <FormButtons
        label={intl.formatMessage({ id: "organisation.saveWords" })}
        send={() => void save()}
        change={change}
        cancel={cancel}
      />
    </Panel>
  );
}

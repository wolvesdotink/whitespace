import { Panel, PillButton } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import type { Words } from "../members/api";
import { WordsFields } from "../members/WordsFields";
import { useConfirmation } from "../onboarding/Confirm";
import { storesFor } from "../state/accountStores";
import { FormButtons, type PartProps, Warning } from "./PublicPart";

/** Where an owner changes the name and the description that stand above it. */
export function WordsPanel({ api, page, change, edit }: PartProps) {
  const intl = useIntl();
  const { announcer, organisations } = storesFor(api);
  // The form takes the place of its button, as a question does.
  const { confirming: editing, ask, cancel, trigger } = useConfirmation();
  const [words, setWords] = useState<Words>(page);
  if (!editing) {
    const open = () => {
      setWords(page);
      ask();
    };
    const label = intl.formatMessage({ id: "organisation.changeWords" });
    return <PillButton ref={trigger} label={label} onPress={open} disabled={change.busy} />;
  }
  const save = () =>
    change.run(
      () => api.organisations.setWords(page.id, words),
      (saved) => {
        edit(() => saved);
        organisations.update(page.id, () => saved);
        cancel();
        announcer.say("organisation.wordsSaved");
      },
    );
  return (
    <Panel gap="lg" testID="organisation-words">
      <Warning
        testID="words-warning"
        id={page.verifiedAt === null ? "organisation.wordsShowMembers" : "organisation.wordsShow"}
      />
      <WordsFields kind="organisation" words={words} setWords={setWords} change={change} />
      <FormButtons
        label={intl.formatMessage({ id: "organisation.saveWords" })}
        send={() => void save()}
        change={change}
        cancel={cancel}
      />
    </Panel>
  );
}

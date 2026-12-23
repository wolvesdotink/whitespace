import { Panel, PillButton } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { useUnloadGuard } from "../compose/UnloadGuard";
import type { Words } from "../members/api";
import { WordsFields } from "../members/WordsFields";
import { useConfirmation } from "../onboarding/Confirm";
import { pageRefusal } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { isPublic } from "./api";
import { FormButtons, type PartProps, Warning } from "./PublicPart";

/** Where an owner changes the name and the description that stand above it. */
export function WordsPanel({ api, page, change, edit }: PartProps) {
  const intl = useIntl();
  const { announcer, organisations } = storesFor(api);
  // The form takes the place of its button, as a question does.
  const { confirming: editing, ask, cancel, trigger } = useConfirmation();
  const [words, setWords] = useState<Words>(page);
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
  const save = () => {
    const old = told ? page : replaced;
    setReplaced(old);
    return change.run(
      () => api.organisations.setWords(page.id, words, old),
      (saved) => {
        edit(() => saved);
        organisations.update(page.id, () => saved);
        cancel();
        announcer.say("organisation.wordsSaved");
      },
    );
  };
  return (
    <Panel gap="lg" testID="organisation-words">
      <Warning
        testID="words-warning"
        id={isPublic(page) ? "organisation.wordsShow" : "organisation.wordsShowMembers"}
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

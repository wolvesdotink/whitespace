import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { useUnloadGuard } from "../compose/UnloadGuard";
import { useConfirmation } from "../onboarding/Confirm";
import { LinksField, linesOf, linksFrom } from "../page/links";
import type { Outcome } from "../session/controller";
import { type PageKind, pageRefusal } from "../session/problems";
import type { NameWords, Words } from "./api";
import { FormButtons, Warning } from "./form";
import { type Change, LINKS_REFUSALS, useEntered, useRefusedField } from "./useChange";
import { WordsFields } from "./WordsFields";

/** The words in the form: the links as they stand in their field. */
type Typed = NameWords & { readonly links: string };
const typedOf = ({ name, description, links }: Words): Typed => ({
  name,
  description,
  links: linesOf(links),
});

/** Where the name, the description and the links that stand above it are changed. */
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
  const [typed, setTyped] = useEntered(change, typedOf(page));
  const [replaced, setReplaced] = useState<Words>(page);
  const links = useRefusedField(change, LINKS_REFUSALS);
  const before = typedOf(replaced);
  useUnloadGuard(
    editing &&
      (typed.name !== before.name ||
        typed.description !== before.description ||
        typed.links !== before.links),
  );
  if (!editing) {
    const open = () => {
      setTyped(typedOf(page));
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
      () => send({ ...typed, links: linksFrom(typed.links) }, old),
      (now) => {
        saved(now);
        cancel();
      },
    );
  };
  const enter = (next: Partial<Typed>) => {
    setReplaced(old);
    setTyped({ ...typed, ...next });
  };
  return (
    <Panel gap="lg" testID={`${kind}-words`}>
      <Warning testID="words-warning" id={warning} />
      <WordsFields kind={kind} words={typed} setWords={enter} change={change} />
      <LinksField
        {...links}
        testID={`${kind}-links`}
        value={typed.links}
        onChangeText={(lines) => enter({ links: lines })}
        disabled={change.busy}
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

import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import type { ReplacementStore, Settled } from "./replacement";

/** Which paper counts, and the one thing to do now. */
const SENTENCES = {
  replaced: ["replace.replaced", "replace.replacedHelp", "replace.done"],
  expired: ["replace.expired", "replace.expiredHelp", "replace.again"],
  elsewhere: ["replace.elsewhere", "replace.elsewhereHelp", "devices.dismiss"],
  other_window: ["replace.otherWindow", "replace.otherWindowHelp", "devices.dismiss"],
  waiting: ["replace.waiting", "replace.waitingHelp", "common.tryAgain"],
  refused: ["replace.waiting", "replace.refusedHelp", "replace.typeAgain"],
} as const satisfies Record<string, readonly [MessageId, MessageId, MessageId]>;

/**
 * What became of the replacement that this device sent, on every screen
 * until the person read it. `start` opens the steps again.
 */
export function ReplacementOutcome({
  said,
  store,
  start,
}: {
  said: Settled;
  store: ReplacementStore;
  start: () => void;
}) {
  const intl = useIntl();
  const [busy, setBusy] = useState(false);
  const refused = said.kind === "waiting" && said.refused;
  const [title, help, next] = SENTENCES[refused ? "refused" : said.kind];
  const press = async () => {
    if (said.kind !== "waiting") store.dismiss();
    if (refused || said.kind === "expired") start();
    if (refused || said.kind !== "waiting" || busy) return;
    setBusy(true);
    await store.look();
    setBusy(false);
  };
  return (
    <>
      <Text role="alert" variant="label">
        {intl.formatMessage({ id: title })}
      </Text>
      <Text>{intl.formatMessage({ id: help })}</Text>
      {said.kind === "waiting" && said.problem !== null && <ProblemNotice problem={said.problem} />}
      <PillButton
        label={intl.formatMessage({ id: busy ? "replace.asking" : next })}
        onPress={() => void press()}
      />
    </>
  );
}

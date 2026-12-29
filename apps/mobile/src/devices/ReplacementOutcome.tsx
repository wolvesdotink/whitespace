import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { AddressUnread } from "../email/AddressUnread";
import type { AccountApi } from "../session/controller";
import { Reseal } from "./Reseal";
import type { ReplacementStore, Settled } from "./replacement";

type Sentences = Record<Settled["kind"], readonly [MessageId, MessageId, MessageId]>;

/** Which paper counts, and the one thing to do now. */
const SENTENCES = {
  replaced: ["replace.replaced", "replace.replacedHelp", "replace.done"],
  expired: ["replace.expired", "replace.expiredHelp", "replace.again"],
  elsewhere: ["replace.elsewhere", "replace.elsewhereHelp", "devices.dismiss"],
  other_window: ["replace.otherWindow", "replace.otherWindowHelp", "devices.dismiss"],
  waiting: ["replace.waiting", "replace.waitingHelp", "common.tryAgain"],
  refused: ["replace.waiting", "replace.refusedHelp", "replace.typeAgain"],
} as const satisfies Sentences;

/** The same for a key that came with no words. */
const BY_PASSKEY = {
  replaced: ["replace.replacedPasskey", "replace.replacedPasskeyHelp", "replace.done"],
  expired: ["replace.expiredPasskey", "replace.expiredPasskeyHelp", "replace.again"],
  elsewhere: SENTENCES.elsewhere,
  other_window: ["replace.otherWindow", "replace.otherWindowPasskeyHelp", "devices.dismiss"],
  waiting: ["replace.waitingPasskey", "replace.waitingPasskeyHelp", "common.tryAgain"],
  refused: ["replace.waitingPasskey", "replace.refusedPasskeyHelp", "replace.chooseAgain"],
} as const satisfies Sentences;

/**
 * What became of the replacement that this device sent, on every screen
 * until the person read it. `start` opens the steps again.
 */
export function ReplacementOutcome({
  api,
  said,
  store,
  start,
}: {
  api: AccountApi;
  said: Settled;
  store: ReplacementStore;
  start: () => void;
}) {
  const intl = useIntl();
  const [busy, setBusy] = useState(false);
  const byPasskey = said.byPasskey === true;
  const [title, help, next] = (byPasskey ? BY_PASSKEY : SENTENCES)[said.kind];
  const behind = said.kind === "replaced" && said.behind === true;
  const press = async () => {
    if (said.kind !== "waiting") {
      if (said.kind !== "refused") store.dismiss();
      if (said.kind === "refused" || said.kind === "expired") start();
      return;
    }
    if (busy) return;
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
      {behind && <Text>{intl.formatMessage({ id: "replace.behind" })}</Text>}
      {behind && <Reseal api={api} held={store.held} act={store.reseal} />}
      {said.kind === "replaced" && said.addressUnread && <AddressUnread api={api} />}
      {said.kind === "waiting" && said.problem !== null && <ProblemNotice problem={said.problem} />}
      <PillButton
        label={intl.formatMessage({ id: busy ? "replace.asking" : next })}
        onPress={() => void press()}
      />
    </>
  );
}

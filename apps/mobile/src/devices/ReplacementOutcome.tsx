import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { MESSAGE_BACKUP_PATH } from "../messages/routes";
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
  const [resealing, setResealing] = useState(false);
  const [left, setLeft] = useState<Awaited<ReturnType<ReplacementStore["reseal"]>>>(null);
  const { navigate } = useRouter();
  const byPasskey = said.byPasskey === true;
  const [title, help, next] = (byPasskey ? BY_PASSKEY : SENTENCES)[said.kind];
  const behind = said.kind === "replaced" && said.behind === true;
  const reseal = async () => {
    if (resealing) return;
    setResealing(true);
    setLeft(null);
    const answer = await store.reseal();
    setResealing(false);
    setLeft(answer);
    // The page of the backup asks for both.
    if (answer === "no_words") navigate(MESSAGE_BACKUP_PATH);
  };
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
      <Text>
        {intl.formatMessage({
          id: behind ? (byPasskey ? "replace.behindPasskeyHelp" : "replace.behindHelp") : help,
        })}
      </Text>
      {behind && left === "behind" && (
        <Text role="alert">{intl.formatMessage({ id: "replace.stillBehind" })}</Text>
      )}
      {behind && left !== null && typeof left === "object" && <ProblemNotice problem={left} />}
      {/* The key that went is gone with it, so there is nothing to try again with. */}
      {behind && !byPasskey && (
        <PillButton
          label={intl.formatMessage({ id: resealing ? "replace.resealing" : "replace.reseal" })}
          onPress={() => void reseal()}
        />
      )}
      {said.kind === "waiting" && said.problem !== null && <ProblemNotice problem={said.problem} />}
      <PillButton
        label={intl.formatMessage({ id: busy ? "replace.asking" : next })}
        onPress={() => void press()}
      />
    </>
  );
}

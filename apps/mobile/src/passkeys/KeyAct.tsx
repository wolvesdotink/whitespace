import type { KeyFrom } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { useAction } from "../messages/MessageField";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { LockNote } from "./LockNote";
import { useOwnKey } from "./useOwnKey";
import { useQuestion } from "./useQuestion";

/**
 * A button for an act that takes the key to the account and changes nothing
 * the person could regret, so no question comes before it. With a passkey one
 * press does it. With the 24 words the first press brings their field, and a
 * key file is taken by a button of its own first, as in every other act.
 */
export function KeyAct({
  api,
  ask,
  doing,
  why,
  held,
  without,
  holds = false,
  act,
}: {
  api: AccountApi;
  /** What the button says. */
  ask: MessageId;
  /** The same while `act` runs. */
  doing?: MessageId;
  /** Why it takes the words, over their field. */
  why: MessageId;
  /** The words of the last try, if the app still has them: then nobody types them again. */
  held?: () => string | null;
  /** Does the act with the key that this device may still hold. `needs_key`: it holds none. */
  without?: () => Promise<Problem | "needs_key" | null>;
  /** Whether this device is known to hold it. Until then nothing says that the phone cannot ask. */
  holds?: boolean;
  act: (from: KeyFrom) => Promise<Problem | null>;
}) {
  const intl = useIntl();
  const { busy, failed, run } = useAction();
  const [open, setOpen] = useState(false);
  /** This device holds no key, so the next press asks for a passkey. */
  const [needed, setNeeded] = useState(false);
  const problem = failed === "not_reachable" ? null : failed;
  const key = useOwnKey(api, { problem, busy });
  const { gate, further, confirmLabel } = key.confirm;
  const asks = key.byWords && (open || needed);
  const locked = useQuestion(api.screenLock?.question);
  const press = () =>
    run(async () => {
      const words = asks || key.byFile ? null : (held?.() ?? null);
      if (words !== null) return act(words);
      if (without !== undefined && !needed && !open) {
        const answer = await locked.ask(without);
        if (answer !== "needs_key") return answer;
        setNeeded(true);
        // A sheet that comes after an answer of the store is one that Safari refuses.
        return null;
      }
      if (key.byWords && !asks) {
        setOpen(true);
        return null;
      }
      const from = await key.take();
      if (!from.ok) return from.problem;
      const refused = await act(from.value);
      if (refused === null) {
        key.drop();
        setOpen(false);
        setNeeded(false);
      }
      return refused;
    });
  const says = busy && doing !== undefined ? doing : ask;
  return (
    <>
      {asks && <Text role="alert">{intl.formatMessage({ id: why })}</Text>}
      {(asks || key.byFile) && gate?.field}
      {needed && !key.byWords && !key.byFile && !busy && problem === null && (
        <Text role="alert">{intl.formatMessage({ id: "passkey.onceMore" })}</Text>
      )}
      {problem !== null && !key.told && <ProblemNotice problem={problem} />}
      {holds && !needed && !open && <LockNote lock={api.screenLock} />}
      <PillButton
        label={confirmLabel ?? intl.formatMessage({ id: says })}
        onPress={() => void press()}
        disabled={busy || (asks && gate?.ready === false)}
      />
      {further?.map(({ label, onPress, whileBusy }) => (
        <PillButton
          key={label}
          label={label}
          onPress={() => {
            onPress();
            setOpen(true);
          }}
          disabled={busy && whileBusy !== true}
        />
      ))}
    </>
  );
}

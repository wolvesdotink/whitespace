import type { KeyFrom } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { useAction } from "../messages/MessageField";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { useOwnKey } from "./useOwnKey";

/**
 * A button for an act that takes the key to the account and changes nothing
 * the person could regret, so no question comes before it. With a passkey, or
 * the key that this device still holds, one press does it. With the 24 words
 * the first press brings their field, and a key file is taken by a button of
 * its own first, as in every other act.
 */
export function KeyAct({
  api,
  ask,
  doing,
  why,
  held,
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
  /** `null`: with the key that this device holds. */
  act: (from: KeyFrom | null) => Promise<Problem | null>;
}) {
  const intl = useIntl();
  const { busy, failed, run } = useAction();
  const [open, setOpen] = useState(false);
  const problem = failed === "not_reachable" ? null : failed;
  const key = useOwnKey(api, { problem, busy, device: "alone" });
  const { gate, further, confirmLabel } = key.confirm;
  const asks = key.byWords && open;
  const press = () =>
    run(async () => {
      const words = asks || key.byFile ? null : (held?.() ?? null);
      if (words !== null) return act(words);
      if (key.byWords && !asks) {
        setOpen(true);
        return null;
      }
      const done = await key.take(async (from) => {
        const refused = await act(from);
        return refused === null ? { ok: true, value: null } : { ok: false, problem: refused };
      });
      if (!done.ok) return done.problem;
      key.drop();
      setOpen(false);
      return null;
    });
  const says = busy && doing !== undefined ? doing : ask;
  return (
    <>
      {asks && <Text role="alert">{intl.formatMessage({ id: why })}</Text>}
      {(asks || !key.byWords) && gate?.field}
      {problem !== null && !key.told && <ProblemNotice problem={problem} />}
      <PillButton
        label={confirmLabel ?? intl.formatMessage({ id: says })}
        onPress={() => void press()}
        disabled={busy || ((asks || !key.byWords) && gate?.ready === false)}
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

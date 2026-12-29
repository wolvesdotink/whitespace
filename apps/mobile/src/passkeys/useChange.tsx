import type { NewOpeners } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { KnownPasskey } from "./known";
import type { Passkey, PasskeyChange } from "./passkeys";
import type { TakeKey } from "./useOwnKey";

/** What the person knows of after a change of theirs, once the list is read again. */
type Learned = (
  known: readonly KnownPasskey[],
  items: readonly Passkey[],
) => readonly KnownPasskey[];

/** One thing at a time that the hub or the system answers, and why the last one did not do it. */
export function useStep() {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  /** Runs one step, and answers what it gave, or `null` and says why not. */
  const during = async <T,>(run: () => Promise<Outcome<T>>): Promise<Outcome<T>> => {
    setBusy(true);
    setProblem(null);
    const answer = await run().catch(
      (): Outcome<T> => ({ ok: false, problem: { kind: "unexpected" } }),
    );
    setBusy(false);
    if (!answer.ok) setProblem(answer.problem);
    return answer;
  };
  return { busy, problem, setProblem, during };
}

/**
 * One change of the list: the key to the account, the signed list and the
 * hub's answer. After a lost one the same list goes again, without a touch.
 */
export function useChange(api: AccountApi, says: MessageId, learned: Learned) {
  const { passkeys, announcer } = storesFor(api);
  const before = useSnapshot(passkeys).meta?.list ?? null;
  const [unsent, setUnsent] = useState<NewOpeners | null>(null);
  const { busy, problem, setProblem, during } = useStep();
  const deliver = async (
    list: NewOpeners,
    then?: () => Promise<Outcome<null>>,
  ): Promise<Outcome<null>> => {
    const sent = await api.passkeys.send(list);
    const ended = sent.ok && then !== undefined ? await then() : sent;
    // What the hub refused stays refused. After anything else it may have the list.
    setUnsent(sent.ok || sent.problem.kind === "passkey" ? null : list);
    await passkeys.refresh();
    if (sent.ok) {
      // The person did it, so the notices above the screens have nothing to tell.
      const storage = api.knownPasskeys();
      const known = storage.read();
      if (known !== null) storage.write(learned(known, passkeys.getSnapshot().items));
      if (ended.ok) announcer.say(says);
    }
    return ended;
  };
  return {
    busy,
    problem,
    setProblem,
    unsent,
    during,
    /**
     * Whether the hub has the change. `take` opens the sheet, so call it straight
     * from a press. `then` runs once the hub took the list, before the page shows it.
     */
    make: (
      take: TakeKey,
      change: () => Omit<PasskeyChange, "before">,
      then?: () => Promise<Outcome<null>>,
    ) =>
      during(() =>
        take(async (from) => {
          const signed = await api.passkeys.sign(from, { ...change(), before });
          if (signed.ok) return deliver(signed.value, then);
          // Another tab can have used up the key here, or put something on the list.
          if (from === null) await passkeys.refresh();
          return signed;
        }),
      ),
    again: (list: NewOpeners) => during(() => deliver(list)),
  };
}

/** A change that got no answer. */
export function Unsent({ busy, onPress }: { busy: boolean; onPress: () => void }) {
  const intl = useIntl();
  return (
    <>
      <Text>{intl.formatMessage({ id: "passkeys.unsent" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: busy ? "passkeys.working" : "common.tryAgain" })}
        onPress={onPress}
        disabled={busy}
      />
    </>
  );
}

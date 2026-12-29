import type { KeyFrom } from "@whitespace/crypto";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import type { TextInput } from "react-native";
import { focusField } from "../components/focus";
import type { ConfirmProps } from "../onboarding/Confirm";
import { PhraseField } from "../onboarding/PhraseField";
import type { AccountApi, Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { Passkey } from "./passkeys";
import { useQuestion } from "./useQuestion";

/**
 * What opens the key to the account for one act: a passkey, whose sheet the
 * button of the act opens, or the 24 words, where the account has no passkey,
 * this device cannot use one or the person asks for them, also while the
 * sheet is open. The sheet does not say what it is for, so the button names
 * the act. Until the list was read once, the sheet offers every passkey of the
 * app, and the act takes only one that opens this account. `among` is for an
 * act that not every passkey of the account may do: it tells which, and the
 * sheet never offers another.
 */
export function useOwnKey(
  api: AccountApi,
  {
    problem,
    busy,
    among,
  }: {
    readonly problem: Problem | null;
    readonly busy: boolean;
    readonly among?: (passkey: Passkey) => boolean;
  },
) {
  const intl = useIntl();
  const { passkeys } = storesFor(api);
  const { first, items: all } = useSnapshot(passkeys);
  const items = all.filter((one) => one.credentialId !== null && (among?.(one) ?? true));
  const [asked, setAsked] = useState(false);
  /** What stood there when the person asked for the words, which answers it. */
  const [answered, setAnswered] = useState<Problem | null>(null);
  const [typed, setTyped] = useState("");
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const { offered, question } = api.passkeys;
  const { ask, isAsked, close } = useQuestion(question);
  // A refresh that failed leaves the list as it was.
  const isRead = first.kind === "ready" || all.length > 0 || among !== undefined;
  useEffect(() => {
    if (!offered) return;
    // `load` leaves a read that failed as it is.
    const failed = passkeys.getSnapshot().first.kind === "error";
    void (failed ? passkeys.refresh() : passkeys.load());
  }, [offered, passkeys]);
  // Until then a passkey may do, and the words are one press away.
  const can = offered && !(isRead && items.length === 0);
  const byWords = !can || asked;
  const wrong =
    byWords && (problem?.kind === "phrase" || problem?.kind === "sign_in") ? problem : null;
  useEffect(() => {
    if (wrong !== null || asked) focusField(field.current);
  }, [wrong, asked]);
  const error = wrong === null ? null : messageOf(wrong);

  /** What was typed, or the passkey: the sheet opens at once, so call it straight from a press. */
  const take = async (): Promise<Outcome<KeyFrom>> =>
    byWords ? { ok: true, value: typed } : ask(() => api.passkeys.use(isRead ? items : null));
  /** Forgets the words, once they did it or the person goes, and ends a question that is still open. */
  const drop = () => {
    close();
    setTyped("");
    setAsked(false);
  };
  const confirm: Pick<ConfirmProps, "gate" | "further"> &
    Partial<Pick<ConfirmProps, "confirmLabel">> = byWords
    ? {
        gate: {
          ready: typed.trim() !== "",
          field: (
            <PhraseField
              ref={field}
              value={typed}
              onChangeText={setTyped}
              disabled={busy}
              {...(error !== null && {
                error: intl.formatMessage({ id: error.id }, error.values),
              })}
            />
          ),
        },
      }
    : {
        // Nothing is done yet, whatever the button says of a running act.
        ...(isAsked && { confirmLabel: intl.formatMessage({ id: "passkey.busy" }) }),
        further: {
          label: intl.formatMessage({ id: "passkey.words" }),
          whileBusy: isAsked,
          onPress: () => {
            close();
            setAnswered(problem);
            setAsked(true);
          },
        },
      };
  // Who asked for the words needs no answer from the sheet any more. What the
  // hub says of the act itself still counts.
  const isSheet = problem?.kind === "passkey" && problem.why === "dismissed";
  const told = wrong !== null || (asked && problem !== null && (isSheet || problem === answered));
  return {
    byWords,
    isAsked,
    take,
    drop,
    confirm,
    /** Whether nothing is left to say of `problem`. */ told,
  };
}

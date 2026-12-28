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

/**
 * What opens the key to the account for one act: a passkey, whose sheet the
 * button of the act opens, or the 24 words, where the account has no passkey,
 * this device cannot use one or the person asks for them. The sheet does not
 * say what it is for, so the button names the act.
 */
export function useOwnKey(
  api: AccountApi,
  { problem, busy }: { readonly problem: Problem | null; readonly busy: boolean },
) {
  const intl = useIntl();
  const { passkeys } = storesFor(api);
  const { first, items } = useSnapshot(passkeys);
  const [asked, setAsked] = useState(false);
  const [typed, setTyped] = useState("");
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const { offered } = api.passkeys;
  useEffect(() => {
    if (offered) void passkeys.load();
  }, [offered, passkeys]);
  // Until the list is read, a passkey may do, and the words are one press away.
  const can = offered && !(first.kind === "ready" && items.length === 0);
  const byWords = !can || asked;
  const wrong =
    byWords && (problem?.kind === "phrase" || problem?.kind === "sign_in") ? problem : null;
  useEffect(() => {
    if (wrong !== null || asked) focusField(field.current);
  }, [wrong, asked]);
  const error = wrong === null ? null : messageOf(wrong);

  /** What was typed, or the passkey: the sheet opens at once, so call it straight from a press. */
  const take = async (): Promise<Outcome<KeyFrom>> =>
    byWords ? { ok: true, value: typed } : api.passkeys.use(items);
  /** Forgets the words, once they did it or the person goes. */
  const drop = () => {
    setTyped("");
    setAsked(false);
  };
  const confirm: Pick<ConfirmProps, "gate" | "further"> = byWords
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
        further: {
          label: intl.formatMessage({ id: "passkey.words" }),
          onPress: () => setAsked(true),
        },
      };
  return { byWords, take, drop, confirm, /** Whether the field says it. */ told: wrong !== null };
}

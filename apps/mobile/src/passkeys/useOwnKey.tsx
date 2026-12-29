import type { KeyFrom } from "@whitespace/crypto";
import { Text } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type TextInput, View } from "react-native";
import { type FocusTarget, focus, focusField } from "../components/focus";
import type { ConfirmProps } from "../onboarding/Confirm";
import { PhraseField } from "../onboarding/PhraseField";
import type { AccountApi, Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { Passkey } from "./passkeys";
import { useFileQuestion, useQuestion } from "./useQuestion";

/**
 * What opens the key to the account for one act: a passkey, whose sheet the
 * button of the act opens, or the 24 words, where the account has no passkey,
 * this device cannot use one or the person asks for them, also while the
 * sheet is open. The sheet does not say what it is for, so the button names
 * the act. Until the list was read once, the sheet offers every passkey of the
 * app, and the act takes only one that opens this account. `among` is for an
 * act that not every passkey of the account may do: it tells which, and the
 * sheet never offers another.
 *
 * A key file does it too, for whoever asks for it, once the list says that
 * there is one.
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
  const may = all.filter((one) => among?.(one) ?? true);
  const items = may.filter((one) => one.credentialId !== null);
  const [asked, setAsked] = useState<"words" | "file" | null>(null);
  /** What stood there when the person took another way, which answers it. */
  const [answered, setAnswered] = useState<Problem | null>(null);
  const [typed, setTyped] = useState("");
  const field = useRef<ComponentRef<typeof TextInput>>(null);
  const note = useRef<FocusTarget>(null);
  const { offered, question, keyFile } = api.passkeys;
  const sheet = useQuestion(question);
  const file = useFileQuestion(keyFile);
  const isAsked = sheet.isAsked || file.isAsked;
  const close = () => {
    sheet.close();
    file.close();
  };
  const reads = offered || keyFile !== undefined;
  // A refresh that failed leaves the list as it was.
  const isRead = first.kind === "ready" || all.length > 0 || among !== undefined;
  useEffect(() => {
    if (!reads) return;
    // `load` leaves a read that failed as it is.
    const failed = passkeys.getSnapshot().first.kind === "error";
    void (failed ? passkeys.refresh() : passkeys.load());
  }, [reads, passkeys]);
  // Until then a passkey may do, and the words are one press away.
  const can = offered && !(isRead && items.length === 0);
  const way = asked ?? (can ? "passkey" : "words");
  const byWords = way === "words";
  const wrong =
    byWords && (problem?.kind === "phrase" || problem?.kind === "sign_in") ? problem : null;
  useEffect(() => {
    if (wrong !== null || asked === "words") focusField(field.current);
    else if (asked === "file") focus(note.current);
  }, [wrong, asked]);
  const error = wrong === null ? null : messageOf(wrong);

  /** What was typed, the passkey or the file: the system asks at once, so call it straight from a press. */
  const take = async (): Promise<Outcome<KeyFrom>> => {
    if (byWords) return { ok: true, value: typed };
    return way === "file"
      ? file.choose()
      : sheet.ask(() => api.passkeys.use(isRead ? items : null));
  };
  /** Forgets the words, once they did it or the person goes, and ends a question that is still open. */
  const drop = () => {
    close();
    setTyped("");
    setAsked(null);
  };
  const other = (next: "words" | "file") => ({
    label: intl.formatMessage({ id: next === "words" ? "passkey.words" : "keyFile.instead" }),
    whileBusy: isAsked,
    onPress: () => {
      close();
      setAnswered(problem);
      setAsked(next);
    },
  });
  const hasFile = keyFile !== undefined && may.some((one) => one.credentialId === null);
  const further = [
    ...(hasFile && way !== "file" ? [other("file")] : []),
    ...(byWords ? [] : [other("words")]),
  ];
  const confirm: Pick<ConfirmProps, "gate" | "further" | "mayCancel"> &
    Partial<Pick<ConfirmProps, "confirmLabel">> = byWords
    ? {
        further,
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
    : way === "file"
      ? {
          further,
          // Some browsers never say that somebody closed the dialog.
          mayCancel: file.isAsked,
          ...((!busy || isAsked) && { confirmLabel: intl.formatMessage({ id: "keyFile.choose" }) }),
          gate: {
            ready: true,
            field: (
              <View ref={note} tabIndex={-1}>
                <Text>{intl.formatMessage({ id: "keyFile.atOnce" })}</Text>
              </View>
            ),
          },
        }
      : {
          further,
          // Nothing is done yet, whatever the button says of a running act.
          ...(isAsked && { confirmLabel: intl.formatMessage({ id: "passkey.busy" }) }),
        };
  // Who took another way needs no answer from the sheet any more, nor does who
  // ended the question for a file. What the hub says of the act itself still counts.
  const isSheet = problem?.kind === "passkey" && problem.why === "dismissed";
  const isFile = problem?.kind === "key_file" && problem.why === "dismissed";
  const told =
    wrong !== null ||
    (isFile && way !== "file") ||
    (asked !== null && problem !== null && (isSheet || problem === answered));
  return {
    byWords,
    byFile: way === "file",
    isAsked,
    take,
    drop,
    confirm,
    /** Whether nothing is left to say of `problem`. */ told,
  };
}

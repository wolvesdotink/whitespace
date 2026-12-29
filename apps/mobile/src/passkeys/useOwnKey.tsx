import type { KeyFrom } from "@whitespace/crypto";
import { Text } from "@whitespace/ui";
import { usePathname } from "expo-router";
import {
  type ComponentRef,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useIntl } from "react-intl";
import { AppState, type TextInput, View } from "react-native";
import { type FocusTarget, focus, focusField } from "../components/focus";
import type { ConfirmProps } from "../onboarding/Confirm";
import { PhraseField } from "../onboarding/PhraseField";
import type { AccountApi, Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { LockNote } from "./LockNote";
import type { Passkey } from "./passkeys";
import { useFileQuestion, useQuestion } from "./useQuestion";

/** Whether this device still holds the key to the account itself. It follows what another tab does. */
export function useHoldsKey({ heldKey }: AccountApi): boolean {
  return useSyncExternalStore(heldKey.subscribe, heldKey.isHere, heldKey.isHere);
}

/**
 * Runs `act` with what opens the key to the account, or says why there is
 * nothing. `null` is the key that this device holds.
 */
export type TakeKey = <T>(
  act: (from: KeyFrom | null) => Promise<Outcome<T>>,
) => Promise<Outcome<T>>;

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
 *
 * `device` lets the act take the key that this device still holds itself, and
 * then it asks for nothing else: a phone asks for its lock inside the act, a
 * browser not at all. So `alone` counts only if the list has nothing on it, in
 * a read that began since this page, or the app, came to the front. Otherwise
 * whoever sits at the browser of a new account could act without its passkey.
 * `always` is for the one question that follows the passkey at once. An act
 * without `device` never takes that key. Once the device forgot it, the other
 * ways are there.
 */
export function useOwnKey(
  api: AccountApi,
  {
    problem,
    busy,
    among,
    device,
  }: {
    readonly problem: Problem | null;
    readonly busy: boolean;
    readonly among?: (passkey: Passkey) => boolean;
    readonly device?: "always" | "alone";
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
  const lock = useQuestion(api.screenLock?.question);
  const holds = useHoldsKey(api);
  const isAsked = sheet.isAsked || file.isAsked;
  const close = () => {
    sheet.close();
    file.close();
    lock.close();
  };
  const reads = offered || keyFile !== undefined || device === "alone";
  const page = usePathname();
  // A refresh that failed leaves the list as it was.
  const isRead = first.kind === "ready" || all.length > 0 || among !== undefined;
  const asksList = holds && device === "alone";
  /** Reads the list, unless it holds or somebody began to read it since `before` stood there. */
  const look = useCallback(
    (before: typeof first) => {
      const { first, items } = passkeys.getSnapshot();
      // `load` leaves a read that failed as it is. And that nothing opens the
      // account has to hold now: a passkey may have been made since.
      const isEmpty = first.kind === "ready" || (first.kind === "loading" && first === before);
      const isOld = first.kind === "error" || (asksList && isEmpty && items.length === 0);
      void (isOld ? passkeys.refresh() : passkeys.load());
    },
    [asksList, passkeys],
  );
  // biome-ignore lint/correctness/useExhaustiveDependencies: once for each time that the page comes to the front.
  useEffect(() => {
    if (reads) look(first);
  }, [reads, look, page]);
  useEffect(() => {
    if (!asksList) return;
    let before = passkeys.getSnapshot().first;
    const front = AppState.addEventListener("change", (state) => {
      if (state === "active") look(before);
      else before = passkeys.getSnapshot().first;
    });
    return () => front.remove();
  }, [asksList, look, passkeys]);
  // Until then a passkey may do, and the words are one press away.
  const can = offered && !(isRead && items.length === 0);
  // Also what `among` leaves out opens the account.
  const isAlone = first.kind === "ready" && all.length === 0;
  const byDevice = asksList ? isAlone : holds && device === "always";
  // Until the list says so nobody knows whether this device's key does it.
  const isSettled = first.kind === "ready" || first.kind === "error";
  const isUnsure = asksList && !isSettled;
  const way = asked ?? (byDevice ? "device" : isUnsure ? "unsure" : can ? "passkey" : "words");
  const byWords = way === "words";
  const wrong =
    byWords && (problem?.kind === "phrase" || problem?.kind === "sign_in") ? problem : null;
  useEffect(() => {
    if (wrong !== null || asked === "words") focusField(field.current);
    else if (asked === "file") focus(note.current);
  }, [wrong, asked]);
  const error = wrong === null ? null : messageOf(wrong);

  /**
   * With what was typed, the passkey or the file: the system asks at once, so
   * call it straight from a press. The phone's lock asks inside the act.
   */
  const take: TakeKey = async (act) => {
    if (way === "device") return lock.ask(() => act(null));
    if (byWords) return act(typed);
    const from = await (way === "file"
      ? file.choose()
      : sheet.ask(() => api.passkeys.use(isRead ? items : null)));
    return from.ok ? act(from.value) : from;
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
      : way === "device"
        ? { gate: { ready: true, field: <LockNote lock={api.screenLock} /> } }
        : way === "unsure"
          ? { gate: { ready: false, field: null } }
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
    byDevice: way === "device",
    /** Nobody knows yet whether the key of this device does it. */
    isUnsure: way === "unsure",
    /** Then the button names the passkey beside the act, for the sheet does not say what it is for. */
    byPasskey: way === "passkey",
    isAsked,
    take,
    drop,
    confirm,
    /** Whether nothing is left to say of `problem`. */ told,
  };
}

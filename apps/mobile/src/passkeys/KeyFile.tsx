import type { OpenedKeyFile } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { usePathname } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm } from "../onboarding/Confirm";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { without } from "./known";
import { LockNote } from "./LockNote";
import { MOST, type SavedKeyFile } from "./passkeys";
import { Unsent, useChange } from "./useChange";
import { useOwnKey } from "./useOwnKey";
import { useFileQuestion, useOneAtATime, useQuestion } from "./useQuestion";

/** The key that this device holds itself. */
const heldHere = async (): Promise<Outcome<null>> => ({ ok: true, value: null });

/**
 * Makes a key file, reads it back from where the person put it, and then puts
 * it on the list with something that opens the account already. The key that
 * goes on the list comes from the file, so nobody relies on one that was never
 * saved. A file that never gets on the list opens nothing.
 *
 * While nothing has opened the account yet, the key that this device still
 * holds puts the file on the list. The device forgets that key only once the
 * file opened its copy. If the app ends before that, the check at the start
 * asks for the file (`PasskeySetup`). It does so too for a file that something
 * else put on the list, since that page said nothing of the key here.
 */
export function AddKeyFile({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const { keyFile } = api.passkeys;
  const { passkeys } = storesFor(api);
  const { items, meta } = useSnapshot(passkeys);
  const isFirst = meta?.holdsRootKey === true && !items.some(({ opened }) => opened);
  useEffect(() => {
    void passkeys.load();
  }, [passkeys]);
  const [saved, setSaved] = useState<SavedKeyFile | null>(null);
  const [read, setRead] = useState<OpenedKeyFile | null>(null);
  const { busy, problem, setProblem, unsent, during, make, again } = useChange(
    api,
    "keyFile.added",
    (known, items) => {
      const added = items.filter(({ id }) => id === saved?.opener);
      return [...known, ...without(added, known)];
    },
  );
  const key = useOwnKey(api, { problem, busy });
  const { choose, isAsked, close } = useFileQuestion(keyFile);
  const locked = useQuestion(api.screenLock?.question);
  const once = useOneAtATime();

  const secret = useRef<Uint8Array | null>(null);
  const keep = useCallback((next: OpenedKeyFile | null) => {
    secret.current?.fill(0);
    secret.current = next?.secret ?? null;
    setRead(next);
  }, []);
  // Another page in front leaves this one in its place below. The person chooses the file again.
  const page = usePathname();
  // biome-ignore lint/correctness/useExhaustiveDependencies: the page is what ends it.
  useEffect(() => () => keep(null), [keep, page]);
  useEffect(() => {
    // The signed list holds the copy for the file. After a refusal the person chooses it again.
    if (unsent !== null) keep(null);
  }, [unsent, keep]);

  const step =
    unsent !== null ? "send" : read !== null ? "connect" : saved !== null ? "read" : "save";
  const heading = useRef<FocusTarget>(null);
  const stood = useRef(step);
  useEffect(() => {
    // The button that led here is gone. The question of `connect` takes the focus itself.
    if (busy || stood.current === step) return;
    if (step !== "connect") focus(heading.current);
    stood.current = step;
  }, [step, busy]);

  // Until the list is read, nobody knows which key can put a file on it.
  if (keyFile === undefined || (meta === undefined && unsent === null)) return null;
  const drop = () => {
    close();
    keep(null);
    setSaved(null);
    key.drop();
    setProblem(null);
  };
  const save = async () => {
    const answer = await during(() => keyFile.save(say("keyFile.notice")));
    if (answer.ok) setSaved(answer.value);
  };
  const readBack = async ({ opener }: SavedKeyFile) => {
    const answer = await during(async () => {
      const chosen = await choose();
      if (!chosen.ok || chosen.value.opener === opener) return chosen;
      chosen.value.secret.fill(0);
      return { ok: false, problem: { kind: "key_file", why: "another" } };
    });
    if (answer.ok) keep(answer.value);
  };
  const connect = async (file: OpenedKeyFile) => {
    // Its reader wipes what it gets, and a sheet that was closed leaves the rest to the next press.
    const copy = () => ({ ...file, secret: file.secret.slice() });
    const prove = async () => {
      const proven = await api.passkeys.prove(copy());
      // The file is on the list, whatever came of this, and the page says what is left to do.
      drop();
      return proven;
    };
    const add = () => ({ add: copy() });
    const answer = await (isFirst
      ? locked.ask(() => make(heldHere, add, prove))
      : make(key.take, add));
    if (answer.ok) drop();
    // Another tab can have used up the key here, or put something else on the list.
    else if (isFirst) await passkeys.refresh();
  };
  const byWords = key.byWords && !isFirst;
  return (
    <Panel gap="md" testID="add-key-file">
      <View ref={heading} tabIndex={-1}>
        <Text variant="title" level={2}>
          {say("keyFile.title")}
        </Text>
      </View>
      {problem !== null && !busy && !(step === "connect" && !isFirst && key.told) && (
        <ProblemNotice problem={problem} />
      )}
      {unsent !== null ? (
        <Unsent
          busy={busy}
          onPress={() => void once(() => again(unsent).then((answer) => answer.ok && drop()))}
        />
      ) : read !== null ? (
        <>
          {isFirst && <LockNote lock={api.screenLock} />}
          <Confirm
            question={say(
              isFirst
                ? "keyFile.connectFirstBody"
                : byWords
                  ? "keyFile.connectWordsBody"
                  : "keyFile.connectBody",
            )}
            confirmLabel={say(
              busy
                ? "passkeys.working"
                : isFirst || byWords
                  ? "keyFile.connect"
                  : "passkeys.agreeWith",
            )}
            cancelLabel={say("common.cancel")}
            onConfirm={() => void once(() => connect(read))}
            onCancel={drop}
            busy={busy}
            inScroll
            {...(!isFirst && key.confirm)}
          />
        </>
      ) : saved !== null ? (
        <>
          <Text>
            {intl.formatMessage({ id: "keyFile.readBody" }, { name: isolate(saved.name) })}
          </Text>
          <PillButton
            label={say("keyFile.choose")}
            onPress={() => void once(() => readBack(saved))}
            disabled={busy}
          />
          <PillButton label={say("common.cancel")} onPress={drop} disabled={busy && !isAsked} />
        </>
      ) : items.length >= MOST ? (
        <Text>{say("passkey.error.full")}</Text>
      ) : (
        <>
          <Text>{say("keyFile.body")}</Text>
          <Text>{say("keyFile.risk")}</Text>
          <PillButton label={say("keyFile.make")} onPress={() => void once(save)} disabled={busy} />
        </>
      )}
    </Panel>
  );
}

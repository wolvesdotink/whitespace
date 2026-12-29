import type { KeyFrom, NewOpeners } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Device } from "../devices/devices";
import { REPLACE_PATH } from "../devices/replacement";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { type KnownPasskey, without } from "./known";
import { dayOf, type NewPasskey, namedOr, type Passkey, type PasskeyChange } from "./passkeys";
import { useOwnKey } from "./useOwnKey";
import { useOneAtATime, useQuestion } from "./useQuestion";

const WORDS: DecisionsWords = {
  title: "passkeys.title",
  intro: "passkeys.intro",
  loading: "passkeys.loading",
  empty: "passkeys.empty",
  rule: null,
};

/**
 * The passkeys that open the account, each with what its maker said of it and
 * what the hub saw. Another list needs the key to the account, so a change
 * takes a passkey that stays on it, or the 24 words. Whatever becomes of the
 * change, something that still opens the account did so a moment ago.
 */
export function PasskeysScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { passkeys, devices } = storesFor(api);
  const { items, meta } = useSnapshot(passkeys);
  const listed = useSnapshot(devices);
  // Without the list of devices nobody knows yet whether this one can remove a passkey.
  const isUnsure = listed.meta === undefined && listed.first.kind !== "error";
  const known = listed.meta?.devices ?? [];
  useEffect(() => {
    void devices.load();
  }, [devices]);
  // The panel of a passkey goes with it, and the focus would fall to the page.
  const top = useRef<FocusTarget>(null);
  const onGone = () => refocus(top.current);
  // A device that holds the key makes the first one alone.
  const isFirst = meta?.holdsRootKey === true && items.length === 0;
  return (
    <DecisionsPage
      list={passkeys}
      words={WORDS}
      testID="passkeys"
      action={
        <View ref={top} tabIndex={-1} style={{ gap: theme.space.md }}>
          {items.length === 1 && <Text>{intl.formatMessage({ id: "passkeys.single" })}</Text>}
          {isFirst ? (
            <PillButton
              label={intl.formatMessage({ id: "account.keep" })}
              {...linkTo("/recovery-phrase")}
            />
          ) : (
            api.passkeys.offered && meta !== undefined && <Add api={api} />
          )}
        </View>
      }
    >
      {(passkey) => (
        <PasskeyPanel key={passkey.id} {...{ passkey, api, onGone, isUnsure }} devices={known} />
      )}
    </DecisionsPage>
  );
}

/** How many passkeys a list holds (identity protocol section 14). */
const MOST = 16;

/** What the person knows of after a change of theirs, once the list is read again. */
type Learned = (
  known: readonly KnownPasskey[],
  items: readonly Passkey[],
) => readonly KnownPasskey[];

/**
 * One change of the list: the key to the account, the signed list and the
 * hub's answer. After a lost one the same list goes again, without a touch.
 */
function useChange(api: AccountApi, says: MessageId, learned: Learned) {
  const { passkeys, announcer } = storesFor(api);
  const before = useSnapshot(passkeys).meta?.list ?? null;
  const [unsent, setUnsent] = useState<NewOpeners | null>(null);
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
  const deliver = async (list: NewOpeners): Promise<Outcome<null>> => {
    const sent = await api.passkeys.send(list);
    // What the hub refused stays refused. After anything else it may have the list.
    setUnsent(sent.ok || sent.problem.kind === "passkey" ? null : list);
    await passkeys.refresh();
    if (sent.ok) {
      // The person did it, so the notices above the screens have nothing to tell.
      const storage = api.knownPasskeys();
      const known = storage.read();
      if (known !== null) storage.write(learned(known, passkeys.getSnapshot().items));
      announcer.say(says);
    }
    return sent;
  };
  return {
    busy,
    problem,
    setProblem,
    unsent,
    during,
    /** Whether the hub has the change. `take` opens the sheet, so call it straight from a press. */
    make: (take: () => Promise<Outcome<KeyFrom>>, change: () => Omit<PasskeyChange, "before">) =>
      during(async () => {
        const from = await take();
        if (!from.ok) return from;
        const signed = await api.passkeys.sign(from.value, { ...change(), before });
        return signed.ok ? deliver(signed.value) : signed;
      }),
    again: (list: NewOpeners) => during(() => deliver(list)),
  };
}

/** A change that got no answer. */
function Unsent({ busy, onPress }: { busy: boolean; onPress: () => void }) {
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

/**
 * Makes another passkey, and then puts it on the list with one that opens the
 * account already. In this order nothing holds the key to the account between
 * two presses. One that never gets on the list opens nothing.
 */
function Add({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const { items } = useSnapshot(storesFor(api).passkeys);
  const [profile, readName] = useRead(api.readProfile, false);
  const handle = profile?.ok ? profile.value?.handle : undefined;
  const [made, setMade] = useState<NewPasskey | null>(null);
  const { busy, problem, setProblem, unsent, during, make, again } = useChange(
    api,
    "passkeys.added",
    (known, items) => {
      const added = items.filter(
        ({ credentialId }) => made !== null && String(credentialId) === String(made.id),
      );
      return [...known, ...without(added, known)];
    },
  );
  const key = useOwnKey(api, { problem, busy });
  const { ask, close } = useQuestion(api.passkeys.question);
  const once = useOneAtATime();
  const button = useRef<FocusTarget>(null);
  const step =
    unsent !== null ? "send" : made === null ? "make" : made.secret === null ? "use" : "connect";
  const heading = useRef<FocusTarget>(null);
  const stood = useRef(step);
  const wasBusy = useRef(false);
  useEffect(() => {
    // The button that led here is gone. The question of `connect` takes the focus itself.
    if (!busy && stood.current !== step) {
      if (step !== "connect") focus(heading.current);
      stood.current = step;
    }
    // A browser takes the focus from a button that is off.
    if (wasBusy.current && !busy) refocus(button.current);
    wasBusy.current = busy;
  }, [step, busy]);
  const secret = useRef<Uint8Array | null>(null);
  const keep = useCallback((next: NewPasskey | null) => {
    secret.current?.fill(0);
    secret.current = next?.secret ?? null;
    setMade(next);
  }, []);
  useEffect(() => () => void secret.current?.fill(0), []);
  useEffect(() => {
    // The signed list holds the copy for the passkey. After a refusal the next try is with another touch.
    if (unsent !== null && made !== null && made.secret !== null) {
      keep({ id: made.id, secret: null });
    }
  }, [unsent, made, keep]);

  const drop = () => {
    close();
    keep(null);
    key.drop();
    setProblem(null);
  };
  const create = async () => {
    if (handle === undefined) return;
    const answer = await during(() => ask(() => api.passkeys.make(handle, items)));
    if (answer.ok) keep(answer.value);
  };
  const use = async ({ id }: NewPasskey) => {
    const answer = await during(() => ask(() => api.passkeys.use([{ credentialId: id }])));
    if (answer.ok) return keep({ id, secret: answer.value.secret });
    // This one never opens anything, so the next try is for another one.
    const { problem } = answer;
    const why = problem.kind === "passkey" ? problem.why : null;
    if (why === "no_secret" || why === "unsupported") keep(null);
  };
  const connect = async ({ id, secret }: NewPasskey) => {
    if (secret === null) return;
    // Its reader wipes what it gets, and a sheet that was closed leaves the rest to the next press.
    const answer = await make(key.take, () => ({ add: { id, secret: secret.slice() } }));
    if (answer.ok) drop();
  };
  return (
    <Panel gap="md" testID="add-passkey">
      <View ref={heading} tabIndex={-1}>
        <Text variant="title" level={2}>
          {say(items.length === 0 ? "passkey.save.title" : "passkeys.addTitle")}
        </Text>
      </View>
      {problem !== null && !busy && !(step === "connect" && key.told) && (
        <ProblemNotice problem={problem} />
      )}
      {unsent !== null ? (
        <Unsent
          busy={busy}
          onPress={() => void again(unsent).then((answer) => answer.ok && drop())}
        />
      ) : profile !== null && !profile.ok ? (
        <>
          <ProblemNotice problem={profile.problem} />
          <PillButton label={say("common.tryAgain")} onPress={() => void readName()} />
        </>
      ) : made === null && items.length >= MOST ? (
        <Text>{say("passkey.error.full")}</Text>
      ) : made === null ? (
        <>
          <Text>{say(items.length === 0 ? "passkey.save.body" : "passkeys.addBody")}</Text>
          <PillButton
            ref={button}
            label={say(
              busy ? "passkey.busy" : items.length === 0 ? "passkey.save.press" : "passkeys.add",
            )}
            onPress={() => void once(create)}
            disabled={busy || handle === undefined}
          />
        </>
      ) : made.secret === null ? (
        <>
          <Text>{say("passkeys.useNewBody")}</Text>
          <PillButton
            ref={button}
            label={say(busy ? "passkey.busy" : "passkeys.useNew")}
            onPress={() => void once(() => use(made))}
            disabled={busy}
          />
          <PillButton label={say("common.cancel")} onPress={drop} disabled={busy} />
        </>
      ) : (
        <Confirm
          question={say(key.byWords ? "passkeys.connectWordsBody" : "passkeys.connectBody")}
          confirmLabel={say(
            busy ? "passkeys.working" : key.byWords ? "passkeys.connectWords" : "passkeys.connect",
          )}
          cancelLabel={say("common.cancel")}
          onConfirm={() => void once(() => connect(made))}
          onCancel={drop}
          busy={busy}
          inScroll
          {...key.confirm}
        />
      )}
    </Panel>
  );
}

/** One passkey, and the way to take it off the list. */
function PasskeyPanel({
  passkey,
  devices,
  isUnsure,
  api,
  onGone,
}: {
  passkey: Passkey;
  devices: readonly Device[];
  /** The devices are not read yet. */
  isUnsure: boolean;
  api: AccountApi;
  onGone: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const { name, madeAt, opened, credentialId, takenAt, takenBy } = passkey;
  const by = devices.find(({ id }) => id === takenBy);
  const newUntil = devices.find(({ own }) => own)?.newUntil ?? null;
  return (
    <Panel gap="md" testID="passkey">
      <Text variant="title" level={2}>
        {namedOr(name, say("passkeys.noName"))}
      </Text>
      {credentialId === null && <Text>{say("passkeys.keyFile")}</Text>}
      <Text>{intl.formatMessage({ id: "passkeys.madeOn" }, { date: dayOf(intl, madeAt) })}</Text>
      {takenAt !== null && (
        <Text>
          {by === undefined
            ? intl.formatMessage({ id: "passkeys.byUnknown" }, { date: dayOf(intl, takenAt) })
            : by.own
              ? intl.formatMessage({ id: "passkeys.byThis" }, { date: dayOf(intl, takenAt) })
              : intl.formatMessage(
                  { id: "passkeys.byOther" },
                  { date: dayOf(intl, takenAt), signedIn: dateOf(by.signedInAt) },
                )}
        </Text>
      )}
      {!opened && <Text>{say("replace.passkeyUnused")}</Text>}
      {isUnsure ? null : newUntil === null ? (
        <Remove id={passkey.id} api={api} onGone={onGone} />
      ) : (
        <Text>{intl.formatMessage({ id: "passkeys.removeFrom" }, { date: dateOf(newUntil) })}</Text>
      )}
    </Panel>
  );
}

/**
 * Whoever held the passkey may have opened the key to the account with it, so
 * the first question is who has it, and a removal is for one that nobody else
 * can have. A new key is the answer to the rest.
 */
function Remove({
  id,
  api,
  onGone,
}: {
  id: string;
  api: AccountApi;
  /** The list is without it. */
  onGone: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const linkTo = useLinkTo();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [isGone, setGone] = useState(false);
  const { busy, problem, setProblem, unsent, make, again } = useChange(
    api,
    "passkeys.removed",
    (known) => known.filter((one) => one.id !== id),
  );
  const key = useOwnKey(api, { problem, busy, among: (one) => one.id !== id });
  const once = useOneAtATime();
  const { items } = useSnapshot(storesFor(api).passkeys);
  const isLast = items.every((one) => one.id === id);
  const ended = (answer: Outcome<null>) => {
    if (answer.ok) onGone();
  };
  const close = () => {
    setGone(false);
    key.drop();
    setProblem(null);
    cancel();
  };
  if (unsent !== null) {
    return (
      <>
        {problem !== null && !busy && <ProblemNotice problem={problem} />}
        <Unsent busy={busy} onPress={() => void again(unsent).then(ended)} />
      </>
    );
  }
  if (!confirming) {
    return <PillButton ref={trigger} label={say("passkeys.remove")} onPress={ask} />;
  }
  if (!isGone) {
    return (
      <>
        <Confirm
          question={say("passkeys.removeAsk")}
          confirmLabel={say("passkeys.nobodyElse")}
          cancelLabel={say("common.cancel")}
          onConfirm={() => setGone(true)}
          onCancel={close}
          inScroll
        />
        <PillButton label={say("passkeys.somebodyElse")} {...linkTo(REPLACE_PATH)} />
      </>
    );
  }
  return (
    <>
      <Confirm
        key="remove"
        question={say(isLast ? "passkeys.removeLast" : "passkeys.removeConfirm")}
        confirmLabel={say(
          busy ? "passkeys.working" : key.byWords ? "passkeys.removeWords" : "passkeys.removeWith",
        )}
        cancelLabel={say("common.cancel")}
        onConfirm={() => void once(() => make(key.take, () => ({ remove: id })).then(ended))}
        onCancel={close}
        busy={busy}
        inScroll
        {...key.confirm}
      />
      {problem !== null && !busy && !key.told && <ProblemNotice problem={problem} />}
    </>
  );
}

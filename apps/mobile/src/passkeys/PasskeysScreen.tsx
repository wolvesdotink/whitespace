import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import type { Device } from "../devices/devices";
import { REPLACE_PATH } from "../devices/replacement";
import { useComesBack } from "../email/useComesBack";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { AccountApi, Outcome } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { AddKeyFile } from "./KeyFile";
import { without } from "./known";
import {
  dayOf,
  KEY_AWAY_PATH,
  MOST,
  type NewPasskey,
  namedOr,
  type Passkey,
  toCheck,
  wantsId,
} from "./passkeys";
import { RequestPanel, UseOnce, Waiting } from "./Requests";
import { Unsent, useChange } from "./useChange";
import { useOwnKey } from "./useOwnKey";
import { useOneAtATime, useQuestion } from "./useQuestion";
import { useWish } from "./wish";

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
  const [gone, onGone] = useReducer((times: number) => times + 1, 0);
  // Only once the panel left: a button that is still there holds the focus.
  useEffect(() => {
    if (gone > 0) refocus(top.current);
  }, [gone]);
  const comesBack = useComesBack(api);
  const requests = meta?.requests ?? [];
  const own = requests.find((one) => one.own);
  const wish = useWish(api, items);
  const unused = wish.listed?.opened === false ? wish.listed : null;
  // A device that holds the key makes the first one alone.
  const holdsKey = meta?.holdsRootKey === true;
  const isFirst = holdsKey && items.length === 0;
  const asksForFile = holdsKey && toCheck(items, api.passkeys.offered) === "keyFile";
  return (
    <DecisionsPage
      list={passkeys}
      words={WORDS}
      testID="passkeys"
      action={
        <View ref={top} tabIndex={-1} style={{ gap: theme.space.md }}>
          {requests.map(
            (request) =>
              !request.own && (
                <RequestPanel
                  key={wantsId(request)}
                  {...{ request, api, onGone }}
                  devices={known}
                />
              ),
          )}
          {items.length === 1 && comesBack !== "yes" && (
            <Text>
              {intl.formatMessage({
                id: items[0]?.credentialId === null ? "keyFile.single" : "passkeys.single",
              })}
            </Text>
          )}
          {isFirst ? (
            <PillButton
              label={intl.formatMessage({ id: "account.keep" })}
              {...linkTo("/recovery-phrase")}
            />
          ) : own !== undefined ? (
            <Waiting api={api} device={own.device} onGone={onGone} />
          ) : unused !== null ? (
            <UseOnce api={api} passkey={unused} settle={wish.settle} onGone={onGone} />
          ) : (
            api.passkeys.offered &&
            meta !== undefined && (
              <Add
                api={api}
                wish={wish}
                canAsk={known.some((one) => !one.own && one.endedAt === null)}
                onAsked={onGone}
              />
            )
          )}
          {asksForFile && (
            <>
              <Text>{intl.formatMessage({ id: "keyFile.check.body" })}</Text>
              <PillButton
                label={intl.formatMessage({ id: "keyFile.check.title" })}
                {...linkTo("/recovery-phrase")}
              />
            </>
          )}
          <AddKeyFile api={api} />
          <Text>{intl.formatMessage({ id: "passkeys.phoneCode" })}</Text>
          <PillButton label={intl.formatMessage({ id: "away.title" })} {...linkTo(KEY_AWAY_PATH)} />
        </View>
      }
    >
      {(passkey) => (
        <PasskeyPanel key={passkey.id} {...{ passkey, api, onGone, isUnsure }} devices={known} />
      )}
    </DecisionsPage>
  );
}

/**
 * Makes another passkey, and then puts it on the list with one that opens the
 * account already. In this order nothing holds the key to the account between
 * two presses. One that never gets on the list opens nothing.
 */
function Add({
  api,
  wish,
  canAsk,
  onAsked,
}: {
  api: AccountApi;
  wish: ReturnType<typeof useWish>;
  /** Whether another device is there that could agree. */
  canAsk: boolean;
  onAsked: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const { passkeys, announcer } = storesFor(api);
  const { items } = useSnapshot(passkeys);
  const [profile, readName] = useRead(api.readProfile, false);
  const handle = profile?.ok ? profile.value?.handle : undefined;
  // The one that nobody agreed to is still in the password manager.
  const [unanswered] = useState<NewPasskey | null>(() =>
    wish.asked && wish.listed === null ? { id: wish.asked, secret: null } : null,
  );
  const [made, setMade] = useState(unanswered);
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

  const forget = () => {
    if (wish.asked !== null) wish.end();
    keep(null);
  };
  const drop = () => {
    close();
    forget();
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
    if (why === "no_secret" || why === "unsupported") forget();
  };
  /** The account has a passkey of this device now, however it got it. */
  const added = () => {
    drop();
    wish.end();
  };
  const connect = async ({ id, secret }: NewPasskey) => {
    if (secret === null) return;
    // Its reader wipes what it gets, and a sheet that was closed leaves the rest to the next press.
    const answer = await make(key.take, () => ({ add: { id, secret: secret.slice() } }));
    if (answer.ok) added();
  };
  const askOthers = async ({ id, secret }: NewPasskey) => {
    if (secret === null) return;
    key.drop();
    // Before the answer, which can get lost.
    wish.ask(id);
    const asked = await during(() => api.passkeys.request({ id, secret: secret.slice() }));
    if (!asked.ok) return;
    await passkeys.refresh();
    // The panel stays where the list could not be read, and needs the secret no more.
    keep(null);
    announcer.say("passkeys.asked");
    onAsked();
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
          onPress={() => void again(unsent).then((answer) => answer.ok && added())}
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
          <Text>{say(made === unanswered ? "passkeys.unanswered" : "passkeys.useNewBody")}</Text>
          <PillButton
            ref={button}
            label={say(busy ? "passkey.busy" : "passkeys.useNew")}
            onPress={() => void once(() => use(made))}
            disabled={busy}
          />
          <PillButton
            label={say(made === unanswered ? "passkeys.giveUp" : "common.cancel")}
            onPress={drop}
            disabled={busy}
          />
        </>
      ) : (
        <>
          <Confirm
            question={say(key.byWords ? "passkeys.connectWordsBody" : "passkeys.connectBody")}
            confirmLabel={say(
              busy
                ? "passkeys.working"
                : key.byWords
                  ? "passkeys.connectWords"
                  : "passkeys.connect",
            )}
            cancelLabel={say("common.cancel")}
            onConfirm={() => void once(() => connect(made))}
            onCancel={drop}
            busy={busy}
            inScroll
            {...key.confirm}
          />
          {canAsk && (
            <>
              <Text>{say("passkeys.askBody")}</Text>
              <PillButton
                label={say("passkeys.ask")}
                onPress={() => void once(() => askOthers(made))}
                disabled={busy}
              />
            </>
          )}
        </>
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
        <Remove id={passkey.id} isFile={credentialId === null} api={api} onGone={onGone} />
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
  isFile,
  api,
  onGone,
}: {
  id: string;
  isFile: boolean;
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
    isFile ? "keyFile.removed" : "passkeys.removed",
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
    return (
      <PillButton
        ref={trigger}
        label={say(isFile ? "keyFile.remove" : "passkeys.remove")}
        onPress={ask}
      />
    );
  }
  if (!isGone) {
    return (
      <>
        <Confirm
          question={say(isFile ? "keyFile.removeAsk" : "passkeys.removeAsk")}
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
        question={say(
          isLast
            ? "passkeys.removeLast"
            : isFile
              ? "keyFile.removeConfirm"
              : "passkeys.removeConfirm",
        )}
        confirmLabel={say(
          busy
            ? "passkeys.working"
            : key.byWords
              ? "passkeys.removeWords"
              : isFile
                ? "keyFile.removeWith"
                : "passkeys.removeWith",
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

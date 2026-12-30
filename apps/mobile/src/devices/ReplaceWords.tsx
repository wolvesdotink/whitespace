import type { MessageId } from "@whitespace/i18n";
import { Checkbox, List, Panel, PillButton, Text } from "@whitespace/ui";
import {
  type ComponentRef,
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useSystemBack } from "../components/systemBack";
import type { EmailState } from "../email/email";
import { isolate } from "../i18n/isolate";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { KeepPhrase } from "../onboarding/KeepPhrase";
import { PhraseField } from "../onboarding/PhraseField";
import { LockNote } from "../passkeys/LockNote";
import { dayOf, namedOr, PASSKEYS_PATH, type Passkey } from "../passkeys/passkeys";
import { useFileQuestion, useOneAtATime, useQuestion } from "../passkeys/useQuestion";
import type { AccountApi } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { DevicePanel } from "./DevicesScreen";
import { DEVICES_PATH, type Device, SHOWN } from "./devices";
import { ReplacementOutcome } from "./ReplacementOutcome";
import type { NotSent, Ready } from "./replacement";

type Form = {
  readonly step: "old" | "devices" | "new" | "touch";
  readonly old: string;
  /** The ids of the devices and passkeys the person ticked. */
  readonly keep: readonly string[];
  /** Outside the step `new`, these are on the person's paper. */
  readonly fresh: string;
};
const EMPTY: Form = { step: "old", old: "", keep: [], fresh: "" };

/** Whether the new key takes no address along: the account has none, or the hub keeps none. */
const isNone = (state: EmailState | null) =>
  state === null || (state.address === null && state.fits);

/**
 * Makes a new key for the account. The person sees every device and passkey
 * and ticks what stays, and then one of these passkeys makes the key, of which
 * nobody sees anything. A key file is one of them here, with a button of its
 * own. Where the account has none that this device can use, or the person asks
 * for it, the key comes with 24 words: what stays,
 * the new ones written down and typed back, and only then the change is sent.
 * That takes the old words or any passkey of today, also one that goes: who
 * has a single one, and no words, must be able to leave it behind. The words are in this component's memory alone, so
 * closing it before that leaves everything as it was. What became of a change
 * that was sent is in the store, and every screen says it.
 *
 * `without` names devices that somebody else signed in on. They go, or, while
 * this device is too new for a new key, the person blocks them here.
 */
export function ReplaceWords({
  api,
  leave,
  without = [],
}: {
  api: AccountApi;
  leave: () => void;
  without?: readonly string[];
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { replacement: store, devices: listed, passkeys: opening } = storesFor(api);
  const known = useSnapshot(listed).meta?.devices ?? [];
  const { said } = useSnapshot(store);
  const [ready, setReady] = useState<Ready | null>(null);
  const [notSent, setNotSent] = useState<NotSent | null>(null);
  /** Counts the wrong phrases, so that the same one twice is told twice. */
  const [mistakes, setMistakes] = useState(0);
  const [{ step, old, keep, fresh }, setForm] = useState(EMPTY);
  const [shown, setShown] = useState(SHOWN);
  /**
   * The person types the two phrases of a refused change again. It ends with
   * every answer that the store has, which then shows, whatever it is.
   */
  const [again, setAgain] = useState(said?.kind === "refused");
  const [asksWords, setAsksWords] = useState(false);
  const [typesOld, setTypesOld] = useState(false);
  const [busy, setBusy] = useState(false);
  const change = (next: Partial<Form>) => setForm((form) => ({ ...form, ...next }));
  const say = (id: MessageId) => intl.formatMessage({ id });
  const passkeys = ready?.passkeys ?? [];
  const usable = passkeys.filter((one) => one.credentialId !== null);
  const files = passkeys.filter((one) => one.credentialId === null);
  const { offered, keyFile } = api.passkeys;
  const canTouch = offered && usable.length > 0;
  const canChoose = keyFile !== undefined && files.length > 0;
  const opens = canTouch || canChoose;
  // A refused change goes again with the key that it had.
  const byPasskey = again ? said?.byPasskey === true : !asksWords && opens;
  /** A passkey opens the old key for a new one with words. */
  const touchesOld = !byPasskey && opens && !typesOld && ready?.held !== true;

  // Once the person read what became of a change, the page is done.
  const told = useRef(false);
  useEffect(() => {
    if (said !== null) told.current = true;
    else if (told.current) leave();
  }, [said, leave]);

  // Read each time, since an address that came is what the person must see here.
  // Nothing waits for the answer.
  const [mail] = useRead(api.email.read, false);
  const alongside = mail !== null && !(mail.ok && isNone(mail.value)) && (
    <Text testID="replace-address">
      {mail.ok && mail.value?.address
        ? intl.formatMessage(
            { id: "replace.address" },
            {
              address: isolate(mail.value.address.text),
              wayBack: mail.value.address.use === "way-back" ? "yes" : "no",
            },
          )
        : say("replace.addressUnread")}
    </Text>
  );

  const open = useCallback(async () => {
    setReady(null);
    setNotSent(null);
    const answer = await store.prepare();
    if (answer === null) return setAgain(false);
    if (answer.kind !== "ready") return setNotSent(answer);
    // Those that signed in long ago come first: they are the person's own.
    const others = answer.devices
      .filter((device) => !device.own && device.endedAt === null)
      .sort((a, b) => (a.newUntil ?? 0) - (b.newUntil ?? 0) || b.signedInAt - a.signedInAt);
    setReady({ ...answer, devices: others });
  }, [store]);
  useEffect(() => void open(), [open]);
  // Somebody creates another passkey on its own page, and this one waits below.
  const { items } = useSnapshot(opening);
  const seen = useRef(items);
  useEffect(() => {
    if (seen.current === items) return;
    seen.current = items;
    const isSame = items.map(({ id }) => id).join() === ready?.passkeys.map(({ id }) => id).join();
    if (!isSame && step === "devices" && fresh === "" && !busy && said === null) void open();
  }, [items, ready, step, fresh, busy, said, open]);

  const start = () => {
    told.current = false;
    setAgain(said?.kind === "refused");
    setAsksWords(false);
    setTypesOld(false);
    setForm(EMPTY);
    void open();
  };
  const mistake = (wrong: Extract<NotSent, { kind: "words" }>) => {
    setNotSent(wrong);
    setMistakes((count) => count + 1);
    change({ step: wrong.which });
  };
  const asking = useQuestion(api.passkeys.question);
  const locked = useQuestion(api.screenLock?.question);
  const file = useFileQuestion(keyFile);
  /** What the person took last, which another try takes again. */
  const [way, setWay] = useState<"passkey" | "file">("passkey");
  const isOff = busy && !asking.isAsked && !file.isAsked;
  /** The person went back while the sheet was open, which closes it. */
  const stopped = useRef(false);
  // A browser takes the focus from a button that is off, and a closed sheet leaves it there.
  const touch = useRef<ComponentRef<typeof PillButton>>(null);
  const wasBusy = useRef(false);
  useEffect(() => {
    if (wasBusy.current && !busy) refocus(touch.current);
    wasBusy.current = busy;
  }, [busy]);
  const once = useOneAtATime();
  const send = (by = way, loseBackups = false) => once(() => sendNow(by, loseBackups));
  const sendNow = async (by: typeof way, loseBackups: boolean) => {
    if (ready === null) return;
    setBusy(true);
    setWay(by);
    stopped.current = false;
    const isKept = ({ id }: Device | Passkey) => keep.includes(id);
    const kept = {
      keep: ready.devices.filter(isKept),
      keepPasskeys: passkeys.filter(isKept),
      loseBackups,
    };
    let answer: NotSent | null;
    if (byPasskey || touchesOld) {
      // The new key goes to one that stays. The old one opens with any.
      const among = byPasskey ? kept.keepPasskeys : usable;
      const used = await (by === "file"
        ? file.choose()
        : asking.ask(() => api.passkeys.use(among)));
      // Everything stands as before the press, also the question whether to stop.
      if (!used.ok && stopped.current) return setBusy(false);
      answer = used.ok
        ? await store.replace({ from: used.value, fresh: byPasskey ? null : fresh, ...kept })
        : { kind: "problem", problem: used.problem };
    } else {
      const from = ready.held ? null : old;
      answer = await locked.ask(() => store.replace({ from, fresh, ...kept }));
    }
    setBusy(false);
    if (answer?.kind === "words") return mistake(answer);
    setNotSent(answer);
    if (answer !== null) return;
    setAgain(false);
    setForm(EMPTY);
  };
  const finish = async () => (touchesOld ? change({ step: "touch" }) : send());
  const toNew = async () => {
    if (fresh !== "") return finish();
    change({ step: "new", ...(!again && { fresh: api.replacement.fresh() }) });
  };
  const checkOld = async () => {
    if (byPasskey || touchesOld) return change({ step: "devices" });
    const wrong = ready?.held === true ? null : await api.replacement.check(old);
    if (wrong !== null) return mistake({ kind: "words", which: "old", problem: wrong });
    setNotSent(null);
    if (ready?.devices.length === 0 && passkeys.length === 0) await toNew();
    else change({ step: "devices" });
  };

  // The words on the person's paper that a next visit would not know. `KeepPhrase` asks by itself.
  const keeping = step === "new" && (notSent === null || notSent.kind === "words");
  const written =
    fresh !== "" && !again && said === null && !keeping && notSent?.kind !== "words_used";
  const { confirming, ask, cancel, trigger } = useConfirmation(written ? notSent : undefined);
  const stop = () => {
    // Its answer would still make the new key.
    stopped.current = true;
    asking.close();
    file.close();
    (written ? ask : leave)();
  };
  // On a blocked device the steps are no page of their own.
  const leaveAnyway = useSystemBack(() => {
    if (!isOff) (confirming ? cancel : stop)();
  }, isOff || written);
  const back = {
    back: stop,
    backDisabled: isOff,
    heading: trigger,
    question: confirming && (
      <Confirm
        question={say("replace.confirmStop")}
        confirmLabel={say("replace.stop")}
        cancelLabel={say("common.cancel")}
        onConfirm={() => leaveAnyway(leave)}
        onCancel={cancel}
        busy={isOff}
      />
    ),
  };
  if (said !== null && !(again && said.kind === "refused")) {
    return (
      <Step key="said" title={say("replace.title")} moved {...back}>
        <ReplacementOutcome api={api} said={said} store={store} start={start} />
      </Step>
    );
  }
  // The sheet was closed, or the passkey was another one: the choice stands, and so does the button.
  const isTouch =
    (step === "devices" || step === "touch") &&
    notSent?.kind === "problem" &&
    (notSent.problem.kind === "passkey" || notSent.problem.kind === "key_file");
  const sending = say(
    asking.isAsked ? "passkey.busy" : file.isAsked ? "keyFile.choose" : "replace.sending",
  );
  if (notSent !== null && notSent.kind !== "words" && !isTouch) {
    const texts: Record<typeof notSent.kind, MessageId[]> = {
      too_new: ["replace.tooNewHelp"],
      too_many: ["replace.tooMany"],
      list_changed: [
        "replace.listChanged",
        ...(byPasskey ? [] : (["replace.listChangedWords"] as const)),
      ],
      words_used: ["replace.wordsUsed"],
      backups_lost: ["replace.backupsLost"],
      problem: [],
    };
    const problem = notSent.kind === "problem" ? messageOf(notSent.problem) : null;
    return (
      <Step key={notSent.kind} title={say("replace.title")} moved {...back}>
        {notSent.kind === "too_new" ? (
          <Text>
            {intl.formatMessage({ id: "replace.tooNew" }, { date: dateOf(notSent.until) })}
          </Text>
        ) : (
          !again && <Text>{say("replace.nothingChanged")}</Text>
        )}
        {(again || (fresh !== "" && notSent.kind !== "words_used")) && (
          <Text>{say(byPasskey ? "replace.waitingPasskey" : "replace.waiting")}</Text>
        )}
        {problem !== null && (
          <Text role="alert">{intl.formatMessage({ id: problem.id }, problem.values)}</Text>
        )}
        {texts[notSent.kind].map((id) => (
          <Text key={id}>{say(id)}</Text>
        ))}
        {notSent.kind === "too_new" &&
          known
            .filter(({ id }) => without.includes(id))
            .map((device) => (
              <DevicePanel
                key={device.id}
                device={device}
                own={known.find(({ own }) => own)}
                api={api}
                asked={without.length === 1}
              />
            ))}
        {(notSent.kind === "too_new" || notSent.kind === "too_many") && (
          <PillButton label={say("devices.title")} {...linkTo(DEVICES_PATH)} />
        )}
        {notSent.kind === "list_changed" && (
          <PillButton
            label={say("replace.chooseAgain")}
            onPress={() => {
              // None stays ticked: what the person knew a device by may be what changed.
              change({ step: "devices", keep: [] });
              void open();
            }}
          />
        )}
        {notSent.kind === "words_used" && (
          <PillButton
            label={say("replace.otherWords")}
            onPress={() => {
              change({ step: "new", fresh: api.replacement.fresh() });
              setNotSent(null);
            }}
          />
        )}
        {notSent.kind === "backups_lost" && (
          <PillButton
            label={busy ? sending : say("replace.loseBackups")}
            onPress={() => void send(way, true)}
            disabled={busy}
          />
        )}
        {notSent.kind === "problem" && (
          <PillButton
            label={busy ? sending : say("common.tryAgain")}
            onPress={() => void (ready !== null ? send() : open())}
            disabled={busy}
          />
        )}
      </Step>
    );
  }
  if (ready === null) {
    return (
      <Step title={say("replace.title")} {...back}>
        <Text aria-live="polite">{say("replace.loading")}</Text>
      </Step>
    );
  }
  const wrong = notSent === null ? null : messageOf(notSent.problem);
  const field = (value: string, onChangeText: (typed: string) => void) => (
    <PhraseField
      value={value}
      onChangeText={onChangeText}
      disabled={busy}
      {...(wrong !== null && {
        error: intl.formatMessage({ id: wrong.id }, wrong.values),
        errorKey: mistakes,
      })}
    />
  );
  const next = (onPress: () => unknown, disabled = false) => (
    <PillButton
      variant="primary"
      label={say(busy ? "replace.sending" : "replace.next")}
      onPress={() => void onPress()}
      disabled={disabled}
    />
  );
  const waysOf = (among: readonly Passkey[]) =>
    (
      [
        { by: "passkey", label: "replace.withPasskey", can: canTouch, some: usable },
        { by: "file", label: "replace.withKeyFile", can: canChoose, some: files },
      ] as const
    ).map(
      ({ by, label, can, some }) =>
        can && (
          <PillButton
            key={by}
            {...(way === by && { ref: touch })}
            variant="primary"
            label={busy && way === by ? sending : say(label)}
            onPress={() => void send(by)}
            disabled={busy || !some.some((one) => among.includes(one))}
          />
        ),
    );
  const refusal = notSent !== null && "problem" in notSent && !busy && (
    <ProblemNotice problem={notSent.problem} />
  );
  switch (step) {
    case "old": {
      const types = !byPasskey && !touchesOld && !ready.held;
      const points = ["pointDevices", "pointRead", "pointStays"] as const;
      const withPaper = byPasskey ? points : ([...points, "pointPaper"] as const);
      return (
        <Step
          key={step}
          title={say("replace.title")}
          moved={again}
          {...back}
          actions={
            <>
              {byPasskey && !again && (
                <PillButton label={say("replace.useWords")} onPress={() => setAsksWords(true)} />
              )}
              {touchesOld && (
                <PillButton label={say("replace.typeInstead")} onPress={() => setTypesOld(true)} />
              )}
              {next(checkOld, types && old.trim() === "")}
            </>
          }
        >
          <Text>
            {say(
              again
                ? byPasskey
                  ? "replace.refusedPasskeyHelp"
                  : "replace.refusedHelp"
                : byPasskey
                  ? "replace.bodyPasskey"
                  : "replace.body",
            )}
          </Text>
          {!again && <List items={withPaper.map((id) => say(`replace.${id}`))} />}
          {!byPasskey && ready.held && <Text>{say("replace.held")}</Text>}
          {!byPasskey && ready.held && <LockNote lock={api.screenLock} />}
          {touchesOld && <Text>{say("replace.touchOld")}</Text>}
          {types && <Text>{say("replace.typeOld")}</Text>}
          {types && field(old, (typed) => change({ old: typed }))}
          {ready.devices.length === 0 && passkeys.length === 0 && alongside}
        </Step>
      );
    }
    case "devices": {
      const tick = (id: string) => ({
        checked: keep.includes(id),
        onChange: (on: boolean) =>
          change({ keep: on ? [...keep, id] : keep.filter((one) => one !== id) }),
        disabled: busy,
      });
      const [gone, others] = [true, false].map((goes) =>
        ready.devices.filter(({ id }) => without.includes(id) === goes),
      );
      return (
        <Step
          key={step}
          title={say(passkeys.length > 0 ? "replace.chooseTitle" : "replace.devicesTitle")}
          moved
          {...back}
          actions={byPasskey ? waysOf(passkeys.filter(({ id }) => keep.includes(id))) : next(toNew)}
        >
          {refusal}
          {passkeys.length > 0 && (
            <>
              <Text variant="title" level={2}>
                {say("replace.passkeysTitle")}
              </Text>
              <Text>{say(byPasskey ? "replace.passkeysBody" : "replace.passkeysWords")}</Text>
              {passkeys.map(({ id, name, madeAt, opened }) => (
                <Checkbox
                  key={id}
                  testID="keep-passkey"
                  label={intl.formatMessage(
                    { id: "replace.passkey" },
                    { name: namedOr(name, say("passkeys.noName")), date: dayOf(intl, madeAt) },
                  )}
                  {...(!opened && { hint: say("replace.passkeyUnused") })}
                  {...tick(id)}
                />
              ))}
              {byPasskey &&
                (canTouch ? usable.length : 0) + (canChoose ? files.length : 0) === 1 && (
                  <>
                    <Text>{say("replace.single")}</Text>
                    <PillButton
                      label={say(canTouch ? "passkeys.add" : "keyFile.make")}
                      {...linkTo(PASSKEYS_PATH)}
                    />
                  </>
                )}
              <Text variant="title" level={2}>
                {say("replace.devicesTitle")}
              </Text>
            </>
          )}
          {gone?.map(({ id, signedInAt }) => (
            <Text key={id}>
              {intl.formatMessage({ id: "replace.goes" }, { date: dateOf(signedInAt) })}
            </Text>
          ))}
          <Text>{say("replace.devicesBody")}</Text>
          <Checkbox label={say("replace.thisDevice")} checked disabled onChange={() => {}} />
          {others?.slice(0, shown).map(({ id, signedInAt, pausedUntil, newUntil }) => (
            <Checkbox
              key={id}
              testID="keep-device"
              label={intl.formatMessage({ id: "devices.signedIn" }, { date: dateOf(signedInAt) })}
              {...(pausedUntil !== null
                ? { hint: say("replace.devicePaused") }
                : newUntil !== null && { hint: say("replace.deviceNew") })}
              {...tick(id)}
            />
          ))}
          {(others?.length ?? 0) > shown && (
            <PillButton label={say("devices.more")} onPress={() => setShown(shown + SHOWN)} />
          )}
          {alongside}
        </Step>
      );
    }
    case "new":
      return again ? (
        <Step
          key={step}
          title={say("replace.typeNew")}
          moved
          {...back}
          actions={next(finish, fresh.trim() === "")}
        >
          {field(fresh, (typed) => change({ fresh: typed }))}
        </Step>
      ) : (
        <KeepPhrase
          replaces
          {...(touchesOld && { finish: "replace.check" })}
          read={async () => ({ ok: true, value: fresh.split(" ") })}
          onKept={async (): Promise<Problem | null> => {
            await finish();
            return null;
          }}
          onLater={leave}
          askLater
        />
      );
    case "touch":
      return (
        <Step
          key={step}
          title={say("replace.touchTitle")}
          moved
          {...back}
          actions={waysOf(passkeys)}
        >
          {refusal}
          <Text>{say("replace.touchBody")}</Text>
        </Step>
      );
  }
}

/**
 * One step. With `moved`, focus goes to its heading: the button that led there is gone. An open
 * `question` takes the place of the actions.
 */
function Step({
  title,
  moved = false,
  heading,
  question,
  actions,
  children,
  ...back
}: {
  title: string;
  moved?: boolean;
  heading: RefObject<FocusTarget | null>;
  question: ReactNode;
  back: () => void;
  backDisabled: boolean;
  actions?: ReactNode;
  children: ReactNode;
}) {
  useEffect(() => {
    if (moved) focus(heading.current);
  }, [moved, heading]);
  const bar = question || actions;
  return (
    <ActionScreen testID="replace-words" {...back} {...(bar !== undefined && { actions: bar })}>
      <View ref={heading} tabIndex={-1}>
        <Text variant="headline" level={1}>
          {title}
        </Text>
      </View>
      <Panel gap="lg">{children}</Panel>
    </ActionScreen>
  );
}

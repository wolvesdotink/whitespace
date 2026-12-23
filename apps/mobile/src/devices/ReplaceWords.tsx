import type { MessageId } from "@whitespace/i18n";
import { Checkbox, List, Panel, PillButton, Text } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { useLinkTo } from "../navigation/useLinkTo";
import { KeepPhrase } from "../onboarding/KeepPhrase";
import { PhraseField } from "../onboarding/PhraseField";
import type { AccountApi } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { DEVICES_PATH, SHOWN } from "./devices";
import { ReplacementOutcome } from "./ReplacementOutcome";
import type { NotSent, Ready } from "./replacement";

type Form = {
  readonly step: "old" | "devices" | "new";
  readonly old: string;
  /** The ids of the devices the person ticked. */
  readonly keep: readonly string[];
  readonly fresh: string;
  /** The person showed that the new words are on their paper. */
  readonly written: boolean;
};
const EMPTY: Form = { step: "old", old: "", keep: [], fresh: "", written: false };

/**
 * Replaces the 24 words: the old ones, the devices that stay, the new ones
 * written down and typed back, and only then the change is sent. The words
 * are in this component's memory alone, so closing it before that leaves
 * everything as it was. What became of a change that was sent is in the
 * store, and every screen says it.
 */
export function ReplaceWords({ api, leave }: { api: AccountApi; leave: () => void }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { replacement: store } = storesFor(api);
  const { said } = useSnapshot(store);
  const [ready, setReady] = useState<Ready | null>(null);
  const [notSent, setNotSent] = useState<NotSent | null>(null);
  const [{ step, old, keep, fresh, written }, setForm] = useState(EMPTY);
  const [shown, setShown] = useState(SHOWN);
  /** The hub refused the change that waits: the person types its two phrases again. */
  const [again, setAgain] = useState(false);
  const [busy, setBusy] = useState(false);
  const change = (next: Partial<Form>) => setForm((form) => ({ ...form, ...next }));
  const say = (id: MessageId) => intl.formatMessage({ id });

  // Once the person read what became of a change, the page is done.
  const told = useRef(false);
  useEffect(() => {
    if (said !== null) told.current = true;
    else if (told.current) leave();
  }, [said, leave]);

  const open = useCallback(async () => {
    setReady(null);
    setNotSent(null);
    const answer = await store.prepare();
    if (answer?.kind !== "ready") return setNotSent(answer);
    // Those that signed in long ago come first: they are the person's own.
    const others = answer.devices
      .filter((device) => !device.own && device.endedAt === null)
      .sort((a, b) => (a.newUntil ?? 0) - (b.newUntil ?? 0) || b.signedInAt - a.signedInAt);
    setReady({ ...answer, devices: others });
  }, [store]);
  useEffect(() => void open(), [open]);

  const start = () => {
    told.current = false;
    setAgain(said?.kind === "waiting");
    setForm(EMPTY);
    void open();
  };
  const send = async () => {
    if (ready === null || busy) return;
    setBusy(true);
    const kept = ready.devices.filter(({ id }) => keep.includes(id));
    const answer = await store.replace({ old: ready.held ? null : old, fresh, keep: kept });
    setBusy(false);
    setNotSent(answer);
    if (answer?.kind === "words") return change({ step: answer.which });
    if (answer !== null) return;
    setAgain(false);
    setForm(EMPTY);
  };
  const toNew = () => {
    if (written) return void send();
    change({ step: "new", ...(!again && fresh === "" && { fresh: api.replacement.fresh() }) });
  };
  const checkOld = async () => {
    const wrong = ready?.held === true ? null : await api.replacement.check(old);
    if (wrong !== null) return setNotSent({ kind: "words", which: "old", problem: wrong });
    setNotSent(null);
    if (ready?.devices.length === 0) toNew();
    else change({ step: "devices" });
  };

  const back = { back: leave, backDisabled: busy };
  if (said !== null && !(again && said.kind === "waiting")) {
    return (
      <Step key="said" title={say("replace.title")} moved {...back}>
        <ReplacementOutcome said={said} store={store} start={start} />
      </Step>
    );
  }
  if (notSent !== null && notSent.kind !== "words") {
    const texts: Record<typeof notSent.kind, MessageId[]> = {
      too_new: ["replace.tooNewHelp"],
      too_many: ["replace.tooMany"],
      list_changed: ["replace.listChanged"],
      words_used: ["replace.wordsUsed"],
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
        {(again || (written && notSent.kind !== "words_used")) && (
          <Text>{say("replace.waiting")}</Text>
        )}
        {problem !== null && (
          <Text role="alert">{intl.formatMessage({ id: problem.id }, problem.values)}</Text>
        )}
        {texts[notSent.kind].map((id) => (
          <Text key={id}>{say(id)}</Text>
        ))}
        {notSent.kind === "too_new" && (
          <PillButton label={say("devices.title")} {...linkTo(DEVICES_PATH)} />
        )}
        {notSent.kind === "list_changed" && (
          <PillButton
            label={say("replace.chooseAgain")}
            onPress={() => {
              change({ step: "devices" });
              void open();
            }}
          />
        )}
        {notSent.kind === "words_used" && (
          <PillButton
            label={say("replace.otherWords")}
            onPress={() => {
              change({ step: "new", fresh: api.replacement.fresh(), written: false });
              setNotSent(null);
            }}
          />
        )}
        {notSent.kind === "problem" && (
          <PillButton
            label={say(busy ? "replace.sending" : "common.tryAgain")}
            onPress={() => void (ready !== null && written ? send() : open())}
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
      {...(wrong !== null && { error: intl.formatMessage({ id: wrong.id }, wrong.values) })}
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
  switch (step) {
    case "old": {
      const points = ["pointDevices", "pointRead", "pointStays", "pointPaper"] as const;
      return (
        <Step
          key={step}
          title={say("replace.title")}
          moved={again}
          {...back}
          actions={next(checkOld, !ready.held && old.trim() === "")}
        >
          <Text>{say(again ? "replace.refusedHelp" : "replace.body")}</Text>
          {!again && <List items={points.map((id) => say(`replace.${id}`))} />}
          <Text>{say(ready.held ? "replace.held" : "replace.typeOld")}</Text>
          {!ready.held && field(old, (typed) => change({ old: typed }))}
        </Step>
      );
    }
    case "devices":
      return (
        <Step key={step} title={say("replace.devicesTitle")} moved {...back} actions={next(toNew)}>
          <Text>{say("replace.devicesBody")}</Text>
          <Checkbox label={say("replace.thisDevice")} checked disabled onChange={() => {}} />
          {ready.devices.slice(0, shown).map(({ id, signedInAt, pausedUntil, newUntil }) => (
            <Checkbox
              key={id}
              testID="keep-device"
              label={intl.formatMessage({ id: "devices.signedIn" }, { date: dateOf(signedInAt) })}
              {...(pausedUntil !== null
                ? { hint: say("replace.devicePaused") }
                : newUntil !== null && { hint: say("replace.deviceNew") })}
              checked={keep.includes(id)}
              onChange={(on) => change({ keep: on ? [...keep, id] : keep.filter((k) => k !== id) })}
              disabled={busy}
            />
          ))}
          {ready.devices.length > shown && (
            <PillButton label={say("devices.more")} onPress={() => setShown(shown + SHOWN)} />
          )}
        </Step>
      );
    case "new":
      return again ? (
        <Step
          key={step}
          title={say("replace.typeNew")}
          moved
          {...back}
          actions={next(send, fresh.trim() === "")}
        >
          {field(fresh, (typed) => change({ fresh: typed }))}
        </Step>
      ) : (
        <KeepPhrase
          key={fresh}
          replaces
          read={async () => ({ ok: true, value: fresh.split(" ") })}
          storageKept={null}
          onKept={async (): Promise<Problem | null> => {
            change({ written: true });
            await send();
            return null;
          }}
          onLater={leave}
          askLater
        />
      );
  }
}

/** One step. With `moved`, focus goes to its heading: the button that led there is gone. */
function Step({
  title,
  moved = false,
  actions,
  children,
  ...back
}: {
  title: string;
  moved?: boolean;
  back: () => void;
  backDisabled: boolean;
  actions?: ReactNode;
  children: ReactNode;
}) {
  const heading = useRef<FocusTarget>(null);
  useEffect(() => {
    if (moved) focus(heading.current);
  }, [moved]);
  return (
    <ActionScreen testID="replace-words" {...back} {...(actions !== undefined && { actions })}>
      <View ref={heading} tabIndex={-1}>
        <Text variant="title" level={1}>
          {title}
        </Text>
      </View>
      <Panel gap="lg">{children}</Panel>
    </ActionScreen>
  );
}

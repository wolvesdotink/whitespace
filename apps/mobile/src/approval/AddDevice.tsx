import type { KeyFrom } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Icon, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { Confirm } from "../onboarding/Confirm";
import { LockNote } from "../passkeys/LockNote";
import { useOwnKey } from "../passkeys/useOwnKey";
import { useOneAtATime, useQuestion } from "../passkeys/useQuestion";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import type { Codes } from "./approval";
import { CodePicture } from "./CodePicture";
import { Scanner } from "./Scanner";
import { useExchange } from "./useExchange";

type At =
  | { readonly kind: "scan" | "waiting" | "done" }
  | { readonly kind: "code"; readonly text: string }
  | {
      readonly kind: "digits";
      readonly again: boolean;
      readonly answer: (digits: string) => void;
    }
  | ({ readonly kind: "question" } & Asked)
  | { readonly kind: "failed"; readonly problem: Problem };

type Asked = {
  /** Why the last key opened nothing. */
  readonly problem: Problem | null;
  /** The answer is on its way. */
  readonly busy: boolean;
  readonly answer: (key: { readonly from: KeyFrom | null } | null) => void;
};

/**
 * Lets a new device into the account: it scans the code that the new one
 * shows. Without a camera it shows a code itself, and the person types the six
 * digits of the new device. Then it asks, and the key to the account signs.
 */
export function AddDevice({
  api,
  codes,
  holdsKey,
  onDone,
  onBack,
}: {
  api: AccountApi;
  codes: Codes;
  /** Whether this device still holds the key to the account. A yes is enough then, if nothing else opens it. */
  holdsKey: boolean;
  onDone: () => void;
  onBack: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const exchange = useExchange();
  const [at, setAt] = useState<At>({ kind: "scan" });
  const [trouble, setTrouble] = useState<Problem | null>(null);
  const { passkeys } = storesFor(api);
  const listed = useSnapshot(passkeys);
  // Whoever has a passkey is asked for it, also while this device holds the
  // key. Each start reads the list again, so none that is new is missed.
  const isEnough = holdsKey && listed.first.kind === "ready" && listed.items.length === 0;
  const locked = useQuestion(api.screenLock?.question);
  const start = async (code: string | null) => {
    const signal = exchange();
    void passkeys.refresh();
    const show = (next: At) => {
      if (!signal.aborted) setAt(next);
    };
    show({ kind: "waiting" });
    setTrouble(null);
    const problem = await locked.ask(() =>
      api.approveDevice({
        code,
        signal,
        showCode: ({ text }) => show({ kind: "code", text }),
        askDigits: (again) =>
          new Promise((resolve) => {
            const answer = (digits: string) => {
              show({ kind: "waiting" });
              resolve(digits);
            };
            show({ kind: "digits", again, answer });
          }),
        askKey: (problem) =>
          new Promise((resolve) => {
            const asked = { kind: "question", problem } as const;
            let isAnswered = false;
            const answer: Asked["answer"] = (key) => {
              // One answer counts. A passkey that comes after it opens nothing.
              if (isAnswered) return forget(key);
              isAnswered = true;
              show(key === null ? { kind: "waiting" } : { ...asked, busy: true, answer });
              resolve(key);
            };
            show({ ...asked, busy: false, answer });
          }),
        onTrouble: (why) => {
          if (!signal.aborted) setTrouble(why);
        },
      }),
    );
    show(problem === null ? { kind: "done" } : { kind: "failed", problem });
  };
  const scan = () => {
    exchange();
    setTrouble(null);
    setAt({ kind: "scan" });
  };
  const scanInstead = (label: MessageId) => <PillButton label={say(label)} onPress={scan} />;
  const showCode = <PillButton label={say("approval.noCamera")} onPress={() => void start(null)} />;
  const actions = () => {
    switch (at.kind) {
      case "waiting":
      case "question":
        return undefined;
      case "scan":
        return showCode;
      case "code":
        return scanInstead("approval.scanInstead");
      case "digits":
        return <Digits again={at.again} answer={at.answer} />;
      case "failed":
        return (
          <>
            {showCode}
            {scanInstead("approval.scanAgain")}
          </>
        );
      case "done":
        return <PillButton variant="primary" label={say("approval.done")} onPress={onDone} />;
    }
  };
  const bar = actions();
  return (
    <ActionScreen testID="add-device" back={onBack} {...(bar !== undefined && { actions: bar })}>
      <Panel gap="lg">
        <Icon name="key" decorative />
        <Text variant="title" level={1}>
          {say("approval.addTitle")}
        </Text>
        {at.kind === "failed" && <ProblemNotice problem={at.problem} />}
        {at.kind === "waiting" && (
          <>
            <Text aria-live="polite">{say("approval.waiting")}</Text>
            <Text tone="muted">{say("approval.leave")}</Text>
          </>
        )}
        {at.kind === "scan" && (
          <>
            <Text>{say("approval.addScan")}</Text>
            <Scanner codes={codes} onCode={(text) => void start(text)} />
          </>
        )}
        {at.kind === "code" && (
          <>
            <Text>{say("approval.addShow")}</Text>
            <CodePicture codes={codes} text={at.text} />
            <Text tone="muted">{say("approval.secret")}</Text>
          </>
        )}
        {at.kind === "digits" && <Text>{say("approval.addDigits")}</Text>}
        {at.kind === "question" && (
          <>
            <Text>{say("approval.addNew")}</Text>
            {isEnough && <LockNote lock={api.screenLock} />}
            <Question api={api} holdsKey={isEnough} asked={at} />
          </>
        )}
        {at.kind === "done" && <Text role="alert">{say("approval.added")}</Text>}
        {trouble !== null && at.kind !== "failed" && <ProblemNotice problem={trouble} />}
      </Panel>
    </ActionScreen>
  );
}

/** Overwrites the secret of a passkey that nobody takes. */
function forget(key: { readonly from: KeyFrom | null } | null): void {
  if (key !== null && key.from !== null && typeof key.from !== "string") key.from.secret.fill(0);
}

/** Asks for the six digits that the new device shows. */
function Digits({ again, answer }: { again: boolean; answer: (digits: string) => void }) {
  const intl = useIntl();
  const [typed, setTyped] = useState("");
  const digits = typed.replace(/\s/g, "");
  const ready = /^\d{6}$/.test(digits);
  const send = () => {
    if (ready) answer(digits);
  };
  return (
    <>
      <TextField
        testID="approval-digits"
        label={intl.formatMessage({ id: "approval.digitsLabel" })}
        value={typed}
        onChangeText={setTyped}
        inputMode="numeric"
        autoComplete="off"
        onSubmitEditing={send}
        {...(again && { error: intl.formatMessage({ id: "approval.digitsWrong" }) })}
      />
      <PillButton
        variant="primary"
        label={intl.formatMessage({ id: "approval.goOn" })}
        onPress={send}
        disabled={!ready}
      />
    </>
  );
}

/**
 * "Sign in a new device?", which the key to the account answers. It stands in
 * the page: Android's own bar for a passkey covers the bar of the actions.
 */
function Question({
  api,
  holdsKey,
  asked: { problem, busy, answer },
}: {
  api: AccountApi;
  holdsKey: boolean;
  asked: Asked;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  // Why the sheet gave no passkey. The rest comes from the last try.
  const [unopened, setUnopened] = useState<Problem | null>(null);
  const [open, setOpen] = useState(false);
  const why = unopened ?? problem;
  const key = useOwnKey(api, { problem: why, busy });
  const asks = open && !key.byWords;
  const once = useOneAtATime();
  const yes = async () => {
    setUnopened(null);
    if (holdsKey) return answer({ from: null });
    setOpen(true);
    const taken = await key.take();
    setOpen(false);
    if (taken.ok) answer({ from: taken.value });
    else setUnopened(taken.problem);
  };
  return (
    <Confirm
      question={say("approval.question")}
      confirmLabel={say(
        busy
          ? "approval.approving"
          : asks
            ? "passkey.busy"
            : holdsKey || key.byWords
              ? "approval.yes"
              : "approval.yesPasskey",
      )}
      cancelLabel={say("common.cancel")}
      onConfirm={() => void once(yes)}
      onCancel={() => answer(null)}
      busy={busy}
      inScroll
      {...(why !== null &&
        !busy &&
        !asks &&
        !key.told && { refused: <ProblemNotice problem={why} /> })}
      {...(!holdsKey && key.confirm)}
      // "Cancel" stays on while the system asks. Its question ends with this one.
      {...(asks && { gate: { field: null, ready: false } })}
    />
  );
}

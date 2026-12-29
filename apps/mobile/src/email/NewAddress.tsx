import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text, TextField } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import type { TextInput } from "react-native";
import { focusField, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { useOneAtATime } from "../passkeys/useQuestion";
import type { AccountApi } from "../session/controller";
import { messageOf } from "../session/problems";
import { storesFor } from "../state/accountStores";
import type { EmailState } from "./email";
import { WAY_BACK_OFFERED } from "./offered";
import { isOvertaken, isRefused, useSigned } from "./useSigned";

/** What no mail can go to. The hub knows more, but only after the touch. */
const ADDRESS = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

/**
 * Gives the account an address: the key to the account signs it first, and then
 * the hub sends a code there. In this order the code brings only what the
 * person already allowed, and somebody who mistypes it signs nothing again.
 */
export function NewAddress({
  api,
  state,
  afterPasskey = false,
  onDone,
}: {
  api: AccountApi;
  state: EmailState;
  /** Whether the person made a passkey a moment ago, on the page before. Then nothing asks for a second touch. */
  afterPasskey?: boolean | undefined;
  /** `overtaken`: another device changed the address first, and this one is not kept. */
  onDone: (overtaken?: true) => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const [typed, setTyped] = useState("");
  const [isWrong, setWrong] = useState(false);
  const [code, setCode] = useState("");
  const [mailed, setMailed] = useState(false);
  const text = typed.trim();
  const address = isolate(text);
  const { confirming, ask, cancel, close, trigger } = useConfirmation(text);
  const change = useSigned(api, afterPasskey ? "always" : "alone");
  const { busy, problem, signed, shown, by } = change;
  const once = useOneAtATime();
  const codeField = useRef<ComponentRef<typeof TextInput>>(null);
  // The question stays until the hub answered for the mail.
  const asksCode = signed !== null && !confirming;
  const askedCode = useRef(false);
  useEffect(() => {
    if (asksCode && !busy) focusField(codeField.current);
    // The button that ended it is gone.
    if (askedCode.current && !asksCode) refocus(trigger.current);
    askedCode.current = asksCode;
  }, [asksCode, busy, trigger]);
  /** What the field on the screen is wrong about. The rest stands above it. */
  const faults = asksCode ? ["code_wrong", "code_over"] : ["invalid"];
  const atField = shown?.kind === "email" && faults.includes(shown.why) ? shown : null;
  const error = atField === null ? {} : { error: intl.formatMessage(messageOf(atField)) };
  const notice = shown !== null && atField === null && <ProblemNotice problem={shown} />;

  const mail = async () => {
    setCode("");
    setMailed(false);
    const language = intl.locale.startsWith("de") ? "de" : "en";
    const asked = await change.tell(() => api.email.askCode(text, language));
    if (asked.ok) setMailed(true);
    return asked;
  };
  const sign = async () => {
    // Who has an address chose what it is for. Nothing turns that on beside a new one.
    const { address: had, consent: before } = state;
    const wayBack = had === null ? WAY_BACK_OFFERED : had.use === "way-back";
    const made = await change.sign({ before, address: { text, wayBack } });
    if (!made.ok) {
      if (isOvertaken(made.problem)) onDone(true);
      return;
    }
    const asked = await mail();
    if (asked.ok || !isRefused(asked.problem)) close();
    else cancel();
  };
  const send = async () => {
    if (signed === null) return;
    const sent = await change.tell(() => api.email.send(signed, code.replace(/\s/g, "")));
    if (!sent.ok) {
      if (isOvertaken(sent.problem)) onDone(true);
      return;
    }
    change.drop();
    setTyped("");
    storesFor(api).announcer.say("email.saved");
    onDone();
  };

  if (asksCode) {
    return (
      <>
        {mailed && (
          <Text role="alert">{intl.formatMessage({ id: "email.sent" }, { address })}</Text>
        )}
        {notice}
        <TextField
          ref={codeField}
          testID="email-code"
          label={say("email.code")}
          value={code}
          onChangeText={setCode}
          inputMode="numeric"
          autoComplete="one-time-code"
          disabled={busy}
          {...error}
        />
        <PillButton label={say("common.cancel")} onPress={change.drop} disabled={busy} />
        <PillButton label={say("email.again")} onPress={() => void once(mail)} disabled={busy} />
        <PillButton
          variant="primary"
          label={say(busy ? "email.working" : "email.confirm")}
          onPress={() => void once(send)}
          disabled={busy || code.replace(/\s/g, "").length !== 8}
        />
      </>
    );
  }
  if (confirming) {
    return (
      <Confirm
        question={intl.formatMessage({ id: "email.ask" }, { address })}
        confirmLabel={intl.formatMessage(
          { id: busy ? "email.working" : "email.do" },
          { act: "add", by },
        )}
        cancelLabel={say("common.cancel")}
        onConfirm={() => void once(sign)}
        onCancel={() => {
          change.drop();
          cancel();
        }}
        busy={busy}
        inScroll
        refused={shown !== null && <ProblemNotice problem={shown} />}
        {...change.confirm}
      />
    );
  }
  return (
    <>
      {notice}
      <TextField
        testID="email-address"
        label={say("email.field")}
        hint={say("email.own")}
        value={typed}
        onChangeText={(next) => {
          setTyped(next);
          setWrong(false);
          if (problem !== null) change.drop();
        }}
        inputMode="email"
        autoCapitalize="none"
        autoComplete="email"
        autoCorrect={false}
        spellCheck={false}
        {...(isWrong ? { error: say("email.error.invalid") } : error)}
      />
      <PillButton
        ref={trigger}
        label={say(state.address === null ? "email.add" : "email.change")}
        onPress={() => (ADDRESS.test(text) ? ask() : setWrong(true))}
        disabled={text === ""}
      />
    </>
  );
}

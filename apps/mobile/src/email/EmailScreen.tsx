import type { OwnAddress } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useReducer, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useNewUntil } from "../money/NewDevice";
import { useRead, useReadOnReturn } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { LockNote } from "../passkeys/LockNote";
import { dayOf, namedOr, type PasskeyList } from "../passkeys/passkeys";
import { useOneAtATime } from "../passkeys/useQuestion";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { EMAIL_PATH, type EmailState } from "./email";
import { NewAddress } from "./NewAddress";
import { WAY_BACK_OFFERED } from "./offered";
import { isOvertaken, useSigned } from "./useSigned";

/** The way to the page from the account page, where the hub keeps addresses. */
export function EmailPanel({ api, disabled }: { api: AccountApi; disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [answer, again] = useRead(api.email.read);
  useReadOnReturn(again);
  if (!answer?.ok || answer.value === null) return null;
  const { address, fits } = answer.value;
  const isNone = address === null && fits;
  return (
    <Panel gap="lg" testID="email-panel">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "email.title" })}
      </Text>
      {address === null ? (
        <None fits={fits} />
      ) : (
        <Text>{intl.formatMessage({ id: "email.panel" }, { address: isolate(address.text) })}</Text>
      )}
      {isNone && <Text>{intl.formatMessage({ id: "email.what" })}</Text>}
      <PillButton
        label={intl.formatMessage({ id: isNone ? "email.add" : "email.look" })}
        {...linkTo(EMAIL_PATH)}
        disabled={disabled}
      />
    </Panel>
  );
}

/** No address, or one that the hub names and the account's key did not sign for. */
function None({ fits }: { fits: boolean }) {
  const intl = useIntl();
  return fits ? (
    <Text>{intl.formatMessage({ id: "email.none" })}</Text>
  ) : (
    <Text role="alert">{intl.formatMessage({ id: "email.mismatch" })}</Text>
  );
}

/**
 * The email address of the account: what holds now, and the ways to change it.
 * Every change needs the key to the account, and a device that is new makes
 * none, since it can be a thief's with a stolen passkey.
 */
export function EmailScreen({ api, holdsKey }: { api: AccountApi; holdsKey: boolean }) {
  const intl = useIntl();
  const theme = useTheme();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const linkTo = useLinkTo();
  const leave = useLeave("/account");
  const [answer, again] = useRead(api.email.read, false);
  const newUntil = useNewUntil(api);
  const [overtaken, setOvertaken] = useState(false);
  const top = useRef<FocusTarget>(null);
  const [changes, onChanged] = useReducer((times: number) => times + 1, 0);
  // Only once the panel left: a button that is still there holds the focus.
  useEffect(() => {
    if (changes > 0) refocus(top.current);
  }, [changes]);
  const changed = async (byAnother?: true) => {
    setOvertaken(byAnother === true);
    if (byAnother === undefined) storesFor(api).replacement.addressRead();
    await again();
    onChanged();
  };
  const state = answer?.ok ? answer.value : null;
  const left = useLeft(api, state?.address?.use === "way-back");
  return (
    <ActionScreen testID="email" back={leave}>
      <View ref={top} tabIndex={-1}>
        <Text variant="title" level={1}>
          {say("email.title")}
        </Text>
      </View>
      <Panel gap="lg">
        <Text>{say("email.what")}</Text>
        {state !== null && <Text>{say(meansOf(state))}</Text>}
        {answer === null && (
          <Text tone="muted" aria-live="polite">
            {say("email.loading")}
          </Text>
        )}
        {answer?.ok === false && (
          <>
            <ProblemNotice problem={answer.problem} />
            <PillButton label={say("common.tryAgain")} onPress={() => void again()} />
          </>
        )}
        {answer?.ok && answer.value === null && <Text>{say("email.closed")}</Text>}
        {overtaken && <Text role="alert">{say("email.error.changed")}</Text>}
        {state !== null && <Now state={state} />}
        {state !== null && newUntil !== null && (
          <Text testID="new-device">
            {intl.formatMessage({ id: "email.newDevice" }, { date: dateOf(newUntil) })}
          </Text>
        )}
      </Panel>
      {state !== null && newUntil === null && (
        // Another statement counts by now, so what was open is over.
        <View key={state.consent} style={{ gap: theme.space.md }}>
          {holdsKey && <LockNote lock={api.screenLock} />}
          {state.address !== null && (
            <Panel gap="md">
              {holdsKey && state.address.use === "way-back" ? (
                <>
                  <Text>{say("email.keepFirst")}</Text>
                  <PillButton label={say("account.keep")} {...linkTo("/recovery-phrase")} />
                </>
              ) : (
                actsOn(state.address.use).map((act) => (
                  <Act
                    key={act}
                    {...{ act, api, holdsKey, state, left }}
                    onDone={(byAnother) => void changed(byAnother)}
                  />
                ))
              )}
            </Panel>
          )}
          <Panel gap="md">
            <Text variant="title" level={2}>
              {say(state.address === null ? "email.addTitle" : "email.changeTitle")}
            </Text>
            <NewAddress
              {...{ api, holdsKey, state }}
              onDone={(byAnother) => void changed(byAnother)}
            />
          </Panel>
        </View>
      )}
    </ActionScreen>
  );
}

/** What holds now. */
function Now({ state: { address, fits } }: { state: EmailState }) {
  const intl = useIntl();
  if (address === null) return <None fits={fits} />;
  const date = dayOf(intl, address.confirmedOn * 86_400);
  const values = { address: isolate(address.text), date };
  return (
    <>
      <Text testID="email-now">{intl.formatMessage({ id: "email.now" }, values)}</Text>
      {address.use === null && (
        <Text>
          {intl.formatMessage({ id: "email.unconfirmed" })}{" "}
          {WAY_BACK_OFFERED && intl.formatMessage({ id: "email.wayOff" })}
        </Text>
      )}
    </>
  );
}

/** What the address does, or could do. */
function meansOf({ address }: EmailState): MessageId {
  if (address?.use === "way-back") return "email.wayBack";
  if (!WAY_BACK_OFFERED) return "email.noWayBack";
  return address?.use === "notices" ? "email.notices" : "email.wayBack";
}

/** Each change without a code: what it asks, what the key signs, and what it says once the hub took it. */
const ACTS = {
  confirmAll: { asks: "email.askOn", wayBack: true, said: "email.saved" },
  confirm: { asks: "email.askConfirm", wayBack: false, said: "email.saved" },
  on: { asks: "email.askOn", wayBack: true, said: "email.wayBackOn" },
  off: { asks: "email.askOff", wayBack: false, said: "email.wayBackOff" },
  remove: { asks: "email.askRemove", wayBack: null, said: "email.removed" },
} as const satisfies Record<string, { asks: MessageId; wayBack: boolean | null; said: MessageId }>;

/** What the page offers for an address, by what it does now. */
const OFFERS = {
  "way-back": ["off", "remove"],
  notices: ["on", "remove"],
  unconfirmed: ["confirmAll", "confirm", "remove"],
} as const satisfies Record<string, readonly (keyof typeof ACTS)[]>;

const actsOn = (use: OwnAddress["use"]): readonly (keyof typeof ACTS)[] =>
  OFFERS[use ?? "unconfirmed"].filter(
    (act) => WAY_BACK_OFFERED || (act !== "on" && act !== "confirmAll"),
  );

/** Without a way back nothing of it can end, so the page asks for no list. */
const readNone = async () => ({ ok: true, value: null }) as const;

/**
 * What still opens the account without the way back, for the question before
 * it `ends`, or `null` while the app reads it. The page reads it for itself:
 * the list of the session can hold what another device removed since.
 */
function useLeft(api: AccountApi, ends: boolean): string | null {
  const intl = useIntl();
  const [answer] = useRead<PasskeyList | null>(ends ? api.passkeys.read : readNone, false);
  if (answer?.ok === false) return intl.formatMessage({ id: "email.leftUnread" });
  if (!answer?.value) return null;
  const opened = answer.value.passkeys.filter((one) => one.opened);
  const noName = intl.formatMessage({ id: "passkeys.noName" });
  const names = intl.formatList(opened.map(({ name }) => namedOr(name, noName)));
  return intl.formatMessage({ id: "email.left" }, { ways: opened.length, names });
}

/** One change without a code: the hub keeps the address for what the key says, or forgets it. */
function Act({
  act,
  api,
  holdsKey,
  state,
  left,
  onDone,
}: {
  act: keyof typeof ACTS;
  api: AccountApi;
  holdsKey: boolean;
  state: EmailState;
  /** What the question says is left if the way back goes (`useLeft`). */
  left: string | null;
  onDone: (overtaken?: true) => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const change = useSigned(api, holdsKey);
  const { busy, signed, shown } = change;
  const once = useOneAtATime();
  const { asks, wayBack, said } = ACTS[act];
  const text = state.address?.text ?? "";
  const ends = state.address?.use === "way-back";
  const question = intl.formatMessage(
    { id: ends && act === "remove" ? "email.askRemoveBoth" : asks },
    { address: isolate(text) },
  );
  const send = async (statement: NonNullable<typeof signed>) => {
    const sent = await change.tell(() => api.email.send(statement, null));
    if (!sent.ok) {
      if (isOvertaken(sent.problem)) onDone(true);
      return;
    }
    change.drop();
    storesFor(api).announcer.say(said);
    onDone();
  };
  const go = async () => {
    // It got no answer, so the hub may have it already.
    if (signed !== null) return send(signed);
    const address = wayBack === null ? null : { text, wayBack };
    const made = await change.sign({ before: state.consent, address });
    if (made.ok) await send(made.value);
    else if (isOvertaken(made.problem)) onDone(true);
  };
  if (!confirming) {
    return (
      <PillButton
        ref={trigger}
        label={intl.formatMessage({ id: "email.do" }, { act, by: "words" })}
        onPress={ask}
        // The question says what is left without it.
        disabled={ends && left === null}
      />
    );
  }
  return (
    <Confirm
      question={ends ? `${question} ${left ?? ""}` : question}
      confirmLabel={intl.formatMessage(
        { id: busy ? "email.working" : signed === null ? "email.do" : "common.tryAgain" },
        { act, by: change.by },
      )}
      cancelLabel={intl.formatMessage({ id: "common.cancel" })}
      onConfirm={() => void once(go)}
      onCancel={() => {
        change.drop();
        cancel();
      }}
      busy={busy}
      inScroll
      refused={shown !== null && <ProblemNotice problem={shown} />}
      {...(signed === null && change.confirm)}
    />
  );
}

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
import { dayOf } from "../passkeys/passkeys";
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
  return (
    <ActionScreen testID="email" back={leave}>
      <View ref={top} tabIndex={-1}>
        <Text variant="title" level={1}>
          {say("email.title")}
        </Text>
      </View>
      <Panel gap="lg">
        <Text>{say("email.what")}</Text>
        <Text>{say(WAY_BACK_OFFERED ? "email.wayBack" : "email.noWayBack")}</Text>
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
              {state.address.use === null && (
                <Act
                  act="confirm"
                  {...{ api, holdsKey, state }}
                  onDone={(byAnother) => void changed(byAnother)}
                />
              )}
              <Act
                act="remove"
                {...{ api, holdsKey, state }}
                onDone={(byAnother) => void changed(byAnother)}
              />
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
      {address.use === null && <Text>{intl.formatMessage({ id: "email.unconfirmed" })}</Text>}
    </>
  );
}

const ASKS = {
  confirm: "email.askConfirm",
  remove: "email.askRemove",
} as const satisfies Record<string, MessageId>;

/** One change without a code: the hub keeps the address, or forgets it. */
function Act({
  act,
  api,
  holdsKey,
  state,
  onDone,
}: {
  act: keyof typeof ASKS;
  api: AccountApi;
  holdsKey: boolean;
  state: EmailState;
  onDone: (overtaken?: true) => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const change = useSigned(api, holdsKey);
  const { busy, signed, shown } = change;
  const once = useOneAtATime();
  const text = state.address?.text ?? "";
  const send = async (statement: NonNullable<typeof signed>) => {
    const sent = await change.tell(() => api.email.send(statement, null));
    if (!sent.ok) {
      if (isOvertaken(sent.problem)) onDone(true);
      return;
    }
    change.drop();
    storesFor(api).announcer.say(act === "remove" ? "email.removed" : "email.saved");
    onDone();
  };
  const go = async () => {
    // It got no answer, so the hub may have it already.
    if (signed !== null) return send(signed);
    // After a new key the hub writes notices alone to the address, and this asks for no more.
    const address = act === "remove" ? null : { text, wayBack: false };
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
      />
    );
  }
  return (
    <Confirm
      question={intl.formatMessage({ id: ASKS[act] }, { address: isolate(text) })}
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

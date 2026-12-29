// A device that has nothing at hand which opens the account asks the others
// for a passkey of its own: what the others ask the person, and what the
// device itself shows until its passkey opened the account once.

import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { DEVICES_PATH, type Device } from "../devices/devices";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm } from "../onboarding/Confirm";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { without } from "./known";
import { LockNote } from "./LockNote";
import { namedOr, type Passkey, type PasskeyRequest, wantsId } from "./passkeys";
import { Unsent, useChange, useStep } from "./useChange";
import { useOwnKey } from "./useOwnKey";
import { useOneAtATime, useQuestion } from "./useQuestion";

/**
 * "Your device wants a passkey". It gives more than the approval of a device
 * did, so it is a question of its own, and the key to the account signs.
 */
export function RequestPanel({
  request,
  devices,
  api,
  onGone,
}: {
  request: PasskeyRequest;
  devices: readonly Device[];
  api: AccountApi;
  /** The request is over. */
  onGone: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const linkTo = useLinkTo();
  const { passkeys, announcer } = storesFor(api);
  const { first, items, meta } = useSnapshot(passkeys);
  // A yes is enough only where nothing else opens the account, as for a new device.
  const holdsKey = first.kind === "ready" && items.length === 0 && meta?.holdsRootKey === true;
  const { busy, problem, unsent, during, make, again } = useChange(
    api,
    "passkeys.added",
    (known, items) => [
      ...known,
      ...without(
        items.filter(({ id }) => id === request.id),
        known,
      ),
    ],
  );
  const key = useOwnKey(api, { problem, busy });
  const once = useOneAtATime();
  const locked = useQuestion(api.screenLock?.question);
  const name = namedOr(request.name, "");
  const [isPutOff, setPutOff] = useState(false);
  // A device that is new cannot end what another one asks.
  const isNew = (devices.find(({ own }) => own)?.newUntil ?? null) !== null;
  const agree = async () => {
    const take = holdsKey ? async () => ({ ok: true, value: null }) as const : key.take;
    if ((await locked.ask(() => make(take, () => ({ add: request })))).ok) onGone();
  };
  const refuse = async () => {
    key.drop();
    if (!(await during(() => api.passkeys.endRequest(request.device))).ok) return;
    await passkeys.refresh();
    announcer.say("passkeys.refused");
    onGone();
  };
  const putOff = () => {
    key.drop();
    const dismissed = api.dismissedStorage();
    dismissed.write([...(dismissed.read() ?? []), wantsId(request)]);
    setPutOff(true);
    onGone();
  };
  if (isPutOff) return null;
  return (
    <Panel gap="md" testID="passkey-request">
      <Text variant="title" level={2}>
        {say("passkeys.wantsTitle")}
      </Text>
      {unsent !== null ? (
        <>
          {problem !== null && !busy && <ProblemNotice problem={problem} />}
          <Unsent
            busy={busy}
            onPress={() => void again(unsent).then((answer) => answer.ok && onGone())}
          />
        </>
      ) : (
        <>
          {holdsKey && <LockNote lock={api.screenLock} />}
          <Confirm
            question={intl.formatMessage(
              { id: name === "" ? "passkeys.wantsAskNameless" : "passkeys.wantsAsk" },
              { date: dateOf(request.signedInAt), name },
            )}
            confirmLabel={say(
              busy
                ? "passkeys.working"
                : holdsKey || key.byWords
                  ? "passkeys.agree"
                  : "passkeys.agreeWith",
            )}
            cancelLabel={say(isNew ? "passkeys.later" : "passkeys.refuse")}
            onConfirm={() => void once(agree)}
            onCancel={isNew ? putOff : () => void once(refuse)}
            busy={busy}
            inScroll
            {...(!holdsKey && key.confirm)}
            // A refusal is an act of its own, and waits for the end of this one.
            {...(!isNew && { mayCancel: false })}
          />
          {problem !== null && !busy && !key.told && <ProblemNotice problem={problem} />}
          {isNew && <Text>{say("passkeys.refuseElsewhere")}</Text>}
          <PillButton label={say("passkeys.unknownDevice")} {...linkTo(DEVICES_PATH)} />
        </>
      )}
    </Panel>
  );
}

/** This device asked, and nobody answered yet. */
export function Waiting({
  api,
  device,
  onGone,
}: {
  api: AccountApi;
  /** The key id of this device. */
  device: string;
  onGone: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const { passkeys } = storesFor(api);
  const { busy, problem, during } = useStep();
  const takeBack = async () => {
    if (!(await during(() => api.passkeys.endRequest(device))).ok) return;
    await passkeys.refresh();
    onGone();
  };
  return (
    <Panel gap="md" testID="passkey-asked">
      <Text variant="title" level={2}>
        {say("passkeys.askedTitle")}
      </Text>
      <Text>{say("passkeys.askedBody")}</Text>
      {problem !== null && !busy && <ProblemNotice problem={problem} />}
      <PillButton
        label={say("passkeys.lookAgain")}
        onPress={() => void passkeys.refresh()}
        disabled={busy}
      />
      <PillButton
        label={say("passkeys.takeBack")}
        onPress={() => void takeBack()}
        disabled={busy}
      />
    </Panel>
  );
}

/**
 * Another device agreed. A use shows that the passkey opens the account, and
 * the hub notes it.
 */
export function UseOnce({
  api,
  passkey,
  settle,
  onGone,
}: {
  api: AccountApi;
  passkey: Passkey;
  settle: (passkey: Passkey) => void;
  onGone: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const { passkeys, announcer } = storesFor(api);
  const { busy, problem, during } = useStep();
  const { ask } = useQuestion(api.passkeys.question);
  const once = useOneAtATime();
  const done = () => {
    settle(passkey);
    onGone();
  };
  const use = async () => {
    const opened = await during(async () => {
      const used = await ask(() => api.passkeys.use([passkey]));
      return used.ok ? api.withRootKey(used.value, async () => null) : used;
    });
    if (!opened.ok) return;
    await passkeys.refresh();
    announcer.say("passkeys.opens");
    done();
  };
  return (
    <Panel gap="md" testID="use-passkey-once">
      <Text variant="title" level={2}>
        {say("passkeys.readyTitle")}
      </Text>
      <Text>{say("passkeys.readyBody")}</Text>
      {problem !== null && !busy && <ProblemNotice problem={problem} />}
      <PillButton
        label={say(busy ? "passkey.busy" : "passkeys.useNew")}
        onPress={() => void once(use)}
        disabled={busy}
      />
      <PillButton label={say("passkeys.later")} onPress={done} disabled={busy} />
    </Panel>
  );
}

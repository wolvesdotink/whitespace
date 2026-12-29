import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ADD_DEVICE_PATH } from "../approval/approval";
import { ProblemNotice } from "../components/ProblemNotice";
import { VOICES_OFFERED } from "../members/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { useOwnKey } from "../passkeys/useOwnKey";
import { useOneAtATime } from "../passkeys/useQuestion";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { OwnCode } from "../voice/OwnCode";
import { blockableFrom, blockedId, type Device } from "./devices";
import { deviceContentHref } from "./published";
import { REPLACE_PATH } from "./replacement";
import { TakeoverNotice } from "./TakeoverNotice";

const WORDS: DecisionsWords = {
  title: "devices.title",
  intro: "devices.intro",
  note: "devices.limits",
  loading: "devices.loading",
  loadingMore: "devices.loadingMore",
  more: "devices.more",
  empty: "devices.empty",
  rule: "devices.rule",
};

/** The account's devices: this one, the others that act for it, and those that ended. */
export function DevicesScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { devices, takeover } = storesFor(api);
  useEffect(() => void takeover.look(), [takeover]);
  const own = useSnapshot(devices).meta?.devices.find((device) => device.own);
  return (
    <DecisionsPage
      list={devices}
      words={WORDS}
      testID="devices"
      first={<TakeoverNotice api={api} isMine={null} />}
      action={
        <>
          <PillButton
            label={intl.formatMessage({ id: "approval.addTitle" })}
            {...linkTo(ADD_DEVICE_PATH)}
          />
          <PillButton
            label={intl.formatMessage({ id: "replace.title" })}
            {...linkTo(REPLACE_PATH)}
          />
          {VOICES_OFFERED && <OwnCode api={api} />}
        </>
      }
    >
      {(device) => <DevicePanel key={device.id} device={device} own={own} api={api} />}
    </DecisionsPage>
  );
}

/** One device, with only what the hub recorded of it, and its block. */
export function DevicePanel({
  device,
  own,
  api,
  asked = false,
}: {
  device: Device;
  own: Device | undefined;
  api: AccountApi;
  asked?: boolean;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { signedInAt, pausedUntil, endedAt } = device;
  const from = blockableFrom(device, own);
  return (
    <Panel gap="md" testID="device">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: device.own ? "account.deviceTitle" : "devices.other" })}
      </Text>
      <Text>{intl.formatMessage({ id: "devices.signedIn" }, { date: dateOf(signedInAt) })}</Text>
      {endedAt !== null ? (
        <Text>{intl.formatMessage({ id: "devices.ended" }, { date: dateOf(endedAt) })}</Text>
      ) : pausedUntil !== null ? (
        <>
          <Text>
            {intl.formatMessage({ id: "devices.blocked" }, { date: dateOf(pausedUntil) })}
          </Text>
          {/* A device that is not new signs it out at once. */}
          {own?.newUntil === null && !device.own && (
            <Block device={device} api={api} asked={asked} />
          )}
        </>
      ) : device.own ? null : from !== null ? (
        <Text>{intl.formatMessage({ id: "devices.blockLater" }, { date: dateOf(from) })}</Text>
      ) : (
        <Block device={device} api={api} asked={asked} />
      )}
      {(endedAt !== null || pausedUntil !== null) && !device.own && (
        <PillButton
          label={intl.formatMessage({ id: "devices.published.title" })}
          {...linkTo(deviceContentHref(device.id))}
        />
      )}
    </Panel>
  );
}

/** Blocks a device, which takes the key to the account. */
function Block({
  device: { id: device, signedInAt },
  api,
  asked,
}: {
  device: Device;
  api: AccountApi;
  asked: boolean;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const key = useOwnKey(api, { problem, busy, device: "alone" });
  const once = useOneAtATime();
  useEffect(() => {
    if (asked) ask();
  }, [asked, ask]);
  const block = async () => {
    setBusy(true);
    setProblem(null);
    const answer = await key
      .take((from) => api.blockDevice(device, from))
      .catch((): Outcome<number | null> => ({ ok: false, problem: { kind: "unexpected" } }));
    setBusy(false);
    if (!answer.ok) return setProblem(answer.problem);
    key.drop();
    cancel();
    // The notice of a block is for the other devices.
    const dismissed = api.dismissedStorage();
    if (answer.value !== null) {
      dismissed.write([...(dismissed.read() ?? []), blockedId(device, answer.value)]);
    }
    const { devices, passkeys } = storesFor(api);
    void devices.refresh();
    // What the device asked for ended with it.
    void passkeys.refresh();
  };
  if (!confirming) {
    return (
      <PillButton ref={trigger} label={intl.formatMessage({ id: "devices.block" })} onPress={ask} />
    );
  }
  const say = (id: MessageId) => intl.formatMessage({ id });
  const question = intl.formatMessage({ id: "devices.blockConfirm" }, { date: dateOf(signedInAt) });
  // A phone asks who holds it. A browser cannot, and does it at the press.
  const isUnasked = key.byDevice && api.screenLock === undefined;
  return (
    <>
      <Confirm
        question={isUnasked ? `${question} ${say("devices.blockHere")}` : question}
        confirmLabel={say(
          busy ? "devices.blocking" : key.byPasskey ? "devices.blockPasskey" : "devices.block",
        )}
        cancelLabel={say("common.cancel")}
        onConfirm={() => void once(block)}
        onCancel={() => {
          key.drop();
          setProblem(null);
          cancel();
        }}
        busy={busy}
        inScroll
        {...key.confirm}
      />
      {problem !== null && !busy && !key.told && <ProblemNotice problem={problem} />}
    </>
  );
}

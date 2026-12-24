import { Panel, PillButton, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { VOICES_OFFERED } from "../members/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { PhraseField } from "../onboarding/PhraseField";
import type { AccountApi, Outcome } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import { OwnCode } from "../voice/OwnCode";
import { blockableFrom, blockedId, type Device } from "./devices";
import { REPLACE_PATH } from "./replacement";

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

/**
 * The account's devices: this one, the others that act for it, and those
 * that ended. `block` is the id of one whose block the page asks about.
 */
export function DevicesScreen({ api, block }: { api: AccountApi; block?: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { devices } = storesFor(api);
  const own = useSnapshot(devices).meta?.devices.find((device) => device.own);
  return (
    <DecisionsPage
      list={devices}
      words={WORDS}
      testID="devices"
      action={
        <>
          <PillButton
            label={intl.formatMessage({ id: "replace.title" })}
            {...linkTo(REPLACE_PATH)}
          />
          {VOICES_OFFERED && <OwnCode api={api} />}
        </>
      }
    >
      {(device) => (
        <DevicePanel
          key={device.id}
          device={device}
          own={own}
          api={api}
          asked={device.id === block}
        />
      )}
    </DecisionsPage>
  );
}

/** One device, with only what the hub recorded of it, and its block. */
function DevicePanel({
  device,
  own,
  api,
  asked,
}: {
  device: Device;
  own: Device | undefined;
  api: AccountApi;
  asked: boolean;
}) {
  const intl = useIntl();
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
            <Block device={device.id} api={api} asked={asked} />
          )}
        </>
      ) : device.own ? null : from !== null ? (
        <Text>{intl.formatMessage({ id: "devices.blockLater" }, { date: dateOf(from) })}</Text>
      ) : (
        <Block device={device.id} api={api} asked={asked} />
      )}
    </Panel>
  );
}

/** Blocks a device: the question asks for the words, which only the person has. */
function Block({ device, api, asked }: { device: string; api: AccountApi; asked: boolean }) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const [phrase, setPhrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  useEffect(() => {
    if (asked) ask();
  }, [asked, ask]);
  const block = async () => {
    setBusy(true);
    setProblem(null);
    const answer = await api
      .blockDevice(device, phrase)
      .catch((): Outcome<number | null> => ({ ok: false, problem: { kind: "unexpected" } }));
    setBusy(false);
    if (!answer.ok) return setProblem(answer.problem);
    setPhrase("");
    cancel();
    // The notice of a block is for the other devices.
    const dismissed = api.dismissedStorage();
    if (answer.value !== null) {
      dismissed.write([...(dismissed.read() ?? []), blockedId(device, answer.value)]);
    }
    void storesFor(api).devices.refresh();
  };
  if (!confirming) {
    return (
      <PillButton ref={trigger} label={intl.formatMessage({ id: "devices.block" })} onPress={ask} />
    );
  }
  const typed = problem?.kind === "phrase" || problem?.kind === "sign_in" ? problem : null;
  const error = typed === null ? null : messageOf(typed);
  return (
    <>
      <Confirm
        question={intl.formatMessage({ id: "devices.blockConfirm" })}
        confirmLabel={intl.formatMessage({ id: busy ? "devices.blocking" : "devices.block" })}
        cancelLabel={intl.formatMessage({ id: "common.cancel" })}
        onConfirm={() => void block()}
        onCancel={() => {
          setPhrase("");
          setProblem(null);
          cancel();
        }}
        busy={busy}
        gate={{
          ready: phrase.trim() !== "",
          field: (
            <PhraseField
              value={phrase}
              onChangeText={setPhrase}
              disabled={busy}
              {...(error !== null && {
                error: intl.formatMessage({ id: error.id }, error.values),
              })}
            />
          ),
        }}
      />
      {problem !== null && typed === null && <ProblemNotice problem={problem} />}
    </>
  );
}

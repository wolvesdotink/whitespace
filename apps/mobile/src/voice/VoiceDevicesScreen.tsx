import type { KeyMember } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { DEVICES_PATH } from "../devices/devices";
import { isolate } from "../i18n/isolate";
import { ChangeNotice, useChange } from "../members/useChange";
import { useLinkTo } from "../navigation/useLinkTo";
import type { Organisation } from "../organisations/api";
import { organisationHref } from "../organisations/routes";
import { nameOf } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { canShutOut, type Voice } from "./api";
import { Renew } from "./Renew";

type Shown = {
  readonly page: Pick<Organisation, "name" | "role">;
  readonly voice: Voice;
  readonly members: readonly KeyMember[];
  readonly bylines: ReadonlyMap<string, Byline>;
};

async function readShown(api: AccountApi, id: string): Promise<Outcome<Shown>> {
  const [page, looked] = await Promise.all([api.organisations.read(id), api.voice.lookAgain(id)]);
  if (!page.ok) return page;
  if (!looked.ok) return looked;
  const voice = await api.voice.read(id);
  if (!voice.ok) return voice;
  const members = await api.voice.readMembers(id);
  if (!members.ok) return members;
  const accounts = members.value.map(({ account }) => account);
  const bylines = await bylinesOf(api, accounts);
  return {
    ok: true,
    value: { page: page.value, voice: voice.value, members: members.value, bylines },
  };
}

/**
 * For owners and admins: the devices that can post as an organisation, since
 * when each is signed in, and what to do about one that nobody knows. The
 * notification of a new device opens it.
 */
export function VoiceDevicesScreen({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave(`/organisation/${id}`);
  const [shown, setShown] = useState<Outcome<Shown> | null>(null);
  const read = useCallback(async () => setShown(await readShown(api, id)), [api, id]);
  useEffect(() => void read(), [read]);
  const change = useChange(() => void read());

  const body = () => {
    if (shown === null) {
      return <Text tone="muted">{intl.formatMessage({ id: "voiceDevices.loading" })}</Text>;
    }
    if (!shown.ok) {
      const label = intl.formatMessage({ id: "common.tryAgain" });
      const again = () => {
        setShown(null);
        void read();
      };
      return <ProblemNotice problem={shown.problem} action={{ label, onPress: again }} />;
    }
    const { page, voice, members, bylines } = shown.value;
    const from = isolate(page.name);
    const say = (message: MessageId) => intl.formatMessage({ id: message }, { from });
    const devices = members
      .flatMap((member) => member.devices)
      .filter(({ holds }) => holds.includes("voice"));
    if (devices.length === 0) return <Text>{say("voiceDevices.empty")}</Text>;
    return (
      <>
        <Text>{say("voiceDevices.intro")}</Text>
        {devices.map((device) => (
          <Panel key={device.id} gap="md" testID="voice-device">
            <Text variant="title" level={2}>
              {device.account === api.account
                ? say("voiceDevices.own")
                : isolate(nameOf(bylines.get(device.account) ?? { kind: "unknown" }, intl))}
            </Text>
            <Text>
              {intl.formatMessage({ id: "devices.signedIn" }, { date: dateOf(device.addedAt) })}
            </Text>
            {device.holds.includes("root") && <Text>{say("voiceDevices.decides")}</Text>}
          </Panel>
        ))}
        <Panel gap="md" testID="voice-stranger">
          <Text variant="title" level={2}>
            {say("voiceDevices.unknown")}
          </Text>
          <Text>{say("voiceDevices.unknownOwn")}</Text>
          <PillButton label={say("devices.title")} {...linkTo(DEVICES_PATH)} />
          <Text>{say("voiceDevices.unknownOther")}</Text>
          <PillButton
            label={say("notifications.openOrganisation")}
            {...linkTo(organisationHref(id))}
          />
          <Text>{say("voiceDevices.thenRenew")}</Text>
          <Renew
            api={api}
            id={id}
            from={from}
            since={null}
            begun={voice.replacing}
            can={canShutOut(page.role, voice)}
            always
            change={change}
            onDone={read}
          />
        </Panel>
      </>
    );
  };
  return (
    <ActionScreen testID="voice-devices" back={leave} actions={<ChangeNotice change={change} />}>
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "voiceDevices.title" })}
      </Text>
      {body()}
    </ActionScreen>
  );
}

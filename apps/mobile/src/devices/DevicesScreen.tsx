import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { DecisionsPage, type DecisionsWords } from "../statements/DecisionsPage";
import { dateOf } from "../statements/sentences";
import type { Device } from "./devices";

const WORDS: DecisionsWords = {
  title: "devices.title",
  intro: "devices.intro",
  note: "devices.limits",
  loading: "devices.loading",
  empty: "devices.empty",
  more: "devices.more",
  loadingMore: "devices.loadingMore",
};

/** The account's devices: this one, the others that act for it, and those that ended. */
export function DevicesScreen({ api }: { api: AccountApi }) {
  return (
    <DecisionsPage list={storesFor(api).devices} words={WORDS} testID="devices">
      {(device) => <DevicePanel key={device.id} device={device} />}
    </DecisionsPage>
  );
}

/** One device, with only what the hub recorded of it. */
function DevicePanel({ device: { own, signedInAt, ended } }: { device: Device }) {
  const intl = useIntl();
  return (
    <Panel gap="md" testID="device">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: own ? "account.deviceTitle" : "devices.other" })}
      </Text>
      <Text>{intl.formatMessage({ id: "devices.signedIn" }, { date: dateOf(signedInAt) })}</Text>
      {ended !== null && (
        <Text>
          {intl.formatMessage(
            { id: ended.signedOut ? "devices.signedOut" : "devices.ended" },
            { date: dateOf(ended.at) },
          )}
        </Text>
      )}
    </Panel>
  );
}

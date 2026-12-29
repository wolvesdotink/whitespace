import { Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import type { AccountApi } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";

/**
 * From when this device can decide where money goes, or `null` if it can now or
 * the devices are not read yet: the hub then refuses it. `AccountNotices`
 * reads them.
 */
export function useNewUntil(api: AccountApi): number | null {
  const { meta } = useSnapshot(storesFor(api).devices);
  return meta?.devices.find((device) => device.own)?.newUntil ?? null;
}

/** Stands in place of what decides where money goes, on a device that cannot yet. */
export function NewDevice({ until }: { until: number }) {
  const intl = useIntl();
  return (
    <Text testID="new-device">
      {intl.formatMessage({ id: "money.newDevice" }, { date: dateOf(until) })}
    </Text>
  );
}

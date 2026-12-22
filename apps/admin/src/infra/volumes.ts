// What the Infrastructure section says about the operations service's
// answer to `GET /ops/volumes` (bins/ws-ops/README.md), as pure functions,
// so each status and each case of a volume's row has a test without a browser.

import type { opsComponents } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";
import type { OpsServer } from "./servers";

export type OpsVolume = opsComponents["schemas"]["OpsVolume"];
type VolumeStatus = opsComponents["schemas"]["OpsVolumeStatus"];

const STATUSES: Record<VolumeStatus, AdminMessageId> = {
  available: "infra.vol_status.available",
  creating: "infra.vol_status.creating",
  unrecognised: "infra.vol_status.unrecognised",
};

/** The status in a word. A newer service can send a status this version has no word for. */
export function volumeStatusWord(status: string): AdminMessageId {
  return knownVolume(status) ? STATUSES[status] : STATUSES.unrecognised;
}

function knownVolume(status: string): status is VolumeStatus {
  return Object.hasOwn(STATUSES, status);
}

/** Whether the volume is one the project declares, by the same labels the servers use. */
export function declared(volume: OpsVolume): boolean {
  return volume.service != null;
}

/** The lines of a volume's entry below its name and status. */
export function volumeLines(
  intl: IntlShape,
  volume: OpsVolume,
  servers: readonly OpsServer[],
): string[] {
  const say = (id: AdminMessageId, values?: Record<string, string | number>) =>
    intl.formatMessage({ id }, values);
  const service = volume.service == null ? null : plain(volume.service);
  const role = volume.role == null ? null : plain(volume.role);
  return [
    say("infra.vol_size", { size: volume.size_gb }),
    say("infra.location", { location: plain(volume.location), country: plain(volume.country) }),
    say("infra.created", {
      at: intl.formatDate(volume.created * 1000, { dateStyle: "medium", timeStyle: "short" }),
    }),
    volume.protected ? say("infra.vol_protected") : say("infra.vol_unprotected"),
    service !== null && role !== null
      ? say("infra.labels", { service, role })
      : service !== null
        ? say("infra.label_service", { service })
        : role !== null
          ? say("infra.label_role", { role })
          : say("infra.vol_unlabelled"),
    attachedLine(intl, volume, servers),
  ];
}

function attachedLine(intl: IntlShape, volume: OpsVolume, servers: readonly OpsServer[]): string {
  const say = (id: AdminMessageId, values?: Record<string, string | number>) =>
    intl.formatMessage({ id }, values);
  if (volume.server == null) return say("infra.vol_detached");
  const found = servers.find((s) => s.id === volume.server);
  if (found !== undefined) return say("infra.vol_attached", { name: plain(found.name) });
  return say("infra.vol_attached_unknown", { id: volume.server });
}

// What the Infrastructure section says about the operations service's
// answer to `GET /ops/volumes` (bins/ws-ops/README.md), as pure functions,
// so each status and each case of a volume's row has a test without a browser.

import type { opsComponents } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";
import { createdLine, labelLine, locationLine, say, statusWordIn } from "./lines";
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
  return statusWordIn(status, STATUSES, STATUSES.unrecognised);
}

/** The lines of a volume's entry below its name and status. */
export function volumeLines(
  intl: IntlShape,
  volume: OpsVolume,
  servers: readonly OpsServer[] | null,
): string[] {
  return [
    say(intl, "infra.vol_size", { size: volume.size_gb }),
    locationLine(intl, volume.location, volume.country),
    createdLine(intl, volume.created),
    volume.protected ? say(intl, "infra.vol_protected") : say(intl, "infra.vol_unprotected"),
    labelLine(intl, volume.service, volume.role, "infra.vol_unlabelled"),
    attachedLine(intl, volume, servers),
  ];
}

function attachedLine(
  intl: IntlShape,
  volume: OpsVolume,
  servers: readonly OpsServer[] | null,
): string {
  if (volume.server == null) return say(intl, "infra.vol_detached");
  if (servers === null) return say(intl, "infra.vol_attached_id", { id: volume.server });
  const found = servers.find((s) => s.id === volume.server);
  if (found !== undefined) return say(intl, "infra.vol_attached", { name: plain(found.name) });
  return say(intl, "infra.vol_attached_unknown", { id: volume.server });
}

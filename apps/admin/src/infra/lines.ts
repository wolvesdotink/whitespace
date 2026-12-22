// Lines shared by the server and volume entries of the Infrastructure
// section: each piece of formatting exists once.

import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";

/** `intl.formatMessage` narrowed to the admin messages. */
export function say(
  intl: IntlShape,
  id: AdminMessageId,
  values?: Record<string, string | number>,
): string {
  return intl.formatMessage({ id }, values);
}

/** The status word from a map whose `unrecognised` key is the fallback. */
export function statusWordIn(
  status: string,
  known: Readonly<Record<string, AdminMessageId>>,
  fallback: AdminMessageId,
): AdminMessageId {
  if (Object.hasOwn(known, status)) {
    const word = known[status];
    if (word !== undefined) return word;
  }
  return fallback;
}

/** "Location {location}, country {country}" */
export function locationLine(intl: IntlShape, location: string, country: string): string {
  return say(intl, "infra.location", { location: plain(location), country: plain(country) });
}

/** "Created {at}" */
export function createdLine(intl: IntlShape, created: number): string {
  return say(intl, "infra.created", {
    at: intl.formatDate(created * 1000, { dateStyle: "medium", timeStyle: "short" }),
  });
}

/** The four-branch label line: both, only service, only role, or `unlabelled`. */
export function labelLine(
  intl: IntlShape,
  service: string | null | undefined,
  role: string | null | undefined,
  unlabelled: AdminMessageId,
): string {
  const svc = service == null ? null : plain(service);
  const r = role == null ? null : plain(role);
  return svc !== null && r !== null
    ? say(intl, "infra.labels", { service: svc, role: r })
    : svc !== null
      ? say(intl, "infra.label_service", { service: svc })
      : r !== null
        ? say(intl, "infra.label_role", { role: r })
        : say(intl, unlabelled);
}

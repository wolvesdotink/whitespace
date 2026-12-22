import type { Href } from "expo-router";

// The app's paths begin otherwise than the hub's `/organisations`, which
// the servers in front of the app forward to the hub.
export const ORGANISATIONS_PATH = "/your-organisations";
export const NEW_ORGANISATION_PATH = "/new-organisation";

/** One organisation, by id. */
export function organisationHref(id: string): Href {
  return { pathname: "/organisation/[organisation]", params: { organisation: id } };
}

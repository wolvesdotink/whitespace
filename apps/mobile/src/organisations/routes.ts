import type { Href } from "expo-router";

// The app's paths begin otherwise than the hub's `/organisations`, which
// the servers in front of the app forward to the hub.
export const ORGANISATIONS_PATH = "/your-organisations";
export const NEW_ORGANISATION_PATH = "/new-organisation";

/** The page of a verified organisation, which everyone who is signed in can read, by id. */
export function organisationPageHref(id: string): Href {
  return { pathname: "/organisation-page/[organisation]", params: { organisation: id } };
}

/** The form that reports the public page of an organisation, by id. */
export function reportOrganisationHref(id: string): Href {
  return { pathname: "/report/organisation/[organisation]", params: { organisation: id } };
}

/** The devices that can post as an organisation, for its owners and admins, by id. */
export function organisationDevicesHref(id: string): Href {
  return { pathname: "/organisation-devices/[organisation]", params: { organisation: id } };
}

/** One organisation as its members see it, by id. */
export function organisationHref(id: string): Href {
  return { pathname: "/organisation/[organisation]", params: { organisation: id } };
}

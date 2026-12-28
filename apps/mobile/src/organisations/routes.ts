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

/** The main key of an organisation, for its owners and admins, by id. */
export function organisationKeyHref(id: string): Href {
  return { pathname: "/organisation-key/[organisation]", params: { organisation: id } };
}

/** The accounts an organisation blocks, for its owners and admins, by id. */
export function organisationBlocksHref(id: string): Href {
  return { pathname: "/organisation-blocks/[organisation]", params: { organisation: id } };
}

/** The notifications of an organisation, for its editors, admins and owners, by id. */
export function organisationInboxHref(id: string): Href {
  return { pathname: "/organisation-inbox/[organisation]", params: { organisation: id } };
}

/** The computer an organisation chose for its photos, for its owners and admins, by id. */
export function organisationComputerHref(id: string): Href {
  return { pathname: "/organisation-computer/[organisation]", params: { organisation: id } };
}

/** What an organisation stored and what was served from it, for its owners and admins, by id. */
export function organisationFootprintHref(id: string): Href {
  return { pathname: "/organisation-footprint/[organisation]", params: { organisation: id } };
}

/** The export of an organisation's data, for its owners, by id. */
export function organisationExportHref(id: string): Href {
  return { pathname: "/organisation-export/[organisation]", params: { organisation: id } };
}

/** All posts of an organisation, for its members, by id. */
export function organisationPostsHref(id: string): Href {
  return { pathname: "/organisation-posts/[organisation]", params: { organisation: id } };
}

/** The drafts that the members of an organisation share, by its id. */
export function organisationDraftsHref(id: string): Href & string {
  return `/organisation-drafts/${id}`;
}

/** One of them, by the id of both. */
export function organisationDraftHref(id: string, draft: string): Href & string {
  return `/organisation-draft/${id}?draft=${draft}`;
}

/** The form that writes one, for editors, admins and owners. Without `draft` it is a new one. */
export function organisationDraftFormHref(id: string, draft: string | null): Href & string {
  return `/organisation-draft-form/${id}${draft === null ? "" : `?draft=${draft}`}`;
}

/** The projects of an organisation, for its owners and admins, by id. */
export function organisationProjectsHref(id: string): Href {
  return { pathname: "/organisation-projects/[organisation]", params: { organisation: id } };
}

/** The decisions of moderators about an organisation, for its members, by id. */
export function organisationDecisionsHref(id: string): Href {
  return { pathname: "/organisation-decisions/[organisation]", params: { organisation: id } };
}

/** What an organisation reported and what became of it, for its owners and admins, by id. */
export function organisationReportsHref(id: string): Href {
  return { pathname: "/organisation-reports/[organisation]", params: { organisation: id } };
}

/** One organisation as its members see it, by id. */
export function organisationHref(id: string): Href {
  return { pathname: "/organisation/[organisation]", params: { organisation: id } };
}

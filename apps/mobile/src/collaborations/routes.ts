import type { Href } from "expo-router";

/** The requests of the account. The hub's own paths begin with `/collaborations`. */
export const REQUESTS_PATH = "/working-together";

/** The people who are open to work together, and what the account says of itself among them. */
export const DIRECTORY_PATH = "/open-to-work";
export const DIRECTORY_ENTRY_PATH = "/open-to-work-entry";

/** The requests of `organisation`, for which the account acts, or with `null` its own. */
export const requestsPath = (organisation: string | null) =>
  organisation === null
    ? REQUESTS_PATH
    : (`${REQUESTS_PATH}?organisation=${encodeURIComponent(organisation)}` as const);

/** The organisation that the address of a page names, or `null`. */
export function organisationIn(params: {
  readonly organisation?: string | readonly string[];
}): string | null {
  const { organisation = null } = params;
  return typeof organisation === "string" ? organisation : (organisation?.[0] ?? null);
}

/** The terms of one accepted request of the account, or of `organisation`. */
export function termsHref(request: string, organisation: string | null = null): Href {
  return {
    pathname: "/request-terms/[request]",
    params: { request, ...(organisation !== null && { organisation }) },
  };
}

/** Who belongs to the messages about one accepted request, and the way to them. */
export function threadHref(request: string, organisation: string | null = null): Href {
  return {
    pathname: "/request-messages/[request]",
    params: { request, ...(organisation !== null && { organisation }) },
  };
}
/** The parts of the terms that hold for one request, and how far each is. */
export const partsPath = (request: string, organisation: string | null = null) =>
  `/request-parts/${encodeURIComponent(request)}${
    organisation === null ? "" : (`?organisation=${encodeURIComponent(organisation)}` as const)
  }` as const;

/** The form that writes a draft for the part that stands at `part` of the terms that hold, from 0. */
export function newDraftHref(request: string, part: number, organisation: string | null): Href {
  return {
    pathname: "/new-draft/[request]",
    params: { request, part: String(part), ...(organisation !== null && { organisation }) },
  };
}

/** One draft of a part, to read, to answer and to publish. */
export function draftHref(request: string, draft: string, organisation: string | null): Href {
  return {
    pathname: "/request-draft/[request]",
    params: { request, draft, ...(organisation !== null && { organisation }) },
  };
}

/** The form in which a side objects to the part that the hub calls `part`, or answers that. */
export function objectionHref(request: string, part: string, organisation: string | null): Href {
  return {
    pathname: "/request-objection/[request]",
    params: { request, part, ...(organisation !== null && { organisation }) },
  };
}

/** The form that reports what the other side wrote in one request to the account, or to `organisation`. */
export function reportRequestHref(request: string, organisation: string | null = null): Href {
  return {
    pathname: "/report/request/[request]",
    params: { request, ...(organisation !== null && { organisation }) },
  };
}

/** The form that asks the account with `handle` to work together. */
export function askHref(handle: string): Href {
  return { pathname: "/ask/[handle]", params: { handle } };
}

/** The form that asks an organisation, by id. */
export function askOrganisationHref(organisation: string): Href {
  return { pathname: "/ask-organisation/[organisation]", params: { organisation } };
}

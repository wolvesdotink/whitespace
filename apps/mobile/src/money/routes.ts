import type { Href } from "expo-router";

/** Where a person sets up to receive money. */
export const RECEIVE_PATH = "/receive-money";
/** Where a person supports the platform itself. */
export const PLATFORM_PATH = "/support-platform";

/**
 * The payment under way on this device. The provider sends the browser back to the same address
 * without `of`, which then shows the part that the tab left to pay for.
 */
export const UNDER_WAY_HREF: Href = {
  pathname: "/from-provider/support",
  params: { of: "account" },
};

/** What the account got, what it gave, and what it gives each month. */
export const RECEIVED_PATH = "/support-received";
export const GIVEN_PATH = "/support-given";
export const MONTHLY_PATH = "/support-monthly";

/** The same for an organisation, by its id: setting up, and what it got. For its owners. */
export const organisationMoneyHref = (organisation: string): Href => ({
  pathname: "/organisation-money/[organisation]",
  params: { organisation },
});
export const organisationSupportHref = (organisation: string): Href => ({
  pathname: "/organisation-support/[organisation]",
  params: { organisation },
});

/** What an organisation paid for agreed work. For its owners. */
export const organisationPaidHref = (organisation: string): Href => ({
  pathname: "/organisation-paid/[organisation]",
  params: { organisation },
});

/** The form to give to an account, by its handle, and to an organisation, by its id. */
export const supportHref = (handle: string): Href => ({
  pathname: "/support/[handle]",
  params: { handle },
});
export const supportOrganisationHref = (organisation: string): Href => ({
  pathname: "/support-organisation/[organisation]",
  params: { organisation },
});

/** For the members of a project what it got and who gets which part, and the form to give to it, all by its id. */
export const projectSupportHref = (project: string): Href => ({
  pathname: "/project-support/[project]",
  params: { project },
});
/** With an `organisation`, for its owners in its name. */
export const projectSharesHref = (project: string, organisation?: string): Href => ({
  pathname: "/project-shares/[project]",
  params: { project, ...(organisation !== undefined && { organisation }) },
});
export const supportProjectHref = (project: string): Href => ({
  pathname: "/support-project/[project]",
  params: { project },
});

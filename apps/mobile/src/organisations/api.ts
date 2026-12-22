import type { ApiClient } from "@whitespace/api-client";
import { type Entry, type PagesApi, pagesApi } from "../members/api";

/** The roles, each with the rights of the ones before it. */
export const ROLES = ["member", "editor", "admin", "owner"] as const;
export type Role = (typeof ROLES)[number];

export type OrganisationEntry = Entry<Role>;
export type Organisation = OrganisationEntry & {
  readonly description: string;
  readonly verified: boolean;
};
export type OrganisationsApi = PagesApi<Role, OrganisationEntry, Organisation>;

export function organisationsApi(hub: ApiClient): OrganisationsApi {
  return pagesApi(
    hub,
    "organisation",
    ROLES,
    ({ id, name }, role) => ({ id, name, role }),
    ({ id, name, description, verified }, role) => ({
      id,
      name,
      role,
      description,
      verified: verified === true,
    }),
  );
}

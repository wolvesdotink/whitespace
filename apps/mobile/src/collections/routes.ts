import type { Href } from "expo-router";

/** The posts of one collection in Explore, by its id. */
export const collectionHref = (id: string): Href => ({
  pathname: "/collection/[id]",
  params: { id },
});

/** The collections in Explore that show a post of the account, and what it says of them. */
export const OWN_COLLECTIONS_PATH = "/in-collections";

/** The same for an organisation, for its editors, admins and owners, by id. */
export function organisationCollectionsHref(id: string): Href {
  return { pathname: "/organisation-collections/[organisation]", params: { organisation: id } };
}

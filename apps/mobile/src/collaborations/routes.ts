import type { Href } from "expo-router";

/** The requests of the account. The hub's own paths begin with `/collaborations`. */
export const REQUESTS_PATH = "/working-together";

/** The terms of one accepted request. */
export function termsHref(request: string): Href {
  return { pathname: "/request-terms/[request]", params: { request } };
}

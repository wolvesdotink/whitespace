import type { Href } from "expo-router";

/** The requests of the account. The hub's own paths begin with `/collaborations`. */
export const REQUESTS_PATH = "/working-together";

/** The terms of one accepted request. */
export function termsHref(request: string): Href {
  return { pathname: "/request-terms/[request]", params: { request } };
}

/** The form that reports what the other side wrote in one request. */
export function reportRequestHref(request: string): Href {
  return { pathname: "/report/request/[request]", params: { request } };
}

/** The form that asks the account with `handle` to work together. */
export function askHref(handle: string): Href {
  return { pathname: "/ask/[handle]", params: { handle } };
}

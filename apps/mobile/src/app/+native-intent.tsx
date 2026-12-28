// What the router does with an address that opened the app. Any page and any
// app can send one, so only the pages that people send each other pass.
// app.config.js declares the same ones to the phone, but the phone compares
// the start of a path only.

const PAGE = /^\/(u|post-comments|organisation-page|project-page|account-stories)\/[\w.@-]+$/;

/** Another address opens the feed, and changes nothing in an app that runs. */
export function redirectSystemPath({ path, initial }: { path: string; initial: boolean }) {
  try {
    const web = new URL(process.env.EXPO_PUBLIC_WEB_APP_URL ?? "");
    const { origin, pathname, search } = new URL(path);
    if (origin === web.origin && PAGE.test(pathname)) return pathname + search;
  } catch {
    // The build names no web app, or the address is none.
  }
  return initial ? "/" : null;
}

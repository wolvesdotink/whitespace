// What the web app loads next, asked for before the rest of its first script
// runs, so that the client core waits neither for the words nor for the first
// drawing. Whoever needs either of them joins this load, or tries again if it
// failed. Rejected: a `preload` in the page, see docs/performance.md.
import { localeNow } from "./i18n/localeNow";
import { loadWords } from "./i18n/words";
import { whyNoAccount } from "./session/browser";

/** Async, since Metro's `import()` can throw at once, which would end the app's entry here. */
async function askForCore(): Promise<void> {
  if (whyNoAccount() === null) await import("@whitespace/crypto");
}

const ignore = () => undefined;

void loadWords(localeNow()).catch(ignore);
void askForCore().catch(ignore);

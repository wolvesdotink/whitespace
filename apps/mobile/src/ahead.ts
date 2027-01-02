// What the web app loads next, asked for before the rest of its first script
// runs. Whoever needs it joins this load, or tries again if it failed.
import { localeNow } from "./i18n/localeNow";
import { loadWords } from "./i18n/words";

void loadWords(localeNow()).catch(() => undefined);

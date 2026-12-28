// What the Infrastructure section says about the operations service's
// answer to `GET /ops/programs` (bins/ws-ops/README.md), as pure functions,
// so each case of a program has a test without a browser.

import type { opsComponents } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { plain } from "../moderation/words";
import { say } from "./lines";

export type OpsProgram = opsComponents["schemas"]["OpsProgram"];

/** The end of a version that `deploy/release.sh` packed from files no commit holds. */
const MODIFIED = "-modified";

/** Whether the program runs, in a word: by its reports, one each minute. */
export function programStatusWord(program: OpsProgram): AdminMessageId {
  return program.silent ? "infra.prog.silent" : "infra.status.running";
}

/** The lines of a program's entry below its name and status. */
export function programLines(intl: IntlShape, program: OpsProgram): string[] {
  const { version } = program;
  const at = (seconds: number) =>
    intl.formatDate(seconds * 1000, { dateStyle: "medium", timeStyle: "short" });
  return [
    say(intl, "infra.prog.host", { host: plain(program.host) }),
    version == null
      ? say(intl, "infra.prog.unversioned")
      : say(intl, "infra.prog.version", { version: plain(version) }),
    ...(version?.endsWith(MODIFIED) ? [say(intl, "infra.prog.modified")] : []),
    say(intl, "infra.prog.started", { at: at(program.started) }),
    ...(program.silent ? [say(intl, "infra.prog.last_seen", { at: at(program.last_seen) })] : []),
  ];
}

/**
 * Whether the programs that run have one version. A silent one runs no version,
 * so where all are silent there is none to compare.
 */
export function versionsSentence(programs: readonly OpsProgram[]): AdminMessageId {
  const versions = programs.filter(({ silent }) => !silent).map(({ version }) => version ?? null);
  if (versions.length === 0) return "infra.prog.none";
  return new Set(versions).size > 1 ? "infra.prog.differ" : "infra.prog.same";
}

// Locks shared by the processes of this machine: a folder that holds the
// owner's process id and, where `/proc` tells it, the owner's start time. A
// lock whose owner is gone is taken over, and so is one whose process id
// now names a process that started at another time, and one whose owner
// stopped before it wrote its id.

import { mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

// An owner writes its id right after it makes the folder. A folder that
// has held no id for this long lost its owner in between.
const ID_WRITE_MS = 5000;

/** Takes the lock at `path`, or returns the process id of its living owner. */
export function tryLock(path: string): { release: () => void } | { owner: number | null } {
  for (;;) {
    try {
      mkdirSync(path);
      const start = startTimeOf(process.pid);
      writeFileSync(
        join(path, "pid"),
        start === null ? `${process.pid}` : `${process.pid} ${start}`,
      );
      return { release: () => rmSync(path, { recursive: true, force: true }) };
    } catch (error) {
      if (!(error instanceof Error && "code" in error && error.code === "EEXIST")) throw error;
    }
    const owner = ownerOf(path);
    if (owner === "gone") {
      rmSync(path, { recursive: true, force: true });
      continue;
    }
    return { owner };
  }
}

/**
 * Who else holds the lock at `path` now: the owner's process id, `null` if
 * it has not written its id yet, or `false` if the lock is free, stale,
 * this process's own or its parent's. A process the owner started works
 * for the owner's run: Playwright's workers, and the process that loads
 * the tests in UI mode and for an editor.
 */
export function heldByAnother(path: string): number | null | false {
  const owner = ownerOf(path);
  return owner === "gone" || owner === process.pid || owner === process.ppid ? false : owner;
}

/** What a second run of the suite in one checkout is told. */
export function secondRun(owner: number | null): Error {
  return new Error(
    `Another run of the browser suite${owner === null ? "" : ` (process ${owner})`} ` +
      "uses e2e/output in this checkout (a run from a terminal, UI mode or an editor's test panel, " +
      "which keeps it from its first run until it closes), " +
      "and this run would delete its builds, traces and screenshots. " +
      "Wait for it to end or close it, or run the second suite from another checkout.",
  );
}

/**
 * Takes the lock at `path` for the rest of this process's life, or keeps it
 * if this process holds it already. It is released when the process exits:
 * after Playwright's reporters wrote the report in a run from the terminal,
 * and when UI mode or an editor's test server ends, which may run global
 * setup and teardown many times in one process. Throws `secondRun` if
 * another process holds it.
 */
export function holdUntilExit(path: string): void {
  if (ownerOf(path) === process.pid) return;
  const taken = tryLock(path);
  if (!("release" in taken)) throw secondRun(taken.owner);
  process.once("exit", taken.release);
}

/** Takes the lock at `path`, waiting while another process holds it. */
export async function lock(path: string): Promise<() => void> {
  let taken = tryLock(path);
  let wait = 50;
  while (!("release" in taken)) {
    await new Promise((resolve) => setTimeout(resolve, wait));
    wait = Math.min(wait * 2, 1000);
    taken = tryLock(path);
  }
  return taken.release;
}

/**
 * When process `pid` started, in clock ticks since boot, from
 * `/proc/<pid>/stat` on Linux; `null` where that cannot be read.
 */
export function startTimeOf(pid: number): string | null {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    // The process name, in parentheses, may hold spaces. The start time is
    // field 22, the 20th after the name.
    return stat.slice(stat.lastIndexOf(")") + 2).split(" ")[19] ?? null;
  } catch {
    return null;
  }
}

/**
 * The process id of the lock's owner if it runs, `null` if the owner made
 * the folder and has not written its id yet, `gone` if there is no lock, if
 * the owner no longer runs, if its id now names a process with another
 * start time, or if the folder has held no id for longer than writing one
 * takes. Without a start time on either side, a running process with the
 * id counts as the owner.
 */
function ownerOf(path: string): number | null | "gone" {
  let pid = Number.NaN;
  let start: string | undefined;
  try {
    const [id, started] = readFileSync(join(path, "pid"), "utf8").split(" ");
    pid = Number(id);
    start = started;
  } catch {
    // No id file: judged by the folder's age below.
  }
  if (!Number.isInteger(pid) || pid <= 0) {
    try {
      // check-allow(test-clock): a folder's age is measured against the system clock.
      return Date.now() - statSync(path).mtimeMs > ID_WRITE_MS ? "gone" : null;
    } catch {
      return "gone";
    }
  }
  try {
    process.kill(pid, 0);
  } catch {
    return "gone";
  }
  const now = startTimeOf(pid);
  return start !== undefined && now !== null && now !== start ? "gone" : pid;
}

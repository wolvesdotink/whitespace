// Locks shared by the processes of this machine: a folder that holds the
// owner's process id and, where `/proc` tells it, the owner's start time. A
// lock whose owner is gone is taken over, and so is one whose process id
// now names a process that started at another time.

import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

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

/** Takes the lock at `path`, waiting while another process holds it. */
export async function lock(path: string): Promise<() => void> {
  for (let wait = 50; ; wait = Math.min(wait * 2, 1000)) {
    const taken = tryLock(path);
    if ("release" in taken) return taken.release;
    await new Promise((resolve) => setTimeout(resolve, wait));
  }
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
 * the folder and has not written its id yet, `gone` if it no longer runs or
 * its id now names a process with another start time. Without a start time
 * on either side, a running process with the id counts as the owner.
 */
function ownerOf(path: string): number | null | "gone" {
  let pid: number;
  let start: string | undefined;
  try {
    const [id, started] = readFileSync(join(path, "pid"), "utf8").split(" ");
    pid = Number(id);
    start = started;
  } catch {
    return null;
  }
  if (!Number.isInteger(pid) || pid <= 0) return null;
  try {
    process.kill(pid, 0);
  } catch {
    return "gone";
  }
  const now = startTimeOf(pid);
  return start !== undefined && now !== null && now !== start ? "gone" : pid;
}

// Locks shared by the processes of this machine: a folder that holds the
// owner's process id. A lock whose owner is gone is taken over.

import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** Takes the lock at `path`, or returns the process id of its living owner. */
export function tryLock(path: string): { release: () => void } | { owner: number | null } {
  for (;;) {
    try {
      mkdirSync(path);
      writeFileSync(join(path, "pid"), String(process.pid));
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
 * The process id of the lock's owner if it runs, `null` if the owner made
 * the folder and has not written its id yet, `gone` if it no longer runs.
 */
function ownerOf(path: string): number | null | "gone" {
  let pid: number;
  try {
    pid = Number(readFileSync(join(path, "pid"), "utf8"));
  } catch {
    return null;
  }
  if (!Number.isInteger(pid) || pid <= 0) return null;
  try {
    process.kill(pid, 0);
    return pid;
  } catch {
    return "gone";
  }
}

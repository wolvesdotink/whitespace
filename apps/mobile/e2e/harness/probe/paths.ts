// Where the probe's lock lives, and where its reporter writes what it saw.

function required(name: string): string {
  const value = process.env[name];
  if (value === undefined || value === "") throw new Error(`${name} is not set`);
  return value;
}

/** The lock the probe takes in place of the run lock. */
export function probeLock(): string {
  return required("WS_E2E_PROBE_LOCK");
}

/** The file the probe's reporter writes when its process is about to exit. */
export function probeReport(): string {
  return required("WS_E2E_PROBE_REPORT");
}

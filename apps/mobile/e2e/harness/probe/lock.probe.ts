// The one test the probe runs. It passes when its worker passes the check
// in the probe's configuration, as the suite's workers pass the run lock.

import { expect, test } from "@playwright/test";

test("runs while its runner holds the lock", () => {
  const { WS_E2E_PROBE_LOCK: lock } = process.env;
  expect(lock).toBeTruthy();
});

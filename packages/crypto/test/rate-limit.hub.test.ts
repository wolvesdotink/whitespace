// A rate limit refusal of the real hub, as the typed client hands it to an
// app: a problem with the code `rate_limited` and `Retry-After`.

import { ApiProblem, createApiClient } from "@whitespace/api-client";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

let hub: TestHub | undefined;

beforeAll(async () => {
  // One handle lookup an hour per client. Every other budget is off.
  hub = await startHub({ env: { WS_API_RATE_LIMIT_HANDLE_LOOKUP: "client=1/3600" } });
});

afterAll(async () => {
  await stopAllHubs();
});

test("a request over its budget gets rate_limited with Retry-After", async () => {
  if (hub === undefined) throw new Error("the hub did not start");
  const client = createApiClient({ baseUrl: hub.url });
  const lookup = () => client.get("/profiles/{handle}", { path: { handle: "nobody.here" } });

  const first = await lookup();
  if (first.ok) throw new Error("an unknown handle was found");
  expect(first.error).toBeInstanceOf(ApiProblem);
  expect(first.error).toMatchObject({ kind: "problem", status: 404 });

  const second = await lookup();
  if (second.ok) throw new Error("the second lookup was admitted");
  const refused = second.error;
  if (!(refused instanceof ApiProblem)) throw new Error(`not a problem: ${refused.kind}`);
  expect(refused.status).toBe(429);
  expect(refused.is("rate_limited")).toBe(true);
  // The first lookup spent the burst, so the next is due in an hour.
  const retryAfter = Number(refused.read().headers.get("Retry-After"));
  expect(Number.isInteger(retryAfter)).toBe(true);
  expect(retryAfter).toBeGreaterThan(3500);
  expect(retryAfter).toBeLessThanOrEqual(3600);

  // Other classes are not limited by the test hub.
  const read = await client.get("/directory/hub-keys");
  expect(read.ok).toBe(true);
});

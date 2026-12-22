// The reading pass on the unsigned reads that take one.

import { createApiClient, ReadingPasses } from "../src/index";
import { baseUrl, fakeFetch, json, problem } from "./helpers";

const now = 1_800_000_000_000;
const page = { profiles: [], next_cursor: null };
const search = { query: { q: "fern" } } as const;

/** A hub that hands out the passes `p1`, `p2` and so on, and takes only those `admits` names. */
function hub(admits: (pass: string | undefined) => boolean, gives = () => true) {
  const passes: (string | undefined)[] = [];
  let given = 0;
  const { fetch, sent } = fakeFetch(({ url, init }) => {
    if (url.endsWith("/identity/reading-pass")) {
      if (!gives()) throw new TypeError("connection reset");
      given += 1;
      return json(200, { pass: `p${given}`, renew_in: 3300 });
    }
    const pass = new Headers(init.headers).get("Whitespace-Reading-Pass") ?? undefined;
    passes.push(pass);
    return admits(pass) ? json(200, page) : problem(401, { code: "reading_pass_refused" });
  });
  const signed = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });
  const readingPasses = new ReadingPasses(() => signed.get("/identity/reading-pass"));
  const client = createApiClient({ baseUrl, fetch, readingPasses });
  const fetches = () => sent.filter(({ url }) => url.endsWith("/identity/reading-pass")).length;
  return { client, passes, fetches, sent };
}

beforeEach(() => jest.useFakeTimers({ now }));
afterEach(() => jest.useRealTimers());

test("reads that run at once share one fetch, and the next pass comes before this one ends", async () => {
  const { client, passes, fetches, sent } = hub(() => true);
  const read = () => client.get("/profiles/search", search);
  await Promise.all([read(), read(), read()]);
  jest.setSystemTime(now + 3_299_000);
  await read();
  expect([passes, fetches()]).toEqual([["p1", "p1", "p1", "p1"], 1]);
  // A redirect would carry the pass to wherever it points.
  expect(sent.at(-1)?.init.redirect).toBe("manual");
  jest.setSystemTime(now + 3_300_000);
  await read();
  expect([passes.at(-1), fetches()]).toEqual(["p2", 2]);
});

test("a refused pass is replaced once, and a read never loops", async () => {
  const renewed = hub((pass) => pass === "p2");
  expect((await renewed.client.get("/profiles/search", search)).ok).toBe(true);
  expect(renewed.passes).toEqual(["p1", "p2"]);
  const never = hub(() => false);
  const refused = await never.client.get("/profiles/search", search);
  expect(!refused.ok && refused.error.kind === "problem" && refused.error.status).toBe(401);
  expect(never.passes).toEqual(["p1", "p2"]);
});

test("a read that cannot be sent fetches no pass", async () => {
  const { client, sent } = hub(() => true);
  const refused = await client.get("/profiles/{handle}", { path: { handle: "" } });
  expect(!refused.ok && refused.error).toMatchObject({ reason: "invalid_path_parameter" });
  expect(sent).toEqual([]);
});

test("a read goes on without a pass while none can be fetched", async () => {
  let up = false;
  const { client, passes, fetches } = hub(
    () => true,
    () => up,
  );
  const read = () => client.get("/profiles/search", search);
  expect((await read()).ok).toBe(true);
  await read();
  expect([passes, fetches()]).toEqual([[undefined, undefined], 1]);
  up = true;
  jest.setSystemTime(now + 30_000);
  await read();
  expect(passes.at(-1)).toBe("p1");
});

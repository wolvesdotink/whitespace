// Each rule of scripts/rules.mjs, run on small sources: once on the mistake
// it exists for, which it must catch, and once on the way to write it
// instead, which it must let through. Run with `node --test scripts/`.

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  cfgTestRanges,
  credentialUrl,
  email,
  emDash,
  HOSTILE_LINTS,
  headingCase,
  homePath,
  hostileLints,
  jsTestClock,
  operations,
  ratchet,
  routeTables,
  rustTestClock,
  secretLiteral,
  titleCaseWord,
  tsSuppression,
} from "./rules.mjs";

const lines = (findings) => findings.map(({ rule, line }) => `${rule}:${line}`);

test("em dashes are caught, en dashes and hyphens pass", () => {
  assert.deepEqual(lines(emDash("a.md", "ok - fine\nnot \u2014 this\n1\u20132")), ["em-dash:2"]);
});

test("home directories are caught, relative paths and the CI runner pass", () => {
  const text = [
    `export TARGET=/${"home"}/someone/target`,
    `C:\\${"Users"}\\someone\\repo`,
    "cd crates/ws-core",
    `/${"home"}/runner/work/repo`,
    "$HOME/.cargo/bin",
  ].join("\n");
  assert.deepEqual(lines(homePath("a.md", text)), ["home-path:1", "home-path:2"]);
});

test("email addresses are caught, examples and no-reply senders pass", () => {
  const text = [
    `write to ${"someone"}@${"gmail"}.com`,
    "alice@example.com and ops@hub.example",
    "noreply@anthropic.com",
    "package@1.2.3 and @biomejs/biome",
    "user@localhost",
  ].join("\n");
  assert.deepEqual(lines(email("a.md", text)), ["email:1"]);
  assert.deepEqual(email("LICENSE", `${"someone"}@${"gmail"}.com`), []);
});

test("headings in title case are caught, sentence case and names pass", () => {
  assert.equal(titleCaseWord("Run The App"), "The");
  assert.equal(titleCaseWord("10.2 What the manifest of a post must be"), undefined);
  assert.equal(titleCaseWord("Decision: the hub signs each page"), undefined);
  assert.equal(titleCaseWord("Why BLAKE3 and OpenAPI on iOS"), undefined);
  assert.equal(titleCaseWord("The `WS_API` settings in Postgres"), undefined);
  const text = "# Build and test\n```\n# Not A Heading\n```\n## Hosted Storage\n";
  assert.deepEqual(lines(headingCase("README.md", text)), ["heading-case:5"]);
  assert.deepEqual(headingCase("src/a.rs", "## Hosted Storage"), []);
});

test("a marker with a reason keeps a finding, a marker without one does not", () => {
  const kept = "<!-- check-allow(heading-case): a product name -->\n## Liquid Glass";
  assert.deepEqual(headingCase("a.md", kept), []);
  const bare = "<!-- check-allow(heading-case): -->\n## Liquid Glass";
  assert.deepEqual(lines(headingCase("a.md", bare)), ["heading-case:2"]);
  const other = "<!-- check-allow(em-dash): a reason -->\n## Liquid Glass";
  assert.deepEqual(lines(headingCase("a.md", other)), ["heading-case:2"]);
});

test("URLs with credentials are caught: the fixture that once failed the secret scan", () => {
  // The past mistake: a made-up URL with a user and password in a test fixture.
  const fixture = `let url = "https://user:${"password"}@provider.example/hosted-storage";`;
  assert.deepEqual(lines(credentialUrl("tests/a.rs", fixture)), ["credential-url:1"]);
  assert.deepEqual(lines(credentialUrl("a.rs", `"mysql://app:${"hunter2"}@db/whitespace"`)), [
    "credential-url:1",
  ]);
  // Built from parts, without credentials, or the documented local database.
  const fine = [
    'let url = format!("{scheme}://{user}:{password}@{host}");',
    '"mysql://db/whitespace"',
    "postgres://whitespace:whitespace@localhost:54320/whitespace",
    "postgres://whitespace:whitespace@127.0.0.1:5432/ws",
    "https://hub.example:8443/path",
  ].join("\n");
  assert.deepEqual(credentialUrl("a.rs", fine), []);
  assert.deepEqual(
    lines(credentialUrl("a.rs", `postgres://whitespace:${"whitespace"}@db.prod/x`)),
    ["credential-url:1"],
  );
});

test("token shapes of known services are caught", () => {
  const text = [
    `-----BEGIN ${"PRIVATE"} KEY-----`,
    `AKIA${"ABCDEFGHIJKLMNOP"}`,
    `ghp_${"a".repeat(36)}`,
    `sk_live_${"a".repeat(24)}`,
    "AKIA is a prefix",
  ].join("\n");
  assert.deepEqual(lines(secretLiteral("a.ts", text)), [
    "secret-literal:1",
    "secret-literal:2",
    "secret-literal:3",
    "secret-literal:4",
  ]);
});

test("Rust tests that read the date or sleep a fixed time are caught", () => {
  // The past mistakes: a test that took "today" from the system clock and
  // failed near midnight UTC, and a test that slept and then asserted.
  const test = [
    "fn today() -> u64 {",
    "    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 86400",
    "}",
    "async fn waits() {",
    "    start();",
    "    tokio::time::sleep(Duration::from_millis(100)).await;",
    "    assert!(done());",
    "}",
  ].join("\n");
  assert.deepEqual(lines(rustTestClock("crates/x/tests/a.rs", test)), [
    "test-clock:2",
    "test-clock:6",
  ]);
  const poll = [
    "let deadline = Instant::now() + WAIT_LIMIT;",
    "while !done() {",
    "    assert!(Instant::now() < deadline);",
    "    tokio::time::sleep(Duration::from_millis(5)).await;",
    "}",
  ].join("\n");
  assert.deepEqual(rustTestClock("crates/x/tests/a.rs", poll), []);
});

test("in a Rust source only the #[cfg(test)] items count as tests", () => {
  const source = [
    "pub fn now() -> u64 { SystemTime::now() }",
    "#[cfg(test)]",
    "mod tests {",
    "    const BRACE: char = '{';",
    "    fn t() { let _ = SystemTime::now(); }",
    "}",
    "pub fn later() -> u64 { SystemTime::now() }",
  ].join("\n");
  assert.deepEqual(cfgTestRanges(source), [[1, 5]]);
  assert.deepEqual(lines(rustTestClock("crates/x/src/lib.rs", source)), ["test-clock:5"]);
});

test("JS tests that read the date or wait with setTimeout are caught", () => {
  const text = [
    `const now = Date${""}.now();`,
    `const when = new Date${""}();`,
    "const fixed = new Date(0);",
    "jest.setTimeout(10_000);",
    `await new Promise((r) => set${""}Timeout(r, 100));`,
  ].join("\n");
  assert.deepEqual(lines(jsTestClock("src/__tests__/a.test.ts", text)), [
    "test-clock:1",
    "test-clock:2",
    "test-clock:5",
  ]);
  assert.deepEqual(jsTestClock("src/core.ts", text), []);
});

test("a JS deadline that is cleared when the state arrives and fails when it fires passes", () => {
  const set = `set${""}Timeout`;
  const text = [
    // The deadline of a wait for a state: kept, cleared, rejects.
    "new Promise((resolve, reject) => {",
    `  const timer = ${set}(() => {`,
    "    reject(new Error('state stayed'));",
    "  }, timeout);",
    "  unsubscribe = subscribe(() => { clearTimeout(timer); resolve(); });",
    "});",
    // A failure after a fixed time, with no handle.
    `new Promise((_, reject) => { ${set}(() => reject(new Error('x')), 20_000); });`,
    // A kept and cleared timer that settles: a fixed wait.
    `const pause = ${set}(() => resolve(), 100);`,
    "clearTimeout(pause);",
    // A kept timer that rejects but is never cleared.
    `const late = ${set}(() => reject(new Error('late')), 100);`,
  ].join("\n");
  assert.deepEqual(lines(jsTestClock("src/testing/wait.ts", text)), [
    "test-clock:7",
    "test-clock:8",
    "test-clock:10",
  ]);
});

test("@ts-ignore and a reasonless @ts-expect-error are caught", () => {
  const text = [
    "// @ts-ignore",
    "// @ts-expect-error",
    "// @ts-expect-error: the path parameter is required.",
  ].join("\n");
  assert.deepEqual(lines(tsSuppression("a.test.ts", text)), [
    "ts-suppression:1",
    "ts-suppression:2",
  ]);
});

test("a counted baseline refuses a new place and asks to lower the count when one goes", () => {
  const baseline = { "a.ts": 2, "gone.ts": 1 };
  const counts = { "a.ts": 3, "new.ts": 1 };
  const found = ratchet("type-assertion", "b.json", baseline, counts, "help");
  assert.deepEqual(
    found.map(({ path, message }) => `${path}: ${message.split(":")[0]}`),
    [
      "a.ts: 3 place(s) where the baseline allows 2",
      "gone.ts: 0 place(s) left of 1",
      "new.ts: 1 place(s) where the baseline allows 0",
    ],
  );
  assert.deepEqual(
    ratchet("type-assertion", "b.json", baseline, { "a.ts": 2, "gone.ts": 1 }, ""),
    [],
  );
});

test("a crate that parses hostile input must carry the lint block, one that does not exist yet is skipped", () => {
  const files = new Set(["crates/ws-protocol/Cargo.toml", "crates/ws-protocol/src/lib.rs"]);
  const lib = { "crates/ws-protocol/src/lib.rs": `//! Docs.\n\n${HOSTILE_LINTS}\n` };
  assert.deepEqual(
    hostileLints(files, (path) => lib[path]),
    [],
  );
  const without = { "crates/ws-protocol/src/lib.rs": "//! Docs.\n" };
  assert.deepEqual(
    hostileLints(files, (path) => without[path]).map(({ path }) => path),
    ["crates/ws-protocol/src/lib.rs"],
  );
});

test("route tables must match the OpenAPI document", () => {
  const ops = operations({
    paths: {
      "/social/me": { get: { responses: { 200: {}, 401: {}, 429: {} } } },
      "/social/following": { get: { responses: { 200: {}, 429: {} } } },
      "/directory/hub-keys": { get: { responses: { 200: {} } } },
    },
  });
  const table = (rows) => `| Route | Answers |\n|---|---|\n${rows.join("\n")}\n`;
  // Current: passes.
  const good = table(["| `GET /social/me` | 200, 401 |", "| `GET /social/following` | 200, 429 |"]);
  assert.deepEqual(routeTables("a.md", good, ops), []);
  // The past mistake: a status changed in code and not in the README, a
  // route renamed, and a new route never listed.
  const stale = table(["| `GET /social/me` | 200, 400 |", "| `GET /social/follows` | 200 |"]);
  assert.deepEqual(
    routeTables("a.md", stale, ops).map(({ line, message }) => `${line}: ${message.split(":")[0]}`),
    [
      "3: GET /social/me answers 200, 401 in api/openapi.json, the table says 200, 400",
      "4: GET /social/follows is not an operation of api/openapi.json",
      "1: the table lists routes under /social but not GET /social/following, which api/openapi.json has",
    ],
  );
  // A mount prefix stated in the file.
  const mounted = `Mounted under \`/directory\`.\n\n${table(["| `GET /hub-keys` | 200 |"])}`;
  assert.deepEqual(routeTables("a.md", mounted, ops), []);
});

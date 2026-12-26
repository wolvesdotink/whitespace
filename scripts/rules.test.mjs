// Each rule of scripts/rules.mjs, run on small sources: once on the mistake
// it exists for, which it must catch, and once on the way to write it
// instead, which it must let through. Run with `node --test scripts/`.

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  cfgTestRanges,
  countsAssertions,
  credentialUrl,
  email,
  emDash,
  HOSTILE_LINTS,
  headingCase,
  homePath,
  hostileLints,
  jsTestClock,
  listedRoutes,
  migrationListed,
  operations,
  ratchet,
  routeTables,
  rustTestClock,
  SECRET_PATTERNS,
  secretLiteral,
  suppressedAssertions,
  testListed,
  titleCaseWord,
  tsSuppression,
} from "./rules.mjs";

const lines = (findings) => findings.map(({ rule, line }) => `${rule}:${line}`);
// Built at run time, so this file holds no em dash for the rule to find.
const EM = String.fromCodePoint(0x2014);

test("em dashes are caught, en dashes and hyphens pass", () => {
  assert.deepEqual(lines(emDash("a.md", `ok - fine\nnot ${EM} this\n1\u20132`)), ["em-dash:2"]);
});

test("em dashes are caught in HTML entities and string escapes too", () => {
  const amp = "&";
  const text = [
    `a ${amp}mdash; b`,
    `c ${amp}#8212; d`,
    `e ${amp}#x2014; f`,
    `"\\u${"2014"}"`,
    `"\\u{${"2014"}}"`,
    `${amp}ndash; and \\u2013 pass`,
  ].join("\n");
  assert.deepEqual(lines(emDash("a.md", text)), [
    "em-dash:1",
    "em-dash:2",
    "em-dash:3",
    "em-dash:4",
    "em-dash:5",
  ]);
});

test("quoted upstream texts under licenses or third_party are not ours to rewrite", () => {
  // Another branch adds upstream notices with authors' names and an address.
  const notice = [
    `# The Independent JPEG Group ${EM} Notice`,
    `Write to ${"someone"}@${"gmail"}.com, or see /${"home"}/someone/src.`,
  ].join("\n");
  for (const path of [
    "crates/ws-imaging/licenses/libjpeg-turbo/README.ijg",
    "crates/ws-imaging/licenses/libjpeg-turbo/NOTICE.md",
    "vendor/third_party/zlib/README.md",
  ]) {
    for (const rule of [email, headingCase, emDash, homePath]) {
      assert.deepEqual(rule(path, notice), [], `${rule.name} ${path}`);
    }
  }
  // The same text anywhere else is ours.
  assert.deepEqual(
    [email, headingCase, emDash, homePath].map((rule) => rule("docs/NOTICE.md", notice).length),
    [1, 1, 1, 1],
  );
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

test("setext and HTML headings are checked too", () => {
  const text = [
    "Run The App",
    "===========",
    "",
    "Build The Hub",
    "---",
    "",
    "<h2>Hosted <em>Storage</em></h2>",
    "",
    "A paragraph line",
    "- a list item",
    "---",
  ].join("\n");
  assert.deepEqual(lines(headingCase("a.md", text)), [
    "heading-case:1",
    "heading-case:4",
    "heading-case:7",
  ]);
});

test("names and German headings keep their capitals", () => {
  for (const heading of [
    "Whitespace Hub on macOS and Windows",
    "Über die Datenbank",
    "Die Datenbank und ihre Tabellen",
  ]) {
    assert.equal(titleCaseWord(heading), undefined, heading);
  }
  assert.deepEqual(headingCase("docs/setup.de.md", "# Die Datenbank Einrichten"), []);
  // English with the same capital is still caught.
  assert.equal(titleCaseWord("The Database Tables"), "Database");
});

test("a marker with a reason keeps a finding, a marker without one does not", () => {
  const kept = "<!-- check-allow(heading-case): a product name -->\n## Liquid Glass";
  assert.deepEqual(headingCase("a.md", kept), []);
  const bare = "<!-- check-allow(heading-case): -->\n## Liquid Glass";
  assert.deepEqual(lines(headingCase("a.md", bare)), ["heading-case:2"]);
  const other = "<!-- check-allow(em-dash): a reason here -->\n## Liquid Glass";
  assert.deepEqual(lines(headingCase("a.md", other)), ["heading-case:2"]);
});

test("a marker covers one line, and its reason has at least three words", () => {
  // The past mistakes: one marker at the end of a line hid an em dash on
  // that line and one on the next, and a reason of three letters passed.
  const after = `a ${EM} b <!-- check-allow(em-dash): quoted from the spec -->\nc ${EM} d`;
  assert.deepEqual(lines(emDash("a.md", after)), ["em-dash:2"]);
  for (const reason of ["abc", "yes", "a quote"]) {
    const short = `a ${EM} b <!-- check-allow(em-dash): ${reason} -->`;
    assert.deepEqual(lines(emDash("a.md", short)), ["em-dash:1"], reason);
  }
  // A marker alone on its line covers the next line only.
  const alone = ["// check-allow(em-dash): quoted from the spec", `x ${EM} y`, `z ${EM} w`].join(
    "\n",
  );
  assert.deepEqual(lines(emDash("a.rs", alone)), ["em-dash:3"]);
  for (const opener of ["//", "#", "<!--", "/*", " *", "--"]) {
    const text = `${opener} check-allow(em-dash): quoted from the spec\nx ${EM} y`;
    assert.deepEqual(emDash("a.txt", text), [], opener);
  }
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

// One example of each token shape, built from parts so that no file holds
// a literal the secret scan or the rule itself rejects.
const TOKENS = {
  "a PEM private key": `-----BEGIN ${"PRIVATE"} KEY-----`,
  "an Anthropic API key": `sk-${"ant"}-api03-${"a".repeat(40)}`,
  "an OpenAI API key": `sk-${"proj"}-${"b".repeat(40)}`,
  "a GitLab token": `${"glpat"}-${"c".repeat(20)}`,
  "an npm token": `${"npm"}_${"d".repeat(36)}`,
  "an AWS access key id": `${"AKIA"}${"ABCDEFGHIJKLMNOP"}`,
  "a GitHub token": `${"ghp"}_${"e".repeat(36)}`,
  "a Slack token": `${"xoxb"}-${"1".repeat(12)}`,
  "a Stripe key": `${"sk_live"}_${"f".repeat(24)}`,
  "a Google API key": `${"AIza"}${"g".repeat(35)}`,
  "a JSON web token": `${"eyJ"}${"h".repeat(12)}.${"eyJ"}${"i".repeat(12)}.${"j".repeat(12)}`,
};

test("every token shape the rule refuses has an example below", () => {
  assert.deepEqual(SECRET_PATTERNS.map(([, what]) => what).sort(), Object.keys(TOKENS).sort());
});

for (const [what, token] of Object.entries(TOKENS)) {
  test(`secret-literal catches ${what}, also in a test vector`, () => {
    for (const path of ["a.ts", "crates/ws-protocol/tests/vectors/keys.json"]) {
      const found = secretLiteral(path, `x = "${token}";`);
      assert.deepEqual(
        found.map(({ line, message }) => `${line}: ${message.split(":")[0]}`),
        [`1: ${what}`],
        path,
      );
    }
  });
}

test("words that start like a token pass", () => {
  assert.deepEqual(secretLiteral("a.md", "AKIA is a prefix, sk-ant- too, and npm_ is a word"), []);
});

test("URLs with a password that holds $ or braces, or with an empty user, are caught", () => {
  const at = "@";
  const caught = [
    `postgres://admin:pa$$w0rd${at}db/x`,
    `redis://:${"pw"}${at}cache:6379`,
    `amqp://guest:{${"x"}}y${at}mq`,
  ];
  for (const url of caught) {
    assert.deepEqual(lines(credentialUrl("a.rs", `"${url}"`)), ["credential-url:1"], url);
  }
  // Placeholders that name where the password comes from.
  const placeholders = [
    `postgres://app:\${PASSWORD}${at}db/x`,
    `postgres://app:$PASSWORD${at}db/x`,
    `format!("{scheme}://{user}:{password}${at}{host}")`,
    `redis://:{password}${at}cache`,
  ];
  for (const url of placeholders) {
    assert.deepEqual(credentialUrl("a.rs", url), [], url);
  }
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

test("a Rust sleep passes only inside a block that polls, whatever lines surround it", () => {
  const found = (source) => lines(rustTestClock("crates/x/tests/a.rs", source));
  // The past mistakes: the same sleep line in a loop hid a later fixed
  // sleep, and any `for` in the ten lines above passed a sleep.
  const twice = [
    "async fn a() {",
    "    while !done() {",
    "        tokio::time::sleep(STEP).await;",
    "    }",
    "    tokio::time::sleep(STEP).await;",
    "    assert!(done());",
    "}",
  ].join("\n");
  assert.deepEqual(found(twice), ["test-clock:5"]);
  const counted = [
    "async fn b() {",
    "    for _ in 0..3 {",
    "        tokio::time::sleep(STEP).await;",
    "    }",
    "}",
  ].join("\n");
  assert.deepEqual(found(counted), ["test-clock:3"]);
  // A poll far below its loop's header still passes: no window of lines.
  const far = [
    "async fn c() {",
    "    let deadline = Instant::now() + LIMIT;",
    "    loop {",
    ...Array.from({ length: 120 }, () => "        step();"),
    "        if done() { break; }",
    "        tokio::time::sleep(STEP).await;",
    "    }",
    "    tokio::time::timeout(LIMIT, async {",
    "        tokio::time::sleep(STEP).await;",
    "    })",
    "    .await;",
    "    // tokio::time::sleep(STEP).await; in a comment is no call",
    '    let help = "thread::sleep(STEP)";',
    "}",
  ].join("\n");
  assert.deepEqual(found(far), []);
  // A sleep on tokio's paused clock advances the clock.
  const paused = [
    "#[tokio::test(start_paused = true)]",
    "async fn d() {",
    "    tokio::time::sleep(STEP).await;",
    "}",
    "#[tokio::test]",
    "async fn e() {",
    "    tokio::time::pause();",
    "    tokio::time::sleep(STEP).await;",
    "}",
    "#[tokio::test]",
    "async fn f() {",
    "    tokio::time::sleep(STEP).await;",
    "}",
  ].join("\n");
  assert.deepEqual(found(paused), ["test-clock:12"]);
});

test("Rust clocks and sleeps are caught under the names a test imports them by", () => {
  const found = (source) => lines(rustTestClock("crates/x/tests/a.rs", source));
  const source = [
    "use std::time::SystemTime as Clock;",
    "use tokio::time::{sleep as nap, Duration};",
    "use std::thread::sleep;",
    "fn a() {",
    "    let t = Clock::now();",
    "    nap(Duration::from_millis(5)).await;",
    "    sleep(Duration::from_millis(5));",
    "    let e = UNIX_EPOCH.elapsed();",
    "    tokio::time::sleep_until(when).await;",
    "}",
  ].join("\n");
  assert.deepEqual(found(source), [
    "test-clock:5",
    "test-clock:8",
    "test-clock:6",
    "test-clock:7",
    "test-clock:9",
  ]);
  // Without the import, a function named sleep is someone else's.
  assert.deepEqual(found("fn a() {\n    sleep(5);\n}"), []);
  // The past mistake: the rule missed a clock read written with its path,
  // which is how this repository writes them, and a sleep through a module
  // imported under another name.
  const paths = [
    "use tokio::time as tt;",
    "fn a() {",
    "    let t = std::time::SystemTime::now();",
    "    let u = chrono::Utc::now();",
    "    let o = time::OffsetDateTime::now_utc();",
    "    let e = std::time::UNIX_EPOCH.elapsed();",
    "    tt::sleep(STEP).await;",
    "    let mine = MySystemTime::now();",
    "}",
  ].join("\n");
  assert.deepEqual(found(paths), [
    "test-clock:3",
    "test-clock:4",
    "test-clock:5",
    "test-clock:6",
    "test-clock:7",
  ]);
});

test("test support files and cfg(all(test, ..)) items count as tests", () => {
  const now = "fn t() { let _ = SystemTime::now(); }";
  assert.deepEqual(lines(rustTestClock("crates/x/src/test_support.rs", now)), ["test-clock:1"]);
  const source = [
    '#[cfg(all(test, feature = "slow"))]',
    "mod slow {",
    "    fn t() { let _ = SystemTime::now(); }",
    "}",
    '#[cfg(any(test, feature = "x"))]',
    "fn helper() { let _ = SystemTime::now(); }",
    "#[cfg(not(test))]",
    "fn real() { let _ = SystemTime::now(); }",
  ].join("\n");
  assert.deepEqual(lines(rustTestClock("crates/x/src/lib.rs", source)), ["test-clock:3"]);
});

test("JS clocks and waits are caught in every spelling", () => {
  const found = (source) => lines(jsTestClock("src/__tests__/a.test.ts", source));
  const source = [
    "const a = new Date;",
    "const b = performance.now();",
    "await new Promise((r) => globalThis.setTimeout(r, 10));",
    "jest.setTimeout(10_000);",
    "const c = new Date(0);",
  ].join("\n");
  assert.deepEqual(found(source), ["test-clock:1", "test-clock:2", "test-clock:3"]);
  const promises = [
    'import { setTimeout as sleep } from "node:timers/promises";',
    "await sleep(100);",
  ].join("\n");
  assert.deepEqual(found(promises), ["test-clock:2"]);
  // performance.now() is fixed under jest's fake timers.
  assert.deepEqual(found("jest.useFakeTimers();\nconst t = performance.now();"), []);
  // A wait inside a while loop polls; one inside a counted for loop does not.
  const loops = [
    "while (!done()) {",
    "  await new Promise((r) => setTimeout(r, 10));",
    "}",
    "for (let i = 0; i < 3; i++) {",
    "  await new Promise((r) => setTimeout(r, 10));",
    "}",
    "// setTimeout(r, 10) in a comment is no call",
  ].join("\n");
  assert.deepEqual(found(loops), ["test-clock:5"]);
  // Code inside a template literal runs; its text does not. A unique name
  // from the clock is the usual way such a read gets into a test.
  const now = `Date${""}.now()`;
  const templates = [
    `const name = \`user-\${${now}}\`;`,
    `const text = \`${now} is only text here\`;`,
    `const nested = \`a \${ { at: \`b \${${now}} c\` }.at } d\`;`,
    `const after = \`\${1} \\\` ${now}\`;`,
    // An object literal's braces do not end the substitution they are in.
    `const braces = \`\${ { a: 1 }.a + ${now} }\`;`,
    // A quoted string is text, and a backtick inside one opens no template.
    `const quoted = "${now} is only text here";`,
    `const tick = '\`'; const t = ${now};`,
    // A string ends at the end of its line, and a block comment where it says.
    `const open = "never closed`,
    `const next = ${now};`,
    `/* ${now} */ const none = 1;`,
    `/* a comment */ const last = ${now};`,
    // An escaped quote does not end its string, and a line comment ends
    // with its line.
    `const escaped = "a \\" ${now}";`,
    `// ${now}`,
    `const end = ${now};`,
  ].join("\n");
  assert.deepEqual(found(templates), [
    "test-clock:1",
    "test-clock:3",
    "test-clock:5",
    "test-clock:7",
    "test-clock:9",
    "test-clock:11",
    "test-clock:14",
  ]);
  // A substitution's braces are code around it too, a closed substitution
  // leaves none open, and a `$` without a brace opens none. A comment and an
  // empty string end where they say.
  const blocks = [
    "while (!done()) {",
    "  log(`$" + "{n}`);",
    "  await new Promise((r) => setTimeout(r, 10));",
    "}",
    "function f() {",
    "  return new RegExp(`^$" + "{n}$`);",
    "}",
    `const t = ${now};`,
    `/* a */${now};`,
    `/* a *//* b */ const x = ${now};`,
    `const empty = ""; const e = ${now};`,
    `/*/ ${now} */ const y = 1;`,
    `const s = "a"/* ${now} */;`,
  ].join("\n");
  assert.deepEqual(found(blocks), [
    "test-clock:8",
    "test-clock:9",
    "test-clock:10",
    "test-clock:11",
  ]);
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
  // The browser suite's specs, harness and support are tests too.
  for (const path of ["apps/mobile/e2e/specs/a.e2e.ts", "apps/mobile/e2e/harness/lock.ts"]) {
    assert.equal(jsTestClock(path, text).length, 3, path);
  }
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

test("type assertions in test support count, in tests they do not, and a suppression still counts", () => {
  assert.equal(countsAssertions("apps/mobile/src/testing/fakeHub.ts"), true);
  assert.equal(countsAssertions("packages/ui/src/test-utils.tsx"), true);
  assert.equal(countsAssertions("apps/mobile/src/__tests__/a.test.ts"), false);
  assert.equal(countsAssertions("packages/crypto/test/hub.ts"), false);
  assert.equal(countsAssertions("README.md"), false);
  const hidden = [
    "// biome-ignore lint/nursery/noUnsafeTypeAssertion: the server sends this shape",
    "const a = value as Shape;",
    "/** biome-ignore-all lint/nursery/noUnsafeTypeAssertion: generated */",
    "// biome-ignore lint/style/noNonNullAssertion: another rule",
  ].join("\n");
  assert.equal(suppressedAssertions(hidden), 2);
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
  assert.deepEqual(hostileLints(files, (path) => lib[path]).findings, []);
  const without = { "crates/ws-protocol/src/lib.rs": "//! Docs.\n" };
  assert.deepEqual(
    hostileLints(files, (path) => without[path]).findings.map(({ path }) => path),
    ["crates/ws-protocol/src/lib.rs"],
  );
  // Signatures, keys and ciphertexts from strangers are parsed in ws-crypto.
  const crypto = new Set(["crates/ws-crypto/Cargo.toml", "crates/ws-crypto/src/lib.rs"]);
  assert.deepEqual(
    hostileLints(crypto, () => "//! Docs.\n").findings.map(({ path }) => path),
    ["crates/ws-crypto/src/lib.rs"],
  );
});

test("a hostile crate may not turn its panic lints off, except one statement with a reasoned expect", () => {
  const lib = "crates/ws-storage-http/src/lib.rs";
  const parse = "crates/ws-storage-http/src/parse.rs";
  const files = new Set(["crates/ws-storage-http/Cargo.toml", lib, parse]);
  const check = (source) =>
    hostileLints(files, (path) => (path === lib ? `//! Docs.\n\n${HOSTILE_LINTS}\n` : source));
  const found = (source) => check(source).findings.map(({ path, line }) => `${path}:${line}`);
  // The past mistake: the block kept word for word, and the lint turned off
  // after it.
  const probe = `${HOSTILE_LINTS}\n#![allow(clippy::indexing_slicing, reason = "the parsers check lengths first")]\npub fn first(b: &[u8]) -> u8 { b[0] }\n`;
  assert.deepEqual(
    hostileLints(files, () => probe).findings.map(({ path, line }) => `${path}:${line}`),
    [lib, parse].map((path) => `${path}:${HOSTILE_LINTS.split("\n").length + 1}`),
  );
  // Other spellings that turn a lint off.
  const off = [
    "#[allow(",
    "    clippy::arithmetic_side_effects,",
    '    reason = "lengths are small"',
    ")]",
    "fn add(a: u64, b: u64) -> u64 { a + b }",
    "#![cfg_attr(not(test), allow(clippy::cast_possible_truncation))]",
    "#[allow(warnings)]",
    "fn quiet() {}",
    '#[allow(clippy::disallowed_methods, reason = "the size is a literal")]',
    "fn split() {}",
    // An expect that covers a whole function, or has no real reason, or
    // also applies to tests, where the lint is off and the build fails.
    '#[cfg_attr(not(test), expect(clippy::indexing_slicing, reason = "the index is masked first"))]',
    "fn masked(i: u8) -> u8 { T[usize::from(i & 63)] }",
    '#[cfg_attr(not(test), expect(clippy::indexing_slicing, reason = "the index is always in range"))]',
    "pub(crate) const fn first(a: &[u8]) -> u8 { a[0] }",
    '#[cfg_attr(not(test), expect(clippy::indexing_slicing, reason = "the index is always in range"))]',
    "const unsafe fn second(a: &[u8]) -> u8 { a[1] }",
    "fn g() {",
    '    #[cfg_attr(not(test), expect(clippy::restriction, reason = "every lint of the group"))]',
    "    let c = T[0];",
    "}",
    "fn f() {",
    '    #[cfg_attr(not(test), expect(clippy::indexing_slicing, reason = "fine"))]',
    "    let c = T[0];",
    '    #[expect(clippy::indexing_slicing, reason = "the index is masked first")]',
    "    let d = T[0];",
    "}",
  ].join("\n");
  assert.deepEqual(found(off), [
    `${parse}:1`,
    `${parse}:6`,
    `${parse}:7`,
    `${parse}:9`,
    `${parse}:11`,
    `${parse}:13`,
    `${parse}:15`,
    `${parse}:18`,
    `${parse}:22`,
    `${parse}:24`,
  ]);
  // A file that ends inside an attribute is rustc's to refuse: no crash.
  assert.deepEqual(found("fn f() {}\n#[allow(clippy::panic"), []);
  assert.deepEqual(found("#[derive(Debug)]\n#[allow(clippy::panic"), []);
  // What passes: an exception on one statement or const item, counted; other
  // lints; tests; comments and strings.
  const fine = [
    "fn symbol(i: u8) -> char {",
    "    #[cfg_attr(",
    "        not(test),",
    '        expect(clippy::indexing_slicing, reason = "index masked to 6 bits; ALPHABET has 64 entries")',
    "    )]",
    "    let c = ALPHABET[usize::from(i & 63)];",
    "    char::from(c)",
    "}",
    '#[cfg_attr(not(test), expect(clippy::arithmetic_side_effects, reason = "constants checked when compiling"))]',
    "const LEN: usize = A + B;",
    '#[allow(clippy::too_many_arguments, reason = "the inputs of section 11")]',
    "fn many() {}",
    "// #[allow(clippy::indexing_slicing)] would hide the index",
    'const HELP: &str = "#[allow(clippy::indexing_slicing)]";',
    "#[cfg(test)]",
    "mod tests {",
    "    #[allow(clippy::indexing_slicing)]",
    "    fn t() {}",
    "}",
  ].join("\n");
  const result = check(fine);
  assert.deepEqual(result.findings, []);
  assert.deepEqual(
    result.exceptions.map(({ path, line, lints }) => `${path}:${line}: ${lints.join(", ")}`),
    [`${parse}:2: clippy::indexing_slicing`, `${parse}:9: clippy::arithmetic_side_effects`],
  );
  // A test file of the crate is not checked.
  assert.deepEqual(
    hostileLints(new Set([...files, "crates/ws-storage-http/src/tests.rs"]), (path) =>
      path === lib ? HOSTILE_LINTS : path.endsWith("tests.rs") ? "#![allow(warnings)]" : "",
    ).findings,
    [],
  );
});

test("a migration that the code of its own crate does not list is caught", () => {
  const crate = "crates/modules/posts";
  const source = {
    [`${crate}/src/lib.rs`]: [
      'Migration::new(1, "posts", include_str!("../migrations/0001_posts.sql")),',
      '// Migration::new(2, "likes", include_str!("../migrations/0002_likes.sql")),',
    ].join("\n"),
    [`${crate}/src/store/list.rs`]:
      'Migration::new(\n    3,\n    "pins",\n    include_str!(\n        "../../migrations/0003_pins.sql"\n    ),\n)',
    // Neither a test nor another crate makes the hub run it.
    [`${crate}/tests/old.rs`]: 'include_str!("../migrations/0002_likes.sql")',
    "crates/modules/media/src/lib.rs": 'include_str!("../../posts/migrations/0002_likes.sql")',
  };
  const migrations = ["0001_posts", "0002_likes", "0003_pins"].map(
    (name) => `${crate}/migrations/${name}.sql`,
  );
  const files = new Set([...Object.keys(source), ...migrations]);
  assert.deepEqual(
    migrationListed(files, (path) => source[path]).map(({ rule, path }) => `${rule}:${path}`),
    [`migration-listed:${migrations[1]}`],
  );
});

test("a test file that no binary of its crate names is caught", () => {
  const source = {
    "crates/ws-core/Cargo.toml": 'autotests = false\n\n[[test]]\nname = "views"\n',
    "crates/ws-core/tests/all.rs": "mod common;\nmod outbox;\n// mod forgotten;\n",
    "crates/ws-core/tests/common/mod.rs": "",
    "crates/ws-core/tests/forgotten.rs": "",
    "crates/ws-core/tests/outbox.rs": "",
    "crates/ws-core/tests/views.rs": "",
    // Cargo finds the files of a crate without the setting by itself.
    "crates/ws-crypto/Cargo.toml": "",
    "crates/ws-crypto/tests/api.rs": "",
  };
  assert.deepEqual(
    testListed(new Set(Object.keys(source)), (path) => source[path]).map(({ path }) => path),
    ["crates/ws-core/tests/forgotten.rs"],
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

test("route tables are found by their routes, checked for every prefix, and a partial one must be covered elsewhere", () => {
  const ops = operations({
    paths: {
      "/social/me": { get: { responses: { 200: {}, 401: {} } } },
      "/social/following": { get: { responses: { 200: {} } } },
      "/posts/feed": { get: { responses: { 200: {}, 401: {} } } },
      "/posts/{id}": { get: { responses: { 200: {}, 404: {} } } },
    },
  });
  const found = (text, elsewhere) =>
    routeTables("a.md", text, ops, elsewhere).map(({ line, message }) => `${line}: ${message}`);
  // The past mistakes: a table of two prefixes missed a route, a table
  // whose route column has another header went unchecked, and a status
  // column not named "Answers" was never compared.
  const two = [
    "| Does | Endpoint | Statuses |",
    "|---|---|---|",
    "| Reads me | `GET /social/me` | 200, 401 |",
    "| Reads the feed | `GET /posts/feed` | 200 |",
    "| Reads one | `GET /posts/{id}` | 200, 404 |",
  ].join("\n");
  assert.deepEqual(found(two), [
    "4: GET /posts/feed answers 200, 401 in api/openapi.json, the table says 200",
    "1: the table lists routes under /social but not GET /social/following, which api/openapi.json has",
  ]);
  // A marked table that lists a part: what it leaves out must be listed in
  // another file.
  const part = [
    "<!-- check-allow(route-table): only the routes of the feed -->",
    "| Route | Does |",
    "|---|---|",
    "| `GET /posts/feed` | The feed |",
  ].join("\n");
  assert.deepEqual(found(part, new Set(["GET /posts/{id}"])), []);
  assert.deepEqual(found(part, new Set()), [
    "2: the table lists part of /posts on purpose, but no other route table lists GET /posts/{id}, which api/openapi.json has",
  ]);
  // A table that refers to routes, several to a cell or with a wildcard,
  // is checked for routes that do not exist, not for the ones it leaves out.
  const refer = [
    "| Class | Routes |",
    "|---|---|",
    "| `read` | `GET /posts/{id}`, `GET /posts/gone` |",
    "| `directory` | every `GET /directory/...` |",
    "| `other` | prose that names `GET /social/me` in passing |",
  ].join("\n");
  assert.deepEqual(found(refer), [
    "3: GET /posts/gone is not an operation of api/openapi.json: fix the route or remove the row",
  ]);
  assert.deepEqual([...listedRoutes("a.md", refer, ops)], ["GET /posts/{id}", "GET /posts/gone"]);
});

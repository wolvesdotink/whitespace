// The rules of scripts/check.mjs. Each rule is a pure function from a
// tracked file's path and text to findings, so scripts/rules.test.mjs can
// call it on small sources and see it fail. AGENTS.md lists every rule.
//
// A finding that is right to keep takes a marker: `check-allow(<rule>):
// <reason>`, with a reason of at least three words. A marker after code
// covers its own line; a marker alone on its line covers the next line.

/** @typedef {{ rule: string, path: string, line: number, message: string }} Finding */

import { posix } from "node:path";

const MARKER = /check-allow\(([a-z-]+)\):\s*(\S.*)?$/;
// What may stand before a marker that is alone on its line: a comment opener.
const ALONE = /^\s*(?:\/\/[/!]?|#|<!--|\/\*+|\*|--)?\s*$/;

/** Words in a reason; three make the shortest reason that says why. */
const words = (reason) => reason.match(/\p{L}[\p{L}\p{N}'-]*/gu)?.length ?? 0;

/** The marker on `line` for `rule` with a reason, and whether it stands alone. */
function marker(line, rule) {
  const found = line?.match(MARKER);
  if (found?.[1] !== rule) return undefined;
  const reason = found[2]?.replace(/(?:-->|\*\/)\s*$/, "") ?? "";
  if (words(reason) < 3) return undefined;
  return { alone: ALONE.test(line.slice(0, found.index)) };
}

/**
 * Whether a marker for `rule` covers line `index` (0-based): one on the
 * line itself, or one alone on the line above.
 */
function allowed(lines, index, rule) {
  return marker(lines[index], rule) !== undefined || marker(lines[index - 1], rule)?.alone === true;
}

/** Findings for every line that matches `pattern`, minus the lines a marker allows. */
function scanLines(rule, path, text, pattern, message, keep = () => true) {
  const lines = text.split("\n");
  const findings = [];
  lines.forEach((line, index) => {
    for (const match of line.matchAll(pattern)) {
      if (!keep(match, line, index)) continue;
      if (allowed(lines, index, rule)) continue;
      findings.push({ rule, path, line: index + 1, message: message(match) });
      return;
    }
  });
  return findings;
}

// Files whose text is not ours to write: licence texts are copied verbatim.
const LICENCE = /(^|\/)LICEN[CS]E(\.[a-z]+)?$/;
// Folders of quoted upstream texts: licences and notices of code we ship,
// with their authors' names and addresses, which must stay as written.
const QUOTED = /(^|\/)(?:licenses|third_party)\//;
// Lock files and generated code repeat what tools wrote.
const GENERATED =
  /(^|\/)(generated\/|pnpm-lock\.yaml$|Cargo\.lock$)|\.gen\.ts$|^api\/(ops\.)?openapi\.json$/;
// Binary files have nothing to read.
const BINARY = /\.(png|jpe?g|gif|webp|avif|ico|wasm|ttf|otf|woff2?)$/;

export function isText(path) {
  return !BINARY.test(path);
}

// ---------------------------------------------------------------------------
// Writing rules

// The em dash, and the ways to write it in HTML and in a string escape. The
// pattern is built from parts so this file holds none of them.
const EM_DASH = new RegExp(
  [
    String.fromCodePoint(0x2014),
    "&" + "mdash;",
    "&#0*8212;",
    "&#[xX]0*2014;",
    "\\\\u\\{?0*" + "2014\\}?",
  ].join("|"),
  "g",
);

/** No em dashes anywhere, in any spelling, but in what a tool wrote. */
export function emDash(path, text) {
  if (QUOTED.test(path) || GENERATED.test(path)) return [];
  return scanLines(
    "em-dash",
    path,
    text,
    EM_DASH,
    () => "em dash: use a comma, a colon, parentheses or two sentences instead",
  );
}

/** No absolute paths into someone's home directory. */
export function homePath(path, text) {
  if (QUOTED.test(path)) return [];
  return scanLines(
    "home-path",
    path,
    text,
    /(?:\/home\/|\/Users\/)(?!runner\/)[A-Za-z0-9._-]+\/|[A-Za-z]:\\\\?Users\\/g,
    (m) =>
      `machine path ${m[0]}: write the path relative to the repository, or use $HOME or a temporary directory`,
  );
}

// Addresses that name no person: documentation domains and no-reply senders.
const EMAIL_ALLOWED = [
  /@(?:[a-z0-9-]+\.)*example(?:\.(?:com|org|net))?$/i,
  /@(?:[a-z0-9-]+\.)*(?:test|invalid|localhost)$/i,
  /^noreply@/i,
  /^no-reply@/i,
  /@users\.noreply\.github\.com$/i,
];

/** No email addresses, except documentation examples and no-reply senders. */
export function email(path, text) {
  if (LICENCE.test(path) || QUOTED.test(path) || GENERATED.test(path)) return [];
  return scanLines(
    "email",
    path,
    text,
    /(?<![\w.%+-])[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}\b/g,
    (m) => `email address ${m[0]}: use an address at example.com, or leave it out`,
    (m) => !EMAIL_ALLOWED.some((pattern) => pattern.test(m[0])),
  );
}

// Words that keep their capital inside a sentence-case heading: names of
// products, standards, languages and places. Add a word when a heading needs
// it; a heading in title case is what the rule is for.
const PROPER = new Set(
  (
    "Android Apple AGPL API APIs Argon2 AVIF BLAKE3 CI Cargo Clippy Compose Docker Expo English " +
    "Europe European German Germany GitHub Google Gradle HLS HTTP HTTPS iOS JavaScript JSON " +
    "Kyber Linux MLS ML-DSA ML-KEM NEON Node OpenAPI OpenMLS Postgres PostgreSQL React " +
    "Redis RFC Rust S3 SDK Stripe SQL TypeScript UniFFI Unicode URL WebAssembly WebP " +
    "Whitespace XChaCha20-Poly1305 Maestro Biome UTC UUID MIT Windows macOS"
  ).split(" "),
);

// Names of more than one word: the project's own products.
const PROPER_PHRASES = ["Whitespace Hub"];

// Words that mark a heading as German, which capitalises every noun: its
// articles, conjunctions and prepositions, or a letter English lacks.
const GERMAN =
  /[äöüÄÖÜß]|\b(?:der|die|das|den|dem|des|ein|eine|einen|einem|einer|eines|und|oder|mit|für|über|von|zum|zur|auf|aus|bei|nach|ist|sind|nicht|wird|werden)\b/;

/** The first word whose capital breaks sentence case, or undefined. */
export function titleCaseWord(heading) {
  if (GERMAN.test(heading)) return undefined;
  const tokens = PROPER_PHRASES.reduce((h, phrase) => h.replaceAll(phrase, "name"), heading)
    .replace(/`[^`]*`/g, "code")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    // A section number such as "10.2" is not the first word.
    .replace(/^(?:[\d.]+\s+)+/, "")
    .split(/[\s/]+/);
  // The first word, and a word after a colon or a full stop, start a sentence.
  let sentenceStart = true;
  for (const token of tokens) {
    const word = token.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
    if (word === "") continue;
    const capitalised = /^\p{Lu}\p{Ll}/u.test(word);
    if (!sentenceStart && capitalised && !PROPER.has(word) && !PROPER.has(word.replace(/s$/, ""))) {
      return word;
    }
    sentenceStart = /[:.?!]$/.test(token);
  }
  return undefined;
}

/**
 * The text of the heading on line `index`, or undefined: an ATX heading
 * (`## Text`), a setext heading (a line underlined with `===` or `---`), or
 * an HTML heading (`<h2>Text</h2>`).
 */
function headingAt(lines, index) {
  const line = lines[index];
  const atx = line.match(/^ {0,3}#{1,6}\s+(.*?)\s*#*\s*$/);
  if (atx) return atx[1];
  const html = line.match(/<h([1-6])\b[^>]*>(.*?)<\/h\1>/i);
  if (html) return html[2].replace(/<[^>]*>/g, "").trim();
  const under = lines[index + 1];
  if (
    under !== undefined &&
    /^ {0,3}(?:=+|-+)\s*$/.test(under) &&
    /\S/.test(line) &&
    !/^\s*(?:[-*+>|]|\d+[.)]\s|<)/.test(line) &&
    (index === 0 || !/\S/.test(lines[index - 1]))
  ) {
    return line.trim();
  }
  return undefined;
}

/**
 * Markdown headings in sentence case. A heading in German is skipped, and
 * so is a whole file whose name ends in `.de.md`: German capitalises nouns.
 */
export function headingCase(path, text) {
  if (!path.endsWith(".md") || LICENCE.test(path) || QUOTED.test(path)) return [];
  if (path.endsWith(".de.md")) return [];
  const lines = text.split("\n");
  const findings = [];
  let fence = false;
  lines.forEach((line, index) => {
    if (/^\s*(```|~~~)/.test(line)) fence = !fence;
    if (fence) return;
    const heading = headingAt(lines, index);
    if (heading === undefined) return;
    const word = titleCaseWord(heading);
    if (word === undefined || allowed(lines, index, "heading-case")) return;
    findings.push({
      rule: "heading-case",
      path,
      line: index + 1,
      message: `heading "${heading}" is not in sentence case at "${word}": capitalise only the first word and names (a name missing from the list goes into PROPER in scripts/rules.mjs)`,
    });
  });
  return findings;
}

// ---------------------------------------------------------------------------
// Literals the secret scan in CI rejects

// The one credential that may appear in a URL: the local development
// database of compose.yaml, which CI's scan accepts.
const DEV_CREDENTIAL = /^whitespace:whitespace@(?:localhost|127\.0\.0\.1)[:/]/;

// A password that only names where the real one comes from: `${PASSWORD}`,
// `$PASSWORD`, or a format placeholder such as `{password}`.
const PLACEHOLDER = /^(?:\$\{[^}]*\}|\$[A-Za-z_]\w*|\{[\w.:]*\})$/;

/** No URL with a user and password in it, the pattern the CI secret scan flags. */
export function credentialUrl(path, text) {
  if (GENERATED.test(path)) return [];
  return scanLines(
    "credential-url",
    path,
    text,
    // The user may be empty, as in a Redis URL with only a password, and
    // either part may hold `$`, `{` and `}`.
    /\b[a-z][a-z0-9+.-]*:\/\/(([^\s/:@'"`<>()]*):([^\s/@'"`<>()]*)@[^\s/'"`]*)/gi,
    (m) =>
      `URL with a user and password (${m[0]}): the CI secret scan rejects it. Build it from parts at run time, such as format!("{scheme}://{user}:{password}@{host}"), or leave the credentials out`,
    (m) => !DEV_CREDENTIAL.test(`${m[1]}/`) && !PLACEHOLDER.test(m[3]) && m[2] + m[3] !== "",
  );
}

/** The token shapes `secret-literal` refuses, each with what it is. */
export const SECRET_PATTERNS = [
  [/-----BEGIN (?:[A-Z]+ )*PRIVATE KEY-----/g, "a PEM private key"],
  [/\bsk-ant-[A-Za-z0-9_-]{20,}/g, "an Anthropic API key"],
  [/\bsk-(?:proj|svcacct|admin)-[A-Za-z0-9_-]{20,}/g, "an OpenAI API key"],
  [/\bglpat-[A-Za-z0-9_-]{20,}/g, "a GitLab token"],
  [/\bnpm_[A-Za-z0-9]{36}\b/g, "an npm token"],
  [/\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/g, "an AWS access key id"],
  [/\bgh[pousr]_[A-Za-z0-9]{36,}\b|\bgithub_pat_[A-Za-z0-9_]{22,}\b/g, "a GitHub token"],
  [/\bxox[abposr]-[A-Za-z0-9-]{10,}/g, "a Slack token"],
  [/\b[rs]k_(?:live|test)_[A-Za-z0-9]{16,}\b/g, "a Stripe key"],
  [/\bAIza[0-9A-Za-z_-]{35}\b/g, "a Google API key"],
  [/\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/g, "a JSON web token"],
];

/** No literal that looks like a token of a known service, test vectors included. */
export function secretLiteral(path, text) {
  if (GENERATED.test(path)) return [];
  return SECRET_PATTERNS.flatMap(([pattern, what]) =>
    scanLines(
      "secret-literal",
      path,
      text,
      pattern,
      () =>
        `${what}: the CI secret scan rejects it. Generate test keys at run time, or split the literal so no part has the shape of a token`,
    ),
  );
}

// ---------------------------------------------------------------------------
// Reading Rust sources

// Literals whose contents must not count as code. The `u` flag makes a
// character outside the basic plane one character.
const RUST_LITERAL = [
  /b?r(#*)"[\s\S]*?"\1/uy,
  /b?"(?:[^"\\]|\\[\s\S])*"/uy,
  /b?'(?:[^'\\\n]|\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|[^\n]))'/uy,
];

/**
 * A Rust source with comments blanked and the contents of string and
 * character literals blanked, so brackets, braces and words in them do not
 * count as code. Every character keeps its offset and line.
 */
export function rustCode(text) {
  const blank = (s) => s.replace(/[^\n]/g, " ");
  const out = [];
  let i = 0;
  let plain = 0;
  const flush = (to) => {
    out.push(text.slice(plain, to));
  };
  while (i < text.length) {
    const c = text[i];
    if (c === "/" && text[i + 1] === "/") {
      const end = text.indexOf("\n", i);
      const stop = end === -1 ? text.length : end;
      flush(i);
      out.push(blank(text.slice(i, stop)));
      i = plain = stop;
      continue;
    }
    if (c === "/" && text[i + 1] === "*") {
      let depth = 0;
      let j = i;
      while (j < text.length) {
        if (text[j] === "/" && text[j + 1] === "*") {
          depth++;
          j += 2;
        } else if (text[j] === "*" && text[j + 1] === "/") {
          depth--;
          j += 2;
          if (depth === 0) break;
        } else j++;
      }
      flush(i);
      out.push(blank(text.slice(i, j)));
      i = plain = j;
      continue;
    }
    if ((c === '"' || c === "'" || c === "b" || c === "r") && !/[\w]/.test(text[i - 1] ?? "")) {
      const literal = RUST_LITERAL.map((pattern) => {
        pattern.lastIndex = i;
        return pattern.exec(text);
      }).find((m) => m !== null);
      if (literal !== undefined) {
        const end = i + literal[0].length;
        flush(i);
        const open = literal[0].indexOf(literal[0].includes('"') ? '"' : "'") + 1;
        out.push(
          literal[0].slice(0, open),
          blank(literal[0].slice(open, -1)),
          literal[0].slice(-1),
        );
        i = plain = end;
        continue;
      }
    }
    i++;
  }
  flush(text.length);
  return out.join("");
}

/**
 * The attributes of a Rust source: the text of each (`#[...]` or `#![...]`),
 * the same text with literals and comments blanked, its 1-based line,
 * whether it is an outer attribute, and the code that follows it, after any
 * further attributes.
 */
export function rustAttributes(text) {
  const code = rustCode(text);
  const attributes = [];
  for (const start of code.matchAll(/#!?\[/g)) {
    let depth = 0;
    let end = start.index;
    for (; end < code.length; end++) {
      if (code[end] === "[") depth++;
      else if (code[end] === "]" && --depth === 0) break;
    }
    // A file that ends inside an attribute: rustc refuses it, nothing to read.
    if (end >= code.length) break;
    let after = end + 1;
    for (;;) {
      while (/\s/.test(code[after] ?? "")) after++;
      if (!code.startsWith("#[", after)) break;
      let inner = 0;
      for (; after < code.length; after++) {
        if (code[after] === "[") inner++;
        else if (code[after] === "]" && --inner === 0) break;
      }
      after++;
    }
    attributes.push({
      text: text.slice(start.index, end + 1),
      code: code
        .slice(start.index, end + 1)
        .replace(/\s+/g, " ")
        .replace(/\s*([()[\],])\s*/g, "$1"),
      line: code.slice(0, start.index).split("\n").length,
      outer: start[0] === "#[",
      next: code
        .slice(after, code.indexOf("\n", after) === -1 ? undefined : code.indexOf("\n", after))
        .trim(),
    });
  }
  return attributes;
}

// ---------------------------------------------------------------------------
// Tests that read the wall clock or wait for a fixed time
//
// A test that reads the date passes or fails by the hour it runs, and a test
// that sleeps a fixed time and then asserts fails on a slow machine. A sleep
// inside a loop that polls for a state until a deadline is the way to wait
// (CONTRIBUTING.md): a sleep passes when a block around it, by brace depth,
// is a `loop`, a `while`, a `do`, or checks a deadline or a timeout. A
// `for` over a fixed count is not a poll. A monotonic `Instant::now` for a
// deadline passes too; it does not depend on the date.

// What makes a block a poll: its header is a loop or names a deadline.
const POLL_HEADER = /\b(?:loop|while|do)\b|deadline|\btimeout\s*\(/i;

/**
 * The headers of the blocks around `offset` in `code` (comments and
 * literals blanked), innermost last: for each open brace, the code from the
 * statement boundary before it, at the same parenthesis depth, to the brace.
 */
export function enclosingHeaders(code, offset) {
  const open = [];
  for (let i = 0; i < offset; i++) {
    if (code[i] === "{") open.push(i);
    else if (code[i] === "}") open.pop();
  }
  return open.map((brace) => {
    let depth = 0;
    let start = brace - 1;
    for (; start >= 0; start--) {
      const c = code[start];
      if (c === ")" || c === "]") depth++;
      else if (c === "(" || c === "[") depth--;
      else if (depth <= 0 && (c === ";" || c === "{" || c === "}")) break;
    }
    return code.slice(start + 1, brace);
  });
}

/** Whether `offset` in `code` sits in a block that polls. */
function inPoll(code, offset) {
  return enclosingHeaders(code, offset).some((header) => POLL_HEADER.test(header));
}

/**
 * Whether `offset` in a Rust test runs on tokio's paused clock, where a
 * sleep advances the clock instead of waiting: a test with
 * `start_paused = true`, or a block that called `time::pause()` before it.
 */
function onPausedClock(code, offset) {
  if (enclosingHeaders(code, offset).some((h) => /\bstart_paused\s*=\s*true\b/.test(h))) {
    return true;
  }
  // From the start of the function the sleep is in.
  let outer = 0;
  for (const m of code.slice(0, offset).matchAll(/\bfn\s+\w/g)) outer = m.index;
  return /\btime::pause\(\)/.test(code.slice(outer, offset));
}

/** The offset in `text` of the start of line `index` (0-based). */
function lineOffset(lines, index) {
  let offset = 0;
  for (let i = 0; i < index; i++) offset += lines[i].length + 1;
  return offset;
}

const RUST_WALL_CLOCK = [
  "SystemTime::now",
  "OffsetDateTime::now_utc",
  "OffsetDateTime::now_local",
  "Utc::now",
  "Local::now",
  "UNIX_EPOCH.elapsed",
];
// A call, not an import: `use std::thread::sleep;` waits for nothing.
const RUST_SLEEP = /\b(?:thread|time)::sleep(?:_until)?\s*\(/g;

/**
 * Names a Rust source imports for the clock types and the sleep functions:
 * `use std::time::SystemTime as Clock` makes `Clock::now` a wall clock
 * read, `use tokio::time::sleep` makes a bare `sleep(..)` a sleep, and
 * `use tokio::time as tt` makes `tt::sleep(..)` one.
 */
function rustImports(code) {
  const clocks = [];
  const sleeps = [];
  const modules = [];
  for (const [, path] of code.matchAll(/\buse\s+([^;]+);/g)) {
    for (const m of path.matchAll(/\b(SystemTime|OffsetDateTime|Utc|Local)\b(?:\s+as\s+(\w+))?/g)) {
      if (m[2] !== undefined) {
        for (const read of RUST_WALL_CLOCK.filter((r) => r.startsWith(`${m[1]}::`))) {
          clocks.push(read.replace(m[1], m[2]));
        }
      }
    }
    if (/\b(?:time|thread)\b/.test(path)) {
      for (const m of path.matchAll(/\b(sleep(?:_until)?)\b(?:\s+as\s+(\w+))?/g)) {
        sleeps.push(m[2] ?? m[1]);
      }
    }
    for (const m of path.matchAll(/\b(?:time|thread)\s+as\s+(\w+)/g)) modules.push(m[1]);
  }
  return { clocks, sleeps, modules };
}

const escapeRegExp = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

const CLOCK_HELP =
  "pass a fixed time through the code's clock type (UnixTime, ManualClock or the crate's test clock) instead. " +
  "A test that must sign for a real process that reads the system clock keeps the call with check-allow(test-clock) and that reason";
const SLEEP_HELP =
  "wait for the state you expect in a loop with a deadline (as crates/ws-core/tests/common does), or pause tokio's clock and advance it";

/** Whether a Rust file is test code as a whole. */
export function isRustTestFile(path) {
  return /(^|\/)(tests|benches)\/|(^|\/)tests?\.rs$|_tests?\.rs$|\/examples\/test_|(^|\/)test_support(\.rs$|\/)/.test(
    path,
  );
}

/** Whether a `cfg` attribute holds only in test builds: `test`, or `all(..)` with `test`. */
function testOnly(attribute) {
  const inner = attribute.match(/^#\[cfg\((.*)\)\]$/s)?.[1]?.replace(/\s+/g, "");
  if (inner === undefined) return false;
  if (inner === "test") return true;
  const all = inner.match(/^all\((.*)\)$/)?.[1];
  if (all === undefined) return false;
  // The arguments of all(..) at depth 0.
  const args = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i <= all.length; i++) {
    const c = all[i];
    if (c === "(") depth++;
    else if (c === ")") depth--;
    else if ((c === "," && depth === 0) || i === all.length) {
      args.push(all.slice(start, i));
      start = i + 1;
    }
  }
  return args.includes("test");
}

/** The 0-based line ranges of the items a test-only `cfg` attribute covers in a Rust source. */
export function cfgTestRanges(text) {
  const code = rustCode(text);
  const lines = text.split("\n");
  const ranges = [];
  for (const attribute of rustAttributes(text)) {
    if (!attribute.outer || !testOnly(attribute.code)) continue;
    const first = attribute.line - 1;
    if (ranges.some(([a, b]) => first >= a && first <= b)) continue;
    // From the attribute to the end of its item: the brace that closes the
    // item's first block, or the semicolon of an item without one.
    let offset = lineOffset(lines, first) + code.slice(lineOffset(lines, first)).indexOf("#");
    let depth = 0;
    let opened = false;
    for (; offset < code.length; offset++) {
      const c = code[offset];
      if (c === "[" && !opened && depth === 0 && code[offset - 1] === "#") {
        // Skip the attribute itself and any after it.
        let inner = 0;
        for (; offset < code.length; offset++) {
          if (code[offset] === "[") inner++;
          else if (code[offset] === "]" && --inner === 0) break;
        }
        continue;
      }
      if (c === "{") {
        depth++;
        opened = true;
      } else if (c === "}" && --depth === 0 && opened) break;
      else if (c === ";" && !opened && depth === 0) break;
    }
    ranges.push([first, code.slice(0, offset).split("\n").length - 1]);
  }
  return ranges;
}

/** No wall clock and no fixed sleeps in Rust test code. */
export function rustTestClock(path, text) {
  if (!path.endsWith(".rs")) return [];
  const code = rustCode(text);
  const codeLines = code.split("\n");
  const { clocks, sleeps, modules } = rustImports(code);
  // A path before the name is part of the call: std::time::SystemTime::now.
  const clock = new RegExp(
    `(?<!\\w)(?:\\w+::)*(?:${[...RUST_WALL_CLOCK, ...clocks].map(escapeRegExp).join("|")})\\b`,
    "g",
  );
  const sleep = new RegExp(
    [
      RUST_SLEEP.source,
      ...sleeps.map((name) => `(?<![\\w:.])${escapeRegExp(name)}\\s*\\(`),
      ...modules.map((name) => `(?<![\\w:.])${escapeRegExp(name)}::sleep(?:_until)?\\s*\\(`),
    ].join("|"),
    "g",
  );
  const lines = text.split("\n");
  // Only code counts: a call named in a comment or a string is not a call.
  const inCode = (match, index) =>
    codeLines[index].slice(match.index, match.index + match[0].length) === match[0];
  const findings = [
    ...scanLines(
      "test-clock",
      path,
      text,
      clock,
      (m) => `${m[0]} in a test reads the date: ${CLOCK_HELP}`,
      (m, _, index) => inCode(m, index),
    ),
    ...scanLines(
      "test-clock",
      path,
      text,
      sleep,
      (m) => `${m[0].replace(/\s*\($/, "")} outside a polling loop in a test: ${SLEEP_HELP}`,
      (m, _, index) => {
        const offset = lineOffset(lines, index) + m.index;
        return inCode(m, index) && !inPoll(code, offset) && !onPausedClock(code, offset);
      },
    ),
  ];
  if (isRustTestFile(path)) return findings;
  const ranges = cfgTestRanges(text);
  return findings.filter(({ line }) => ranges.some(([a, b]) => line - 1 >= a && line - 1 <= b));
}

/** Whether a JS or TS file is a test or test support. */
export function isJsTestFile(path) {
  return (
    /\.(?:ts|tsx|js|mjs|cjs)$/.test(path) &&
    /(^|\/)(__tests__|test|tests|testing|e2e)\/|\.test\.[cm]?[jt]sx?$|jest\.[\w.]*setup\.[jt]s$/.test(
      path,
    )
  );
}

/**
 * Whether the type assertions of a JS or TS file are counted: every file
 * but the tests themselves, which cast on purpose to feed wrong types. Test
 * support (`testing/`, `test-utils`) is counted, since its casts reach every
 * test that uses it.
 */
export function countsAssertions(path) {
  return (
    /\.(?:ts|tsx|js|mjs|cjs)$/.test(path) &&
    !/(^|\/)(__tests__|test|tests)\/|\.test\.[cm]?[jt]sx?$|jest\.[\w.]*setup\.[jt]s$/.test(path)
  );
}

/**
 * The type assertions a file hides from Biome with a suppression comment.
 * They still count: a suppression would take a place out of the count for
 * good.
 */
export function suppressedAssertions(text) {
  return (
    text.match(/biome-ignore(?:-all|-start)?\s+lint\/nursery\/noUnsafeTypeAssertion\b/g)?.length ??
    0
  );
}

/**
 * A JS or TS source with comments blanked and the text of string and
 * template literals blanked. The code inside a template's `${..}` stays,
 * since it runs. Every character keeps its offset and line.
 */
export function jsCode(text) {
  const blank = (s) => s.replace(/[^\n]/g, " ");
  const out = [];
  let i = 0;
  // One entry per `${` the scan is inside: the braces open since it.
  const substitutions = [];
  // Blanks the text of a template from `i` up to the backtick that ends it
  // or the `${` that starts code, and keeps that delimiter.
  const template = () => {
    const from = i;
    let delimiter = 0;
    while (i < text.length) {
      if (text[i] === "\\") i += 2;
      else if (text[i] === "`") {
        delimiter = 1;
        break;
      } else if (text[i] === "$" && text[i + 1] === "{") {
        delimiter = 2;
        substitutions.push(0);
        break;
      } else i++;
    }
    i = Math.min(i, text.length);
    out.push(blank(text.slice(from, i)), text.slice(i, i + delimiter));
    i += delimiter;
  };
  while (i < text.length) {
    const c = text[i];
    if (c === "/" && (text[i + 1] === "/" || text[i + 1] === "*")) {
      const line = text[i + 1] === "/";
      const found = text.indexOf(line ? "\n" : "*/", i + 2);
      const end = found === -1 ? text.length : found + (line ? 0 : 2);
      out.push(blank(text.slice(i, end)));
      i = end;
    } else if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < text.length && text[j] !== c && text[j] !== "\n") j += text[j] === "\\" ? 2 : 1;
      const end = Math.min(j + 1, text.length);
      const body = text.slice(i, end);
      out.push(body[0] + blank(body.slice(1, -1)) + body.slice(-1));
      i = end;
    } else if (c === "`") {
      out.push(c);
      i++;
      template();
    } else if (c === "}" && substitutions.at(-1) === 0) {
      // The end of a substitution: the template's text goes on.
      substitutions.pop();
      out.push(c);
      i++;
      template();
    } else {
      if (substitutions.length > 0 && (c === "{" || c === "}")) {
        substitutions.push(substitutions.pop() + (c === "{" ? 1 : -1));
      }
      out.push(c);
      i++;
    }
  }
  return out.join("");
}

/**
 * Whether the setTimeout on line `index` is the deadline of a wait for a
 * state: the test keeps its handle, clears it when the state arrives, and
 * rejects or throws if it fires. A fixed wait keeps no handle, or settles
 * when it fires.
 */
function jsDeadline(lines, index) {
  const found = lines[index].match(
    /(?:\b(?:const|let)\s+)?([\w$]+)\s*=\s*(?:(?:globalThis|window|global|self)\.)?setTimeout\(/,
  );
  if (found === null) return false;
  if (!lines.some((line) => line.includes(`clearTimeout(${found[1]})`))) return false;
  // The arguments of the call, up to its closing parenthesis.
  const rest = lines
    .slice(index, index + 10)
    .join("\n")
    .slice((found.index ?? 0) + found[0].length);
  let depth = 1;
  let end = 0;
  while (end < rest.length && depth > 0) {
    if (rest[end] === "(") depth++;
    else if (rest[end] === ")") depth--;
    end++;
  }
  return depth === 0 && /\breject\(|\bthrow\b/.test(rest.slice(0, end));
}

/** Names a JS source imports for the promise timers of Node: `setTimeout as sleep`. */
function jsTimerImports(text) {
  const names = [];
  for (const [, list] of text.matchAll(
    /import\s*\{([^}]*)\}\s*from\s*["'](?:node:)?timers\/promises["']/g,
  )) {
    for (const m of list.matchAll(
      /\b(setTimeout|setImmediate|scheduler)\b(?:\s+as\s+([\w$]+))?/g,
    )) {
      names.push(m[2] ?? m[1]);
    }
  }
  return names;
}

/** No wall clock and no fixed waits in JS tests. */
export function jsTestClock(path, text) {
  if (!isJsTestFile(path)) return [];
  const code = jsCode(text);
  const codeLines = code.split("\n");
  const lines = text.split("\n");
  const inCode = (match, index) =>
    codeLines[index].slice(match.index, match.index + match[0].length) === match[0];
  // jest's modern fake timers start performance.now() at 0, so it is
  // fixed in a file that uses them; the date needs setSystemTime as well.
  const fakeTimers = /\buseFakeTimers\s*\(/.test(code);
  const timers = jsTimerImports(text).filter((name) => name !== "setTimeout");
  const wait = new RegExp(
    [
      "(?<![\\w$.])(?:(?:globalThis|window|global|self)\\.)?setTimeout\\(",
      ...timers.map((name) => `(?<![\\w$.])${escapeRegExp(name)}\\s*\\(`),
    ].join("|"),
    "g",
  );
  return [
    ...scanLines(
      "test-clock",
      path,
      text,
      /\bDate\.now\(\)|\bnew Date\b(?!\s*\(\s*[^\s)])(?:\s*\(\s*\))?|\bperformance\.now\(\)/g,
      (m) =>
        `${m[0]} in a test reads the clock: pass a fixed clock (such as a Clock of @whitespace/crypto) or use jest's fake timers with a set system time`,
      (m, _, index) => inCode(m, index) && !(fakeTimers && m[0].startsWith("performance")),
    ),
    ...scanLines(
      "test-clock",
      path,
      text,
      wait,
      (m) =>
        `${m[0].replace(/\s*\($/, "")} outside a polling loop in a test: wait for the state with a deadline, or use jest's fake timers and advance them`,
      (m, _, index) =>
        inCode(m, index) &&
        !inPoll(code, lineOffset(lines, index) + m.index) &&
        !jsDeadline(lines, index),
    ),
  ];
}

// ---------------------------------------------------------------------------
// Escape hatches in TypeScript that Biome does not cover

/** `@ts-expect-error` and `@ts-ignore` need a reason after them. */
export function tsSuppression(path, text) {
  if (!/\.(?:ts|tsx)$/.test(path) || GENERATED.test(path)) return [];
  return scanLines(
    "ts-suppression",
    path,
    text,
    /@ts-(expect-error|ignore|nocheck)\b(.*)$/g,
    (m) =>
      m[1] === "expect-error"
        ? "@ts-expect-error without a reason: say after it, on the same line, why the line must not type-check"
        : `@ts-${m[1]}: fix the type instead, or use @ts-expect-error with a reason in a test of the types`,
    (m) => m[1] !== "expect-error" || !/[\p{L}]{3,}/u.test(m[2]),
  );
}

// ---------------------------------------------------------------------------
// Crates that parse bytes from strangers

/**
 * The crates that read hostile input, in order of exposure. Each one's
 * lib.rs carries HOSTILE_LINTS. A crate that is not among the files checked
 * is skipped.
 */
export const HOSTILE_CRATES = [
  "crates/ws-crypto",
  "crates/ws-protocol",
  "crates/ws-storage-http",
  "crates/ws-core",
  "crates/ws-avif",
  "crates/ws-imaging",
  "crates/ws-video",
  "crates/ws-qr",
  "crates/ws-reviewer-http",
  "crates/ws-transcode-http",
  "bins/ws-transcode",
  "crates/ws-hetzner",
  "crates/ws-mail",
  "crates/modules/staff",
  "crates/modules/stories",
  "crates/modules/moderation",
  "crates/modules/notifications",
  "crates/modules/organisations",
  "crates/modules/projects",
  "crates/modules/messaging",
  "crates/modules/payments",
  "crates/modules/collaborations",
  "crates/ws-mls",
  "bins/ws-ops",
  "bins/ws-conformance",
  "bins/ws-node",
  "crates/ws-fetch",
  "crates/ws-web-push",
  "crates/ws-stripe",
  "crates/ws-phone-push",
  "crates/ws-s3",
  "crates/ws-shield",
  "crates/ws-native",
  "crates/ws-photo-web",
];

/** The block every hostile crate's lib.rs carries, verbatim. */
export const HOSTILE_LINTS = `// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]`;

// The lints of HOSTILE_LINTS, and the groups that would turn them off too.
const HOSTILE_LINT_NAMES = [...HOSTILE_LINTS.matchAll(/clippy::[a-z_]+/g)].map((m) => m[0]);
const LINT_GROUPS = ["clippy::restriction", "warnings"];

// What an exception may sit on: one statement or one `const` item, never an
// item that holds more code (a function, a module, an impl block).
const WHOLE_ITEM =
  /^(?:pub(?:\([^)]*\))?\s+)?(?:const\s+(?=(?:async|unsafe|extern|fn)\b))?(?:async\s+|unsafe\s+|extern\s+"[^"]*"\s+)*(?:fn|mod|impl|trait|struct|enum|union|static|type|use|extern|macro_rules!)\b/;

/**
 * Every hostile crate's lib.rs carries the lint block, and no code of the
 * crate outside tests turns one of its lints off. The one exception is
 * `#[cfg_attr(not(test), expect(<lint>, reason = "..."))]` on a single
 * statement or `const` item, with a reason of at least three words: an
 * `expect` fails the build once the code no longer needs it, and the
 * report counts every one. `exceptions` lists them.
 */
export function hostileLints(files, read) {
  const findings = [];
  const exceptions = [];
  for (const crate of HOSTILE_CRATES.filter((c) => files.has(`${c}/Cargo.toml`))) {
    const lib = `${crate}/src/lib.rs`;
    if (!files.has(lib) || !read(lib).includes(HOSTILE_LINTS)) {
      findings.push({
        rule: "hostile-lints",
        path: lib,
        line: 1,
        message:
          "this crate parses bytes from strangers, so its lib.rs must carry HOSTILE_LINTS from scripts/rules.mjs verbatim, after the crate documentation",
      });
    }
    for (const path of [...files].filter((f) => f.startsWith(`${crate}/src/`)).sort()) {
      if (!path.endsWith(".rs") || isRustTestFile(path)) continue;
      const text = read(path);
      const tests = cfgTestRanges(text);
      for (const attribute of rustAttributes(text)) {
        if (tests.some(([a, b]) => attribute.line - 1 >= a && attribute.line - 1 <= b)) continue;
        const named = [...HOSTILE_LINT_NAMES, ...LINT_GROUPS].filter((lint) =>
          new RegExp(`(?<![\\w:])${lint}(?![\\w])`).test(attribute.code),
        );
        if (named.length === 0 || !/\b(?:allow|expect)\s*\(/.test(attribute.code)) continue;
        const reason = attribute.text.match(/\breason\s*=\s*"((?:[^"\\]|\\.)*)"/)?.[1] ?? "";
        const exception =
          attribute.outer &&
          !/\ballow\s*\(/.test(attribute.code) &&
          /^#\[cfg_attr\(\s*not\(\s*test\s*\)\s*,\s*expect\(/.test(attribute.code) &&
          !named.some((lint) => LINT_GROUPS.includes(lint)) &&
          words(reason) >= 3 &&
          !WHOLE_ITEM.test(attribute.next);
        if (exception) {
          exceptions.push({ path, line: attribute.line, lints: named, reason });
          continue;
        }
        findings.push({
          rule: "hostile-lints",
          path,
          line: attribute.line,
          message: `${named.join(", ")} turned off in a crate that reads bytes from strangers: write the code so the lint passes, or put #[cfg_attr(not(test), expect(<lint>, reason = "<why it cannot fail>"))] on the one statement, with a reason of at least three words (docs/engineering.md, "Types that refuse wrong states")`,
        });
      }
    }
  }
  return { findings, exceptions };
}

/**
 * Every migration file is in an `include_str!` of the code of its own crate.
 * A file that no list holds never runs, and the program starts without it.
 */
export function migrationListed(files, read) {
  const included = new Set();
  for (const path of files) {
    const [crate] = path.split("/src/", 1);
    if (!path.endsWith(".rs") || crate === path) continue;
    const text = read(path);
    if (!text.includes("migrations/")) continue;
    const code = rustCode(text);
    for (const { index, 1: file } of text.matchAll(/include_str!\(\s*"([^"]+\.sql)"/g)) {
      const target = posix.join(posix.dirname(path), file);
      if (code.startsWith("include_str!", index) && target.startsWith(`${crate}/migrations/`))
        included.add(target);
    }
  }
  return [...files]
    .filter((path) => /\/migrations\/[^/]+\.sql$/.test(path) && !included.has(path))
    .map((path) => ({
      rule: "migration-listed",
      path,
      line: 1,
      message:
        "no list of migrations in the code of this crate holds this file, so it never runs: add a Migration::new with its include_str! to the list",
    }));
}

/**
 * A crate with `autotests = false` builds the test files that something names:
 * `tests/all.rs` with a `mod`, or its `Cargo.toml` with a `[[test]]`. A file
 * that neither names never runs, and nothing says so.
 */
export function testListed(files, read) {
  const findings = [];
  for (const path of files) {
    const at = /^(.+)\/tests\/([^/]+)\.rs$/.exec(path);
    if (at === null || at[2] === "all" || !files.has(`${at[1]}/Cargo.toml`)) continue;
    const manifest = read(`${at[1]}/Cargo.toml`);
    if (!/^autotests = false$/m.test(manifest)) continue;
    const all = files.has(`${at[1]}/tests/all.rs`) ? rustCode(read(`${at[1]}/tests/all.rs`)) : "";
    const named =
      new RegExp(`^mod ${at[2]};$`, "m").test(all) ||
      new RegExp(`^\\[\\[test\\]\\]\\nname = "${at[2]}"$`, "m").test(manifest);
    if (named) continue;
    findings.push({
      rule: "test-listed",
      path,
      line: 1,
      message: `no test binary holds this file, so its tests never run: add \`mod ${at[2]};\` to tests/all.rs`,
    });
  }
  return findings;
}

/**
 * docs/good-tests.md names the tests that caught a mistake. A row whose file
 * no longer holds the test means that one was deleted or renamed unseen.
 */
export function goodTests(files, read) {
  const path = "docs/good-tests.md";
  const findings = [];
  for (const [i, line] of (read(path) ?? "").split("\n").entries()) {
    const row = /^\| `([^`]+)` \| (.+) \| [^|]+ \|$/.exec(line);
    if (row === null) continue;
    const name = row[2].replaceAll("\\|", "|").replaceAll("&lt;", "<");
    const text = files.has(row[1]) ? read(row[1]) : "";
    // A title in a string literal has its quotes escaped.
    if (text.includes(name) || text.includes(JSON.stringify(name).slice(1, -1))) continue;
    findings.push({
      rule: "good-test",
      path,
      line: i + 1,
      message: `${row[1]} no longer holds "${name}", which caught a mistake: bring it back, or change this row and say why in the pull request`,
    });
  }
  return findings;
}

/** The rules that look at one file at a time. */
export const FILE_RULES = [
  emDash,
  homePath,
  email,
  headingCase,
  credentialUrl,
  secretLiteral,
  rustTestClock,
  jsTestClock,
  tsSuppression,
];

// ---------------------------------------------------------------------------
// Counted baselines: a lint the existing code breaks in many places applies
// to new code by a count per file that may only shrink.

/**
 * Compares the count per file with the committed baseline. A count above
 * the baseline is a new place; a count below it means the baseline file
 * must be lowered, so the count cannot creep back up.
 */
export function ratchet(name, baselinePath, baseline, counts, help) {
  const findings = [];
  for (const path of new Set([...Object.keys(baseline), ...Object.keys(counts)])) {
    const allowedCount = baseline[path] ?? 0;
    const count = counts[path] ?? 0;
    if (count > allowedCount) {
      findings.push({
        rule: name,
        path,
        line: 1,
        message: `${count} place(s) where the baseline allows ${allowedCount}: ${help}`,
      });
    } else if (count < allowedCount) {
      findings.push({
        rule: name,
        path,
        line: 1,
        message: `${count} place(s) left of ${allowedCount}: lower its count in ${baselinePath} to ${count}${count === 0 ? " (remove the entry)" : ""}`,
      });
    }
  }
  return findings;
}

// ---------------------------------------------------------------------------
// Route tables in Markdown against the OpenAPI document

const METHODS = ["get", "put", "post", "delete", "patch"];

/** Every operation of an OpenAPI document as "METHOD /path", with its statuses. */
export function operations(api) {
  const ops = new Map();
  for (const [path, item] of Object.entries(api.paths ?? {})) {
    for (const method of METHODS) {
      const op = item[method];
      if (op !== undefined)
        ops.set(`${method.toUpperCase()} ${path}`, Object.keys(op.responses ?? {}));
    }
  }
  return ops;
}

/** The cells of a Markdown table row, or undefined for a line that is not one. */
function cells(line) {
  if (!/^\s*\|.*\|\s*$/.test(line)) return undefined;
  return line
    .trim()
    .slice(1, -1)
    .split("|")
    .map((cell) => cell.trim());
}

const ROUTE_CELL = /^`([A-Z]+) (\/[^`]*)`$/;
const ROUTE = /`((?:GET|PUT|POST|DELETE|PATCH|HEAD|OPTIONS)) (\/[^`]*)`/g;

/** Whether a cell names routes and nothing else: `` `GET /a`, `POST /b` ``. */
const routesOnly = (cell) =>
  cell.match(ROUTE) !== null && /^(?:\s|,|\band\b|\bor\b)*$/.test(cell.replace(ROUTE, ""));
// The columns that list the statuses of a route.
const STATUS_COLUMN = /^(?:Answers|Statuses|Status)$/;

/**
 * The route tables of a Markdown file: tables with a column whose cells
 * name operations (`` `GET /path` ``), whatever its header. Each comes
 * with the routes it names, the index of its status column (-1 for none),
 * whether every row names exactly one route (a table of routes, not a
 * table that refers to some), whether a `check-allow(route-table)` marker
 * stands above it, and the line of its header. A file that says "Mounted
 * under `/x`" lists its routes without that prefix.
 */
function routeTablesOf(text, ops) {
  const mount = text.match(/Mounted under `(\/[^`]+)`/)?.[1] ?? "";
  const lines = text.split("\n");
  const tables = [];
  for (let i = 0; i < lines.length; i++) {
    const header = cells(lines[i]);
    if (header === undefined || !/^\s*\|[\s|:-]+\|\s*$/.test(lines[i + 1] ?? "")) continue;
    let end = i + 2;
    const body = [];
    for (; end < lines.length; end++) {
      const row = cells(lines[end]);
      if (row === undefined) break;
      body.push({ line: end + 1, row });
    }
    const column = header.findIndex((_, c) => body.some(({ row }) => routesOnly(row[c] ?? "")));
    if (column >= 0) {
      const rows = [];
      for (const { line, row } of body) {
        // A sentence that names a route in passing lists none.
        if (!routesOnly(row[column] ?? "")) continue;
        for (const [, method, route] of (row[column] ?? "").matchAll(ROUTE)) {
          // `GET /directory/...` stands for every route under a prefix.
          if (route.includes("...")) continue;
          const full = ops.has(`${method} ${route}`) ? route : `${mount}${route}`;
          rows.push({ line, row, method, path: route, key: `${method} ${full}` });
        }
      }
      tables.push({
        header: i,
        rows,
        status: header.findIndex((cell) => STATUS_COLUMN.test(cell)),
        perRoute: body.every(({ row }) => ROUTE_CELL.test(row[column] ?? "")),
        partial: allowed(lines, i, "route-table"),
      });
    }
    i = end;
  }
  return tables;
}

/** The operations the route tables of a Markdown file list. */
export function listedRoutes(path, text, ops) {
  if (!path.endsWith(".md")) return new Set();
  return new Set(routeTablesOf(text, ops).flatMap(({ rows }) => rows.map(({ key }) => key)));
}

/**
 * Route tables against api/openapi.json:
 * - every route a table lists is an operation of the document;
 * - a status column (`Answers`, `Statuses` or `Status`) lists the statuses
 *   the document gives the route (429, which every route can answer, may be
 *   left out);
 * - a table of routes, one per row, lists every operation under each first
 *   path segment its routes use. A table that lists a part on purpose takes a
 *   `check-allow(route-table)` marker above its header; then each operation
 *   it leaves out must be listed by a route table in another file
 *   (`elsewhere`).
 */
export function routeTables(path, text, ops, elsewhere = new Set()) {
  if (!path.endsWith(".md")) return [];
  const findings = [];
  const fail = (line, message) => findings.push({ rule: "route-table", path, line, message });
  for (const table of routeTablesOf(text, ops)) {
    const listed = new Set(table.rows.map(({ key }) => key));
    for (const { line, row, method, path: route, key } of table.rows) {
      const statuses = ops.get(key);
      if (statuses === undefined) {
        fail(
          line,
          `${method} ${route} is not an operation of api/openapi.json: fix the route or remove the row`,
        );
        continue;
      }
      if (table.status >= 0) {
        const documented = new Set(row[table.status]?.match(/\b[1-5]\d\d\b/g) ?? []);
        const expected = new Set(statuses);
        if (!documented.has("429")) expected.delete("429");
        const same =
          documented.size === expected.size && [...documented].every((s) => expected.has(s));
        if (!same) {
          fail(
            line,
            `${key} answers ${[...expected].sort().join(", ")} in api/openapi.json, the table says ${[...documented].sort().join(", ")}`,
          );
        }
      }
    }
    if (!table.perRoute) continue;
    const prefixes = new Set([...listed].map((key) => key.split(" ")[1].split("/")[1]));
    for (const key of ops.keys()) {
      if (!prefixes.has(key.split(" ")[1].split("/")[1]) || listed.has(key)) continue;
      if (table.partial && elsewhere.has(key)) continue;
      fail(
        table.header + 1,
        table.partial
          ? `the table lists part of /${key.split(" ")[1].split("/")[1]} on purpose, but no other route table lists ${key}, which api/openapi.json has`
          : `the table lists routes under /${key.split(" ")[1].split("/")[1]} but not ${key}, which api/openapi.json has`,
      );
    }
  }
  return findings;
}

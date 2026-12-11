// The package entry is TypeScript that Node 24 runs by stripping the types.
// This imports it by its package name in a plain Node process, without Jest
// or Babel, and makes one call against a fake fetch.

import { execFileSync } from "node:child_process";
import { join } from "node:path";

const packageDir = join(__dirname, "..");

const script = `
import { createApiClient } from "@whitespace/api-client";
const fetch = async (url, init) =>
  new Response(JSON.stringify({ status: "ok", url, method: init.method }), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
const client = createApiClient({ baseUrl: "https://hub.example", fetch });
const result = await client.get("/healthz");
process.stdout.write(JSON.stringify({ ok: result.ok, status: result.status, data: result.data }));
`;

test("plain Node imports the package entry and makes a call", () => {
  const output = execFileSync(process.execPath, ["--input-type=module", "-e", script], {
    cwd: packageDir,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });

  expect(JSON.parse(output)).toEqual({
    ok: true,
    status: 200,
    data: { status: "ok", url: "https://hub.example/healthz", method: "GET" },
  });
});

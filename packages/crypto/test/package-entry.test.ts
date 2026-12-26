// The package entry is TypeScript that Node 24 runs by stripping the types,
// and the module's glue is plain JavaScript. This imports the package by its
// name in a plain Node process, without Jest or Babel, loads the module and
// signs a request.

import { execFileSync } from "node:child_process";
import { join } from "node:path";

const packageDir = join(__dirname, "..");

const script = `
import { loadCrypto } from "@whitespace/crypto";
const [crypto, other] = await Promise.all([loadCrypto(), loadCrypto()]);
const root = crypto.generateRootKey();
const session = crypto.generateSession(new Uint8Array(16), root.verifyingKey);
const header = session.signRequest(
  { method: "GET", path: "/profiles/me", rawQuery: "", body: new Uint8Array() },
  1800000000,
);
process.stdout.write(JSON.stringify({ length: header.length, same: other === crypto && (await loadCrypto()) === crypto }));
`;

test("plain Node imports the package entry and signs", () => {
  const output = execFileSync(process.execPath, ["--input-type=module", "-e", script], {
    cwd: packageDir,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  expect(JSON.parse(output)).toEqual({ length: 4511, same: true });
});

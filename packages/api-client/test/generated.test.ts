import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { operationTable } from "../src/generated/operations";
import { MAX_LISTED_ACCOUNTS } from "../src/lists";

const packageDir = join(__dirname, "..");
const generatedDir = join(packageDir, "src", "generated");
const spec = JSON.parse(readFileSync(join(packageDir, "..", "..", "api", "openapi.json"), "utf8"));

describe("generated files", () => {
  // The generator runs in its own Node process, because openapi-typescript is
  // an ES module that Jest's module system does not load. With --print it
  // renders the files in memory and writes nothing.
  test("match a fresh rendering of the API documents", () => {
    const output = execFileSync(process.execPath, ["scripts/generate.ts", "--print"], {
      cwd: packageDir,
      encoding: "utf8",
      // The default of 1 MiB is less than the files hold.
      maxBuffer: 16 * 1024 * 1024,
    });
    const rendered: Record<string, string> = JSON.parse(output);

    const committed = Object.fromEntries(
      readdirSync(generatedDir).map((name) => [
        name,
        readFileSync(join(generatedDir, name), "utf8"),
      ]),
    );
    // If this fails, run `pnpm --filter @whitespace/api-client generate`.
    expect(committed).toEqual(rendered);
  });

  test("the signature table marks exactly the operations the spec secures", () => {
    const expected: Record<string, boolean> = {};
    const forProviders: string[] = [];
    for (const [path, item] of Object.entries<Record<string, { security?: unknown[] }>>(
      spec.paths,
    )) {
      // The client leaves out what a storage provider calls, see `forApps`.
      if (path.startsWith("/storage/")) {
        forProviders.push(path);
        continue;
      }
      for (const [method, operation] of Object.entries(item)) {
        const security = operation.security ?? spec.security ?? [];
        expected[`${method} ${path}`] = security.some(
          (requirement: unknown) =>
            typeof requirement === "object" &&
            requirement !== null &&
            "whitespace_signature" in requirement,
        );
      }
    }

    const actual: Record<string, boolean> = {};
    for (const [path, item] of Object.entries(operationTable)) {
      for (const [method, entry] of Object.entries(item)) {
        actual[`${method} ${path}`] = entry.signed;
      }
    }

    expect(actual).toEqual(expected);
    expect(forProviders).toEqual(["/storage/v1/providers/{provider_id}/delistings"]);
    // Every other operation is signed. These carry their own authority, come
    // before any device key exists, or are public reads. The directory's
    // answers are signed envelopes a verifier checks itself. The platform's
    // costs and the published transparency numbers are the same for everyone,
    // and so are a post's published comments, an account's live stories and a
    // photo that the hub relays from somebody's own computer. A
    // report without an account is sent by nobody the hub knows, and read by its
    // code. The payment provider signs its webhook itself. The hub does not
    // learn who lets which device in, and somebody who lost every device asks for
    // a mail without a key. A new unsigned operation fails here on purpose, so
    // that someone looks at it.
    expect(
      Object.keys(actual)
        .filter((key) => !actual[key])
        .sort(),
    ).toEqual([
      "delete /identity/approval-boxes/{name}",
      "get /comments/by-post/{post_id}",
      "get /costs/months",
      "get /directory/accounts/{account}/key-standings",
      "get /directory/accounts/{account}/root-key",
      "get /directory/hub-keys",
      "get /directory/hub-root-key",
      "get /directory/key-standings/{key_id}",
      "get /directory/providers/{provider_id}",
      "get /directory/root-keys",
      "get /healthz",
      "get /identity/accounts/{account}/deletion",
      "get /identity/approval-boxes/{name}",
      "get /identity/sign-up",
      "get /legal/{document}/{language}",
      "get /media/pictures/{page}/{content_id}",
      "get /media/previews/{post_or_story_id}/{object_id}",
      "get /media/relay/{post_or_story_id}/v1/objects/{object_id}",
      "get /moderation/transparency",
      "get /organisations/search",
      "get /organisations/{id}/page",
      "get /payments/goals/{recipient}",
      "get /payments/platform",
      "get /payments/supporters/{recipient}",
      "get /posts/areas",
      "get /posts/by-account/{account}",
      "get /posts/by-area/{area}",
      "get /posts/by-topic/{topic}",
      "get /posts/collections",
      "get /posts/collections/{id}",
      "get /posts/explore",
      "get /posts/highlights/{account}",
      "get /posts/search",
      "get /posts/{post_id}",
      "get /profiles/by-account",
      "get /profiles/by-account/{account}",
      "get /profiles/search",
      "get /profiles/{handle}",
      "get /projects/search",
      "get /readyz",
      "get /stories/by-account/{account}",
      "post /identity/account-lookups",
      "post /identity/accounts/{account}/sign-outs",
      "post /identity/email-requests",
      "post /identity/opener-lookups",
      "post /identity/recovery-accounts",
      "post /identity/recovery-links",
      "post /identity/recovery-links/stop",
      "post /identity/reservations",
      "post /moderation/open-reports",
      "post /moderation/open-reports/complaint",
      "post /moderation/open-reports/state",
      "post /payments/webhook",
      "put /identity/approval-boxes/{name}/messages/{number}",
    ]);
  });

  test("a list of accounts is as long as the hub takes", () => {
    for (const path of ["/directory/root-keys", "/profiles/by-account"]) {
      expect(spec.paths[path].get.parameters[0].schema.maxItems).toBe(MAX_LISTED_ACCOUNTS);
    }
  });
});

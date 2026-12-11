// Checks of the call types. `pnpm typecheck` compiles this file. Each
// expected error below fails the build if the line it marks compiles.

import { createApiClient } from "../src/index";
import { account, baseUrl, fakeFetch, json } from "./helpers";

test("calls are typed by path and method", async () => {
  const { fetch } = fakeFetch(() => json(200, { status: "ok" }));
  const client = createApiClient({ baseUrl, fetch, signer: () => "c2ln" });

  // A call whose options are all optional takes none.
  await client.get("/healthz");

  // @ts-expect-error: a path the spec does not have.
  await client.get("/nowhere");
  // @ts-expect-error: /healthz has no POST.
  await client.post("/healthz");
  // @ts-expect-error: the path parameter is required.
  await client.get("/identity/accounts/{account}/keys");
  // @ts-expect-error: the body is required.
  await client.post("/identity/accounts", {});
  // @ts-expect-error: the body lacks the certificate.
  await client.post("/identity/accounts", { body: { account } });
  // @ts-expect-error: /healthz takes no body.
  await client.get("/healthz", { body: {} });

  const result = await client.post("/identity/accounts", {
    body: { account, certificate: "AAAA" },
  });
  if (result.ok) {
    const status: 200 | 201 = result.status;
    // @ts-expect-error: the spec lists no 204 for this operation.
    const never: 204 = result.status;
    void [status, never];
  } else {
    switch (result.error.kind) {
      case "problem":
        void (result.error.is("expired") satisfies boolean);
        void (result.error.read().code satisfies string | null);
        // @ts-expect-error: the code is not a property, so a logger cannot read it.
        void result.error.code;
        break;
      case "response":
      case "network":
      case "redirect":
      case "signature":
      case "request":
        break;
      default:
        result.error satisfies never;
    }
  }
  expect(fetch).toHaveBeenCalled();
});

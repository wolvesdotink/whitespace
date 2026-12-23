import { createApiClient } from "@whitespace/api-client";

/** A client whose hub answers every request with `body`. */
export const answering = (body: object) =>
  createApiClient({
    baseUrl: "https://hub.test",
    fetch: async () =>
      new Response(JSON.stringify(body), { headers: { "Content-Type": "application/json" } }),
    signer: () => "AAAA",
  });

import type { SignatureInput } from "../src/index";

export interface SentRequest {
  url: string;
  init: RequestInit;
}

/**
 * A fake fetch that records each request and answers from `respond`. It
 * copies a Uint8Array body at the time of the call, so a later change to the
 * array cannot hide what was sent. It refuses a request with a `cache`
 * option: React Native's fetch adds a query parameter for some of its values,
 * which would change a signed query after signing.
 */
export function fakeFetch(respond: (request: SentRequest) => Response | Promise<Response>) {
  const sent: SentRequest[] = [];
  const sentBodies: (Uint8Array | undefined)[] = [];
  const fetch = jest.fn(async (url: string, init: RequestInit) => {
    if ("cache" in init) throw new Error("The client set a cache option.");
    const request = { url, init };
    sent.push(request);
    const body: unknown = init.body;
    sentBodies.push(body instanceof Uint8Array ? body.slice() : undefined);
    return respond(request);
  });
  return { fetch, sent, sentBodies };
}

export function json(
  status: number,
  body: unknown,
  headers: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

export function problem(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/problem+json" },
  });
}

/** A signer that records what it got and returns a fixed header value. */
export function recordingSigner(value = "c2lnbmF0dXJl") {
  const inputs: SignatureInput[] = [];
  const signer = jest.fn((input: SignatureInput) => {
    inputs.push(input);
    return value;
  });
  return { signer, inputs };
}

export const account = "8f14e45fceea167a5a36dedd4bea2543";
export const baseUrl = "https://hub.example";

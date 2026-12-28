// What stands before two sides agree on paid work, for a spec that begins
// after it. `requests` and `working-together` walk the request itself.

import { randomBytes } from "node:crypto";
import type { Page } from "@playwright/test";
import type { ApiFailure, components } from "@whitespace/api-client";
import { loadCrypto, systemClock } from "@whitespace/crypto";
import { expect } from "../fixtures";
import type { Stack } from "../harness/stack";
import { isolated, openApp } from "./app";
import { createOrganisation, ownAuthor } from "./hub";
import { text } from "./messages";
import { answerProvider, leadToProvider, providerOf } from "./provider";

/** What the hub answered, or its refusal as an error. */
export async function answered<T>(
  answer: Promise<{ readonly ok: true; readonly data: T } | ApiFailure>,
): Promise<T> {
  const got = await answer;
  if (!got.ok) throw new Error(got.error.message);
  return got.data;
}

/**
 * The account of `owner` makes the organisation `name`, with a public page and
 * a voice. That of `person` can receive money and asks it to work together
 * under `title`, and the organisation accepts. Both pages find the provider's
 * pages. The hub needs `payments`, `WS_TEST_HUB_PAID_WORK`,
 * `WS_TEST_HUB_VOICES` and `WS_TEST_HUB_PROVES_WEBSITES`. Answers both as
 * authors in the test's process, and the ids.
 */
export async function acceptedRequest(
  stack: Stack,
  { owner, person }: { readonly owner: Page; readonly person: Page },
  { name, title }: { readonly name: string; readonly title: string },
) {
  const crypto = await loadCrypto();
  await Promise.all([leadToProvider(stack, owner), leadToProvider(stack, person)]);
  const [owns, delivers] = [
    await ownAuthor(owner, crypto, stack),
    await ownAuthor(person, crypto, stack),
  ];
  const organisation = await createOrganisation(owns.client, {
    name,
    description: "Ships and the people who built them.",
    // A hub counts a website as proven for one organisation alone.
    website: `https://harbour-${randomBytes(4).toString("hex")}.example`,
    legal_notice: { entity: name, address: "1 Quay Road", contact: "mail@harbour.example" },
  });
  await Promise.all([
    (async () => {
      await openApp(owner, `/organisation/${organisation}`);
      await owner.getByRole("button", { name: text("voice.setUp"), exact: true }).click();
      await expect(owner.getByTestId("voice")).toContainText(
        text("voice.can", { name: isolated(name) }),
      );
    })(),
    (async () => {
      await answerProvider(person);
      await expect(person.getByTestId("receiving")).toBeVisible();
      await providerOf(stack)("events");
    })(),
  ]);
  const query = { organisation };
  const body = { requests_from: "everyone" } as const;
  await answered(owns.client.put("/collaborations/requests-from", { query, body }));
  const asked = await answered(
    delivers.client.post("/collaborations/requests", {
      body: {
        account: organisation,
        title,
        brief: "One story each month.",
        creation_key: randomBytes(16).toString("hex"),
      },
    }),
  );
  const path = { id: asked.id };
  await answered(owns.client.post("/collaborations/requests/{id}/accept", { path, query }));
  return { crypto, organisation, request: asked.id, owner: owns, person: delivers };
}

/** What `acceptedRequest` answers. */
type Accepted = Awaited<ReturnType<typeof acceptedRequest>>;

/**
 * The first version of the terms of an accepted request, written by the person, the first side, and signed by both.
 * Without an organisation `owner` signs for themselves. Answers the project, if they found one.
 */
export async function agreedTerms(
  {
    organisation,
    request,
    owner,
    person,
  }: Pick<Accepted, "request" | "owner" | "person"> & { readonly organisation: string | null },
  words: Omit<components["schemas"]["CollaborationTermsInput"], "number">,
): Promise<string | null> {
  const terms = "/collaborations/requests/{id}/terms";
  const path = { id: request };
  await answered(person.client.post(terms, { path, body: { ...words, number: 1 } }));
  const [version] = (await answered(person.client.get(terms, { path }))).versions;
  const bytes = Buffer.from(version?.terms ?? "", "base64url");
  for (const [by, side, query] of [
    [person, "first", {}],
    [owner, "second", organisation === null ? {} : { organisation }],
  ] as const) {
    const signature = by.session.signTerms(bytes, side, { signedAt: systemClock() });
    const body = { number: 1, signature: Buffer.from(signature).toString("base64url") };
    const signatures = "/collaborations/requests/{id}/signatures";
    await answered(by.client.post(signatures, { path, query, body }));
  }
  return (await answered(person.client.get(terms, { path }))).project ?? null;
}

/**
 * Two people signed terms with `parts`, which `person` delivers to `owner`.
 * The hub needs `collaborations`. Answers the request.
 */
export async function agreedParts(
  stack: Stack,
  { owner, person }: { readonly owner: Page; readonly person: Page },
  title: string,
  parts: readonly { readonly kind: "post" | "story"; readonly shows: string }[],
): Promise<string> {
  const crypto = await loadCrypto();
  const owns = await ownAuthor(owner, crypto, stack);
  const delivers = await ownAuthor(person, crypto, stack);
  const body = { requests_from: "everyone" } as const;
  await answered(owns.client.put("/collaborations/requests-from", { body }));
  const { id: request } = await answered(
    delivers.client.post("/collaborations/requests", {
      body: {
        account: owns.session.accountText,
        title,
        brief: "What we agreed on.",
        creation_key: randomBytes(16).toString("hex"),
      },
    }),
  );
  await answered(
    owns.client.post("/collaborations/requests/{id}/accept", { path: { id: request } }),
  );
  const part = { by: "first", last_day: Math.floor(systemClock() / 86_400) + 14 } as const;
  await agreedTerms(
    { organisation: null, request, owner: owns, person: delivers },
    {
      ...{ owner: "first", answer_days: 3, change_rounds: 1, public_days: 30 },
      ...{ shares_figures: false, title, agreed: "", note: "" },
      parts: parts.map((one) => ({ ...part, ...one })),
    },
  );
  return request;
}

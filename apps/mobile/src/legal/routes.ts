import type { components } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import type { Href } from "expo-router";

export type LegalDocument = components["schemas"]["LegalDocument"];

/** How old a person must be to have an account. The sentence they agree to and the request that makes the account both take it from here. */
export const MINIMUM_AGE = 16;

/** The operator's texts with their titles, in the order the links stand. */
export const LEGAL_DOCUMENTS = [
  ["legal-notice", "legal.notice"],
  ["privacy", "legal.privacy"],
  ["terms", "legal.terms"],
  ["guidelines", "legal.guidelines"],
  ["contact", "legal.contact"],
] as const satisfies readonly (readonly [LegalDocument, MessageId])[];

/** The terms for supporters, which only the form to give money leads to. */
const SUPPORT = ["support", "legal.support"] as const;

/** The text that the address of `src/app/legal-texts/[document].tsx` names, if any. */
export function legalDocumentOf(param: string | undefined) {
  return [...LEGAL_DOCUMENTS, SUPPORT].find(([document]) => document === param);
}

// The path begins otherwise than the hub's `/legal`, which the servers in
// front of the app forward to the hub.
export const LEGAL_PATH = "/legal-texts/";

/** The page of our licence and those of the free software in the app. */
export const FREE_SOFTWARE_PATH = "/free-software" satisfies Href;

/** The page of what was reported and decided in a year. */
export const TRANSPARENCY_PATH = "/transparency-report" satisfies Href;

export function legalHref(document: LegalDocument): Href {
  return { pathname: "/legal-texts/[document]", params: { document } };
}

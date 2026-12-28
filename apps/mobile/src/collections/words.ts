import type { components } from "@whitespace/api-client";

/** The text of a collection in the language the app shows: the team writes each in German and English. */
export const inWords = ({ de, en }: components["schemas"]["InBothLanguages"], locale: string) =>
  locale.split("-")[0] === "de" ? de : en;

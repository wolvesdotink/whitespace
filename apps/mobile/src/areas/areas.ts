import type { components } from "@whitespace/api-client";
import type { Href } from "expo-router";
import type { IntlShape } from "react-intl";
import { inWords } from "../collections/words";
import type { AccountApi, Outcome } from "../session/controller";

/**
 * A place a post can be about, by the hub's list: a country, a region or a
 * town. In the code it is an area, since the places of a post are the pages it
 * shows on (`src/places`).
 */
export type Area = components["schemas"]["AreaView"];
export type Areas = components["schemas"]["Areas"];

const read = new WeakMap<AccountApi, Areas>();

/**
 * The whole list, which the app reads once in a session and searches on the
 * device: the hub does not learn which place somebody looks for.
 */
export async function readAreas(api: AccountApi): Promise<Outcome<Areas>> {
  const known = read.get(api);
  if (known !== undefined) return { ok: true, value: known };
  const answer = await api.readAreas();
  if (answer.ok) read.set(api, answer.value);
  return answer;
}

/** Whether `id` can be the id of a place: an ISO 3166 code, or the number of a town. */
export const isAreaId = (id: unknown): id is string =>
  typeof id === "string" && /^[a-z0-9]+(-[a-z0-9]+)?$/.test(id);

/** The place that `value` describes, as this app wrote it, or `null`. */
export function areaIn(value: unknown): Area | null {
  const { id, within, name }: Partial<Record<keyof Area, unknown>> = Object(value);
  const { en, de }: Partial<Record<keyof Area["name"], unknown>> = Object(name);
  if (!isAreaId(id) || typeof en !== "string" || typeof de !== "string") return null;
  return { id, ...(typeof within === "string" && { within }), name: { en, de } };
}

/** The posts about a place. */
export const areaHref = (id: string): Href => ({ pathname: "/place/[area]", params: { area: id } });

/** The countries, or with `country` the places inside one. */
export const areasHref = (country?: string): Href =>
  country === undefined ? "/places" : { pathname: "/places/[country]", params: { country } };

/** Letters that no accent makes, which many keyboards lack. */
const PLAIN: Readonly<Record<string, string>> = { ß: "ss", ł: "l", ø: "o", æ: "ae", đ: "d" };

const folded = (text: string) =>
  text
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[ßłøæđ]/g, (letter) => PLAIN[letter] ?? letter);

/** The list with the names in the language of the app. */
export interface Atlas {
  readonly find: (id: string) => Area | undefined;
  readonly name: (area: Area) => string;
  /** The name with the country after it. */
  readonly full: (area: Area) => string;
  /** The countries by name, or the regions and towns of `country`. */
  readonly under: (country: Area | null) => readonly Area[];
  /** The places of `under`, or with no country all, whose name in either language holds `words`, those that begin with it first. */
  readonly search: (words: string, country: Area | null) => readonly Area[];
}

export function atlasOf(areas: readonly Area[], intl: IntlShape): Atlas {
  const byId = new Map(areas.map((area) => [area.id, area]));
  const around = ({ within }: Area) => (within == null ? undefined : byId.get(within));
  const countryOf = (area: Area): Area => {
    const outer = around(area);
    return outer === undefined ? area : countryOf(outer);
  };
  const name = (area: Area) => inWords(area.name, intl.locale);
  const full = (area: Area) => {
    const country = countryOf(area);
    return country.id === area.id ? name(area) : `${name(area)}, ${name(country)}`;
  };
  const sorted = (some: readonly Area[]) =>
    some.toSorted((one, other) => name(one).localeCompare(name(other), intl.locale));
  const under = (country: Area | null) =>
    sorted(
      areas.filter((area) =>
        country === null
          ? around(area) === undefined
          : area.id !== country.id && countryOf(area).id === country.id,
      ),
    );
  return {
    find: (id) => byId.get(id),
    name,
    full,
    under,
    search: (words, country) => {
      const wanted = folded(words.trim());
      const names = ({ name: { de, en } }: Area) => [folded(de), folded(en)];
      const found = (country === null ? sorted(areas) : under(country)).filter((area) =>
        names(area).some((word) => word.includes(wanted)),
      );
      const first = found.filter((area) => names(area).some((word) => word.startsWith(wanted)));
      return [...first, ...found.filter((area) => !first.includes(area))];
    },
  };
}

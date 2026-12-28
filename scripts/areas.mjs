// Makes crates/ws-core/areas.tsv, the places a post can be about.
//
//   node scripts/areas.mjs fetch DIR   saves the answers of the sources in DIR
//   node scripts/areas.mjs write DIR   writes the file from them, and says
//                                      what a person has to look at
//
// Only `fetch` uses the network, and no build and no hub runs this script. The
// names and codes of countries and regions come from Unicode CLDR, the
// populations and the towns from Wikidata. A person chooses the towns: to add
// one, add a line with `q` and its Wikidata number to the file and run both
// steps, which fill in the rest. Read each changed line before you commit it.
// crates/ws-core/README.md says what the file holds and why.

import * as fs from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const FILE = join(dirname(fileURLToPath(import.meta.url)), "../crates/ws-core/areas.tsv");
const CLDR = "https://raw.githubusercontent.com/unicode-org/cldr/release-48-2/common/";
const CLDR_FILES = [
  ...["main/en", "main/de", "subdivisions/en", "subdivisions/de"],
  ...["supplemental/subdivisions", "validity/region"],
];
const WIKIDATA = "https://query.wikidata.org/sparql";
/** Fewer people than this and the name of a region or town points at a person. */
const LIMIT = 100_000;

/** The countries whose regions and towns the list holds. */
const DETAILED =
  "at be bg ch cy cz de dk ee es fi fr gb gr hr hu ie is it li lt lu lv mt nl no pl pt ro se si sk";

/** In CLDR beside the countries of ISO 3166-1, which only reserves their codes. */
const NOT_COUNTRIES = ["ac", "cp", "cq", "dg", "ea", "ic", "ta"];

/** Regions of CLDR that the list leaves out. */
const NOT_REGIONS = {
  "fr-971 fr-972 fr-973 fr-974 fr-976 fr-nc fr-pf nl-aw nl-cw": "stand in the list as countries",
  "no-30 no-38 no-54": "Norway divided them again in 2024",
};

/** Regions CLDR does not have yet: ISO 3166-2 since 2024. Finnmark, `no-56`, is below the limit. */
const NEW_REGIONS = {
  "no-31": "Østfold",
  "no-32": "Akershus",
  "no-33": "Buskerud",
  "no-39": "Vestfold",
  "no-40": "Telemark",
  "no-55": "Troms",
};

/** Over the limit by the census of 2021 or 2022, where Wikidata has no population or a wrong one. */
const OVER_THE_LIMIT =
  "ie-u pt-01 pt-04 pt-05 pt-07 pt-08 pt-09 pt-12 pt-14 pt-16 pt-17 pt-18".split(" ");

/** Names that are wrong in their source, in English and German. */
const NAMES = {
  "cz-10": ["Prague", "Prag"],
  "si-061": ["Ljubljana", "Ljubljana"],
  q2415: ["Kristiansand", "Kristiansand"],
};

/** Where a town is, if Wikidata does not lead there. */
const WITHIN = {
  q216: "lt-vl",
  q4115712: "lt-ku",
  q776965: "lt-kl",
  q134712: "lt-sa",
  q200036: "gr-e",
};

/** What the name of a region says besides, or of a town, where another place of its country has it too. */
const KINDS = { region: ["region", "Region"], town: ["town", "Stadt"] };

const Q = (url) => url.slice(url.lastIndexOf("/") + 1).toLowerCase();
const saved = (dir, name) => fs.readFileSync(join(dir, name), "utf8");
const savedAs = (path) => `${path.replace("/", "-")}.xml`;

/** The lines of the file as it is, by id. */
function listed() {
  const lines = fs.existsSync(FILE) ? fs.readFileSync(FILE, "utf8").split("\n") : [];
  return new Map(lines.filter(Boolean).map((line) => [line.split("\t")[0], line]));
}
const towns = () => [...listed().keys()].filter((id) => /^q\d/.test(id));

/** Asks Wikidata, one question at a time, and returns the rows of the answer. */
async function ask(query) {
  for (let wait = 5; ; wait *= 2) {
    const answer = await fetch(WIKIDATA, {
      method: "POST",
      headers: { Accept: "application/sparql-results+json", "User-Agent": "list-of-places/1.0" },
      body: new URLSearchParams({ query }),
    });
    if (answer.ok) return (await answer.json()).results.bindings;
    if (answer.status !== 429 || wait > 40) throw new Error(`Wikidata answered ${answer.status}`);
    await new Promise((resolve) => setTimeout(resolve, wait * 1000));
  }
}

/** Asks about `ids` in parts, with `where` for what to find about `?x`. */
async function about(ids, where) {
  const rows = [];
  for (let at = 0; at < ids.length; at += 200) {
    const items = ids.slice(at, at + 200).map((id) => `wd:${id.toUpperCase()}`);
    rows.push(...(await ask(`SELECT * WHERE { VALUES ?x { ${items.join(" ")} } ${where} }`)));
  }
  return rows;
}

async function fetchAll(dir) {
  fs.mkdirSync(dir, { recursive: true });
  const save = (name, value) => fs.writeFileSync(join(dir, name), value);
  for (const path of CLDR_FILES) {
    const answer = await fetch(`${CLDR}${path}.xml`);
    if (!answer.ok) throw new Error(`${path}: ${answer.status}`);
    save(savedAs(path), await answer.text());
  }
  const people = "SELECT ?iso (MAX(?p) AS ?people) WHERE { ?x wdt:P300 ?iso ; wdt:P1082 ?p }";
  save("regions.json", JSON.stringify(await ask(`${people} GROUP BY ?iso`)));
  const label = (language) =>
    `OPTIONAL { ?x rdfs:label ?${language} FILTER(LANG(?${language}) = "${language}") }`;
  const named = `${["en", "de", "mul"].map(label).join(" ")} OPTIONAL { ?x wdt:P1082 ?people }`;
  save("towns.json", JSON.stringify(await about(towns(), named)));
  // From each town up through what it is located in, to where a code of ISO 3166-2 stands.
  const places = {};
  for (let next = towns(); next.length > 0; ) {
    for (const id of next) places[id] = { up: [], codes: [] };
    const where = "OPTIONAL { ?x wdt:P131 ?up } OPTIONAL { ?x wdt:P300 ?iso }";
    for (const { x, up, iso } of await about(next, where)) {
      const place = places[Q(x.value)];
      if (up !== undefined) place.up.push(Q(up.value));
      if (iso !== undefined) place.codes.push(iso.value.toLowerCase());
    }
    next = [...new Set(next.flatMap((id) => places[id].up))].filter((id) => !(id in places));
  }
  save("within.json", JSON.stringify(places));
}

/** The names in `xml` of the elements `tag`, without the other names some have. */
function namesIn(xml, tag) {
  const all = xml.matchAll(new RegExp(`<${tag} type="(\\w+)"([^>]*)>([^<]+)<`, "g"));
  const plain = [...all].filter(([, , more]) => !more.includes("alt="));
  // CLDR numbers a name that two places share: "La Rioja²".
  return new Map(
    plain.map(([, code, , name]) => [
      code.toLowerCase(),
      name.replace("&amp;", "&").replace(/[²³]$/, ""),
    ]),
  );
}

/** The codes of the regular regions, which CLDR writes as `AL~M` for AL and AM. */
function countries(xml) {
  const [, list] = /idStatus='regular'>(?:\s*<!--.*?-->)?([^<]*)</.exec(xml);
  const codes = list.trim().split(/\s+/);
  return codes.flatMap((code) => {
    const [first, last] = code.toLowerCase().split("~");
    if (last === undefined) return [first];
    const [from, to] = [first.charCodeAt(1), last.charCodeAt(0)];
    return Array.from(
      { length: to - from + 1 },
      (_, at) => first[0] + String.fromCharCode(from + at),
    );
  });
}

/**
 * Says of a region that shares its name with a town or its country that it is
 * the region, and of a town that shares it with its country that it is the
 * town. A post shows the name alone.
 */
function tellApart(lines) {
  const places = [...lines.values()].map((line) => line.split("\t"));
  const countryOf = ([id, within]) =>
    within === "" ? id : countryOf(places.find(([around]) => around === within));
  for (const at of [2, 3]) {
    // Without accents: the region is "Zürich" in English, and its town "Zurich".
    const plain = (place) => place[at].normalize("NFD").replace(/\p{M}/gu, "");
    const sharing = Map.groupBy(places, (place) => `${countryOf(place)} ${plain(place)}`);
    for (const [first, ...others] of sharing.values()) {
      if (others.length === 0) continue;
      const isCountry = first[1] === "";
      for (const place of isCountry ? others : [first, ...others]) {
        const isTown = /^q\d/.test(place[0]);
        if (isTown && !isCountry) continue;
        place[at] += ` (${KINDS[isTown ? "town" : "region"][at - 2]})`;
      }
    }
  }
  for (const place of places) lines.set(place[0], place.join("\t"));
}

function write(dir) {
  const cldr = (path) => saved(dir, savedAs(path));
  const before = listed();
  const look = [];
  const lines = new Map();
  const add = (id, within, en, de) => {
    const [english, german] = NAMES[id] ?? [en, de];
    if (!english || !german) look.push(`${id} has no name in both languages: ${en}, ${de}`);
    lines.set(id, [id, within, english, german].join("\t"));
  };

  const [en, de] = ["en", "de"].map((language) => namesIn(cldr(`main/${language}`), "territory"));
  for (const id of countries(cldr("validity/region"))) {
    if (!NOT_COUNTRIES.includes(id)) add(id, "", en.get(id), de.get(id));
  }

  const people = new Map(
    JSON.parse(saved(dir, "regions.json")).map((row) => [
      row.iso.value.toLowerCase(),
      Number(row.people.value),
    ]),
  );
  const notRegions = Object.keys(NOT_REGIONS).join(" ").split(" ");
  const [enRegions, deRegions] = ["en", "de"].map((language) =>
    namesIn(cldr(`subdivisions/${language}`), "subdivision"),
  );
  for (const country of DETAILED.split(" ")) {
    const type = `type="${country.toUpperCase()}" contains="`;
    const [codes = ""] = cldr("supplemental/subdivisions").split(type).slice(1);
    for (const code of codes.slice(0, codes.indexOf('"')).split(" ").filter(Boolean)) {
      const id = `${country}-${code.slice(2)}`;
      if (notRegions.includes(id)) continue;
      if ((people.get(id) ?? 0) < LIMIT && !OVER_THE_LIMIT.includes(id)) continue;
      add(id, country, enRegions.get(code), deRegions.get(code));
    }
  }
  for (const [id, name] of Object.entries(NEW_REGIONS)) add(id, id.slice(0, 2), name, name);

  const within = JSON.parse(saved(dir, "within.json"));
  /** The nearest region of the list around `id`, or its country. */
  const around = (id) => {
    const seen = [id];
    for (const at of seen) {
      const { up = [], codes = [] } = within[at] ?? {};
      const code = codes.find((one) => lines.has(one));
      if (code !== undefined) return at === id ? null : code;
      seen.push(...up.filter((one) => !seen.includes(one)));
    }
    return undefined;
  };
  const found = new Map();
  for (const row of JSON.parse(saved(dir, "towns.json"))) {
    const known = found.get(Q(row.x.value));
    if (known === undefined || Number(row.people?.value) > Number(known.people?.value)) {
      found.set(Q(row.x.value), row);
    }
  }
  for (const id of towns()) {
    const row = found.get(id);
    const region = WITHIN[id] ?? around(id);
    if (row === undefined || !region) {
      const why =
        region === null ? "is a region itself, take it out" : "nobody says in which region";
      look.push(`${id} ${row?.en?.value}: ${why}`);
      lines.set(id, before.get(id));
      continue;
    }
    if (!(Number(row.people?.value) >= LIMIT)) {
      look.push(`${id} ${row.en?.value}: ${row.people?.value} people without its municipality`);
    }
    add(id, region, row.en?.value ?? row.mul?.value, row.de?.value ?? row.mul?.value);
  }

  tellApart(lines);

  const order = (id) => {
    const [, parent = "", name] = lines.get(id).split("\t");
    if (parent === "") return id;
    return `${order(parent)} ${/^q\d/.test(id) ? `~${name}` : id}`;
  };
  const sorted = [...lines.keys()]
    .map((id) => [order(id), id])
    .sort(([a], [b]) => (a < b ? -1 : 1));
  fs.writeFileSync(FILE, sorted.map(([, id]) => `${lines.get(id)}\n`).join(""));

  for (const id of before.keys()) if (!lines.has(id)) console.log(`gone     ${before.get(id)}`);
  for (const [id, line] of lines) {
    if (before.get(id) !== line) console.log(`${before.has(id) ? "changed" : "new    "}  ${line}`);
  }
  for (const line of look) console.log(`look at  ${line}`);
}

const [step, dir] = process.argv.slice(2);
if (step === "fetch" && dir !== undefined) await fetchAll(dir);
else if (step === "write" && dir !== undefined) write(dir);
else throw new Error("node scripts/areas.mjs fetch DIR, then node scripts/areas.mjs write DIR");

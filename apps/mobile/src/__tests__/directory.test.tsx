// The directory of people who are open to work together: the list with its
// filters, and joining, changing and leaving it.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AskScreen } from "../collaborations/AskScreen";
import { DirectoryEntryScreen } from "../collaborations/DirectoryEntryScreen";
import { DirectoryScreen } from "../collaborations/DirectoryScreen";
import type { DirectoryPerson } from "../collaborations/directory";
import { offeredLanguages } from "../collaborations/directory";
import { RequestsScreen } from "../collaborations/RequestsScreen";
import { memoryApi, OWN, profileOf, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../collaborations/offered", () => ({ COLLABORATIONS_OFFERED: true }));

const en = MESSAGES.en;
const MIRA = "b".repeat(32);
const LIST = "GET /collaborations/directory";
const ENTRY = "/collaborations/directory/entry";

const mira: DirectoryPerson = {
  account: MIRA,
  topics: ["film", "music"],
  languages: ["de", "fck"],
  work: "unpaid",
  band: "from_1000",
  reachable: true,
};

const hub = (world: Partial<World> = {}) =>
  memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, { ...profileOf(MIRA, "mira", "Mira"), bio: "I film harbours." }],
    ]),
    collaborations: {
      received: [],
      sent: [],
      directory: { own: { entry: null, band: "from_10000" }, people: [mira] },
    },
    ...world,
  });

async function open(memory: ReturnType<typeof hub>, url: string) {
  const { api } = memory;
  const screens = {
    "working-together": () => <RequestsScreen api={api} />,
    "open-to-work": () => <DirectoryScreen api={api} />,
    "open-to-work-entry": () => <DirectoryEntryScreen api={api} />,
    "ask/[handle]": () => <AskScreen api={api} handle="mira" />,
  };
  await renderScreens(api, screens, url);
}

const button = (name: string) => screen.getByRole("button", { name });
const press = (name: string) => fireEvent.press(button(name));

it("leads from the requests to the people, who say what they do and show a band", async () => {
  await open(hub(), "/working-together");
  const link = await screen.findByRole("link", { name: en["collaborations.directory.link"] });
  await fireEvent.press(link);
  const person = await screen.findByTestId("directory-person");
  for (const words of [
    "I film harbours.",
    "Film and Music",
    "Works in German",
    en["collaborations.directory.looksFor.unpaid"],
    en["collaborations.directory.band.from_1000"],
  ]) {
    expect(within(person).getByText(words)).toBeOnTheScreen();
  }
  // A code that names no language could be a word nobody can report.
  expect(screen.queryByText(/fck/i)).toBeNull();
  await fireEvent.press(within(person).getByRole("link", { name: /^(?!Ask).*Mira/ }));
  expect(screen).toHavePathname("/u/mira");
});

it("offers to ask only whom the hub says the person may ask, and says it of the others", async () => {
  const notYou = en["collaborations.directory.notYou"];
  const shut = "c".repeat(32);
  const memory = hub({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
      [shut, profileOf(shut, "noor", "Noor")],
    ]),
    collaborations: {
      received: [],
      sent: [],
      directory: {
        own: { entry: null, band: "from_1000" },
        people: [
          { ...mira, account: OWN, reachable: false },
          { ...mira, account: shut, reachable: false },
          mira,
        ],
      },
    },
  });
  await open(memory, "/open-to-work");
  const people = await screen.findAllByTestId("directory-person");
  const said = people.map((person) => [
    within(person).queryByText(notYou) !== null,
    within(person).queryByRole("link", { name: /^Ask to work together/ }) !== null,
  ]);
  // The own entry says neither.
  expect(said).toEqual([
    [false, false],
    [true, false],
    [false, true],
  ]);
  await fireEvent.press(screen.getByRole("link", { name: /^Ask to work together/ }));
  expect(screen).toHavePathname("/ask/mira");
});

it("asks the hub for the people of each filter, and for everybody again", async () => {
  const memory = hub();
  await open(memory, "/open-to-work");
  await screen.findByTestId("directory-person");
  expect(memory.count(LIST)).toBe(1);
  await press(en["collaborations.directory.change.topic"]);
  await press(en["topic.film"]);
  await waitFor(() => expect(memory.count(`${LIST} topic=film`)).toBe(1));
  await press(en["collaborations.directory.change.language"]);
  await press("German");
  await press(en["collaborations.directory.change.work"]);
  await press(en["collaborations.directory.work.paid"]);
  await press(en["collaborations.directory.change.band"]);
  await press(en["collaborations.directory.band.from_1000"]);
  const all = `${LIST} topic=film language=de work=paid band=from_1000`;
  await waitFor(() => expect(memory.count(all)).toBe(1));
  await press(en["collaborations.directory.change.topic"]);
  await press(en["collaborations.directory.any.topic"]);
  await waitFor(() => expect(memory.count(`${LIST} language=de work=paid band=from_1000`)).toBe(1));
});

it("shows the band before the person joins, then joins, changes and leaves", async () => {
  const memory = hub();
  await open(memory, "/open-to-work-entry");
  expect(await screen.findByTestId("entry-band")).toHaveTextContent("10,000 to 100,000 followers");
  expect(screen.getByTestId("entry-now")).toHaveTextContent(/You do not stand/);
  // Nothing about who the person is or looks for is chosen for them.
  const join = en["collaborations.directory.entry.join"];
  await press(en["topic.film"]);
  expect(button(join)).toBeDisabled();
  await press(en["collaborations.directory.work.both"]);
  await press(join);
  expect(await screen.findByText(en["collaborations.directory.entry.isIn"])).toBeOnTheScreen();
  const put = `PUT ${ENTRY}`;
  const said = { topics: ["film"], languages: ["en"], work: "both" };
  expect(memory.count(`${put} ${JSON.stringify(said)}`)).toBe(1);

  await press(en["topic.music"]);
  await press(en["topic.art"]);
  // The most that an entry holds.
  expect(button(en["topic.food"])).toBeDisabled();
  await press(en["topic.film"]);
  await press(en["collaborations.directory.entry.save"]);
  const changed = JSON.stringify({ ...said, topics: ["music", "art"] });
  await waitFor(() => expect(memory.count(`${put} ${changed}`)).toBe(1));

  await press(en["collaborations.directory.entry.leave"]);
  expect(await screen.findByText(en["collaborations.directory.entry.isOut"])).toBeOnTheScreen();
  expect(memory.count(`DELETE ${ENTRY}`)).toBe(1);
});

it("offers only languages that have a name, each once and by name", () => {
  const offered = offeredLanguages(["de", "qqx"], "en");
  const names = offered.map(({ name }) => name);
  expect(names).toEqual([...new Set(names)].sort((a, b) => a.localeCompare(b, "en")));
  expect(offered.filter(({ code }) => code === "de")).toEqual([{ code: "de", name: "German" }]);
  expect(offered.some(({ code }) => code === "qqx")).toBe(false);
});

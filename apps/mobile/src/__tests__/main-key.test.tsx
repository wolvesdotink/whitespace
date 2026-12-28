// The main key of an organisation: what an owner can do about it with and
// without it, and what whoever compares its code is asked.

import type { KeyKind } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { Role } from "../organisations/api";
import type { Outcome } from "../session/controller";
import { inSentence } from "../testing/fixtures";
import { memoryApi, NOT_ASKED, OWN, profileOf } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import type { MainKeyChange, Voice, VoiceApi } from "../voice/api";
import { MainKeyScreen } from "../voice/MainKeyScreen";

const en = MESSAGES.en;
const ID = "1".repeat(32);
const MIRA = "b".repeat(32);
const CODE = "01234 56789 01234 56789 01234 56789";
const NEXT = "99999 56789 01234 56789 01234 56789";
const NORTH = inSentence("Studio North");
const AT = 1_800_000_000;
const UNPROVEN = "https://unproven.example";
const ASKED = { code: CODE, declined: false, replacedAt: AT };
const FILE = "https://north.example/.well-known/whitespace-root-key.txt";

const LOST = { ok: false, problem: { kind: "unreachable" } } as const;

interface World {
  held: readonly KeyKind[];
  asked: Voice["asked"];
  changes: readonly MainKeyChange[];
  /** Whether the device has a main key to put in the place of the one that counts. */
  changing: boolean;
  /** Whether the hub answers which main key counts. */
  answers: boolean;
}

/** Opens the page for the own account with `role`; `page` changes the organisation. */
async function open(role: Role, start: Partial<World> = {}, website = "https://north.example") {
  const world: World = {
    held: ["voice"],
    asked: null,
    changes: [],
    changing: false,
    answers: true,
    ...start,
  };
  const memory = memoryApi({
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [MIRA, profileOf(MIRA, "mira", "Mira")],
    ]),
    organisations: new Map([
      [
        ID,
        {
          name: "Studio North",
          description: "",
          website,
          ...(website !== UNPROVEN && { verifiedAt: AT }),
          members: [
            { account: MIRA, role: "owner" },
            { account: OWN, role },
          ],
          invitations: [],
        },
      ],
    ]),
  });
  const changeMainKey = jest.fn<
    ReturnType<VoiceApi["changeMainKey"]>,
    Parameters<VoiceApi["changeMainKey"]>
  >();
  const agree = jest.fn<Promise<Outcome<boolean>>, [string, string]>(async () => {
    world.asked = null;
    return { ok: true, value: true };
  });
  // As the device, which asks nothing before it looked which main key counts.
  let looked = false;
  const api = {
    ...memory.api,
    voice: {
      ...memory.api.voice,
      lookAgain: async (ids: Iterable<string>) => {
        if (!world.answers) return LOST;
        looked ||= [...ids].includes(ID);
        return { ok: true, value: undefined } as const;
      },
      read: async () => {
        const { held, changing } = world;
        const asked = looked ? world.asked : null;
        return {
          ok: true,
          value: { ...NOT_ASKED, held, asked, changing, damaged: [], exists: true },
        } as const;
      },
      readMainKeyChanges: async () => ({ ok: true, value: world.changes }) as const,
      readNextCode: async () => {
        world.changing = true;
        return { ok: true, value: NEXT } as const;
      },
      changeMainKey,
      agree,
      decline: async () => {
        if (world.asked !== null) world.asked = { ...world.asked, declined: true };
        return { ok: true, value: undefined } as const;
      },
    },
  };
  await renderScreens(api, { index: () => <MainKeyScreen api={api} id={ID} /> });
  await waitFor(() => expect(screen.queryByText(en["mainKey.loading"])).toBeNull());
  return { world, changeMainKey, agree };
}

const words = (id: keyof typeof en) => en[id].replaceAll("{from}", NORTH);
const press = async (id: keyof typeof en) =>
  fireEvent.press(await screen.findByRole("button", { name: en[id] }));
const confirm = async (id: keyof typeof en) =>
  fireEvent.press(
    within(await screen.findByTestId("confirm")).getByRole("button", { name: en[id] }),
  );

it("changes the main key of an owner's device after a question, and says when it came too late", async () => {
  const { world, changeMainKey } = await open("owner", { held: ["voice", "root"] });
  expect(screen.getByText(en["mainKey.unchanged"])).toBeOnTheScreen();
  expect(screen.queryByTestId("main-key-lost")).toBeNull();
  await press("mainKey.change");
  expect(await screen.findByText(words("mainKey.changeConfirm"))).toBeOnTheScreen();
  expect(changeMainKey).not.toHaveBeenCalled();
  changeMainKey.mockImplementationOnce(async () => {
    world.changes = [{ at: AT, by: MIRA, replacement: false }];
    world.held = ["voice"];
    return { ok: true, value: "other_owner" };
  });
  await confirm("mainKey.change");
  expect(await screen.findByText(en["mainKey.overtaken"])).toBeOnTheScreen();
  expect(changeMainKey).toHaveBeenCalledWith(ID, "planned", NEXT);
  expect(screen.getByTestId("main-key-history")).toHaveTextContent(
    /January 15, 2027: .*Mira.* changed it\. The old main key confirmed/,
  );
  expect(screen.getByTestId("main-key-nobody")).toBeOnTheScreen();
});

it("replaces a lost main key once the owner saw its code and where it goes", async () => {
  const { world, changeMainKey } = await open("owner");
  expect(screen.queryByTestId("main-key-change")).toBeNull();
  expect(screen.queryByRole("button", { name: en["mainKey.replace"] })).toBeNull();
  expect(screen.getByText(words("mainKey.deleteMeans"))).toBeOnTheScreen();
  await press("organisation.showCode");
  const places = within(await screen.findByTestId("website-code"));
  for (const text of [NEXT, FILE, "_whitespace-root-key.north.example"]) {
    expect(places.getByText(text)).toBeOnTheScreen();
  }
  changeMainKey.mockResolvedValueOnce({
    ok: false,
    problem: { kind: "organisation", code: "website_file_missing" },
  });
  await press("mainKey.replace");
  await confirm("mainKey.replace");
  expect(await screen.findByText(en["organisations.error.fileMissing"])).toBeOnTheScreen();
  // The code stays, so that the owner can see what the website should show.
  expect(screen.getByText(NEXT)).toBeOnTheScreen();
  changeMainKey.mockImplementationOnce(async () => {
    world.changes = [{ at: AT, by: null, replacement: true }];
    world.held = ["voice", "root"];
    return { ok: true, value: "done" };
  });
  await press("mainKey.replace");
  await confirm("mainKey.replace");
  const after = within(await screen.findByTestId("main-key-after"));
  expect(after.getByRole("link", { name: en["voicePosts.title"] })).toBeOnTheScreen();
  expect(changeMainKey.mock.calls).toEqual([
    [ID, "lost", NEXT],
    [ID, "lost", NEXT],
  ]);
  expect(screen.getByTestId("main-key-history")).toHaveTextContent(
    /Somebody whose account is deleted replaced it\./,
  );
});

it("offers no replacement while no website verifies the organisation", async () => {
  await open("owner", {}, UNPROVEN);
  expect(screen.getByText(en["organisations.error.websiteUnproven"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["organisation.showCode"] })).toBeNull();
});

it("shows an admin the changes and nothing to change", async () => {
  // Somebody who was an owner has the main key still.
  await open("admin", {
    held: ["voice", "root"],
    changes: [{ at: AT, by: OWN, replacement: false }],
  });
  expect(screen.getByText(en["mainKey.onlyOwners"])).toBeOnTheScreen();
  for (const id of ["main-key-change", "main-key-lost", "main-key-after"])
    expect(screen.queryByTestId(id)).toBeNull();
});

it("asks an owner about a replacement before anything else, and lets them undo it after a no", async () => {
  const { agree } = await open("owner", { held: ["voice", "root"], asked: ASKED });
  const question = within(screen.getByTestId("main-key-question"));
  expect(question.getByText(CODE)).toBeOnTheScreen();
  expect(question.getByText(FILE)).toBeOnTheScreen();
  expect(question.getByText(/gives January 15, 2027 as the date/)).toBeOnTheScreen();
  expect(screen.queryByTestId("main-key-change")).toBeNull();
  expect(screen.queryByTestId("main-key-lost")).toBeNull();

  await press("mainKey.otherCode");
  expect(await screen.findByText(words("mainKey.declined"))).toBeOnTheScreen();
  expect(screen.queryByText(CODE)).toBeNull();
  // The old main key on this device signs no change any more.
  expect(screen.queryByTestId("main-key-change")).toBeNull();
  expect(screen.getByTestId("main-key-lost")).toBeOnTheScreen();

  await press("mainKey.compareAgain");
  await press("mainKey.sameCode");
  await waitFor(() => expect(screen.queryByTestId("main-key-question")).toBeNull());
  expect(agree).toHaveBeenCalledWith(ID, CODE);
});

it("shows the code of yet another main key that came during the answer", async () => {
  const { world, agree } = await open("admin", { asked: ASKED });
  agree.mockImplementationOnce(async () => {
    world.asked = { ...ASKED, code: NEXT };
    return { ok: true, value: false };
  });
  await press("mainKey.sameCode");
  // Beside the question, and not only where a screen reader finds it.
  const question = within(screen.getByTestId("main-key-question"));
  expect(await question.findByText(words("mainKey.anotherCode"))).toBeOnTheScreen();
  // No second press at the same place agrees to a code that nobody compared.
  expect(screen.queryByRole("button", { name: en["mainKey.sameCode"] })).toBeNull();
  await press("mainKey.compareNew");
  expect(await question.findByText(NEXT)).toBeOnTheScreen();
  await press("mainKey.sameCode");
  await waitFor(() => expect(agree).toHaveBeenLastCalledWith(ID, NEXT));
});

it("takes a change whose answer was lost as done once the hub shows it, and never makes a second", async () => {
  const { world, changeMainKey } = await open("owner", { held: ["voice", "root"] });
  changeMainKey.mockImplementationOnce(async () => {
    world.changes = [{ at: AT, by: OWN, replacement: false }];
    world.changing = false;
    return LOST;
  });
  await press("mainKey.change");
  await confirm("mainKey.change");
  expect(await screen.findByTestId("main-key-after")).toBeOnTheScreen();
  // Only a replacement leads to the posts.
  expect(screen.queryByRole("link", { name: en["voicePosts.title"] })).toBeNull();
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull(),
  );
  expect(screen.queryByText(en["problem.unreachable"])).toBeNull();
  expect(changeMainKey).toHaveBeenCalledTimes(1);
});

it("finishes with the same press a change that did not reach the hub", async () => {
  const { world, changeMainKey } = await open("owner", { held: ["voice", "root"] });
  changeMainKey.mockResolvedValueOnce(LOST);
  await press("mainKey.change");
  await confirm("mainKey.change");
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  changeMainKey.mockImplementationOnce(async () => {
    world.changes = [{ at: AT, by: OWN, replacement: false }];
    world.changing = false;
    return { ok: true, value: "done" };
  });
  await press("common.tryAgain");
  expect(await screen.findByTestId("main-key-after")).toBeOnTheScreen();
  expect(changeMainKey.mock.calls).toEqual([
    [ID, "planned", NEXT],
    [ID, "planned", NEXT],
  ]);
});

it.each(["editor", "member"] as const)(
  "tells somebody who is only %s by now who can help",
  async (role) => {
    await open(role);
    expect(screen.getByText(words("mainKey.notManaging"))).toBeOnTheScreen();
    expect(screen.queryByText(words("voiceDevices.empty"))).toBeNull();
  },
);

it("never reads a look that failed as nothing replaced", async () => {
  const { world } = await open("admin", { asked: ASKED, answers: false });
  expect(screen.getByText(en["problem.unreachable"])).toBeOnTheScreen();
  expect(screen.queryByTestId("main-key-history")).toBeNull();
  world.answers = true;
  await press("common.tryAgain");
  expect(await screen.findByTestId("main-key-question")).toBeOnTheScreen();
});

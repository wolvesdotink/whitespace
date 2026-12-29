// The drafts that the members of an organisation share: who writes them, how
// one becomes a post, and that nobody loses words when two people write at once.

import type { ApiClient } from "@whitespace/api-client";
import type { KeyKind } from "@whitespace/crypto";
import type { RecordingRead } from "@whitespace/crypto/feed";
import { MESSAGES } from "@whitespace/i18n";
import { router, useLocalSearchParams } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { Alert, Text } from "react-native";
import type { ImageRead } from "../images/read";
import type { Role } from "../organisations/api";
import { type SharedDraft, type SharedFiles, sharedDraftsApi } from "../organisations/drafts";
import { organisationDraftHref, organisationDraftsHref } from "../organisations/routes";
import { SharedDraftForm } from "../organisations/SharedDraftForm";
import { SharedDraftScreen, SharedDraftsScreen } from "../organisations/SharedDraftsScreen";
import type { RecordingKit } from "../recordings/prepare";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { RecordingWay } from "../state/images";
import { inSentence } from "../testing/fixtures";
import {
  memoryApi,
  NOT_ASKED,
  OWN,
  photo,
  profileOf,
  textPost,
  videoOf,
} from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { renderScreens } from "../testing/screens";

jest.mock("../members/offered", () => ({ PROJECTS_OFFERED: true, VOICES_OFFERED: true }));

const en = MESSAGES.en;
const NORTH = "a1".repeat(16);
const NAME = inSentence("Studio North");
const MIRA = "c".repeat(32);
const DRAFT = "9".repeat(32);
const DAY = 86_400;
const POST_AS = en["compose.postAs"].replace("{name}", NAME);
const AT = `/organisations/${NORTH}/drafts`;

/** What `by` saved as `version` of the draft. */
function saved(text: string, version: number, by: string | null = MIRA, photos = 0): SharedDraft {
  const images = ["door", "lake"].slice(0, photos).map((id) => photo(id, 1, `The ${id}.`));
  const savedAt = 1_800_000_000;
  return {
    ...{ id: DRAFT, version, list: photos === 0 ? null : `list-${version}` },
    files: images.map(({ original }) => original),
    ...{ savedBy: by, savedAt, endsAt: savedAt + 184 * DAY },
    shows: {
      ...{ id: `${DRAFT}/${version}`, kind: "text", author: NORTH, publishedAt: savedAt },
      ...{ language: "fr", paidPartnership: false, cameBackAt: null },
      parts: [
        ...images.map((image) => ({ kind: "image", image }) as const),
        { kind: "text", text } as const,
      ],
      held:
        photos === 0
          ? null
          : {
              ...{ provider: "b".repeat(64), signer: "" },
              blocks: images.map(({ original }) => ({ imageOriginal: original, aspectRatio: 1 })),
            },
    },
  };
}

/** The same with a video, which this device verified unless `isAltered`. */
function filmed(version: number, isAltered = false, poster = "poster-film"): SharedDraft {
  const { shows, ...draft } = saved("Dawn", version);
  const file = { recordingOriginal: "film", recordingSize: 4, durationMs: 5000 };
  const film = { ...videoOf("film", "A boat."), picture: photo(poster, 9 / 16, "A boat.") };
  const open = { account: NORTH, read: async () => PLAYS };
  return {
    ...{ ...draft, list: `list-${version}`, files: ["film", poster] },
    shows: {
      ...shows,
      parts: [{ kind: "recording", recording: { ...film, open } }, ...shows.parts],
      held: {
        ...{ provider: "b".repeat(64), signer: "" },
        blocks: isAltered ? [] : [{ imageOriginal: poster, aspectRatio: null, ...file }],
      },
    },
  };
}

function One({ api, form = false }: { api: AccountApi; form?: boolean }) {
  const { draft: id } = useLocalSearchParams<{ draft?: string }>();
  return form ? (
    <SharedDraftForm key={id} api={api} organisation={NORTH} id={id ?? null} />
  ) : (
    <SharedDraftScreen key={id} api={api} organisation={NORTH} id={id ?? ""} />
  );
}

async function open(
  url: string,
  {
    role = "editor",
    draft = null,
    held = ["voice"],
    images = new Map(),
  }: {
    role?: Role;
    draft?: SharedDraft | null;
    held?: readonly KeyKind[];
    images?: Map<string, ImageRead>;
  } = {},
) {
  const drafts = new Map(draft === null ? [] : [[DRAFT, draft]]);
  const newest = { ...textPost("1".repeat(64), NORTH, "Dusk", 1), language: "fr" };
  const memory = memoryApi(
    {
      images,
      posts: new Map([[NORTH, [newest]]]),
      profiles: new Map([[MIRA, profileOf(MIRA, "mira", "Mira North")]]),
      sharedDrafts: new Map([[NORTH, drafts]]),
      organisations: new Map([
        [
          NORTH,
          {
            ...{ name: "Studio North", description: "", invitations: [] },
            members: [{ account: OWN, role }],
            legalNotice: { entity: "Mira North", address: "1 Quay Street", contact: "421 555" },
            ...{ website: "https://studio.north.example", verifiedAt: 1 },
          },
        ],
      ]),
    },
    { photos: memoryPhotos().kit, decodeImage: DECODES, recordings: RECORDINGS },
  );
  const read = async () =>
    ({ ok: true, value: { ...NOT_ASKED, damaged: [], exists: true, held } }) as const;
  const api = { ...memory.api, voice: { ...memory.api.voice, read } };
  await renderScreens(
    api,
    {
      "organisation-drafts/[organisation]": () => (
        <SharedDraftsScreen api={api} organisation={NORTH} />
      ),
      "organisation-draft/[organisation]": () => <One api={api} />,
      "organisation-draft-form/[organisation]": () => <One api={api} form />,
      "organisation-page/[organisation]": () => <Text>page of the organisation</Text>,
    },
    url,
  );
  await act(async () => {});
  return { api, memory, drafts, forms: storesFor(api).partDrafts };
}

const PLAYS: RecordingRead = { kind: "ready", versions: [] as never, load: jest.fn(), peaks: null };
const NO_WAY: RecordingWay = {
  ...{ gate: async () => null, isRelayed: () => false },
  ...{ notRelayed: () => {}, relayIsOff: () => {} },
};
const RECORDINGS: RecordingKit = {
  ...{ stories: false, pick: async () => ({ name: "sea.m4a", blob: new Blob(["sea"]) }) },
  copy: async () => ({
    ...{ contentId: "sea", blob: new Blob(["sea"]), uri: "sea", release: () => {} },
    ...{ size: 3, durationMillis: 1000, picture: null, hiddenStart: false },
  }),
  poster: async () => null,
};
const DECODES = async (bytes: Uint8Array) => {
  return { uri: "memory:drawn", width: 100, height: 100, bytes: bytes.length, release: () => {} };
};
const LIST = `/organisation-drafts/${NORTH}`;
const PAGE = `/organisation-draft/${NORTH}?draft=${DRAFT}`;
const FORM = `/organisation-draft-form/${NORTH}?draft=${DRAFT}`;
const NEW = `/organisation-draft-form/${NORTH}`;

const press = async (name: string, role: "button" | "link" = "button") =>
  await fireEvent.press(await screen.findByRole(role, { name }));
const text = () => screen.findByTestId("compose-text");
const write = async (words: string) => fireEvent.changeText(await text(), words);
const sent = ({ memory }: Awaited<ReturnType<typeof open>>, what = "PUT") =>
  memory.requests.filter((request) => request.startsWith(what));

it("saves a new draft for the members, which signs and publishes nothing", async () => {
  const opened = await open(NEW);
  // Nobody posts a draft that no other member could read before.
  expect(screen.queryByRole("button", { name: POST_AS })).toBeNull();
  await write("Dawn");
  expect(opened.forms.getSnapshot()).toBe("words");
  await press(en["sharedDrafts.save"]);
  expect(await screen.findByTestId("shared-draft-page")).toBeOnTheScreen();
  expect(screen.getByText("Dawn")).toBeOnTheScreen();
  expect(opened.memory.publications).toEqual([]);
  expect(opened.forms.getSnapshot()).toBe("none");
  const [stored] = [...opened.drafts.values()];
  // The organisation's language, and not the device's.
  expect(stored).toMatchObject({ version: 1, savedBy: OWN, shows: { language: "fr" } });
});

it("shows a member what it holds, who saved it and until when, without a way to change it", async () => {
  await open(PAGE, { role: "member", draft: saved("Dawn", 3, MIRA, 1) });
  expect(await screen.findByText("Dawn")).toBeOnTheScreen();
  expect(screen.getByText(/^Last saved by .*Mira North/)).toBeOnTheScreen();
  expect(screen.getByText(/deletes it on July 18, 2027/)).toBeOnTheScreen();
  expect(screen.getByText(new RegExp(`Every member of ${NAME} reads`))).toBeOnTheScreen();
  expect(screen.getByText(/The door\./)).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: en["sharedDrafts.edit"] })).toBeNull();
  expect(screen.queryByRole("button", { name: en["sharedDrafts.delete"] })).toBeNull();
});

it("lists the drafts, and offers a new one to whoever may write", async () => {
  await open(LIST, { role: "member", draft: saved("Dawn", 3, null) });
  expect(await screen.findByText("Dawn")).toBeOnTheScreen();
  // Somebody who left or hides, so without a name.
  expect(screen.getByText(/^Last saved Jan/)).toBeOnTheScreen();
  expect(screen.queryByRole("link", { name: en["sharedDrafts.new"] })).toBeNull();
});

it("saves another text over the photos that the hub holds, and uploads and lists none again", async () => {
  const opened = await open(FORM, { draft: saved("Dawn", 3, MIRA, 1) });
  await waitFor(async () => expect(await text()).toHaveProp("value", "Dawn"));
  await write("Dusk");
  await press(en["sharedDrafts.save"]);
  await waitFor(() => expect(opened.drafts.get(DRAFT)?.version).toBe(4));
  expect(sent(opened)).toEqual([`PUT ${AT}/${DRAFT} replaces 3 list list-3`]);
  expect(sent(opened, "POST /v1/uploads")).toEqual([]);

  // With other photos the list of before does not fit.
  await press(en["sharedDrafts.edit"], "link");
  await press("Remove photo 1");
  await press(en["sharedDrafts.save"]);
  await waitFor(() => expect(opened.drafts.get(DRAFT)?.version).toBe(5));
  expect(sent(opened).at(-1)).toBe(`PUT ${AT}/${DRAFT} replaces 4 list null`);
});

it("posts a draft in the voice of the organisation, and the draft is gone", async () => {
  const opened = await open(FORM, { draft: saved("Dawn", 3) });
  await waitFor(async () => expect(await text()).toHaveProp("value", "Dawn"));
  await press(POST_AS);
  expect(await screen.findByText("page of the organisation")).toBeOnTheScreen();
  expect(opened.memory.world.posts.get(NORTH)?.[0]).toMatchObject({
    ...{ parts: [{ text: "Dawn" }], language: "fr" },
  });
  expect(opened.drafts.size).toBe(0);
  expect(opened.forms.getSnapshot()).toBe("none");
});

it("says why this device cannot post the draft, and saves it all the same", async () => {
  const opened = await open(NEW, { held: [] });
  expect(await screen.findByTestId("cannot-post")).toHaveTextContent(
    new RegExp(`^${en["sharedDrafts.cannotPost"]} \\S`),
  );
  expect(screen.queryByRole("button", { name: POST_AS })).toBeNull();
  // Nor can it list photos for the organisation.
  expect(screen.getByTestId("no-photos")).toBeOnTheScreen();
  expect(screen.queryByTestId("compose-add-photos")).toBeNull();
  expect(screen.queryByTestId("compose-add-recording")).toBeNull();
  expect(screen.getByText(en["sharedDrafts.emptyText"])).toBeOnTheScreen();
  await write("Dusk");
  await press(en["sharedDrafts.save"]);
  expect(await screen.findByTestId("shared-draft-page")).toBeOnTheScreen();
  // It cannot tell the language of the organisation, and says nothing of its own.
  expect([...opened.drafts.values()]).toMatchObject([{ shows: { language: null } }]);
});

describe("when somebody else saved the draft meanwhile", () => {
  /** The person wrote "Dusk" over version 3, and Mira saved version 4 before they press `how`. */
  const meanwhile = async (how: string) => {
    const opened = await open(FORM, { draft: saved("Dawn", 3) });
    await waitFor(async () => expect(await text()).toHaveProp("value", "Dawn"));
    await write("Dusk");
    opened.drafts.set(DRAFT, saved("Noon", 4));
    await press(how);
    expect(await screen.findByTestId("draft-theirs")).toHaveTextContent(/Noon/);
    expect(await text()).toHaveProp("value", "Dusk");
    expect(screen.getByRole("button", { name: en["sharedDrafts.save"] })).toBeDisabled();
    return opened;
  };

  it.each([en["sharedDrafts.save"], POST_AS])("changes nothing at the hub by %s", async (how) => {
    const opened = await meanwhile(how);
    expect(opened.drafts.get(DRAFT)?.shows).toEqual(saved("Noon", 4).shows);
    expect(opened.memory.world.posts.get(NORTH)).toHaveLength(1);
  });

  it("takes theirs, and leaves the own text on the page", async () => {
    await meanwhile(en["sharedDrafts.save"]);
    await press(en["sharedDrafts.takeTheirs"]);
    await waitFor(async () => expect(await text()).toHaveProp("value", "Noon"));
    expect(screen.getByTestId("draft-left")).toHaveTextContent(/Dusk/);
    expect(screen.queryByTestId("draft-theirs")).toBeNull();
  });

  it("asks before their version takes the own photos and descriptions away", async () => {
    const opened = await open(FORM, { draft: saved("Dawn", 3, MIRA, 1) });
    await waitFor(async () => expect(await text()).toHaveProp("value", "Dawn"));
    await fireEvent.changeText(await screen.findByDisplayValue("The door."), "The red door.");
    opened.drafts.set(DRAFT, saved("Noon", 4, MIRA, 1));
    await press(en["sharedDrafts.save"]);
    await press(en["sharedDrafts.takeTheirs"]);
    expect(await text()).toHaveProp("value", "Dawn");
    expect(screen.getByText(en["sharedDrafts.takeConfirm"])).toBeOnTheScreen();
    await press(en["sharedDrafts.takeTheirs"]);
    await waitFor(async () => expect(await text()).toHaveProp("value", "Noon"));
    expect(await screen.findByDisplayValue("The door.")).toBeOnTheScreen();
  });

  it("keeps the own version after a question, and leaves their text on the page once saved", async () => {
    const opened = await meanwhile(en["sharedDrafts.save"]);
    const asked = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    await press(en["sharedDrafts.keepMine"]);
    expect(screen.getByText(en["sharedDrafts.keepConfirm"])).toBeOnTheScreen();
    await press(en["sharedDrafts.keepMine"]);
    await press(en["sharedDrafts.save"]);
    await waitFor(() => expect(opened.drafts.get(DRAFT)?.version).toBe(5));
    expect(opened.drafts.get(DRAFT)?.shows.parts).toMatchObject([{ text: "Dusk" }]);
    await waitFor(() => expect(opened.forms.getSnapshot()).toBe("none"));
    expect(await text()).toHaveProp("value", "Dusk");
    expect(screen.getByTestId("draft-left")).toHaveTextContent(/Noon/);
    // A saved draft goes to its page, which would ask here whether to lose the text.
    expect(asked).not.toHaveBeenCalled();
  });

  it("asks again after a second version, also when the form opens again", async () => {
    const opened = await meanwhile(en["sharedDrafts.save"]);
    await press(en["sharedDrafts.keepMine"]);
    await press(en["sharedDrafts.keepMine"]);
    opened.drafts.set(DRAFT, saved("Midnight", 5));
    await press(en["sharedDrafts.save"]);
    expect(await screen.findByText("Midnight")).toBeOnTheScreen();
    expect(opened.drafts.get(DRAFT)?.version).toBe(5);
  });
});

it("shows what the hub has of a new draft whose first save got no answer, and goes on", async () => {
  const opened = await open(NEW);
  await write("Dawn");
  opened.memory.publishSteps({ kind: "stored_then_lost" });
  await press(en["sharedDrafts.save"]);
  await press(en["compose.stop"]);
  await write("Dusk");
  await press(en["sharedDrafts.save"]);
  expect(await screen.findByTestId("draft-theirs")).toHaveTextContent(/Dawn/);
  expect(screen.getByText(en["sharedDrafts.changedOwn"])).toBeOnTheScreen();
  await press(en["sharedDrafts.keepMine"]);
  await press(en["sharedDrafts.keepMine"]);
  await press(en["sharedDrafts.save"]);
  await waitFor(() =>
    expect([...opened.drafts.values()]).toMatchObject([
      { version: 2, shows: { parts: [{ text: "Dusk" }] } },
    ]),
  );
});

it("posts a draft once, also when the answer is lost", async () => {
  const opened = await open(FORM, { draft: saved("Dawn", 3) });
  await waitFor(async () => expect(await text()).toHaveProp("value", "Dawn"));
  opened.memory.publishSteps({ kind: "stored_then_lost" });
  await press(POST_AS);
  await press(en["compose.tryNow"]);
  expect(await screen.findByText("page of the organisation")).toBeOnTheScreen();
  expect(opened.memory.world.posts.get(NORTH)).toHaveLength(2);
  expect(opened.drafts.size).toBe(0);
});

it("says before a save which photos did not load, and loads them for whoever comes back", async () => {
  const images = new Map<string, ImageRead>([["lake", { kind: "failed", failure: "unreachable" }]]);
  const opened = await open(FORM, { draft: saved("Dawn", 3, MIRA, 2), images });
  expect(await screen.findByTestId("draft-missing")).toHaveTextContent(/A photo .* for everyone/);
  expect(screen.getAllByLabelText(/^Description of/)).toHaveLength(1);
  // It does not say that the form holds what everybody reads.
  expect(screen.queryByText(en["sharedDrafts.saved"])).toBeNull();
  images.delete("lake");
  await act(async () => router.replace(organisationDraftHref(NORTH, DRAFT)));
  await press(en["sharedDrafts.edit"], "link");
  await waitFor(() => expect(screen.getAllByLabelText(/^Description of/)).toHaveLength(2));
  expect(screen.queryByTestId("draft-missing")).toBeNull();
  expect(opened.forms.getSnapshot()).toBe("none");
});

it("says so until the draft is saved without them, also after another pick", async () => {
  const images = new Map<string, ImageRead>([["lake", { kind: "failed", failure: "missing" }]]);
  const opened = await open(FORM, { draft: saved("Dawn", 3, MIRA, 2), images });
  await screen.findByTestId("draft-missing");
  await press(en["compose.addMorePhotos"]);
  expect(screen.getByTestId("draft-missing")).toBeOnTheScreen();
  await press(en["sharedDrafts.save"]);
  await waitFor(() => expect(opened.drafts.get(DRAFT)?.version).toBe(4));
  await press(en["sharedDrafts.edit"], "link");
  expect(await text()).toHaveProp("value", "Dawn");
  expect(screen.queryByTestId("draft-missing")).toBeNull();
});

/** The draft as the app reads it from these answers of the hub, one after the other. */
async function readFrom(
  answers: readonly { readonly files: readonly object[]; readonly [more: string]: unknown }[],
  verify: SharedFiles["verify"] = async () => "altered",
) {
  const photos = ["door", "lake"].map((original) => ({ original, aspect_ratio: 1, alt_text: "" }));
  const recording = { kind: "sound", original: "bells", duration_ms: 900, title: "Bells" };
  const words = { text: "", language: null, paid_partnership: false };
  const content = { ...words, photos, recording, manifest: "list" };
  const saved = { id: DRAFT, version: 1, saved_by: null, saved_at: 1, ends_at: 2 };
  const queue = answers.map((answer) => ({ ok: true, data: { ...saved, content, ...answer } }));
  const hub = { get: async () => queue.shift() } as unknown as ApiClient;
  const addresses = async () => ({ ok: true, value: async () => [] }) as const;
  const answer = await sharedDraftsApi(hub, { addresses, verify }).read(NORTH, DRAFT);
  if (!answer.ok) throw new Error("the draft does not read");
  return answer.value;
}
const fileOf = (original: string, locations: readonly object[] = [], removed = false) =>
  ({ original, size: 1, media_type: "image/jpeg", locations, removed }) as const;

it("finds the photos of a draft at their provider, also once the hub lost the first", async () => {
  const at = { provider_id: "b".repeat(64), base_url: "https://b.example" };
  const shown = await readFrom([{ files: [fileOf("door"), fileOf("lake", [at])] }]);
  expect(shown.shows.held?.provider).toBe(at.provider_id);
  // A hub without storage names no file, and the form still says which photos are missing.
  expect((await readFrom([{ files: [] }])).shows.held?.blocks).toHaveLength(2);
});

it("plays the sound of a draft, and gives it to a form, only once it verified", async () => {
  const files = [fileOf("bells")];
  const playback = { derivation: { delisted: [] } };
  const verify = jest.fn<ReturnType<SharedFiles["verify"]>, Parameters<SharedFiles["verify"]>>();
  const again = async (answer: Parameters<typeof readFrom>[0][number], verified = true) => {
    verify.mockResolvedValue(verified ? async () => PLAYS : "altered");
    const { parts, held } = (await readFrom([{ files, playback }, answer], verify)).shows;
    const open = parts[0]?.kind === "recording" ? parts[0].recording.open : "";
    if (typeof open === "string" || !("read" in open)) throw new Error("nothing to play");
    const lists = held?.blocks.some(({ recordingOriginal }) => recordingOriginal === "bells");
    return { lists, read: await open.read(new AbortController().signal, NO_WAY) };
  };
  expect(await again({ files, playback })).toEqual({ lists: true, read: PLAYS });
  expect(verify.mock.calls[0]).toEqual([NORTH, { original: "bells", isSound: true }, playback]);
  const failed = (failure: string) => ({ kind: "failed", failure });
  expect(await again({ files, playback }, false)).toEqual({
    lists: false,
    read: failed("altered"),
  });
  // What the hub says as the person presses play counts.
  const gone = failed("removed");
  expect((await again({ files: [fileOf("bells", [], true)], playback })).read).toEqual(gone);
  const delisted = { derivation: { delisted: ["piece"] } };
  expect((await again({ files, playback: delisted })).read).toEqual(gone);
  const { parts, held } = (await readFrom([{ files, playback: delisted }], verify)).shows;
  expect(parts[0]).toMatchObject({ recording: { removed: true } });
  expect(held?.blocks.some(({ recordingOriginal }) => recordingOriginal === "bells")).toBe(false);
  const content = { photos: [], recording: null, text: "Dusk" };
  expect((await again({ files, playback, content })).read).toEqual(gone);
  // Another try helps neither without the poster nor without a list that the hub takes.
  const film = { ...content, recording: { kind: "video", original: "bells", poster: "still" } };
  const still = fileOf("still", [], true);
  const read = { files: [...files, still], playback: null, content: film };
  expect((await again(read)).read).toEqual(gone);
  expect((await again({ files: [], playback: null })).read).toEqual(failed("missing"));
});

it("keeps what the person wrote of a draft that somebody deleted, and makes it a new one", async () => {
  const opened = await open(FORM, { draft: saved("Dawn", 3) });
  await waitFor(async () => expect(await text()).toHaveProp("value", "Dawn"));
  await write("Dusk");
  opened.drafts.delete(DRAFT);
  await press(en["sharedDrafts.save"]);
  expect(await screen.findByTestId("draft-gone")).toBeOnTheScreen();
  expect(await text()).toHaveProp("value", "Dusk");
  await press(en["sharedDrafts.asNew"]);
  await press(en["sharedDrafts.save"]);
  expect(await screen.findByTestId("shared-draft-page")).toBeOnTheScreen();
  const [[id, stored] = []] = [...opened.drafts];
  expect(id).not.toBe(DRAFT);
  expect(stored).toMatchObject({ version: 1, shows: { parts: [{ text: "Dusk" }] } });
});

it("leads from the list back to words that only this device has, also of a deleted draft", async () => {
  const opened = await open(LIST, { draft: saved("Dawn", 3) });
  const form = opened.forms.of(`shared/${NORTH}/${DRAFT}`, { sharedBy: NORTH });
  await act(async () => form.setText("Dusk"));
  opened.drafts.delete(DRAFT);
  await act(async () => {});
  expect(await screen.findByText(en["sharedDrafts.unsaved"])).toBeOnTheScreen();
  await press(en["sharedDrafts.goOnNamed"].replace("{text}", inSentence("Dusk")), "link");
  expect(await text()).toHaveProp("value", "Dusk");
});

it("deletes a draft after a question that names who saved it, but not a newer version", async () => {
  const opened = await open(PAGE, { draft: saved("Dawn", 3) });
  await press(en["sharedDrafts.delete"]);
  expect(screen.getByText(/Mira North.* saved this draft last\. Delete/)).toBeOnTheScreen();
  opened.drafts.set(DRAFT, saved("Noon", 4));
  await press(en["sharedDrafts.delete"]);
  expect(await screen.findByText("Noon")).toBeOnTheScreen();
  expect(opened.drafts.size).toBe(1);
  await press(en["sharedDrafts.delete"]);
  await press(en["sharedDrafts.delete"]);
  expect(await screen.findByText(en["sharedDrafts.none"])).toBeOnTheScreen();
});

it("uploads the photos anew once the hub lost one, without a word of somebody else", async () => {
  const opened = await open(FORM, { draft: saved("Dawn", 3, MIRA, 1) });
  await waitFor(async () => expect(await text()).toHaveProp("value", "Dawn"));
  await write("Dusk");
  opened.memory.publishSteps({ kind: "refused", code: "draft_photos_missing" });
  await press(en["sharedDrafts.save"]);
  expect(await screen.findByText(en["organisations.error.draftPhotos"])).toBeOnTheScreen();
  expect(screen.queryByTestId("draft-theirs")).toBeNull();
  await press(en["sharedDrafts.save"]);
  await waitFor(() => expect(opened.drafts.get(DRAFT)?.version).toBe(4));
  expect(sent(opened).at(-1)).toBe(`PUT ${AT}/${DRAFT} replaces 3 list null`);
});

it("opens no form for a member who may not write", async () => {
  await open(FORM, { role: "member", draft: saved("Dawn", 3) });
  expect(await screen.findByText(en["organisations.error.role"])).toBeOnTheScreen();
  expect(screen.queryByTestId("compose-text")).toBeNull();
});

it("saves another text beside a video that somebody else added, and posts it once the person ticks", async () => {
  const opened = await open(FORM, { draft: filmed(3) });
  expect(await screen.findByTestId("compose-recording-words")).toHaveProp("value", "A boat.");
  await write("Dusk");
  // Whoever changes the text says nothing about the file.
  expect(screen.getByTestId("ticks-to-post")).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: POST_AS })).toBeDisabled();
  await press(en["sharedDrafts.save"]);
  await waitFor(() => expect(opened.drafts.get(DRAFT)?.version).toBe(4));
  expect(sent(opened)).toEqual([`PUT ${AT}/${DRAFT} replaces 3 list list-3`]);
  expect(sent(opened, "POST /v1/uploads")).toEqual([]);

  await press(en["sharedDrafts.edit"], "link");
  await fireEvent.press(await screen.findByTestId("compose-recording-rights"));
  await press(POST_AS);
  expect(await screen.findByText("page of the organisation")).toBeOnTheScreen();
  expect(opened.memory.world.posts.get(NORTH)?.[0]).toMatchObject({
    parts: [{ kind: "recording", recording: { original: "film" } }, { text: "Dusk" }],
  });
});

it("saves a sound whose cover a moderator took down with a list of the files that stay", async () => {
  const cover = { cover: "tower", cover_alt_text: "A tower." };
  const recording = { kind: "sound", original: "bells", duration_ms: 900, title: "Bells" };
  const words = { text: "Dawn", language: null, paid_partnership: false, photos: [] };
  const content = { ...words, recording: { ...recording, ...cover }, manifest: "list-1" };
  const at = { provider_id: "b".repeat(64), base_url: "https://b.example" };
  const files = [fileOf("bells", [at]), fileOf("tower", [], true)];
  const answer = { files, playback: { derivation: { delisted: [] } }, content };
  const opened = await open(FORM, {
    draft: await readFrom([answer], async () => async () => PLAYS),
  });
  expect(await screen.findByTestId("compose-recording-words")).toHaveProp("value", "Bells");
  await write("Dusk");
  await press(en["sharedDrafts.save"]);
  // The hub refuses the old list, which names the cover too.
  await waitFor(() => expect(sent(opened)).toEqual([`PUT ${AT}/${DRAFT} replaces 1 list null`]));
});

it("takes over no video that this device could not verify, and says what a save loses", async () => {
  await open(FORM, { draft: filmed(3, true) });
  expect(await screen.findByTestId("draft-missing")).toHaveTextContent(
    /^The video or the sound .* gone for everyone/,
  );
  expect(screen.queryByTestId("compose-recording")).toBeNull();
});

it.each([
  ["words", "A red boat.", filmed(4)],
  ["picture", "A boat.", filmed(4, false, "another-poster")],
])("asks before the other version takes away the %s of a video", async (_, words, theirs) => {
  const opened = await open(FORM, { draft: filmed(3) });
  await fireEvent.changeText(await screen.findByTestId("compose-recording-words"), words);
  await write("Dusk");
  opened.drafts.set(DRAFT, theirs);
  await press(en["sharedDrafts.save"]);
  await screen.findByTestId("draft-theirs");
  await press(en["sharedDrafts.takeTheirs"]);
  expect(screen.getByText(en["sharedDrafts.takeConfirm"])).toBeOnTheScreen();
});

it("uploads a sound that the person adds, and the list names it", async () => {
  const opened = await open(NEW);
  await press(en["compose.recording.add"]);
  await fireEvent.changeText(await screen.findByTestId("compose-recording-words"), "The sea");
  // It goes to the other members, so the person says first that it may.
  expect(await screen.findByText(en["compose.blocked.rights"])).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: en["sharedDrafts.save"] })).toBeDisabled();
  await fireEvent.press(screen.getByTestId("compose-recording-rights"));
  await press(en["sharedDrafts.save"]);
  expect(await screen.findByTestId("shared-draft-page")).toBeOnTheScreen();
  expect(sent(opened, "POST /v1/uploads")).toEqual(["POST /v1/uploads sea"]);
  await act(async () => router.replace(organisationDraftsHref(NORTH)));
  expect(await screen.findByText(/A sound recording\./)).toBeOnTheScreen();
});

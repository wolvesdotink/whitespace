// The picture of a page: that a screen asks for each once and keeps none, and
// what whoever edits the page can do with it.

import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { Stack } from "expo-router";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { EditProfile } from "../app/edit-profile";
import type { Role } from "../organisations/api";
import { OrganisationScreen } from "../organisations/OrganisationScreen";
import { PICTURE_MAX_BYTES } from "../photos/plan";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { PhotoKit } from "../session/controller";
import { type PagePicture, PictureStore } from "../state/pictures";
import { memoryApi, OWN, profileOf, refused } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const NORTH = "1".repeat(32);
const MIRA = "b".repeat(32);
const PICTURE = `01${"ab".repeat(32)}`;
const mira = { ...profileOf(MIRA, "mira", "Mira"), picture: PICTURE };

const settle = () => act(async () => {});
const button = (name: string) => screen.findByRole("button", { name });
/** The pictures and the initials on screen, in order, the header's first. */
const drawn = () =>
  screen
    .queryAllByTestId(/^page-avatar-/, { includeHiddenElements: true })
    .map((avatar) => avatar.props["testID"].replace("page-avatar-", ""));

describe("the pictures of a screen", () => {
  it("asks for one once, however many places show it, and again after the last one left", async () => {
    const reads: { picture: PagePicture; signal: AbortSignal }[] = [];
    const released: string[] = [];
    const store = new PictureStore(async (picture, signal) => {
      const uri = `memory:${reads.push({ picture, signal })}`;
      return { uri, width: 384, height: 384, bytes: 1, release: () => released.push(uri) };
    });
    const picture = { page: MIRA, id: PICTURE };
    const places = [store.want(picture), store.want({ ...picture })];
    await settle();
    expect(store.uriOf(picture)).toBe("memory:1");
    places[0]?.();
    await settle();
    expect(released).toEqual([]);
    // The next screen takes it over in the same moment.
    places[1]?.();
    const next = store.want(picture);
    await settle();
    expect([reads.length, released]).toEqual([1, []]);
    next();
    await settle();
    expect([store.uriOf(picture), released]).toEqual([undefined, ["memory:1"]]);
    store.want(picture);
    await settle();
    expect(store.uriOf(picture)).toBe("memory:2");
    store.want({ ...picture, page: NORTH });
    store.end();
    await settle();
    expect(reads[2]?.signal.aborted).toBe(true);
    expect(released).toEqual(["memory:1", "memory:2", "memory:3"]);
  });

  it.each([
    ["show", undefined, "image"],
    ["leave the initials where one cannot be read", refused({ kind: "unexpected" }), "initials"],
  ])("%s", async (_, answer, shows) => {
    const memory = memoryApi({ profiles: new Map([[MIRA, mira]]) });
    if (answer !== undefined) memory.queue("readPicture", answer);
    await renderScreens(memory.api, {}, "/u/mira");
    await screen.findByRole("heading", { name: "Mira" });
    await settle();
    expect(memory.count(`GET /media/pictures/${MIRA}/${PICTURE}`)).toBe(1);
    expect(drawn()).toEqual([shows]);
  });
});

describe("whoever edits a page", () => {
  /** An organisation in which the own account has `role`, and the photos the person can pick. */
  function north(role: Role, photos: PhotoKit, picture?: string) {
    const members = [{ account: OWN, role }];
    const page = { name: "Studio North", description: "", members, invitations: [] };
    return memoryApi(
      { organisations: new Map([[NORTH, { ...page, ...(picture !== undefined && { picture }) }]]) },
      { photos },
    );
  }
  const open = async (memory: ReturnType<typeof memoryApi>) => {
    await renderScreens(memory.api, {
      index: () => <OrganisationScreen api={memory.api} id={NORTH} />,
    });
    await screen.findByRole("heading", { name: "Studio North" });
  };
  const changes = ({ requests }: ReturnType<typeof memoryApi>) =>
    requests.filter((request) => /^(PUT|DELETE) \/media/.test(request));

  it("sets a square copy as an admin, signs the read of it, and removes it", async () => {
    const photos = memoryPhotos();
    const memory = north("admin", photos.kit);
    await open(memory);
    photos.pick({ name: "logo.png", blob: new Blob([png(900, 600, 1)]) });
    await fireEvent.press(await button(en["picture.choose"]));
    expect(await screen.findByText(en["picture.saved"])).toBeOnTheScreen();
    expect(changes(memory)).toEqual([`PUT /media/pictures/${NORTH} 384x384`]);
    expect(memory.requests.at(-1)).toMatch(new RegExp(`^GET /media/member-pictures/${NORTH}/`));
    // The header, the place where it is changed, and the one member, who has none.
    expect(drawn()).toEqual(["image", "image", "initials"]);
    expect(photos.revoked).toEqual(photos.made);
    await fireEvent.press(await button(en["picture.remove"]));
    expect(await screen.findByText(en["picture.gone"])).toBeOnTheScreen();
    expect(changes(memory).at(-1)).toBe(`DELETE /media/pictures/${NORTH}`);
    expect(drawn()).toEqual(["initials", "initials", "initials"]);
    expect(screen.queryByRole("button", { name: en["picture.remove"] })).toBeNull();
  });

  it("sends a smaller copy where the full one has too many bytes", async () => {
    const photos = memoryPhotos();
    const prepare: PhotoKit["prepare"] = async (source, aspect, side) => {
      const prep = await photos.kit.prepare(source, aspect, side);
      return prep.ok && prep.photo.width === 384
        ? { ok: true, photo: { ...prep.photo, size: PICTURE_MAX_BYTES + 1 } }
        : prep;
    };
    const memory = north("owner", { ...photos.kit, prepare });
    await open(memory);
    photos.pick({ name: "logo.png", blob: new Blob([png(900, 600, 1)]) });
    await fireEvent.press(await button(en["picture.choose"]));
    await screen.findByText(en["picture.saved"]);
    expect(changes(memory)).toEqual([`PUT /media/pictures/${NORTH} 256x256`]);
    expect(photos.revoked).toEqual(photos.made);
  });

  it("hears why a file or the hub does not do, and keeps the picture there is", async () => {
    const photos = memoryPhotos();
    const memory = north("owner", photos.kit, PICTURE);
    await open(memory);
    photos.pick({ name: "notes.txt", blob: new Blob(["A list"]) });
    await fireEvent.press(await button(en["picture.change"]));
    expect(await screen.findByText(/^notes\.txt is not a photo/)).toBeOnTheScreen();
    expect(changes(memory)).toEqual([]);
    memory.queue("setPicture", refused({ kind: "picture", code: "picture_removed" }));
    photos.pick({ name: "logo.png", blob: new Blob([png(900, 600, 1)]) });
    await fireEvent.press(await button(en["picture.change"]));
    expect(await screen.findByText(en["picture.error.removed"])).toBeOnTheScreen();
    expect(screen.queryByText(/^notes\.txt/)).toBeNull();
    expect(drawn()).toEqual(["image", "image", "initials"]);
  });

  it("can press again after a file went away while it was read", async () => {
    const photos = memoryPhotos();
    const pick = jest.fn(photos.kit.pick).mockRejectedValueOnce(new Error("The file is gone."));
    const memory = north("owner", { ...photos.kit, pick });
    await open(memory);
    await fireEvent.press(await button(en["picture.choose"]));
    expect(await screen.findByText(en["problem.unexpected"])).toBeOnTheScreen();
    photos.pick({ name: "logo.png", blob: new Blob([png(900, 600, 1)]) });
    await fireEvent.press(await button(en["picture.choose"]));
    expect(await screen.findByText(en["picture.saved"])).toBeOnTheScreen();
  });

  it("is an owner or an admin of it: an editor sees the picture alone", async () => {
    await open(north("editor", memoryPhotos().kit, PICTURE));
    expect(drawn()).toEqual(["image", "initials"]);
    expect(screen.queryByTestId("picture")).toBeNull();
  });

  it("reads on their profile that a decision removed the last one, until they set another", async () => {
    const photos = memoryPhotos();
    const memory = memoryApi({}, { photos: photos.kit });
    const profile = { ...profileOf(OWN, "quill", "Quill"), held_handles: [], updated_at: 1 };
    const removed_fields = [{ field: "picture" as const, case_id: "c".repeat(32) }];
    memory.queue("readProfile", { ok: true, value: { ...profile, removed_fields } });
    await renderScreens(memory.api, { index: () => <EditProfile api={memory.api} /> });
    const part = within(await screen.findByTestId("picture"));
    expect(part.getByText(en["picture.removed"])).toBeOnTheScreen();
    photos.pick({ name: "me.png", blob: new Blob([png(900, 600, 1)]) });
    await fireEvent.press(await button(en["picture.choose"]));
    expect(await part.findByText(en["picture.hint"])).toBeOnTheScreen();
    expect(changes(memory)).toEqual([`PUT /media/pictures/${OWN} 384x384`]);
  });

  it("sees the new one on their profile, also after they left the form with Cancel", async () => {
    const memory = memoryApi();
    const profile = { ...profileOf(OWN, "quill", "Quill"), held_handles: [], updated_at: 1 };
    const next = `01${"cd".repeat(32)}`;
    // The profile, the form, and the profile again.
    for (const picture of [PICTURE, PICTURE, next]) {
      const value = { ...profile, removed_fields: [], picture };
      memory.queue("readProfile", { ok: true, value });
    }
    await renderScreens(memory.api, {
      _layout: () => <Stack />,
      index: () => <OwnProfileScreen api={memory.api} />,
      "edit-profile": () => <EditProfile api={memory.api} />,
    });
    await fireEvent.press(await button(en["ownProfile.edit"]));
    await screen.findByTestId("picture");
    await fireEvent.press(await button(en["common.cancel"]));
    await button(en["ownProfile.edit"]);
    await settle();
    expect(memory.requests.filter((request) => request.includes("pictures/")).at(-1)).toBe(
      `GET /media/member-pictures/${OWN}/${next}`,
    );
    expect(drawn()).toEqual(["image"]);
  });
});

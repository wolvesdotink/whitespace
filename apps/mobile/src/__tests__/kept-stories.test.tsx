// The page of the stories this device keeps: the choice, the copies, what a
// person saves of one, and what they delete.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { ExportFile } from "../session/accountExport";
import { storesFor } from "../state/accountStores";
import { KeptStoriesScreen } from "../stories/KeptStories";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const AT = Date.UTC(2026, 11, 23, 12) / 1000;
const story = {
  at: AT,
  language: "en",
  paidPartnership: true,
};
const PHOTO = Uint8Array.of(1, 2, 3);

const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const sure = async (name: string) =>
  fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name }));

/** The page with a text and, newer, a photo that this device keeps. */
async function open(options: Parameters<typeof memoryApi>[1] = {}) {
  const { api } = memoryApi({}, options);
  const { archive } = storesFor(api);
  await archive.turn(true);
  await archive.keep({ ...story, id: "a", text: "Fog.", photo: null }, async () => PHOTO);
  const words = { place: "top", text: "Up here." } as const;
  const photo = { size: 3, mediaType: "image/jpeg", altText: "A hill.", words };
  await archive.keep({ ...story, id: "b", text: "", photo }, async () => PHOTO);
  await renderScreens(api, { index: () => <KeptStoriesScreen api={api} /> }, "/");
  await screen.findAllByTestId("kept-story");
  return archive;
}

it("shows each copy as it was published, newest first, and keeps them when the person turns it off", async () => {
  const release = jest.fn();
  const image = { uri: "memory:b", width: 9, height: 16, bytes: 3, release };
  const archive = await open({ decodeImage: async (bytes) => (bytes.length === 3 ? image : null) });
  const [newer, older] = screen.getAllByTestId("kept-story");
  if (newer === undefined || older === undefined) throw new Error("two copies");
  expect(within(newer).getByText("Up here.")).toBeOnTheScreen();
  expect(await within(newer).findByLabelText(/A hill\./)).toBeOnTheScreen();
  expect(within(older).getByText("Fog.")).toBeOnTheScreen();
  expect(within(older).getByText(en["advertising.label"])).toBeOnTheScreen();
  await press(en["keptStories.off"]);
  await waitFor(() =>
    expect(screen.getByTestId("keeping-now")).toHaveTextContent(en["keptStories.nowOff"]),
  );
  expect(screen.getAllByTestId("kept-story")).toHaveLength(2);
  expect(archive.getSnapshot()).toMatchObject({ on: false });
});

it("hands over the photo and the texts of a copy as files, and says when that fails", async () => {
  const files: ExportFile[] = [];
  const saveFile = async (file: ExportFile) => files.push(file);
  await open({ saveFile });
  await press(en["keptStories.savePhoto"]);
  await waitFor(() => expect(files).toHaveLength(1));
  const [text] = screen.getAllByRole("button", { name: en["keptStories.saveText"] });
  if (text === undefined) throw new Error("no text to save");
  await fireEvent.press(text);
  await waitFor(() => expect(files).toHaveLength(2));
  expect(files).toEqual([
    { name: "whitespace-story-2026-12-23.jpg", mediaType: "image/jpeg", bytes: PHOTO },
    {
      name: "whitespace-story-2026-12-23.txt",
      mediaType: "text/plain",
      bytes: new TextEncoder().encode("Up here.\n\nA hill.\n"),
    },
  ]);
  files.push = () => {
    throw new Error("no room");
  };
  await fireEvent.press(text);
  expect(await screen.findByText(en["problem.storage"])).toBeOnTheScreen();
});

it("hands over a video as a file, and leaves it on the disk until somebody asks for it", async () => {
  const files: ExportFile[] = [];
  const { api } = memoryApi({}, { saveFile: async (file) => files.push(file) });
  const { archive } = storesFor(api);
  await archive.turn(true);
  const FILM = Uint8Array.of(4, 5, 6, 7);
  const photo = { size: 3, mediaType: "image/jpeg", altText: "The tide.", words: null };
  const video = { contentId: "f1", size: 4, durationMillis: 5000, width: 9, height: 16 };
  await archive.keep({ ...story, id: "v", text: "", photo, video }, async (part) =>
    part === "video" ? FILM : PHOTO,
  );
  const read = jest.spyOn(archive, "video");
  await renderScreens(api, { index: () => <KeptStoriesScreen api={api} /> }, "/");
  await screen.findByRole("button", { name: en["keptStories.saveVideo"] });
  expect(read).not.toHaveBeenCalled();
  await press(en["keptStories.saveVideo"]);
  await waitFor(() => expect(files).toHaveLength(1));
  expect(files).toEqual([
    { name: "whitespace-story-2026-12-23.mp4", mediaType: "video/mp4", bytes: FILM },
  ]);
  expect(screen.queryByRole("button", { name: en["keptStories.savePhoto"] })).toBeNull();
});

it("deletes one copy, or all of them, after a question", async () => {
  const archive = await open();
  const [newer] = screen.getAllByRole("button", { name: en["keptStories.delete"] });
  if (newer === undefined) throw new Error("no copy");
  await fireEvent.press(newer);
  expect(archive.getSnapshot()).toMatchObject({ stories: [{ id: "b" }, { id: "a" }] });
  await sure(en["keptStories.delete"]);
  await waitFor(() => expect(screen.getAllByTestId("kept-story")).toHaveLength(1));
  expect(screen.getByText("Fog.")).toBeOnTheScreen();
  await press(en["keptStories.deleteAll"]);
  await sure(en["keptStories.deleteAll"]);
  expect(await screen.findByTestId("kept-none")).toBeOnTheScreen();
  expect(archive.getSnapshot()).toMatchObject({ on: true, stories: [] });
});

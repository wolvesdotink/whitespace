// When the account's devices tell of something new: the choice, and the hour,
// which the hub holds in UTC and the person reads by the clock of the device.
// And whether they tell of messages, a choice of its own, and the quiet hours.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { NewsScreen } from "../push/NewsScreen";
import { memoryApi, refused } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

const en = MESSAGES.en;
const at = (hour: number) => new Date(2027, 0, 31, hour);
const time = (hour: number) =>
  new Intl.DateTimeFormat("en", { timeStyle: "short" }).format(at(hour));
const choice = (name: string, selected: boolean) => screen.findByRole("button", { name, selected });
/** Without what a screen reader is told. */
const page = () => within(screen.getByTestId("news"));
const comesAt = (hour: number) => en["news.hour"].replace("{time}", time(hour));

beforeEach(() => {
  jest.spyOn(Date, "now").mockReturnValue(at(12).getTime());
});

it("says first that this device shows no notifications, and claims none for it", async () => {
  const memory = memoryApi();
  await renderScreens(memory.api, { index: () => <NewsScreen api={memory.api} /> }, "/");
  await fireEvent.press(await choice(en["news.daily"], false));
  await page().findByText(en["news.dailyNow"]);
  const said = [
    en["push.unsupported"],
    en["news.question"],
    "Devices with notifications on tell you",
  ];
  expect(screen.getByTestId("news")).toHaveTextContent(
    new RegExp(said.join(".*").replace(/\?/g, "\\?")),
  );
});

it("starts with no news, and saves a daily hour in UTC that it shows by the clock of the device", async () => {
  const memory = memoryApi();
  await renderScreens(memory.api, { index: () => <NewsScreen api={memory.api} /> }, "/");
  await choice(en["news.off"], true);
  expect(screen.queryByText(en["news.clocks"])).toBeNull();

  await fireEvent.press(await choice(en["news.daily"], false));
  expect(await page().findByText(comesAt(18))).toBeOnTheScreen();
  const chosen = (hour: number) =>
    `PUT /notifications/push/news {"when":"daily","hour":${at(hour).getUTCHours()}}`;
  expect(memory.requests).toEqual([chosen(18)]);

  memory.queue("chooseNews", refused({ kind: "unreachable" }));
  await fireEvent.press(screen.getByRole("button", { name: en["news.changeHour"] }));
  await fireEvent.press(screen.getByRole("button", { name: time(7) }));
  const again = await screen.findByRole("button", { name: en["common.tryAgain"] });
  expect(page().getByText(comesAt(18))).toBeOnTheScreen();
  await fireEvent.press(again);
  expect(await page().findByText(comesAt(7))).toBeOnTheScreen();
  expect(memory.requests).toEqual([chosen(18), chosen(7), chosen(7)]);

  await fireEvent.press(await choice(en["news.off"], false));
  await choice(en["news.off"], true);
  expect(screen.queryByText(en["news.clocks"])).toBeNull();
});

it("starts with no push for messages, and turns it on without news", async () => {
  const memory = memoryApi();
  await renderScreens(memory.api, { index: () => <NewsScreen api={memory.api} /> }, "/");
  await choice(en["messagePush.off"], true);
  await fireEvent.press(await choice(en["messagePush.on"], false));
  await choice(en["messagePush.on"], true);
  expect(page().getByText(en["messagePush.onNow"])).toBeOnTheScreen();
  await choice(en["news.off"], true);
  expect(memory.requests).toEqual(['PUT /notifications/push/messages {"on":true}']);
});

it("starts without quiet hours, turns them on from 22 to 7 in one press, and changes each hour", async () => {
  const memory = memoryApi();
  await renderScreens(memory.api, { index: () => <NewsScreen api={memory.api} /> }, "/");
  await choice(en["quietHours.off"], true);
  expect(page().getByText(en["quietHours.warnings"])).toBeOnTheScreen();
  const from = (hour: number) => en["quietHours.from"].replace("{time}", time(hour));
  const to = (hour: number) => en["quietHours.to"].replace("{time}", time(hour));
  const chosen = (start: number, end: number) => {
    const [fromUtc, toUtc] = [at(start).getUTCHours(), at(end).getUTCHours()];
    return `PUT /notifications/push/quiet-hours {"when":"daily","from":${fromUtc},"to":${toUtc}}`;
  };

  await fireEvent.press(await choice(en["quietHours.on"], false));
  expect(await page().findByText(from(22))).toBeOnTheScreen();
  expect(page().getByText(to(7))).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["quietHours.changeFrom"] }));
  // They cannot begin in the hour in which they end.
  const hours = within(screen.getByTestId("quiet-hours-from"));
  expect(hours.queryByRole("button", { name: time(7) })).toBeNull();
  await fireEvent.press(hours.getByRole("button", { name: time(19) }));
  expect(await page().findByText(from(19))).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["quietHours.changeTo"] }));
  const ends = within(screen.getByTestId("quiet-hours-to"));
  await fireEvent.press(ends.getByRole("button", { name: time(6) }));
  expect(await page().findByText(to(6))).toBeOnTheScreen();
  expect(memory.requests).toEqual([chosen(22, 7), chosen(19, 7), chosen(19, 6)]);

  await fireEvent.press(await choice(en["quietHours.off"], false));
  await choice(en["quietHours.off"], true);
  expect(page().queryByText(from(19))).toBeNull();
});

it("changes one of the quiet hours at a time, and offers no second try of an hour that the other one took", async () => {
  const memory = memoryApi();
  const [from, to] = [at(22).getUTCHours(), at(7).getUTCHours()];
  await memory.api.chooseQuietHours({ when: "daily", from, to });
  await renderScreens(memory.api, { index: () => <NewsScreen api={memory.api} /> }, "/");
  const pick = async (change: string, testID: string, hour: number) => {
    await fireEvent.press(await screen.findByRole("button", { name: change }));
    const hours = within(screen.getByTestId(testID));
    await fireEvent.press(hours.getByRole("button", { name: time(hour) }));
  };
  let end = (_: ReturnType<typeof refused>) => {};
  memory.queue("chooseQuietHours", new Promise((resolve) => (end = resolve)));
  await pick(en["quietHours.changeFrom"], "quiet-hours-from", 19);
  expect(screen.queryByRole("button", { name: en["quietHours.changeTo"] })).toBeNull();
  await act(async () => end(refused({ kind: "unreachable" })));
  expect(await page().findByText(en["common.tryAgain"])).toBeOnTheScreen();
  await pick(en["quietHours.changeTo"], "quiet-hours-to", 19);
  await page().findByText(en["quietHours.to"].replace("{time}", time(19)));
  expect(page().queryByText(en["common.tryAgain"])).toBeNull();
});

it("says that a daily hour in the quiet hours comes when they end", async () => {
  const memory = memoryApi();
  await memory.api.chooseNews({ when: "daily", hour: 3 });
  await memory.api.chooseQuietHours({ when: "daily", from: 22, to: 4 });
  await renderScreens(memory.api, { index: () => <NewsScreen api={memory.api} /> }, "/");
  expect(await page().findByText(en["quietHours.dailyInside"])).toBeOnTheScreen();
  await memory.api.chooseNews({ when: "daily", hour: 4 });
  await renderScreens(memory.api, { index: () => <NewsScreen api={memory.api} /> }, "/");
  await page().findByText(en["quietHours.clocks"]);
  expect(page().queryByText(en["quietHours.dailyInside"])).toBeNull();
});

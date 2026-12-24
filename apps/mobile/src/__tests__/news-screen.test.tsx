// When the account's devices tell of something new: the choice, and the hour,
// which the hub holds in UTC and the person reads by the clock of the device.
// And whether they tell of messages, a choice of its own.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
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

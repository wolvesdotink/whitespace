// How good photos and videos look: the choice, where it is kept, and what it
// becomes on a system that spares data.

import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen } from "expo-router/testing-library";
import { QualityScreen } from "../account/Quality";
import { storesFor } from "../state/accountStores";
import { storedQuality } from "../state/quality";
import { systemSavesData } from "../state/savesData";
import { memoryApi, OWN } from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../state/savesData", () => ({ systemSavesData: jest.fn() }));
const en = MESSAGES.en;
const choice = (id: keyof typeof en, selected: boolean) =>
  screen.getByRole("button", { name: en[id], selected });

it("keeps the choice on this device for this account, and asks the hub nothing", async () => {
  jest.mocked(systemSavesData).mockReturnValue(true);
  const storage = memoryStorage();
  const { api, requests } = memoryApi({}, { storage });
  await renderScreens(api, { index: () => <QualityScreen api={api} /> }, "/");
  const { quality } = storesFor(api).images;
  // The system's wish counts until the person has one.
  choice("quality.automatic", true);
  expect(screen.getByText(en["quality.systemSaves"])).toBeOnTheScreen();
  expect(quality.inForce()).toBe("sparing");

  await fireEvent.press(choice("quality.best", false));
  choice("quality.best", true);
  expect(screen.getByText(en["quality.bestMeans"])).toBeOnTheScreen();
  expect(screen.queryByText(en["quality.systemSaves"])).toBeNull();
  expect(quality.inForce()).toBe("best");
  expect(requests).toEqual([]);
  expect(storedQuality(storage).of(OWN).read()).toBe("best");
  expect(storedQuality(storage).of("f".repeat(32)).read()).toBeNull();
});

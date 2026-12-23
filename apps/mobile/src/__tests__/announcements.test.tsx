// The region that reads out what an action did. On iOS, which has no live
// regions, each announcement is spoken directly, also when it repeats the
// sentence before it.

import { act, render } from "@testing-library/react-native";
import { MESSAGES } from "@whitespace/i18n";
import { IntlProvider } from "react-intl";
import { AccessibilityInfo, Platform } from "react-native";
import { Announcements } from "../components/Announcements";
import { storesFor } from "../state/accountStores";
import { memoryApi } from "../testing/memoryApi";

it("speaks the same sentence twice on iOS when it is said twice", async () => {
  expect(Platform.OS).toBe("ios");
  const spoken = jest
    .spyOn(AccessibilityInfo, "announceForAccessibilityWithOptions")
    .mockImplementation();
  const { api } = memoryApi();
  const { announcer } = storesFor(api);
  render(
    <IntlProvider locale="en" messages={MESSAGES.en}>
      <Announcements api={api} />
    </IntlProvider>,
  );
  await act(async () => announcer.say("postMenu.deleted"));
  await act(async () => announcer.say("postMenu.deleted"));
  expect(spoken.mock.calls).toEqual([
    [MESSAGES.en["postMenu.deleted"], { queue: true }],
    [MESSAGES.en["postMenu.deleted"], { queue: true }],
  ]);
  spoken.mockRestore();
});

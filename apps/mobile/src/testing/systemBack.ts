import { router } from "expo-router";
import { act } from "expo-router/testing-library";
import { BackHandler } from "react-native";

const EVENT = { type: "hardwareBackPress", timeStamp: 0 };

/** The ways back that a phone offers beside the screen's own. Call it before the screens render. */
export function systemBack() {
  type Press = Parameters<typeof BackHandler.addEventListener>[1];
  const held: Press[] = [];
  jest.spyOn(BackHandler, "addEventListener").mockImplementation((_, press) => {
    held.push(press);
    return { remove: () => void held.splice(held.indexOf(press), 1) };
  });
  return {
    /** Android's button or gesture, which asks the last listener first. */
    button: () => act(() => void held.toReversed().some((press) => press(EVENT))),
    /** The iPhone's swipe, which leaves the page unless that holds it. */
    swipe: () => act(() => router.back()),
  };
}

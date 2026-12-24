// How a conversation keeps its end in sight, on made-up measures: Jest lays nothing out.

import { renderHook } from "@testing-library/react-native";
import { useEnd } from "../messages/ConversationScreen";

/** The hook with the calls of its view: `show` scrolls, as the view or a person does. */
async function conversation() {
  const { result } = await renderHook(useEnd);
  const { scroll, toEnd } = result.current;
  const { ref, onScroll, onLayout, onContentSizeChange } = scroll;
  const scrollTo = jest.fn();
  Object.assign(ref, { current: { scrollTo } });
  const show = (content: number, window: number, y: number) => {
    const nativeEvent = {
      contentSize: { width: 0, height: content },
      layoutMeasurement: { width: 0, height: window },
      contentOffset: { x: 0, y },
    };
    onScroll(Object.assign(Object.create(null), { nativeEvent }));
  };
  const resize = (height: number) => onLayout({ nativeEvent: { layout: { height } } });
  const grow = (content: number) => onContentSizeChange(0, content);
  resize(300);
  grow(1000);
  show(1000, 300, 700);
  scrollTo.mockClear();
  return { scrollTo, show, resize, grow, toEnd };
}

it("keeps the end in sight when the view scrolls before it tells that it became lower", async () => {
  const { scrollTo, show, resize } = await conversation();
  show(1000, 200, 700);
  resize(200);
  expect(scrollTo).toHaveBeenLastCalledWith({ y: 800, animated: false });
});

it("follows a new message that a scroll tells of before the view does", async () => {
  const { scrollTo, show } = await conversation();
  show(1200, 300, 700);
  expect(scrollTo).toHaveBeenLastCalledWith({ y: 900, animated: false });
});

it("leaves a person who reads further up there, in a view that never told its height", async () => {
  const { scrollTo, show, grow } = await conversation();
  // As when the content and the actions became one page, which another view scrolls.
  grow(1400);
  show(1400, 390, 1010);
  show(1400, 390, 500);
  scrollTo.mockClear();
  grow(1450);
  expect(scrollTo).not.toHaveBeenCalled();
});

it("shows what somebody writes also when they read further up", async () => {
  const { scrollTo, show, grow, toEnd } = await conversation();
  show(1000, 300, 200);
  toEnd();
  grow(1100);
  expect(scrollTo).toHaveBeenLastCalledWith({ y: 800, animated: false });
});

// The handle of a host component on a phone. React Native has a global
// HTMLElement there, whose elements are no DOM elements.

import { webElement } from "../web";

it("is no DOM element on a phone, though React Native calls its class HTMLElement", () => {
  class HTMLElement {}
  Object.assign(globalThis, { HTMLElement });
  expect(webElement(new HTMLElement())).toBeNull();
  Reflect.deleteProperty(globalThis, "HTMLElement");
});

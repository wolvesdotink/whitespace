// An image block in the timeline: until the app draws images, it shows a
// translated sentence with the image's alt text, in the place of the
// block, between the post's texts.

import { DEFAULT_LOCALE, MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { postItem } from "../page/lists";
import type { Post } from "../session/controller";

const post: Post = {
  id: "p1",
  kind: "text",
  author: "a".repeat(32),
  parts: [
    { kind: "text", text: "Before." },
    { kind: "image", altText: "A grey square." },
    { kind: "image", altText: "" },
    { kind: "text", text: "After." },
  ],
  language: "en",
  publishedAt: 1_800_000_000,
};

it.each([
  ["en", "Before.\n\nImage: A grey square.\n\nAn image without a description.\n\nAfter."],
  ["de", "Before.\n\nBild: A grey square.\n\nEin Bild ohne Beschreibung.\n\nAfter."],
] as const)("an image shows as its alt text in place, in %s", (locale, text) => {
  const intl = createIntl({ locale, defaultLocale: DEFAULT_LOCALE, messages: MESSAGES[locale] });
  expect(postItem(post, intl)).toMatchObject({ id: "p1", kind: "text", text });
});

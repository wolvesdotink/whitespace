// A post as the timeline lays it out: text alone keeps the text card, and a
// post with images keeps its blocks in their order, with images that
// follow each other as one run.

import { DEFAULT_LOCALE, MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { postItem } from "../page/lists";
import { imagePost, photo } from "../testing/memoryApi";

const intl = createIntl({ locale: "en", defaultLocale: DEFAULT_LOCALE, messages: MESSAGES.en });
const author = "a".repeat(32);

it("keeps a post of text alone a text card", () => {
  const item = postItem(imagePost("p1", author, ["Before.", "After."], 1_800_000_000), intl);
  expect(item).toMatchObject({ id: "p1", kind: "text", text: "Before.\n\nAfter." });
});

it("lays out text and images in their order, with images in a row as one run", () => {
  const [one, two, three] = [photo("c1"), photo("c2", 16 / 9), photo("c3", 1)];
  const item = postItem(
    imagePost("p2", author, ["Before.", one, two, "Between.", three], 1_800_000_000),
    intl,
  );
  expect(item).toMatchObject({
    id: "p2",
    kind: "post",
    blocks: [
      { kind: "text", text: "Before." },
      { kind: "images", images: [one, two] },
      { kind: "text", text: "Between." },
      { kind: "images", images: [three] },
    ],
  });
});

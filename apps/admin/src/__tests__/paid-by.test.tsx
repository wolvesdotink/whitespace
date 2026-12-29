// Who paid for a reported post or story, as the page of its case says it.

import type { PostRead, VerifiedPost, VerifiedStory } from "@whitespace/crypto";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { ThemeProvider } from "@whitespace/ui";
import type { ComponentProps } from "react";
import { IntlProvider } from "react-intl";
import { ReportedPost, ReportedStory } from "../moderation/content";
import type { CaseView } from "../moderation/words";

// The package has no @types/react-dom, so this names the one call it uses.
const { renderToStaticMarkup } = jest.requireActual("react-dom/server") as {
  renderToStaticMarkup: (node: React.ReactNode) => string;
};

// Jest has no asset registry for the typeface and the drawings, which say nothing here.
jest.mock("react-native-svg", () => ({}));
jest.mock("expo-font", () => ({ useFonts: () => [true], isLoaded: () => true }));

const PAYER = "0b".repeat(16);
const LABELLED = { paidPartnership: true, cameBackAt: null };
const post = { blocks: [], ...LABELLED } as unknown as VerifiedPost;
const read: PostRead = { kind: "verified", post, delisted: [] };
const story = {
  ...{ content: { kind: "text", text: "Fog." }, words: null, hasMention: false },
  ...{ publishedAt: 1_800_000_000, expiresAt: 1_800_086_400, ...LABELLED },
} as unknown as VerifiedStory;
const shown = { state: "live", markedAsAd: false, delisted: [], recordings: new Map() };
const view = { content: { author: "5f".repeat(16) } } as unknown as CaseView;
type StoryProps = ComponentProps<typeof ReportedStory>;
const frames = {} as StoryProps["frames"];
const playing = {} as StoryProps["playing"];

const says = (node: React.ReactNode) =>
  renderToStaticMarkup(
    <IntlProvider locale="en" timeZone="UTC" messages={ADMIN_MESSAGES.en}>
      <ThemeProvider>{node}</ThemeProvider>
    </IntlProvider>,
  );

it.each([
  [
    "post",
    (paid: { paidBy?: string }) => (
      <ReportedPost
        {...{ post: read, state: "published", frames, author: "5f0c", ...paid }}
        heading="case.post"
      />
    ),
  ],
  [
    "story",
    (paid: { paidBy?: string }) => (
      <ReportedStory
        {...{ view, frames, playing }}
        story={
          {
            shown: { kind: "story", story, ...shown, ...paid },
            outdated: false,
          } as unknown as StoryProps["story"]
        }
      />
    ),
  ],
])("a moderator reads which organisation paid for a %s, and nothing where none did", (kind, of) => {
  const line = `The organisation ${PAYER} paid for this ${kind} through Whitespace.`;
  expect(says(of({ paidBy: PAYER }))).toContain(line);
  expect(says(of({}))).not.toContain("paid for this");
});

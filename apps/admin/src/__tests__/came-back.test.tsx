// What a moderator and a curator read of an account that got a new key by
// email, and that nothing of the app shows what an account signed without it
// (docs/protocol/directory.md, section 8.8).

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { ThemeProvider } from "@whitespace/ui";
import { IntlProvider } from "react-intl";
import { CameBack } from "../moderation/content";

// The package has no @types/react-dom, so this names the one call it uses.
const { renderToStaticMarkup } = jest.requireActual("react-dom/server") as {
  renderToStaticMarkup: (node: React.ReactNode) => string;
};

// Jest has no asset registry for the typeface and the drawings, which say nothing here.
jest.mock("react-native-svg", () => ({}));
jest.mock("expo-font", () => ({ useFonts: () => [true], isLoaded: () => true }));

const says = (cameBackAt: number | null) =>
  renderToStaticMarkup(
    <IntlProvider locale="en" timeZone="UTC" messages={ADMIN_MESSAGES.en}>
      <ThemeProvider>
        <CameBack content={{ cameBackAt }} />
      </ThemeProvider>
    </IntlProvider>,
  );

it("says since when, and nothing of an account that never came back", () => {
  expect(says(Date.UTC(2027, 2, 3, 12) / 1000)).toMatch(
    /This account got a new key by email on Mar 3, 2027, 12:00\sPM\. Whitespace cannot prove/,
  );
  expect(says(null)).not.toContain("new key");
});

/** What a component names that has a post, a comment or a story whose signature was checked. */
const SIGNED =
  /\b(?:PostRead|CandidateRead|CommentShown|StoryShown|Verified(?:Post|Comment|Story))\b|\buse(?:Post|PostUnder|Comment|Story)\(|<typeof use(?:Post|PostUnder|Comment|Story)>/;
/** The components that name one and show nothing of it that needs the line. */
const WITHOUT: Record<string, string> = {
  "app/moderation/[caseId].tsx CaseBody": "hands its reads to what shows them",
  "app/payments/objections/[id].tsx LivePost": "hands its read to `ReportedPost`",
  "collections/Candidate.tsx Candidate": "hands its read to `Post`",
};

it("no component shows a post, a comment or a story and leaves the line out", () => {
  const src = join(__dirname, "..");
  const found = readdirSync(src, { recursive: true, encoding: "utf8" })
    .filter((file) => file.endsWith(".tsx") && !file.startsWith("__tests__/"))
    .flatMap((file) =>
      readFileSync(join(src, file), "utf8")
        .split(/^(?=(?:export )?(?:default )?function )/m)
        .filter((part) => SIGNED.test(part) && / {2}return \(\n/.test(part))
        .filter((part) => !part.includes("<CameBack "))
        .map((part) => `${file} ${/function (\w+)/.exec(part)?.[1]}`),
    );
  expect(found.sort()).toEqual(Object.keys(WITHOUT).sort());
});

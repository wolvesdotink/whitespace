// The buttons a staff member chooses among, as the browser gets them.

import { ThemeProvider } from "@whitespace/ui";
import { Choice } from "../moderation/form";

// The package has no @types/react-dom, so this names the one call it uses.
const { renderToStaticMarkup } = jest.requireActual("react-dom/server") as {
  renderToStaticMarkup: (node: React.ReactNode) => string;
};

// Jest has no asset registry for the typeface and the drawings, which say nothing here.
jest.mock("react-native-svg", () => ({}));
jest.mock("expo-font", () => ({ useFonts: () => [true], isLoaded: () => true }));

it("puts each hint below its own button, which names it for a screen reader", () => {
  const options = [
    { value: "keep", label: "Keep it", hint: "Nothing changes." },
    { value: "remove", label: "Remove it" },
    { value: "hide", label: "Hide it", hint: "Only its author sees it." },
  ];
  const html = renderToStaticMarkup(
    <ThemeProvider>
      <Choice
        label="Outcome"
        options={options}
        chosen="remove"
        onChoose={() => {}}
        error={undefined}
        disabled={false}
      />
    </ThemeProvider>,
  );
  const said = html.split(/<[^>]*>/).filter((text) => text !== "");
  expect(said).toEqual([
    "Outcome",
    "Keep it",
    "Nothing changes.",
    "Remove it",
    "Hide it",
    "Only its author sees it.",
  ]);
  const named = [...html.matchAll(/aria-describedby="([^"]+)"/g)].map(
    ([, id]) => html.split(`id="${id}"`)[1]?.match(/>([^<]*)</)?.[1],
  );
  expect(named).toEqual(["Nothing changes.", "Only its author sees it."]);
});

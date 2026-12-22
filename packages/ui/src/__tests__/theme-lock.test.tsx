import { render, screen } from "@testing-library/react-native";
import { useFonts } from "expo-font";
import { Component, type ReactNode } from "react";
import { Text } from "../components/Text";
import { ThemeProvider } from "../theme/ThemeProvider";
import { typeface } from "../tokens/typography";

jest.mock("expo-font", () => ({ useFonts: jest.fn(), isLoaded: jest.fn(() => false) }));
const mockUseFonts = jest.mocked(useFonts);

const sample = "Sample";

class Boundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override render() {
    return this.state.failed ? null : this.props.children;
  }
}

function Broken(): ReactNode {
  throw new Error("This render never reaches the screen.");
}

// The lock lasts for the JS runtime, so this case has its own test file.
it("does not lock the face from a render that never reached the screen", async () => {
  jest.spyOn(console, "error").mockImplementation(() => {});
  mockUseFonts.mockReturnValue([false, null]);
  await render(
    <Boundary>
      <ThemeProvider lockFont>
        <Broken />
      </ThemeProvider>
    </Boundary>,
  );
  mockUseFonts.mockReturnValue([true, null]);
  await render(
    <ThemeProvider lockFont>
      <Text>{sample}</Text>
    </ThemeProvider>,
  );
  expect(screen.getByText(sample)).toHaveStyle({ fontFamily: typeface.fontFamily });
});

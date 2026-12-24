import { render } from "@testing-library/react-native";
import { useEffect } from "react";
import { useIntl } from "react-intl";
import { I18nProvider } from "../i18n/I18nProvider";

function Screen({ onStart }: { onStart: (locale: string) => void }) {
  const intl = useIntl();
  useEffect(() => onStart(intl.locale), [intl, onStart]);
  return null;
}

test("a navigation, which draws the provider again, starts no effect again that depends on the words", async () => {
  const started = jest.fn();
  const app = () => (
    <I18nProvider>
      <Screen onStart={started} />
    </I18nProvider>
  );
  const { rerender } = await render(app());
  await rerender(app());
  expect(started).toHaveBeenCalledTimes(1);
});

// The question before a phone goes back from a form that is not sent.

import { MESSAGES } from "@whitespace/i18n";
import { router } from "expo-router";
import { act, fireEvent, screen } from "expo-router/testing-library";
import { useState } from "react";
import { Alert, Pressable, Text, TextInput } from "react-native";
import { useFormGuard } from "../compose/UnloadGuard";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";
import { systemBack } from "../testing/systemBack";

const en = MESSAGES.en;

function Form({ name }: { name: string }) {
  const [text, setText] = useState("");
  useFormGuard(text !== "", "openReport.leave");
  return <TextInput aria-label={name} value={text} onChangeText={setText} />;
}

it("asks once on every way back while a form of the page holds something, and goes only after a yes", async () => {
  const back = systemBack();
  const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
  const answer = async (label: string) => {
    expect(alert).toHaveBeenCalledTimes(1);
    expect(alert.mock.lastCall?.[1]).toBe(en["openReport.leave"]);
    const button = alert.mock.lastCall?.[2]?.find(({ text }) => text === label);
    await act(async () => button?.onPress?.());
    alert.mockClear();
  };
  await renderScreens(memoryApi().api, {
    index: () => <Text>before</Text>,
    account: () => (
      <>
        <Form name="first" />
        <Form name="second" />
        <Pressable role="button" aria-label="arrow" onPress={() => router.back()} />
      </>
    ),
  });
  const arrow = () => fireEvent.press(screen.getByRole("button", { name: "arrow" }));
  await act(() => router.push("/account"));
  await arrow();
  expect(alert).not.toHaveBeenCalled();
  expect(await screen.findByText("before")).toBeOnTheScreen();

  await act(() => router.push("/account"));
  await fireEvent.changeText(screen.getByLabelText("first"), "Moss");
  await fireEvent.changeText(screen.getByLabelText("second"), "Fern");
  for (const leave of [arrow, back.button, back.swipe]) {
    await leave();
    await answer(en["form.leave.stay"]);
    expect(screen.getByLabelText("first")).toHaveProp("value", "Moss");
  }
  await back.swipe();
  await answer(en["form.leave.confirm"]);
  expect(await screen.findByText("before")).toBeOnTheScreen();
  expect(alert).not.toHaveBeenCalled();
});

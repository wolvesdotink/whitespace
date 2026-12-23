import { PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { type FocusTarget, focus } from "./focus";

/**
 * What is chosen, and a button that opens the choices. Choosing one closes
 * them and gives focus back to the button. On the web, Escape closes them
 * too. `buttonRef` and `blockRef` hand the button and the whole block to a
 * screen that moves focus itself.
 */
export function Choice<K extends string | null>({
  chosen,
  change,
  choices,
  editable,
  onChoose,
  children,
  testID,
  buttonRef,
  blockRef,
}: {
  /** The sentence of what is chosen. */
  chosen: string;
  /** The label of the button that opens the choices. */
  change: string;
  choices: readonly { readonly key: K; readonly label: string }[];
  editable: boolean;
  onChoose: (key: K) => void;
  /** What stands under the choices. */
  children?: ReactNode;
  testID: string;
  buttonRef?: (view: FocusTarget | null) => void;
  blockRef?: (view: FocusTarget | null) => void;
}) {
  const theme = useTheme();
  const [choosing, setChoosing] = useState(false);
  const button = useRef<FocusTarget | null>(null);
  const block = useRef<FocusTarget | null>(null);
  const close = useCallback(() => {
    setChoosing(false);
    focus(button.current);
  }, []);
  useEffect(() => {
    const element = webElement(block.current);
    if (!choosing || element === null) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      close();
    };
    element.addEventListener("keydown", onKey);
    return () => element.removeEventListener("keydown", onKey);
  }, [choosing, close]);

  return (
    <View
      ref={(view) => {
        block.current = view;
        blockRef?.(view);
      }}
      style={{ gap: theme.space.sm }}
    >
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          flexWrap: "wrap",
          gap: theme.space.sm,
        }}
      >
        <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
          <Text tone="muted">{chosen}</Text>
        </View>
        {editable && (
          <PillButton
            ref={(view) => {
              button.current = view;
              buttonRef?.(view);
            }}
            label={change}
            expanded={choosing}
            onPress={() => setChoosing((open) => !open)}
          />
        )}
      </View>
      {choosing && editable && (
        <View
          testID={testID}
          style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
        >
          {choices.map(({ key, label }) => (
            <PillButton
              key={key ?? "none"}
              label={label}
              onPress={() => {
                onChoose(key);
                close();
              }}
            />
          ))}
        </View>
      )}
      {children}
    </View>
  );
}

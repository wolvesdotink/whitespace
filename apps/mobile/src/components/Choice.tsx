import {
  IconButton,
  type IconName,
  IconTile,
  PillButton,
  Text,
  useTheme,
  webElement,
} from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { type FocusTarget, focus } from "./focus";

interface Shown {
  /** What it is about. It repeats the sentence, so screen readers skip it. */
  icon?: IconName;
  /** The sentence of what is chosen. */
  chosen: string;
  /** The label of the button that opens the choices. */
  change: string;
  editable: boolean;
  /** What the choice means, which stands above the choices once they are open. */
  why?: string;
  /** What stands under the sentence, open or not. */
  children?: ReactNode;
  buttonRef?: ((view: FocusTarget | null) => void) | undefined;
  blockRef?: ((view: FocusTarget | null) => void) | undefined;
}

/** What is chosen, and a button that opens the choices as pills. */
export function Choice<K extends string | null>({
  choices,
  onChoose,
  testID,
  ...shown
}: Shown & {
  choices: readonly { readonly key: K; readonly label: string }[];
  onChoose: (key: K) => void;
  testID: string;
}) {
  const theme = useTheme();
  return (
    <Fold
      {...shown}
      open={(close) => (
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
    />
  );
}

/**
 * What is chosen, and a button that opens what `open` draws to choose anew.
 * Whoever chooses calls its `close`, which gives focus back to the button. On
 * the web, Escape closes it too. `buttonRef` and `blockRef` hand the button and
 * the whole block to a screen that moves focus itself.
 */
export function Fold({
  icon,
  chosen,
  change,
  editable,
  open,
  why,
  children,
  buttonRef,
  blockRef,
}: Shown & { open: (close: () => void) => ReactNode }) {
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
      <View style={{ flexDirection: "row", alignItems: "center", gap: theme.space.md }}>
        {icon !== undefined && <IconTile icon={icon} />}
        <View style={{ flex: 1, minWidth: 0 }}>
          <Text variant="label">{chosen}</Text>
          {children}
        </View>
        {editable && (
          <IconButton
            ref={(view) => {
              button.current = view;
              buttonRef?.(view);
            }}
            icon={choosing ? "close" : "open"}
            label={change}
            expanded={choosing}
            onPress={() => setChoosing((now) => !now)}
          />
        )}
      </View>
      {choosing && editable && why !== undefined && (
        <Text variant="caption" tone="muted">
          {why}
        </Text>
      )}
      {choosing && editable && open(close)}
    </View>
  );
}

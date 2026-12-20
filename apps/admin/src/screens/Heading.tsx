import { Text, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef } from "react";
import { View } from "react-native";

/**
 * The one heading of a screen. It takes focus when the screen appears, so
 * after each step the keyboard and a screen reader start at the top of
 * what is new, not on a control that is gone.
 */
export function Heading({ children }: { children: string }) {
  const box = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    webElement(box.current)?.focus();
  }, []);
  return (
    <View ref={box} tabIndex={-1}>
      <Text variant="title" level={1}>
        {children}
      </Text>
    </View>
  );
}

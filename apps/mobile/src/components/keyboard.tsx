import { useTheme } from "@whitespace/ui";
import { type ComponentRef, type Ref, useCallback, useEffect, useRef, useState } from "react";
import {
  Keyboard,
  type KeyboardEvent,
  Platform,
  ScrollView,
  type ScrollViewProps,
  TextInput,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { FocusTarget } from "./focus";

/**
 * How much of a view the phone's keyboard covers from below, for a view that
 * reaches the bottom of the screen and pads itself by that. It measures the
 * view in the window, so a notice above the screens needs no telling: React
 * Native's `KeyboardAvoidingView` measures in the parent, and came out short
 * by the notice's height. Neither phone shrinks the app by itself. 0 on the web.
 */
export function useKeyboardCover() {
  const box = useRef<FocusTarget>(null);
  const [covered, setCovered] = useState(0);
  const keyboard = useRef<number | undefined>(undefined);
  const onLayout = useCallback(() => {
    // 0 is what iOS says of a keyboard that fades instead of moving.
    const top = keyboard.current || Number.POSITIVE_INFINITY;
    setCovered(Math.max(0, (box.current?.getBoundingClientRect().bottom ?? 0) - top));
  }, []);
  useEffect(() => {
    if (Platform.OS === "web") return;
    keyboard.current = Keyboard.metrics()?.screenY;
    const move = (event: KeyboardEvent, top?: number) => {
      if (top === keyboard.current) return;
      Keyboard.scheduleLayoutAnimation(event);
      keyboard.current = top;
      onLayout();
    };
    // Android says it only afterwards. An iPhone says it before, too, and a view that comes in
    // between has missed that, while `metrics` still tells what was.
    const show = (event: KeyboardEvent) => move(event, event.endCoordinates.screenY);
    const hide = (event: KeyboardEvent) => move(event);
    const events = [
      Keyboard.addListener("keyboardWillShow", show),
      Keyboard.addListener("keyboardDidShow", show),
      Keyboard.addListener("keyboardWillHide", hide),
      Keyboard.addListener("keyboardDidHide", hide),
    ];
    return () => {
      for (const event of events) event.remove();
    };
  }, [onLayout]);
  return { covered, box, onLayout };
}

export type Scroller = ComponentRef<typeof ScrollView>;

/**
 * The scroller of every screen that can hold a field. On a phone it keeps the
 * field that has the focus above the keyboard, with its label over it and, if
 * there is room, its hint and the button after it. A field in full view
 * moves only when the keyboard comes, not under the tap on it. iOS does none
 * of that by itself, and Android shows the field alone. One that may not
 * scroll (`scrollEnabled`) leaves the field to the scroller around it.
 */
export function FieldScroll({
  ref,
  onLayout,
  onContentSizeChange,
  ...props
}: ScrollViewProps & { ref?: Ref<Scroller> }) {
  const theme = useTheme();
  const { top: inset } = useSafeAreaInsets();
  const scroller = useRef<Scroller>(null);
  const hold = useCallback(
    (view: Scroller | null) => {
      scroller.current = view;
      if (typeof ref === "function") ref(view);
      else if (ref) ref.current = view;
    },
    [ref],
  );
  const label = theme.touch.min;
  const after = theme.touch.min * 2 + theme.space.md;
  const before = useRef({ end: 0, keyboard: false });
  const still = props.scrollEnabled === false;
  const look = useCallback(() => {
    if (Platform.OS === "web" || still) return;
    const field = TextInput.State.currentlyFocusedInput();
    const area = scroller.current?.getNativeScrollRef();
    if (!area) return;
    const { top, bottom } = area.getBoundingClientRect();
    const end = Math.min(bottom, Keyboard.metrics()?.screenY || bottom);
    // Another field can bring a keyboard of another height: that one was there already.
    const came = end !== before.current.end && !before.current.keyboard;
    before.current = { end, keyboard: Keyboard.isVisible() };
    if (!field || !area.contains(field)) return;
    const at = field.getBoundingClientRect();
    if (!came && at.bottom <= end) return;
    const by = Math.min(at.bottom + after - end, at.top - label - top - inset);
    if (by > 0) scroller.current?.scrollTo({ y: area.scrollTop + by });
  }, [still, inset, label, after]);
  // On a tap from one field into another, the iPhone's keyboard speaks before the new field has
  // the focus here. A frame later it has: until then all but the focus itself would move the
  // page to the field the person left.
  const later = useCallback(() => {
    requestAnimationFrame(look);
  }, [look]);
  useEffect(() => {
    const events = [
      Keyboard.addListener("keyboardDidShow", later),
      Keyboard.addListener("keyboardDidHide", later),
    ];
    return () => {
      for (const event of events) event.remove();
    };
  }, [later]);
  return (
    <ScrollView
      contentInsetAdjustmentBehavior="never"
      // By default the first tap on a button only closes the keyboard.
      keyboardShouldPersistTaps="handled"
      {...props}
      ref={hold}
      onFocus={look}
      onLayout={(event) => {
        onLayout?.(event);
        later();
      }}
      onContentSizeChange={(width, height) => {
        onContentSizeChange?.(width, height);
        later();
      }}
    />
  );
}

import { SurfaceProvider, useTheme } from "@whitespace/ui";
import { type ReactNode, type Ref, useEffect, useImperativeHandle, useRef, useState } from "react";
import { Platform, type ScrollViewProps, TextInput, useWindowDimensions, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { BackButton } from "./BackButton";
import { FieldScroll, type Scroller, useKeyboardCover } from "./keyboard";

export type ActionScreenProps = {
  children: ReactNode;
  /** Leaves the screen: the arrow above its content, where every screen has it. */
  back?: () => void;
  backDisabled?: boolean;
  /**
   * What stands beside the arrow and stays while the content scrolls, such as
   * the person a conversation is with. It keeps no state of its own.
   */
  bar?: ReactNode;
  /**
   * The screen's actions, at the bottom of the screen within thumb reach.
   * The primary action goes last, nearest the thumb.
   */
  actions?: ReactNode;
  /**
   * Room the screen keeps free at its bottom edge for chrome that floats
   * over it, such as the tab bar, safe area included. The actions sit above it.
   */
  endSpace?: number;
  /** Scroll handling for the content, such as the props that let the tab bar shrink. */
  scroll?: Pick<
    ScrollViewProps,
    | "onScroll"
    | "onScrollBeginDrag"
    | "onScrollEndDrag"
    | "onMomentumScrollEnd"
    | "onLayout"
    | "onContentSizeChange"
    | "scrollEventThrottle"
  > & { readonly ref?: Ref<Scroller | null> };
  testID?: string;
};

/** With fewer lines of the reader's text size than this above the actions, all is one page. */
const LEAST_LINES = 6;

/** The least width, in text of the usual size, that has room for a title beside the arrow back. */
const BESIDE_ARROW = 300;

/**
 * A screen with content that scrolls and actions that stay at the bottom,
 * for onboarding and forms. It sits on the frame, keeps inside the safe
 * area, and moves the actions above the keyboard on iOS and Android. Actions
 * with no room left there, such as a question with a field, scroll too.
 * Actions that leave the content too little room, as with very large text,
 * scroll with it as one page and stand at its end. Both ways the views are
 * the same ones, so a question that opens or a field in use stays.
 */
export function ActionScreen({
  children,
  back,
  backDisabled = false,
  bar,
  actions,
  endSpace = 0,
  scroll: { ref: given, ...scroll } = {},
  testID,
}: ActionScreenProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const { width, fontScale } = useWindowDimensions();
  const { covered, box, onLayout } = useKeyboardCover();
  const outer = useRef<Scroller>(null);
  const content = useRef<Scroller>(null);
  /** Whether the person last touched the actions, not the content. */
  const inActions = useRef(false);
  const [heights, setHeights] = useState({ box: 0, content: 0, actions: 0, bar: 0 });
  const measured = (now: Partial<typeof heights>) => setHeights((was) => ({ ...was, ...now }));
  const top = insets.top + theme.layout.gutter;
  const least =
    (bar === undefined ? top : theme.layout.gutter) +
    LEAST_LINES * theme.typeScale.body.lineHeight * fontScale;
  // The room without the keyboard, which does not count.
  const pinned = bar === undefined ? 0 : heights.bar;
  const room = heights.box - heights.actions - pinned;
  // What the content has beyond its room. Up to a point is rounding.
  const beyond = Math.max(0, heights.content - room);
  const known = heights.box > 0 && heights.actions > 0;
  const page = actions !== undefined && known && room < least && beyond > 1;
  // The screen that asks for the scroller has the one that scrolls now.
  type Shown = Scroller | null;
  useImperativeHandle<Shown, Shown>(given, () => (page ? outer : content).current, [page]);
  const before = useRef({ page, actions: 0 });
  useEffect(() => {
    const was = before.current;
    before.current = { page, actions: heights.actions };
    if (page !== was.page) {
      // The content stays where it was, in the scroller that has it now.
      const [left, taken] = page
        ? [content.current, outer.current]
        : [outer.current, content.current];
      const y = Math.min(left?.getNativeScrollRef()?.scrollTop ?? 0, beyond);
      left?.scrollTo({ y: 0, animated: false });
      taken?.scrollTo({ y, animated: false });
    }
    if (!page || !inActions.current || heights.actions <= was.actions) return;
    // What the person pressed or is asked stays in sight, but not at the cost of the field they
    // write in. A browser moves the focus to what is pressed.
    const field = Platform.OS === "web" ? null : TextInput.State.currentlyFocusedInput();
    if (field && content.current?.getNativeScrollRef()?.contains(field)) return;
    outer.current?.scrollToEnd({ animated: false });
  }, [page, heights.actions, beyond]);
  const touched = (actionsTouched: boolean) => {
    const note = () => {
      inActions.current = actionsTouched;
    };
    return { onTouchStart: note, onFocus: note };
  };
  // A browser scrolls the page through a scroller that has nothing to scroll, but not through
  // one that is off.
  const scrolls = (on: boolean) => ({ scrollEnabled: on || Platform.OS === "web" });
  // Beside the arrow, a title would break inside a word there, so it stands under it.
  const narrow = width / fontScale < BESIDE_ARROW;
  const head = back !== undefined && (
    <View
      style={{
        flexDirection: "row",
        flexWrap: narrow ? "wrap" : "nowrap",
        alignItems: "flex-start",
        gap: theme.space.sm,
      }}
    >
      <BackButton onPress={back} disabled={backDisabled} />
      {bar !== undefined && (
        <View style={narrow ? { width: "100%" } : { flex: 1, minWidth: 0 }}>{bar}</View>
      )}
    </View>
  );
  const pins = bar !== undefined && !page;
  const edge = Math.max(insets.bottom, endSpace);
  const under = Math.max(0, edge - covered);
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  const column = {
    width: "100%",
    maxWidth: theme.layout.maxContentWidth,
    alignSelf: "center",
  } as const;
  return (
    <SurfaceProvider surface="frame">
      <View
        ref={box}
        onLayout={(event) => {
          onLayout();
          measured({ box: event.nativeEvent.layout.height });
        }}
        testID={testID}
        style={{ flex: 1, paddingBottom: covered, backgroundColor: theme.colors.frame }}
      >
        {pins && (
          <View
            testID="pinned-bar"
            onLayout={({ nativeEvent }) => measured({ bar: nativeEvent.layout.height })}
            style={{ paddingTop: top, paddingBottom: theme.space.sm, paddingHorizontal: side }}
          >
            <View style={column}>{head}</View>
          </View>
        )}
        <FieldScroll
          ref={outer}
          {...(page && scroll)}
          {...scrolls(page)}
          alwaysBounceVertical={page}
          scrollsToTop={page}
          contentContainerStyle={page ? { flexGrow: 1 } : { flex: 1 }}
        >
          <FieldScroll
            ref={content}
            {...(!page && scroll)}
            {...scrolls(!page)}
            alwaysBounceVertical={!page}
            scrollsToTop={!page}
            onContentSizeChange={(width, height) => {
              if (!page) scroll.onContentSizeChange?.(width, height);
              measured({ content: height });
            }}
            // It takes what the actions leave, so they shrink only when nothing is left.
            style={page ? { flexShrink: 0 } : { flexBasis: 0 }}
            contentContainerStyle={{
              flexGrow: 1,
              paddingTop: pins ? theme.space.sm : top,
              // Without a bar of actions the list itself ends above what
              // `endSpace` names, such as the tab bar.
              paddingBottom: (actions === undefined ? endSpace : 0) + theme.layout.gutter,
              paddingHorizontal: side,
            }}
          >
            <View {...touched(false)} style={{ ...column, gap: theme.space.lg }}>
              {!pins && head}
              {children}
            </View>
          </FieldScroll>
          {actions !== undefined && (
            <FieldScroll
              {...scrolls(!page)}
              alwaysBounceVertical={false}
              // A tap on the status bar goes to the content above.
              scrollsToTop={false}
              onContentSizeChange={(_width, height) => measured({ actions: height + edge - under })}
              style={{ flexGrow: 0, ...(page && { flexShrink: 0 }) }}
              contentContainerStyle={{
                paddingHorizontal: side,
                paddingTop: theme.space.sm,
                paddingBottom: under + theme.space.lg,
              }}
            >
              <View {...touched(true)} style={{ ...column, gap: theme.space.sm }}>
                {actions}
              </View>
            </FieldScroll>
          )}
        </FieldScroll>
      </View>
    </SurfaceProvider>
  );
}

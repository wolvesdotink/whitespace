# @whitespace/ui

The design system of the Whitespace app: tokens, light and dark themes, icons, the logo and the primitives screens are built from.

The look follows docs/PLAN.md: a near-black frame, warm off-white panels, corner radii of 28 to 36 pt, one grotesk typeface, and a monochrome UI. Photos and videos supply the colour, so the UI has no accent colour of its own.

The light theme is that look and the default. The dark theme keeps the near-black frame and makes the panels dark, so no large light surface remains at night.

The look is restraint: few surfaces, each with one job, a lot of calm space, and one clear thing per area.

## Rules

- Components read every colour, size and space from the tokens in `src/tokens`. They write no numbers of their own.
- Components hold no user-facing text. Callers pass in text that is already translated. The hardcoded-string test in `apps/mobile` checks this package too.
- Text always follows the system font size. `Text` does not accept the props that would cap it.
- Every pressable control is at least 44 by 44 pt (`touch.min`).
- An icon is either decorative and hidden from screen readers, or it carries a translated label. `Icon` demands one of the two, and `IconButton` requires a label.
- Layouts are designed for a screen 360 pt wide.
- One surface per element. A surface does not sit inside another surface unless it is a photo. A control on a panel shows its state through its icon or its outline, not through another box behind it.
- Chrome that floats over content, such as the tab bar, sits on `Glass`. Content, such as posts, text and photos, sits on a `Panel` and never on glass.
- Components do not check the platform for glass. `Glass` decides.

## Use it

Wrap the app in `ThemeProvider` and pass the layout direction of the locale the app shows. The provider follows the device's light or dark setting and loads the typeface. It renders at once with the system font while the typeface loads. The app sets `lockFont` as the opening lifts. The face that shows then stays for the rest of the JS runtime, even in a root the router mounts again, so a late font cannot move visible text.

```tsx
<ThemeProvider direction={direction}>
  <Screen>
    <Panel>
      <Text variant="title">{intl.formatMessage({ id: "home.title" })}</Text>
    </Panel>
  </Screen>
</ThemeProvider>
```

`useTheme()` returns the tokens for the current scheme: `colors`, `space`, `radius`, `touch`, `layout`, `typeScale`, `iconSize`, `avatarSize`, `storyRing`, `borderWidth` and the loaded `fontFamily`.

## Surfaces

Content sits on one of two surfaces: the frame or a panel. Each has its own colours, because dark text that reads well on an off-white panel cannot be read on the near-black frame.

`Screen` tells its content that it sits on the frame, and `Panel` that it sits on a panel. They do this with `SurfaceProvider`. `Text`, `Icon`, `IconButton` and `Logo` read the surface and pick its foreground colour, so callers do not name a colour. The nearest surface wins: a panel inside a panel is a panel, and content after a panel is on the frame again. Content outside any `Screen` or `Panel` counts as the frame, as the navigation header does.

`useSurface()` returns the current surface and its colours by role: `background`, `foreground`, `muted`, `hairline` and `pressed`. Use it in a new component that draws on whatever surface it lands on.

A caller can still override the surface for a special case. `Text` takes a scrim tone and `Icon` and `Logo` take a `color` token. `Pill` uses both for its text and icon on the scrim.

`Glass` puts its content on the panel surface, so controls on it take the panel's colours whether it draws Liquid Glass or its fallback.

<!-- check-allow(heading-case): Liquid Glass is the name of Apple's material. -->
## Liquid Glass

`Glass` is the one place that decides how floating chrome looks. On iOS 26 and later it draws `GlassView` from `expo-glass-effect` with the `regular` style, the app's colour scheme and the `glassTint` token as its tint. It does so only when `isLiquidGlassAvailable()` and `isGlassEffectAPIAvailable()` both return true, because some iOS 26 betas lack the API and crash on it, and only once the system reports Reduce Transparency as off. Until that lookup answers, and if it fails, it keeps the fallback, so a user who turned transparency off never sees glass flash. A change to the setting wins over a lookup that answers after it. `useAccessibilitySetting` follows the setting, and the tab bar uses the same hook for Reduce Motion and the screen reader. Everywhere else, on Android, on the web, on older iOS and with Reduce Transparency on, it draws a solid panel with a hairline edge and a soft `floatShadow`, so it stays apart from a panel of the same colour that scrolls under it.

To animate a glass, move or scale it, or a view around it, with a transform, and keep the opacity of the glass and every view above it at 1. Apple advises against opacity below 1 on a glass view or its parents, and `expo-glass-effect` leaves the effect out while the combined opacity is near zero and installs it only once. Do not change its size or its props while it moves either, since the library sets the effect again on every prop change. The fallback takes the same transforms, so callers animate both paths the same way. How a glass looks under a scale has not been checked on a device yet.

Glass floats over photos of any colour, and how much the system blurs and lightens them is not ours to control. So the tint is the panel colour at 70 %, strong enough that the panel's foreground meets WCAG AA on the tint alone over a pure white or a pure black photo, without counting on the glass. A test checks both extremes in both themes. Only foreground text and icons go on glass, never muted text.

Use glass for navigation and controls that float over content, the way iOS 26 uses it for its own tab bars and toolbars: the tab bar today, and later a floating header or round buttons over a full-screen photo. Do not put posts, text or photos on it. The pills on photos in the feed keep their scrim: they label content rather than control it, and dozens of glass views in a recycled list are where `expo-glass-effect` has had bugs.

Jest runs without native code, and jest-expo's stand-in for a native view drops its children, so `jest.setup.ts` replaces `expo-glass-effect` with a plain `View` that keeps its props, and reports glass as unavailable. The glass tests switch it on.

## Tokens

- `src/tokens/colors.ts`: the two palettes and `SURFACES`, which maps each surface's roles to tokens. Names say what a colour is for. Each surface has a background (`frame`, `panel`), a foreground (`onFrame`, `onPanel`), muted text (`onFrameMuted`, `onPanelMuted`), a hairline (`frameHairline`, `panelHairline`) and a pressed layer (`framePressed`, `panelPressed`). The scrims for pills over photos, the glass tint and the shadow under floating chrome complete the set. Both palettes have the same names.
- `src/tokens/scale.ts`: spacing on a 4 pt grid, radii, the touch target, layout widths, icon sizes and `logoSize`, the width of the mark in the opening. There are four radii: `thumbnail` for story previews, `card` for a photo inset in a panel, `panel`, and `pill`. `card` is `panel` minus the `space.sm` inset, so a photo's corners run parallel to its panel's.
- `src/tokens/typography.ts`: the typeface and the type scale, from `display` for short text posts down to `caption`.
- `src/tokens/motion.ts`: timings and curves. `tabBarMotion` holds the spring and the web transition between the tab bar's two forms, and how often a list reports its scrolling. The sizes of the compact bar, `tabBarCompact`, and the scroll distances that change its form, `tabBarScroll`, are in `src/tokens/scale.ts`.

The tests compute the contrast of each surface's foreground and muted text on that surface in both themes and require WCAG AA (4.5:1). Hairlines carry no text, so AA does not apply, but they must show: the tests require 1.25:1 against their surface, and 1.15:1 for the pressed layer. They also check text on each scrim over a white and a black photo.

## Typeface

The app uses Hanken Grotesk under the SIL Open Font Licence, in weights 400 and 500, from `@expo-google-fonts/hanken-grotesk`. Regular sets reading text and display type, medium sets titles and controls. To change the family, edit `typeface` in `src/tokens/typography.ts`: swap the two weight imports for the same weights of another `@expo-google-fonts/*` package and change the family name. Nothing else names the family. Add the new package to `apps/mobile` with `npx expo install`.

## Icons

The icons are [coolicons](https://coolicons.cool/) v5 from the npm package `@coolicons/svg`, under the MIT licence. Line style with Round corners is the default, and Fill style with Round corners shows an active state. A script turns the icons we use into `react-native-svg` components in `src/icons/generated`. Those files are checked in, and a test fails when they differ from what the script writes.

To add an icon:

1. Find its name at https://coolicons.cool/ or in `node_modules/@coolicons/svg/manifest.json`.
2. Add one line to `ICON_LIST` in `src/icons/icon-list.ts`, such as `share: { source: "share" },`. Add `mirrorInRtl: true` if the icon points along the reading direction, as back and forward do.
3. Run `pnpm --filter @whitespace/ui icons`.
4. Commit the list and the generated files.

To update coolicons, change the version of `@coolicons/svg` in `package.json`, run `pnpm install` and the script, and review the diff of the generated files.

The script accepts only SVG files of the shape coolicons uses now: a 24 by 24 grid with flat shape elements inside. If a new version changes that, the script stops with an error instead of writing a broken icon.

## Logo

`Logo` takes a width in points and derives its height from the view box of the mark, which is 796 by 198. Only the opening shows it. Leave off the label so the mark stays decorative. The component, `assets/logo.svg` and `assets/icon.svg` share one path. The app icon draws the ring at 60 % of its width, so it sits in the icon's mask with room around it. Expo uses a 1024 px export of the icon in `apps/mobile/icon.png`.

To make `apps/mobile/icon.png` again after a change to `assets/icon.svg`, render the SVG with headless Google Chrome. Chrome is not a dependency of the repository; Chrome 157 gives the committed file pixel for pixel. Run this from the repository root:

```sh
google-chrome --headless --hide-scrollbars --force-device-scale-factor=1 \
  --window-size=1024,1024 --screenshot=apps/mobile/icon.png "file://$PWD/assets/icon.svg"
```

The SVG is 1024 by 1024 and fills its whole box, so the window size sets the export size and no margin or transparency appears. Chrome compresses the PNG its own way, so the bytes can differ between versions while the pixels stay the same. Compare the pixels, not the file hash.

The web app's icons are the same picture at the sizes its manifest and iOS ask for. The ring stays inside the circle that a maskable icon keeps, so one file serves both purposes. To make them again:

```sh
while read -r size name; do
  icon=$(mktemp --suffix=.svg)
  sed "s/width=\"1024\" height=\"1024\"/width=\"$size\" height=\"$size\"/" assets/icon.svg > "$icon"
  google-chrome --headless --hide-scrollbars --force-device-scale-factor=1 \
    --window-size="$size,$size" --screenshot="$PWD/apps/mobile/public/$name" "file://$icon"
  rm "$icon"
done <<'SIZES'
192 icon-192.png
512 icon-512.png
180 apple-touch-icon.png
SIZES
```

## Opening

The ring spreads like a ripple and turns six degrees to level out. Both ends settle together around a fixed centre. The frame stays `#0E0E0D` and the ring stays `#F4F1EB` in both themes. Home starts with the following feed.

The root mounts navigation, the tabs and the first screen immediately. It reads the motion preference once and hands the launch screen to `Opening` at first layout. The overlay ignores touches and screen readers. A touch dismisses it without claiming the gesture. Backgrounding ends it too. Route changes and resume never start it again.

Nothing leaves the app covered once the root has mounted and JavaScript runs. The root arms one timer for the deadline when it mounts with the opening. If the overlay never lays out or its animation never ends, the timer hides the launch screen and removes the overlay in one step, without a fade. An animation that stops for any reason other than the overlay's own unmount lifts the overlay too, and so does either web animation when something cancels it. On the web a missing element or a browser without the Web Animations API lifts it at once. A root that mounts after the first one, even before the first laid out, skips the opening. It keeps the launch screen until its own first layout, so no empty frame shows, and hides it anyway at the deadline or after 250 ms, whichever is later. Hiding the launch screen and ending the opening are safe to repeat.

At full length, the mark grows from 144 to about 173 pt over 400 ms. It fades from 240 to 400 ms. The frame fades from 310 to 640 ms. Only opacity and transforms change, through native `Animated` or the Web Animations API. The root budgets 850 ms from bundle start on native or the end of HTML parsing on web, and from the moment the root module runs when the platform reports neither. The opening scales down to fit. It waits at most 80 ms for the motion preference and uses the still variant without an answer. The effect that starts the animation takes one sample of the time left and picks the variant and the durations from it, with no render in between. With less than 260 ms left or reduced motion on, the ring stays still and the fade takes at most 150 ms. With less than 60 ms left, at first layout or at that start, the overlay lifts immediately. The variant never changes while the animation runs. Nothing waits on fonts or data. If Hanken Grotesk misses the reveal, the system face stays until the app restarts. The choice counts from the first reveal that reaches the screen.

Expo centres a transparent 144 pt square on the iOS launch storyboard. On Android the plugin centres the same square in a 288 dp canvas, inside the 192 dp safe circle for a system icon without a background. Android controls the system splash. The PNG stays still until the app takes over. The web template places the same PNG at 144 CSS pixels over the root while JavaScript loads. With scripts off it hides that layer and shows Expo's English notice instead. The width is `logoSize.opening`, and a test in `apps/mobile` fails when `app.json` or `public/index.html` drift from it or from the `frame` colour. Check the handoff in release builds on both native platforms.

To render the transparent square at four times its display size, run from the repository root with Google Chrome. The SVG view box centres the path in the square.

```sh
ring=$(mktemp --suffix=.svg)
sed 's/currentColor/#F4F1EB/' assets/logo.svg > "$ring"
google-chrome --headless --hide-scrollbars --default-background-color=00000000 \
  --force-device-scale-factor=1 --window-size=576,576 \
  --screenshot="$PWD/apps/mobile/public/splash.png" "file://$ring"
rm "$ring"
```

## Primitives

- `Screen`: the frame of a screen. It fills the background with the near-black frame, keeps content inside the safe area and centres it at a readable width. Its `scroll` prop passes `onScroll`, `onScrollBeginDrag`, `onScrollEndDrag`, `onMomentumScrollEnd`, `onLayout`, `onContentSizeChange` and `scrollEventThrottle` to its scroll view, so a screen can tell the tab bar that it scrolls. The scroll view sets `contentInsetAdjustmentBehavior` to "never", which is also React Native's default: the padding keeps the content in the safe area, and the scroll event would not report insets that iOS adds. The side padding is equal on both sides and comes from the larger of the left and right insets, so a notch on one side stays clear in right-to-left layouts too. Its content sits on the frame surface.
- `Panel`: a rounded surface on the frame, off white in the light theme and dark grey in the dark theme. Its content sits on the panel surface.
- `Text`: text in a variant of the type scale and a tone. `default` and `muted` follow the surface, `inverse` uses the background on filled controls, and the scrim tones are for text on a scrim. `scale` multiplies the variant's size and line height, for text that must fit a width it cannot wrap in; the system font size still multiplies the result. In a browser, a text that is word for word one of the messages in `OwnWords`, which each app fills with its catalogue, breaks a long word with the browser's hyphens. Rejected: hyphens on every text, which would put one into a name, a handle or a link.
- `Pill`: a small translucent label for use over photos. The caller picks a `light` or `dark` scrim, because only it knows what lies underneath. On a `MediaCard` overlay its text truncates to `MEDIA_OVERLAY_LINES`, and elsewhere it wraps.
- `IconButton`: a round button with one icon, a 44 pt target and a required label. Its icon and pressed layer follow the surface. Pass `active` to make it a toggle: screen readers then announce whether it is on, and the icon is filled while it is. Leave `active` out for a button that only runs an action. Pass `expanded` for a button that opens and closes content, such as a post's menu. Pass `mark` for a dot on the icon when something is new there; its label must say so too, since screen readers find no dot.
- `PillButton`: a text button in a pill, outlined by default. Use `variant="primary"` for the one main action of a screen, filled with the surface's foreground. Its label wraps instead of being cut off. Use `expanded` for a disclosure, `active` for a toggle or the chosen one of a set of choices (pressed on the web, selected on iOS and Android; draw it `primary` too), and `role="link"` for navigation. `name` gives screen readers more than the label shows, such as the month a toggle opens or "Remove photo 2" for "Remove"; it must hold the label's words, so speech input finds the button by what it shows (WCAG 2.5.3). A name without them warns in development and never stops the screen: the app checks its pairs of messages in its tests (`apps/mobile/src/i18n/namedLabels.ts`).
- A `PillButton` with `role="link"` takes `href`, the path it goes to, beside `onPress`, which goes there with the app's router. On the web it is an anchor with that address, so Enter opens it, as a browser opens any link. A plain click or Enter prevents the browser's page load and calls `onPress`. A click with Ctrl, Cmd or Shift, or with a button other than the main one, is left to the browser, which opens the address in a new tab or window. On iOS and Android it stays a pressable with the link role. `linkPressable` owns this behaviour, and every pressable with the link role takes its props from it: `PillButton` does, and so does the app's byline, in the feed and in the lists of people. In the app, `useLinkTo` makes both `href` and `onPress` from one destination. Decision: the anchor is the design system's own, through react-native-web's `href`. Rejected: wrapping the pill in expo-router's `Link`, which would tie the design system to the app's router, and pressing a `div` with the link role on Enter, which leaves the link without an address to open in a new tab.
- `Glass`: the surface for chrome that floats over content. See Liquid Glass above.
- `PillButton` also takes `disabled`, for an action that is running or not possible yet. Screen readers hear it as unavailable, and its edge and label turn muted. With `describedBy` it still takes focus on the web, so that somebody with a keyboard hears why it is off. It passes `ref` to its pressable, so a screen can move focus back to it, as after cancelling a confirmation. `IconButton` takes `ref` the same way.
- `TextField`: a labelled text input with an optional hint and error under it. It draws an outline and no fill, so on a panel it stays one surface. The outline is the surface's muted colour, which meets the 3:1 that WCAG asks of a control's edge (the hairline does not), and the foreground while the field has focus or an error. An error also shows the warning icon and is announced, so it does not rest on colour. Screen readers hear the error and the hint after the label each time the field gets focus: on the web the input names both with `aria-describedby`, because react-native-web drops `accessibilityHint`, and on iOS and Android they are its `accessibilityHint`. Its height grows with the text size and, with `multiline`, with its text up to ten lines; more text scrolls inside it. Without that limit a long text would push the controls below it far out of view. It passes `ref` to its input, for a screen that moves focus to it.
- `Checkbox`: a confirmation with its label as one 44 pt target. The state shows in the icon's shape, an empty or a ticked box, and screen readers hear a checkbox with its state. On the web, Space toggles it once per press, also when held, and Enter does nothing, as for a native checkbox. `disabled` shows the state, takes no change and is announced as disabled. `hint` stands below the row and is heard after the label.
- `Notice`: a short message with the warning icon and an optional action, such as an error after a request failed. Screen readers announce it: a browser by the role `alert`, and on a phone `Text` reads out what has that role, since React Native does not. It draws no surface of its own. `size="caption"` sets its text at caption size, beside help text of that size. The action takes `ref`, for a screen that moves focus to it, as after a failed deletion.

## Feed components

These take content from the server and lay it out. None of them takes or shows a count of likes, followers or views, and none asks for a reaction: counts are for the creator only (see docs/PLAN.md). A test in `apps/mobile` fails if a prop is named like a count.

- `Avatar`: a round photo, or a rounded square in the story strip. Without one, or when it fails to load, it shows initials, taken by grapheme so emoji and combining marks stay whole, or a person icon for an empty name. Sizes come from `avatarSize`.
- `StoryRing`: a rounded thumbnail. An unopened story has a ring around it and an opened one has none, so the state does not rest on colour. The name truncates to one line, and the caller's label gives screen readers the full name and the state. The name is the button; the picture above it opens the same for the finger only, so the initials are no visible text the button's name lacks.
- `StoryRow`: a sideways list of story previews of one size, in the order given, each a list item. It never sorts. An optional tile before the list writes a story of one's own; without it and without previews the row takes no room. An optional button after the previews shows more of them. It reaches `space.xs` beyond its place on each side, so that it does not clip the focus ring of a preview.
- `Player`, from `@whitespace/ui/player`: a video or a sound in the browser's media element, with our controls. The app gives the words, the picture and the function that feeds the element, so the package needs neither the client core nor a translation layer. With `peaks` a waveform stands in place of the plain bar: decoration for the slider, which keeps its name, its value and its keys. It is drawn with the loudest part at full height, so a quiet recording shows its shape too. Rejected: the heights as they are, which make most voice recordings a flat line. With `instead` the app puts something of its own in place of the controls, such as a question. With `closer` words it goes from picture to picture and at half speed, for moderators. A subpath, so that the phone builds, which have no such element, do not carry it.
- `PlayerControls`, from `@whitespace/ui/player-controls`: what stands below the picture of a player, in a browser and on a phone. Each player brings its own slider and what plays.
- `MediaCard`: a photo that fills the inset of a panel at one of the ratios in `src/tokens/media.ts` (4:5, 1:1, 16:9, 9:16). Any other ratio clamps to the nearest one. The dominant colour fills the card while the image loads. A value that is not `#RRGGBB` shows `MEDIA_FALLBACK_COLOR`, and `dominantColorOf` is the one place that checks it. `top` and `bottom` take a function of the overlay the card chose, so pills on it stay readable. They are for short pills only: each edge is one row and at most half the card, and a pill's text truncates to `MEDIA_OVERLAY_LINES` while screen readers get the full text. `caption` sits on the same panel and takes content of any length below the photo, which is never truncated and makes the card taller.
- `Photo`: a photo in a frame of a fixed ratio with the `card` radius, for the inset of a panel. The frame has its final size from the first render, so nothing moves when the image arrives: `width` 100 %, `aspectRatio`, and with `maxHeight` a `maxWidth` of that height times the ratio, so a tall photo gets narrower and centres instead of being cropped or letterboxed. Until the image is there, and behind it, the frame shows the placeholder the caller passes: the blurhash, drawn by the decoder below, over the dominant colour. Without a placeholder, or with a malformed one, it takes the surface's `hairline` tone. With `size`, the image's own size in pixels, an image smaller than the frame is drawn at that size, one pixel to a layout point, centred on the placeholder's colour without the blur, and one as large as the frame fills it; the frame keeps its size either way. The image replaces the placeholder at once, without a fade, so there is nothing for Reduce Motion to remove and nothing flashes. `message` puts words and an optional button in place of the image, such as why it is missing; only words that need more room than the ratio gives make the frame taller, instead of lying over what stands around it. With `overPlaceholder` the placeholder stays, and the words stand on a plate over it, for an image that may still come. They are not a live region, so a list that scrolls past several does not read each one out. A press of that button moves focus to the frame, which is out of the Tab order, so focus stays on the photo when the button goes, as after "Try again"; `frameRef` hands that frame to a caller that gives focus back to it. `press` lays a button over the frame, for a photo that opens on a tap; it goes while a `message` shows. With `press.icon`, as for the poster of a video, that button repeats one beside the photo, so only a finger or a mouse finds it. The frame is one `img` named by `label`; the image views are hidden from screen readers, and on the web their `img` elements have an empty `alt`. `PHOTO_MAX_SCREEN_SHARE` and `PHOTO_MAX_HEIGHT` in `src/tokens/media.ts` give the `maxHeight` callers pass: a share of the screen's height, never above a fixed ceiling, each with its reason.
- `TextCard`: a text post on a panel. Up to 120 graphemes it is set in display type, up to 600 in body type, and beyond that, or with a title, it becomes an article with an excerpt. The thresholds are `TEXT_POST_LAYOUT` in `src/tokens/media.ts`. `readMore` adds a control under the excerpt. With `href` it is a link that opens the full text there, as `PillButton` describes. With `expanded` it is a button with its expanded state that shows the full text in place. The card keeps no state: the caller holds it and passes the label that fits it.
- `TabBar`: the bottom bar, one `Glass` capsule that floats over the content above the home indicator, with the tabs straight on it. It shows icons only, Line when idle and Fill when selected, so selection shows in the shape and nothing else marks it. An item with `mark` has a dot on its icon, for something new there, and its label says so. Create is a tab like the others. Each destination's name is on its tab for screen readers. The bar reports the height it covers through `onHeightChange`, so screens can pad their end by that much; `Screen` takes it as `endSpace`. Screens reserve `TAB_BAR_MIN_CLEARANCE` plus the bottom inset from the first render, and a larger measured height takes over. On a screen too narrow for its side padding, such as a phone at 200 percent, the bar grows into the padding, so each tab keeps its 44 pt. The minimum is the height the fallback bar covers above the safe area, built from the same tokens as its layout: one touch target, the capsule's padding and edge, and the gap under it. Liquid Glass has no edge, so the glass bar covers 2 pt less and screens still reserve the minimum. On Android and the web each item is a tab with its selected state. On iOS, where React Native gives the tab role no meaning, it is a selected button, and the caller's `positionLabel` names it with its place in the row, such as "Home, tab, 1 of 5". On the web only the selected tab is in the tab order: the arrow keys move focus in the reading direction, Home and End go to the first and last tab, and Enter or Space opens the focused one. The row takes the direction of the theme there, and the arrow keys follow it, so the order on screen and the keys agree even under a document in the other direction. On iOS and Android the row follows `I18nManager`. On the web an item's `tabId` becomes the tab's id and its `panelId` the tab's `aria-controls`, so the caller can relate each tab to its `tabpanel`. On the web the bar draws above content that follows it in the document, so the caller can place the tab list before its panels, where the tabs pattern puts it in the focus order, and the bar still floats at the bottom. The bar knows nothing of the navigator: the caller passes `panelId` only while that panel is in the document, so no tab names a missing element. Native platforms ignore both.

  Compact form. With `compact` set, the capsule shrinks to `tabBarCompact.scale` around its bottom centre and lowers by `tabBarCompact.lower`, with every icon still in it, so the content gets more room, the user still sees where they are, and every tab is still one tap away. A press on a compact tab calls `onExpand` and then `onSelect`, so the bar grows and the tab opens with one tap. The change is a transform of the capsule and nothing else: a spring (`tabBarMotion.spring`) on the native driver on iOS and Android, and a CSS transition (`tabBarMotion.durationMs`, `tabBarMotion.easing`) on the web, which the browser runs on the compositor. Opacity stays at 1, as `Glass` asks, and the layout does not change, so the bar reports the full height in both forms and screens keep reserving it. A list that reaches its end shows its last item above the full bar, and the bar is full there anyway. The icons sit in the capsule, and the tabs that take touches, focus and the screen reader sit in a layer over it that is its sibling, not its child, so the transform never scales them, and UIKit never drops a touch for falling outside the smaller glass view. The layer keeps the full capsule's size and reaches `tabBarCompact.lower` below it, so each tab's target is at least 44 pt high in both forms and all the way between them, and it covers the compact capsule. `tabHitFlex` shares the width: the borders between tabs sit between where the full and the compact icons meet, so each icon stays inside its own tab at every scale, and at a 320 pt wide window every tab still owns at least 44 pt. The layer is a rectangle in both forms: the width of the bar's frame, and the height of the full capsule plus `tabBarCompact.lower` (4 pt) below it. So it takes touches where no capsule shows. In the full form that is inside the frame beside the capsule's rounded ends, and the 4 pt under the capsule. In the compact form it is also the ring around the smaller capsule, out to the full capsule's edge. A touch there opens the nearest tab rather than reaching the list. The tabs' rounded corners do not narrow this on iOS and Android, where a view takes touches across its whole rectangle; browsers clip a click to them. Touches outside the layer, in the bar's side padding and in the gap and safe area below it, reach the content under the bar. The compact bar has the same tabs, roles, names and selected state as the full one. The bar stays full while a screen reader runs on iOS or Android, while Reduce Motion or `prefers-reduced-motion` is on, and until the system has reported these settings: both on iOS and Android, Reduce Motion alone on the web. When one of them turns on, the bar takes the full form at once, with no spring and a transition of 0 ms. When these settings change whether the compact form is allowed, in either direction, while the caller asks for it, the bar drops that request and calls `onExpand`, so it never comes back without a new scroll. A setting that turns on while another already keeps the bar full changes nothing and calls nothing. The first report of the settings is not a change: a compact request made while they were still unknown takes effect once they arrive and allow it, and the bar then shrinks with its usual motion. Browsers do not say whether a screen reader runs, so the web cannot keep the bar full for one. There any key press in the tab list grows the bar, and it stays full until focus leaves the list. Focus that enters from the keyboard grows it too, and a click that focuses a tab leaves the form to the scroll until a key is pressed. A screen reader's virtual cursor need not move focus or send key events, so a screen reader user on the web can meet the compact bar, which keeps every tab's role, name and selected state. Enter and Space open a tab through the same path as a tap, so the bar grows first. The bar does not decide when to be compact: the caller does, from scrolling. In the app, `useTabBarScroll` makes that request from a list's scroll events. It reads the insets from the event's `contentInset`, which on iOS is the list's `contentInset` prop plus any room made for the keyboard, and not the insets iOS adds by automatic adjustment. React Native turns that adjustment off by default. A list that turns it on, with a `contentInsetAdjustmentBehavior` other than "never", must pass its real top and bottom insets to the hook as `effectiveInsets`, which then replace the event's, or turn the adjustment off. The feed and `Screen` pad their content and set "never".
- `EmptyState`: one icon, a centred heading, muted copy and an optional primary action, with room around them. It draws no surface of its own: put it in a `Panel` or straight on the frame.

### Blurhash

`src/blurhash.ts` decodes the hub's blurhash for `Photo`'s placeholder. The hash is the hub's word about an image the viewer has not checked yet, so the decoder takes it as hostile input: it draws nothing for a string whose length is not the one its size flag states, whose size flag is past 9 by 9 components, or that holds a character outside the alphabet, and it draws at most `BLURHASH_MAX_SIDE` (64) pixels a side, whatever the caller asks. `Photo` asks for `PHOTO_PLACEHOLDER_SIDE` (32) on the longer side. The pixels go into an uncompressed 24-bit BMP in a `data:` address that the platform's image view scales up smoothly; the BMP is built from decoded numbers, so no byte from the hub reaches an image decoder. `src/__tests__/blurhash.test.ts` holds the malformed strings and the bounds.

Decision: a decoder of our own, about a hundred lines with the BMP writer. Rejected: `expo-image`'s `placeholder={{ blurhash }}`, which decodes in native code on iOS and Android and in its own script on the web, so the bounds and the refusal of a malformed string would differ by platform and could not be tested here; and the `blurhash` package from npm, a dependency for the same few lines that would still need the BMP writer to draw on every platform.

### Overlays on photos

`overlayFor` in `src/overlay.ts` picks the scrim for pills over a photo from its dominant colour, or its luminance when the server sends one. It picks the scrim that stands out from the photo: dark on light photos, light on dark ones. Its text must meet WCAG AA over the scrimmed photo colour and also over pure white and pure black, because the pixels under a pill need not match the average. The tests check this for 4,096 colours.

## What the tests cannot show

Jest does not lay out or draw, so the tests read props and styles. Tests named `*.web.test.tsx` run with react-native-web in a DOM, for behaviour only the web build has, such as keyboard focus. They check that nothing caps text size, limits lines or fixes the height of a box that holds text, with a 60-character name, in both themes and both directions. They cannot see text that overflows because of layout alone, wrong glyph shapes, or how a scrim looks over a real photo. They also cannot run the native driver, so the tab bar's tests check the spring it starts and the form it ends in, not how the motion feels, its frame rate or how Liquid Glass looks while it scales. They work out the tabs' targets from the flex values the bar renders, as flexbox would, since Jest has no layout, and a touch on the compact glass bar still needs a check on an iOS 26 device. Check new components on a device with the largest text size and in a right-to-left locale.

## Licences

The package is part of Whitespace and licensed under AGPL-3.0-only. The blurhash decoder follows the published algorithm of woltapp/blurhash (MIT); it copies no code. `Avatar` and `MediaCard` use `expo-image`, which is MIT licensed. The text helpers split text into graphemes with `unicode-segmenter`, which is MIT licensed, has no dependencies and follows the rules of Unicode 17 (UAX #29). It runs on every engine, so iOS, Android and the web split text the same way, with or without `Intl.Segmenter`. coolicons is MIT licensed, and its licence notice is in `src/icons/generated/LICENSE`. Hanken Grotesk is under the SIL Open Font Licence 1.1, and its licence ships in `@expo-google-fonts/hanken-grotesk`.

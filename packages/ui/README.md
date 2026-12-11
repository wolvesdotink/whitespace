# @whitespace/ui

The design system of the Whitespace app: tokens, light and dark themes, icons, the logo and the primitives screens are built from.

The look follows docs/PLAN.md: a near-black frame, warm off-white panels, corner radii of 28 to 36 pt, one grotesk typeface, and a monochrome UI. Photos and videos supply the colour, so the UI has no accent colour of its own.

The light theme is that look and the default. The dark theme keeps the near-black frame and makes the panels dark, so no large light surface remains at night.

## Rules

- Components read every colour, size and space from the tokens in `src/tokens`. They write no numbers of their own.
- Components hold no user-facing text. Callers pass in text that is already translated. The hardcoded-string test in `apps/mobile` checks this package too.
- Text always follows the system font size. `Text` does not accept the props that would cap it.
- Every pressable control is at least 44 by 44 pt (`touch.min`).
- An icon is either decorative and hidden from screen readers, or it carries a translated label. `Icon` demands one of the two, and `IconButton` requires a label.
- Layouts are designed for a screen 360 pt wide.

## Use it

Wrap the app in `ThemeProvider` and pass the layout direction of the locale the app shows. The provider follows the device's light or dark setting and loads the typeface. It renders at once: text uses the system font until the typeface has loaded, and keeps it if loading fails.

```tsx
<ThemeProvider direction={direction}>
  <Screen>
    <Panel>
      <Text variant="title">{intl.formatMessage({ id: "home.title" })}</Text>
    </Panel>
  </Screen>
</ThemeProvider>
```

`useTheme()` returns the tokens for the current scheme: `colors`, `space`, `radius`, `touch`, `layout`, `typeScale`, `iconSize` and the loaded `fontFamily`.

## Surfaces

Content sits on one of two surfaces: the frame or a panel. Each has its own colours, because dark text that reads well on an off-white panel cannot be read on the near-black frame.

`Screen` tells its content that it sits on the frame, and `Panel` that it sits on a panel. They do this with `SurfaceProvider`. `Text`, `Icon`, `IconButton` and `Logo` read the surface and pick its foreground colour, so callers do not name a colour. The nearest surface wins: a panel inside a panel is a panel, and content after a panel is on the frame again. Content outside any `Screen` or `Panel` counts as the frame, as the navigation header does.

`useSurface()` returns the current surface and its colours by role: `background`, `foreground`, `muted`, `hairline` and `pressed`. Use it in a new component that draws on whatever surface it lands on.

A caller can still override the surface for a special case. `Text` takes a scrim tone and `Icon` and `Logo` take a `color` token. `Pill` uses both for its text and icon on the scrim.

## Tokens

- `src/tokens/colors.ts`: the two palettes and `SURFACES`, which maps each surface's roles to tokens. Names say what a colour is for. Each surface has a background (`frame`, `panel`), a foreground (`onFrame`, `onPanel`), muted text (`onFrameMuted`, `onPanelMuted`), a hairline (`frameHairline`, `panelHairline`) and a pressed layer (`framePressed`, `panelPressed`). The scrims for pills over photos complete the set. Both palettes have the same names.
- `src/tokens/scale.ts`: spacing on a 4 pt grid, radii, the touch target, layout widths and icon sizes.
- `src/tokens/typography.ts`: the typeface and the type scale, from `display` for short text posts down to `caption`.

The tests compute the contrast of each surface's foreground and muted text on that surface in both themes and require WCAG AA (4.5:1). Hairlines carry no text, so AA does not apply, but they must show: the tests require 1.25:1 against their surface, and 1.15:1 for the pressed layer. They also check text on each scrim over a white and a black photo.

## Typeface

The app uses Hanken Grotesk under the SIL Open Font Licence, in weights 400, 500 and 600, from `@expo-google-fonts/hanken-grotesk`. To change the family, edit `typeface` in `src/tokens/typography.ts`: swap the three weight imports for the same weights of another `@expo-google-fonts/*` package and change the family name. Nothing else names the family. Add the new package to `apps/mobile` with `npx expo install`.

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

`Logo` takes a width in points and derives its height from the 796 by 198 mark. Use `logoSize.header` (88 pt) in the feed. It fills the open ring with the surface foreground unless you pass a `color` token. Pass a translated `label` for a standalone mark. Without one it stays decorative. The component, `assets/logo.svg` and `assets/icon.svg` share one path. Expo uses a 1024 px export of the icon in `apps/mobile/icon.png`.

## Primitives

- `Screen`: the frame of a screen. It fills the background with the near-black frame, keeps content inside the safe area and centres it at a readable width. The side padding is equal on both sides and comes from the larger of the left and right insets, so a notch on one side stays clear in right-to-left layouts too. Its content sits on the frame surface.
- `Panel`: a rounded surface on the frame, off white in the light theme and dark grey in the dark theme. Its content sits on the panel surface.
- `Text`: text in a variant of the type scale and a tone. Use `eyebrow` for small, spaced capitals. `default` and `muted` follow the surface, `inverse` uses the background on filled controls, and the scrim tones are for text on a scrim.
- `Pill`: a small translucent label for use over photos. The caller picks a `light` or `dark` scrim, because only it knows what lies underneath. On a `MediaCard` overlay its text truncates to `MEDIA_OVERLAY_LINES`, and elsewhere it wraps.
- `IconButton`: a round button with one icon, a 44 pt target and a required label. Its icon and pressed layer follow the surface. Pass `active` to make it a toggle: screen readers then announce whether it is on, and the icon is filled while it is. Leave `active` out for a button that only runs an action.
- `PillButton` draws an outlined action by default. Use `variant="primary"` for a filled label with an attached round chevron. Both parts share one target. Use `role="link"` for navigation and `expanded` for a disclosure.
- `SegmentedControl` shows a row of icon tabs on a grey track. The selected segment inverts the surface colours. Supply translated labels, a position formatter, the selected key and an `onSelect` handler. It shares the keyboard behaviour below with `TabBar`.
- `StatsBar` wraps short, translated content details with decorative icons. Each entry takes a stable key, an icon and a label. It renders nothing for an empty list. Keep engagement counts private.

## Feed components

These take content from the server and lay it out. None of them takes or shows a count of likes, followers or views, and none asks for a reaction: counts are for the creator only (see docs/PLAN.md). A test in `apps/mobile` fails if a prop is named like a count.

- `Avatar`: a round photo, or a rounded square in the story strip. Without one, or when it fails to load, it shows initials, taken by grapheme so emoji and combining marks stay whole, or a person icon for an empty name. Sizes come from `avatarSize`.
- `StoryRing`: a rounded thumbnail with a matching outline. An unopened story has a thick ring and an opened one a thin ring, so the state does not rest on colour. The name truncates to one line, and the caller's label gives screen readers the full name and the state.
- `StoryRow`: a sideways list of story previews, in the order given. It never sorts. "Your story" comes first with an add badge. The strip enlarges the thumbnail named by `selectedKey`, or your own by default.
- `MediaCard`: a photo that fills the inset of a panel at one of the ratios in `src/tokens/media.ts` (4:5, 1:1, 16:9, 9:16). Any other ratio clamps to the nearest one. The dominant colour fills the card while the image loads. A value that is not `#RRGGBB` shows `MEDIA_FALLBACK_COLOR`, and `dominantColorOf` is the one place that checks it. `top` and `bottom` take a function of the overlay the card chose, so pills on it stay readable. They are for short pills only: each edge is one row and at most half the card, and a pill's text truncates to `MEDIA_OVERLAY_LINES` while screen readers get the full text. `caption` sits on the same panel and takes content of any length below the photo, which is never truncated and makes the card taller.
- `TextCard`: a text post on a panel. Up to 120 graphemes it is set in display type, up to 600 in body type, and beyond that, or with a title, it becomes an article with an excerpt. The thresholds are `TEXT_POST_LAYOUT` in `src/tokens/media.ts`. `readMore` adds a control under the excerpt. Without `expanded` it is a link that opens the full text elsewhere. With `expanded` it is a button with its expanded state that shows the full text in place. The card keeps no state: the caller holds it and passes the label that fits it.
- `TabBar`: the bottom bar. It places a segmented control in a rounded panel above the home indicator. It shows icons only, Line when idle and Fill when selected, with each destination's name for screen readers. It keeps clear of the home indicator, and an item marked `primary` is a larger round button. On Android and the web each item is a tab with its selected state. On iOS, where React Native gives the tab role no meaning, it is a selected button, and the caller's `positionLabel` names it with its place in the row, such as "Home, tab, 1 of 5". On the web only the selected tab is in the tab order: the arrow keys move focus in the reading direction, Home and End go to the first and last tab, and Enter or Space opens the focused one. The row takes the direction of the theme there, and the arrow keys follow it, so the order on screen and the keys agree even under a document in the other direction. On iOS and Android the row follows `I18nManager`. On the web an item's `tabId` becomes the tab's id and its `panelId` the tab's `aria-controls`, so the caller can relate each tab to its `tabpanel`. The bar knows nothing of the navigator: the caller passes `panelId` only while that panel is in the document, so no tab names a missing element. Native platforms ignore both.
- `EmptyState`: a decorative field of rings, a centred heading, muted copy and an optional primary action. Use it in a panel with `padding="sm"` to match photo insets.

### Overlays on photos

`overlayFor` in `src/overlay.ts` picks the scrim for pills over a photo from its dominant colour, or its luminance when the server sends one. It picks the scrim that stands out from the photo: dark on light photos, light on dark ones. Its text must meet WCAG AA over the scrimmed photo colour and also over pure white and pure black, because the pixels under a pill need not match the average. The tests check this for 4,096 colours.

## What the tests cannot show

Jest does not lay out or draw, so the tests read props and styles. Tests named `*.web.test.tsx` run with react-native-web in a DOM, for behaviour only the web build has, such as keyboard focus. They check that nothing caps text size, limits lines or fixes the height of a box that holds text, with a 60-character name, in both themes and both directions. They cannot see text that overflows because of layout alone, wrong glyph shapes, or how a scrim looks over a real photo. Check new components on a device with the largest text size and in a right-to-left locale.

## Licences

The package is part of Whitespace and licensed under AGPL-3.0-only. `Avatar` and `MediaCard` use `expo-image`, which is MIT licensed. The text helpers split text into graphemes with `unicode-segmenter`, which is MIT licensed, has no dependencies and follows the rules of Unicode 17 (UAX #29). It runs on every engine, so iOS, Android and the web split text the same way, with or without `Intl.Segmenter`. coolicons is MIT licensed, and its licence notice is in `src/icons/generated/LICENSE`. Hanken Grotesk is under the SIL Open Font Licence 1.1, and its licence ships in `@expo-google-fonts/hanken-grotesk`.

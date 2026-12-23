/**
 * The icons the app uses, by our name, with the coolicons icon each one comes
 * from. To add an icon, add one line here and run
 * `pnpm --filter @whitespace/ui icons`. Find source names at
 * https://coolicons.cool/ or in `@coolicons/svg/manifest.json`.
 *
 * Set `mirrorInRtl` for icons that point along the reading direction, such as
 * back and forward. They flip in right-to-left layouts.
 *
 * The generator and the Icon component both read this file, so it must stay
 * plain data that Node can run without a build step.
 */
export const ICON_LIST = {
  add: { source: "plus" },
  back: { source: "chevron-left", mirrorInRtl: true },
  bookmark: { source: "bookmark" },
  camera: { source: "camera" },
  checkbox: { source: "checkbox" },
  checked: { source: "checkbox-checked" },
  close: { source: "close" },
  comments: { source: "chat-circle" },
  compass: { source: "compass" },
  create: { source: "square-plus" },
  edit: { source: "pencil" },
  forward: { source: "chevron-right", mirrorInRtl: true },
  fullScreen: { source: "fullscreen" },
  fullScreenExit: { source: "fullscreen-exit" },
  heart: { source: "heart" },
  home: { source: "house" },
  key: { source: "key" },
  lock: { source: "lock" },
  message: { source: "chat" },
  more: { source: "more-horizontal" },
  pause: { source: "pause" },
  play: { source: "play" },
  refresh: { source: "reload" },
  search: { source: "search" },
  settings: { source: "settings" },
  share: { source: "share-alt" },
  signOut: { source: "log-out" },
  soundOff: { source: "volume-off" },
  soundOn: { source: "volume-high" },
  user: { source: "user" },
  users: { source: "users" },
  warning: { source: "triangle-warning" },
} as const satisfies Record<string, IconSource>;

export type IconSource = {
  /** The file name, without `.svg`, in `@coolicons/svg/<style>/round/`. */
  source: string;
  mirrorInRtl?: boolean;
};

export type IconName = keyof typeof ICON_LIST;

/** coolicons styles we generate: Line for the default state, Fill for the active one. */
export const ICON_STYLES = { line: "line/round", fill: "fill/round" } as const;

export type IconStyle = keyof typeof ICON_STYLES;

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
  archive: { source: "archive" },
  arrow: { source: "arrow-right", mirrorInRtl: true },
  back: { source: "chevron-left", mirrorInRtl: true },
  bell: { source: "bell" },
  bookmark: { source: "bookmark" },
  briefcase: { source: "briefcase" },
  building: { source: "building-1" },
  camera: { source: "camera" },
  chart: { source: "chart-bar-vertical" },
  checkbox: { source: "checkbox" },
  checked: { source: "checkbox-checked" },
  close: { source: "close" },
  comments: { source: "chat-circle" },
  compass: { source: "compass" },
  create: { source: "square-plus" },
  devices: { source: "devices" },
  download: { source: "download" },
  edit: { source: "pencil" },
  eye: { source: "eye" },
  flag: { source: "flag" },
  folder: { source: "folder" },
  forward: { source: "chevron-right", mirrorInRtl: true },
  fullScreen: { source: "fullscreen" },
  fullScreenExit: { source: "fullscreen-exit" },
  globe: { source: "globe" },
  heart: { source: "heart" },
  home: { source: "house" },
  info: { source: "info" },
  key: { source: "key" },
  laptop: { source: "laptop" },
  lock: { source: "lock" },
  mail: { source: "mail" },
  megaphone: { source: "megaphone" },
  message: { source: "chat" },
  more: { source: "more-horizontal" },
  open: { source: "chevron-down" },
  pause: { source: "pause" },
  photo: { source: "image" },
  place: { source: "map-pin" },
  play: { source: "play" },
  refresh: { source: "reload" },
  search: { source: "search" },
  send: { source: "paper-plane", mirrorInRtl: true },
  settings: { source: "settings" },
  share: { source: "share-alt" },
  shield: { source: "shield" },
  signOut: { source: "log-out" },
  sound: { source: "waveform" },
  soundOff: { source: "volume-off" },
  soundOn: { source: "volume-high" },
  storage: { source: "cloud" },
  tag: { source: "tag" },
  text: { source: "text" },
  trash: { source: "trash" },
  user: { source: "user" },
  users: { source: "users" },
  video: { source: "video" },
  wallet: { source: "wallet" },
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

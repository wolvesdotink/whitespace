// The camera of the composer and the story writer, for a photo or a video. A
// phone opens its own camera app; the web build has a small screen of its
// own, for photos. What it takes arrives as a picked file does, so the same
// copy without place, date and camera details is all that is ever published.

import type { PickedPhoto } from "./prepare";

/** Whose photo or video it is, for one that outlives the app (`Camera.left`). */
export type CameraUse = "post" | "story";

/** Which way a camera looks: at the person, or away. */
export type Facing = "user" | "environment";

/** What the camera of a browser sees, for as long as it stands open. */
export type Viewfinder<Taken = PickedPhoto> = {
  /** Draws it into `place`, from now on. */
  readonly show: (place: HTMLElement, label: string) => void;
  /** The picture it sees now, or `null` if it gives none. */
  readonly shoot: () => Promise<Taken | null>;
  /** The way the device's other camera looks, if it has one. */
  readonly other: Facing | null;
  /** Hears that the camera went away by itself: unplugged, or no longer allowed. */
  readonly onEnd: (listener: () => void) => void;
  /** Turns the camera off. */
  readonly stop: () => void;
};

export type Shot<Taken = PickedPhoto> =
  | { readonly kind: "taken"; readonly taken: Taken }
  | { readonly kind: "viewfinder"; readonly finder: Viewfinder<Taken> }
  /** The person went back without taking anything. */
  | { readonly kind: "closed" }
  /** The person, or a setting of theirs, does not allow the camera. */
  | { readonly kind: "refused" }
  /** The device has no camera, or another app holds it. */
  | { readonly kind: "none" };

export type Camera<Taken = PickedPhoto> = {
  /** Whether it is a phone's own camera app, and not a screen of ours. */
  readonly isSystem: boolean;
  /** Whether `open` asks the person for the permission first, as far as the platform says. */
  readonly asks: () => Promise<boolean>;
  readonly open: (use: CameraUse | null, facing?: Facing) => Promise<Shot<Taken>>;
  /**
   * What the phone's camera handed over for `use` after the system
   * had ended the app to free memory for it. It is handed out once.
   */
  readonly left: (use: CameraUse) => Promise<Taken | null>;
};

/** What a refusal calls the photo, which has no name of its own. */
export const SHOT_NAME = "camera.jpg";

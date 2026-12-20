// Whether a story was published from this device: one flag, kept in the
// browser's local storage under `whitespace.storyPublished`. It holds
// nothing about what was written, nor which account wrote it, and no
// request carries it. Another device, a cleared storage or a platform
// without local storage starts without it.

/** One yes-or-no this device remembers. */
export type DeviceFlag = { readonly get: () => boolean; readonly set: () => void };

const KEY = "whitespace.storyPublished";

/**
 * The flag in `storage`, or in memory where there is none or it fails. A
 * value that a write could not keep still holds for this page.
 */
export function storedFlag(storage: Storage | undefined): DeviceFlag {
  let here = false;
  return {
    get: () => {
      if (here) return true;
      try {
        return storage?.getItem(KEY) === "1";
      } catch {
        return false;
      }
    },
    set: () => {
      here = true;
      try {
        storage?.setItem(KEY, "1");
      } catch {
        // The memory copy keeps it for this page.
      }
    },
  };
}

/** The flag of this device. */
export const storyPublishedHere: DeviceFlag = storedFlag(
  typeof localStorage === "undefined" ? undefined : localStorage,
);

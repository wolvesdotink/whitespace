/** Written by scripts/phone-notices.mjs. */
export const phoneNotices = async () =>
  (await import("../../licenses/generated/android.json")).default;

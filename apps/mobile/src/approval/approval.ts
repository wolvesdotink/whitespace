// What the pages of an approval give the session (identity protocol section
// 22): a device that is signed in lets a new one in, over a code that one of
// the two shows and the other scans.

import type {
  ApproveDeviceOptions,
  KeyFrom,
  SignInByApprovalOptions,
  WhitespaceCrypto,
} from "@whitespace/crypto";
import type { Problem } from "../session/problems";

/** Where a device that is signed in lets another one in. */
export const ADD_DEVICE_PATH = "/add-device";

/** Draws the code of an approval, and finds it in the picture of a camera. */
export type Codes = Pick<WhitespaceCrypto, "drawCode" | "readCode">;

type Asks = {
  /** Hears why a request is tried again, and `null` once one got through. */
  readonly onTrouble: (problem: Problem | null) => void;
};

/** What the new device shows and asks. */
export type NewDeviceAsks = Asks &
  Pick<SignInByApprovalOptions, "code" | "signal" | "showCode" | "showDigits" | "confirm">;

/** What the device that is signed in shows and asks. */
export type AddDeviceAsks = Asks &
  Pick<ApproveDeviceOptions, "code" | "signal" | "showCode" | "askDigits"> & {
    /**
     * Asks whether to sign in the new device, and what opens the key to the
     * account: `from` is `null` for the key that this device still holds.
     * `null` on a no. `problem` says why the last one opened nothing.
     */
    readonly askKey: (problem: Problem | null) => Promise<{ readonly from: KeyFrom | null } | null>;
  };

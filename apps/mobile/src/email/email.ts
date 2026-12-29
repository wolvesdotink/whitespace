import type { AddressState, KeyFrom, SignAddressOptions, SignedAddress } from "@whitespace/crypto";
import type { Outcome } from "../session/controller";

export const EMAIL_PATH = "/email-address";

/** The address of the account, as far as this device could check it. */
export type EmailState = AddressState;

/** What the root key says next: `before` is the statement that the person saw. */
export type EmailChange = Pick<SignAddressOptions, "before" | "address">;

export type EmailApi = {
  /** `null` where the hub keeps no addresses. Then the app shows nothing about them. */
  read(): Promise<Outcome<EmailState | null>>;
  /** Signs the next statement. `from` is `null` for the key that this device still holds. */
  sign(from: KeyFrom | null, change: EmailChange): Promise<Outcome<SignedAddress>>;
  /** Has the hub send a code of 8 digits to `address`. It ends the one before. */
  askCode(address: string, language: "de" | "en"): Promise<Outcome<null>>;
  /** Sends a statement, with the code where it is for a new address. After a lost answer send the same one again. */
  send(signed: SignedAddress, code: string | null): Promise<Outcome<null>>;
};

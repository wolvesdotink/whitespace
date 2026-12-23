/**
 * Whether people may connect a computer of their own. Off until the hub
 * sends uploads there: a connected computer would do nothing. The hub's
 * switch and this one go on together (decision 0005, steps 11 and 12). Only
 * a test build sets the variable.
 */
export const OWN_COMPUTER_OPEN = process.env.EXPO_PUBLIC_OWN_COMPUTER === "open";

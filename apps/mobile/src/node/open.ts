/**
 * Whether the app shows the way to connect a computer of one's own. Off unless
 * the build says so. The hub's switch, `WS_API_STORAGE_NODES`, goes on first:
 * until then it refuses every new computer. A build for a hub with connected
 * computers stays open, since their owners give a new address here
 * (docs/deploy.md, "Photos on people's own computers").
 */
export const OWN_COMPUTER_OPEN = process.env.EXPO_PUBLIC_OWN_COMPUTER === "open";

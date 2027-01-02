// Metro, as Expo configures it, but a `.wasm` file is an asset: the export serves
// the client core under a name with its hash, as the one of apps/mobile does.

const { getDefaultConfig } = require("expo/metro-config");

const config = getDefaultConfig(__dirname);
config.resolver.assetExts.push("wasm");

module.exports = config;

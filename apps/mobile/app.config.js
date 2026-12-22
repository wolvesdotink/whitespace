// app.json, and what the generated projects need of the app's own words: the
// two sentences of a push, which the phone shows while the app is closed.

const words = (language) => {
  const text = require(`../../packages/i18n/messages/${language}.json`);
  return {
    push_title: text["push.title"],
    push_body: text["push.body"],
    push_channel: text["push.heading"],
  };
};

const locale = (language) => ({
  ios: { "Localizable.strings": words(language) },
  android: words(language),
});

module.exports = ({ config }) => ({
  ...config,
  ios: {
    ...config.ios,
    // `development` or `production`, by the build (modules/push/ios).
    entitlements: { "aps-environment": "$(APS_ENVIRONMENT)" },
  },
  locales: { en: locale("en"), de: locale("de") },
});

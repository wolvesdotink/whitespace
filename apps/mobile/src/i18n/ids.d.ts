import type { MessageId } from "@whitespace/i18n";

declare global {
  // Makes react-intl check message ids against `MessageId`, so a typo in an id
  // is a type error in this app. The admin app has other messages, and its
  // browser test reads this app's.
  namespace FormatjsIntl {
    interface Message {
      ids: MessageId;
    }
  }
}

import { PillButton } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { NoticePanel } from "../devices/NoticePanel";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { dayOf } from "../passkeys/passkeys";
import { EMAIL_PATH } from "./email";
import type { AddressNews } from "./known";

/**
 * That the email address of the account is another one, or is for something
 * else, and not by this device. Whoever did it had the key to the account, so
 * somebody else's is a reason for a new one.
 */
export function AddressNotice({
  news,
  dismiss,
  wasSomeoneElse,
}: {
  news: AddressNews;
  dismiss: () => void;
  wasSomeoneElse: () => void;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { how, day } = news;
  const what =
    how === "went"
      ? intl.formatMessage({ id: "email.news.went" })
      : intl.formatMessage(
          { id: `email.news.${how}` },
          {
            address: isolate(news.address.text),
            wayBack: news.address.use === "way-back" ? "yes" : "no",
          },
        );
  const when =
    day === null
      ? ""
      : ` ${intl.formatMessage({ id: "email.news.day" }, { day: dayOf(intl, day * 86_400) })}`;
  return (
    <NoticePanel sentence={`${what}${when}`} help={intl.formatMessage({ id: "email.news.help" })}>
      <PillButton label={intl.formatMessage({ id: "devices.dismiss" })} onPress={dismiss} />
      <PillButton label={intl.formatMessage({ id: "email.title" })} {...linkTo(EMAIL_PATH)} />
      <PillButton
        label={intl.formatMessage({ id: "devices.someoneElse" })}
        onPress={wasSomeoneElse}
      />
    </NoticePanel>
  );
}

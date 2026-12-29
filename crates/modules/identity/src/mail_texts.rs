//! The words of the hub's emails: section 7 of
//! `docs/decisions/0016-sign-in.md`.
//!
//! The mail provider reads them, and so does whoever holds the mailbox. So
//! none names an account, and none has a link: a mail with one teaches people
//! to follow the next. The one about a way back that runs has the only one,
//! because somebody without a device has nothing else to stop it with. No hub
//! may take addresses before the web app has the page behind it (step 12 of
//! that decision).

use time::{Date, OffsetDateTime};

use crate::email_key::Language;

/// What a mail says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Message<'a> {
    /// The code that confirms the address of an account.
    Confirm {
        code: &'a str,
        until: OffsetDateTime,
    },
    /// The code for the way back into an account.
    WayBack {
        code: &'a str,
        until: OffsetDateTime,
    },
    /// The code for its last step.
    Finish {
        code: &'a str,
        until: OffsetDateTime,
    },
    /// Somebody asked for the way back, and no account has the address.
    NoAccount,
    /// Somebody asked for it, and the account with this address allows none.
    NoWayBack,
    NewDevice(OffsetDateTime),
    NewRootKey(OffsetDateTime),
    /// To the address before.
    AddressChanged(OffsetDateTime),
    AddressRemoved(OffsetDateTime),
    WayBackOn(OffsetDateTime),
    WayBackOff(OffsetDateTime),
    AccountDeleted(OffsetDateTime),
    /// Somebody began the way back by mail, and `link` stops it.
    WayBackRuns {
        began: OffsetDateTime,
        opens: OffsetDateTime,
        link: &'a str,
    },
    /// It can finish now, on the device that began it.
    WayBackReady {
        began: OffsetDateTime,
        ends: OffsetDateTime,
        link: &'a str,
    },
    WayBackStopped(OffsetDateTime),
    WayBackLapsed(OffsetDateTime),
    /// A new device has the account.
    WayBackDone(OffsetDateTime),
    /// The money of the account, or of an organisation that it owns, goes to
    /// another bank account, from `opens` on.
    PayoutBank {
        found: OffsetDateTime,
        opens: OffsetDateTime,
        of_organisation: bool,
    },
}

const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_DE: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];

fn date(date: Date, language: Language) -> String {
    let (day, year) = (date.day(), date.year());
    let month = usize::from(u8::from(date.month())).saturating_sub(1);
    let name = |names: [&'static str; 12]| names.get(month).copied().unwrap_or_default();
    match language {
        Language::English => format!("{day} {} {year}", name(MONTHS_EN)),
        Language::German => format!("{day}. {} {year}", name(MONTHS_DE)),
    }
}

fn clock(at: OffsetDateTime, language: Language) -> String {
    let (hour, minute) = (at.hour(), at.minute());
    match language {
        Language::English => format!("{hour:02}:{minute:02} UTC"),
        Language::German => format!("{hour:02}:{minute:02} Uhr UTC"),
    }
}

fn moment(at: OffsetDateTime, language: Language) -> String {
    let joint = match language {
        Language::English => "at",
        Language::German => "um",
    };
    format!(
        "{} {joint} {}",
        date(at.date(), language),
        clock(at, language)
    )
}

/// The subject and the text.
pub(crate) fn words(message: Message<'_>, language: Language) -> (&'static str, String) {
    match language {
        Language::English => english(message),
        Language::German => german(message),
    }
}

fn english(message: Message<'_>) -> (&'static str, String) {
    const NEVER: &str = "Enter it only in the Whitespace app. Nobody from Whitespace ever asks you \
                         for it, not in a mail, not on the phone and not in a message.";
    /// Only the root key signs what these mails tell of, so nothing but a new one
    /// ends it. A device that signed in less than 14 days ago cannot make one,
    /// but for the one that created the account.
    const NEW_KEY: &str = "If it was not you, somebody had the key to your account. Open Whitespace \
                           on the device where you created the account, or on one where you signed \
                           in more than 14 days ago. Under “Devices of your account”, make a new \
                           key and choose only what you know.";
    let at = |at| moment(at, Language::English);
    match message {
        Message::Confirm { code, until } => (
            "Your code to confirm this address",
            format!(
                "Somebody wants to add this address to a Whitespace account.\n\n\
                 The code to confirm this address: {code}\n\n\
                 It works until {}. {NEVER}\n\n\
                 If this was not you, do nothing. Without the code nobody can add your address.\n",
                clock(until, Language::English)
            ),
        ),
        Message::WayBack { code, until } => (
            "Your code to get back into your account",
            format!(
                "Somebody wants to get back into a Whitespace account with this address.\n\n\
                 The code to get back into the account: {code}\n\n\
                 It works until {}. {NEVER}\n\n\
                 If this was not you, do nothing and tell nobody the code.\n",
                clock(until, Language::English)
            ),
        ),
        Message::Finish { code, until } => (
            "Your code for the last step into your account",
            format!(
                "Somebody wants to take over a Whitespace account with this address now. The time \
                 to stop it is almost over.\n\n\
                 The code for the last step: {code}\n\n\
                 It works until {}. {NEVER}\n\n\
                 If this was not you, tell nobody the code. Stop it on a device where you are \
                 signed in, or on the page in our mails before this one.\n",
                clock(until, Language::English)
            ),
        ),
        Message::NoAccount => (
            "No Whitespace account has this address",
            "Somebody wants to get back into a Whitespace account with this address.\n\n\
             No account has this address. If you had one, it was deleted or has another address.\n\n\
             If this was not you, do nothing.\n"
                .to_owned(),
        ),
        Message::NoWayBack => (
            "This address opens no way back",
            "Somebody wants to get back into a Whitespace account with this address.\n\n\
             An account has this address, but only for news about the account. Nobody gets into it \
             by mail. To get in, use a passkey, a key file or a device that is signed in.\n\n\
             If this was not you, do nothing.\n"
                .to_owned(),
        ),
        Message::NewDevice(when) => (
            "A new device signed in",
            format!(
                "A new device signed in to a Whitespace account with this address on {}.\n\n\
                 If this was you, do nothing.\n\n\
                 If it was not you, open Whitespace on a device you used before. Go to the devices \
                 of your account and block the new one.\n",
                at(when)
            ),
        ),
        Message::NewRootKey(when) => (
            "Your account has a new key",
            format!(
                "A Whitespace account with this address got a new key on {}. Of what opened the \
                 account before, only the passkeys and key files that were chosen then still do. \
                 Devices that were not chosen are signed out.\n\n\
                 If this was you, do nothing.\n\n\
                 If it was not you, open Whitespace on a device you used before and look at the \
                 devices of your account.\n",
                at(when)
            ),
        ),
        Message::AddressChanged(when) => (
            "Your address was replaced",
            format!(
                "A Whitespace account had this address. It got another one on {}. This one gets \
                 no more mails about the account.\n\n\
                 If this was you, do nothing.\n\n\
                 {NEW_KEY} The new key keeps the other address, so enter yours again after that, \
                 under “Email address”.\n",
                at(when)
            ),
        ),
        Message::AddressRemoved(when) => (
            "Your address was removed",
            format!(
                "A Whitespace account had this address. Somebody removed it on {}. It gets no more \
                 mails about the account.\n\n\
                 If this was you, do nothing.\n\n\
                 {NEW_KEY} After that, add your address again under “Email address”.\n",
                at(when)
            ),
        ),
        Message::WayBackOn(when) => (
            "The way back by mail is on",
            format!(
                "Somebody switched on the way back by mail for a Whitespace account with this \
                 address on {}. From now on, whoever reads this mailbox can ask for the account. If \
                 nobody stops it, they have the account after 14 days.\n\n\
                 If this was you, do nothing.\n\n\
                 {NEW_KEY} The new key does not switch the way back off, so do that after it, under \
                 “Email address”.\n",
                at(when)
            ),
        ),
        Message::WayBackOff(when) => (
            "The way back by mail is off",
            format!(
                "Somebody switched off the way back by mail for a Whitespace account with this \
                 address on {}. Nobody gets into the account with this address any more. It still \
                 gets mails when something happens to the account.\n\n\
                 If this was you, do nothing.\n\n\
                 {NEW_KEY} After that, you can switch the way back on again under “Email address”.\n",
                at(when)
            ),
        ),
        Message::AccountDeleted(when) => (
            "Your account was deleted",
            format!(
                "A Whitespace account with this address was deleted on {}. Whitespace deletes \
                 this address too, within an hour.\n\n\
                 Nobody can bring the account back.\n\n\
                 If this was not you, write to Whitespace at once. The app shows the address under \
                 “Contact points”, also to somebody who is not signed in. If people gave this \
                 account money, some of it can still be waiting, and Whitespace can hold it back.\n",
                at(when)
            ),
        ),
        Message::WayBackRuns { began, opens, link } => (
            "Somebody wants to take over your account",
            format!(
                "On {} somebody asked to take over a Whitespace account with this address. They \
                 had a code from this mailbox.\n\n\
                 If nobody stops it, they can have the account from {}. Until then it goes on as it \
                 is.\n\n\
                 If this was you, do nothing.\n\n\
                 If it was not you, stop it on a device where you are signed in, or on this page: \
                 {link}\n\n\
                 Then change the password of this mailbox. Somebody else can read it.\n",
                at(began),
                at(opens)
            ),
        ),
        Message::WayBackReady { began, ends, link } => (
            "The last step into your account is open",
            format!(
                "On {} somebody asked to take over a Whitespace account with this address. Nobody \
                 stopped it, so they can have the account now.\n\n\
                 If this was you, you can go on now, on the device where you began. You have time \
                 until {}.\n\n\
                 If it was not you, stop it at once, on a device where you are signed in, or on \
                 this page: {link}\n\n\
                 Then change the password of this mailbox. Somebody else can read it.\n",
                at(began),
                at(ends)
            ),
        ),
        Message::WayBackStopped(when) => (
            "Nobody takes over your account",
            format!(
                "Somebody wanted to take over a Whitespace account with this address. It was \
                 stopped on {}.\n\n\
                 If somebody else began it, change the password of this mailbox. Whoever can read \
                 it can begin again.\n",
                at(when)
            ),
        ),
        Message::WayBackLapsed(when) => (
            "The way back into your account has ended",
            format!(
                "Somebody wanted to get back into a Whitespace account with this address and did \
                 not finish in time. It ended on {}. The account is as it was.\n\n\
                 If this was you, you can begin again in the Whitespace app.\n",
                at(when)
            ),
        ),
        Message::WayBackDone(when) => (
            "A new device has your account",
            format!(
                "A new device took over a Whitespace account with this address on {}, with a code \
                 from this mailbox. Every device that was signed in before is signed out.\n\n\
                 If this was you, do nothing.\n\n\
                 If it was not you, change the password of this mailbox. Then ask for the account \
                 back in the Whitespace app.\n",
                at(when)
            ),
        ),
        Message::PayoutBank {
            found,
            opens,
            of_organisation,
        } => {
            let (subject, whose, was_you) = if of_organisation {
                (
                    "Your organisation has a new bank account for money",
                    "The money of an organisation that you own, with a Whitespace account with \
                     this address,",
                    "If you or another owner did this",
                )
            } else {
                (
                    "Your money goes to a new bank account",
                    "The money for a Whitespace account with this address",
                    "If this was you",
                )
            };
            let text = format!(
                "{whose} goes to a new bank account. Whitespace found it at the payment provider \
                 on {}. No money goes there before {}.\n\n\
                 {was_you}, do nothing.\n\n\
                 If not, somebody else got into the login at the payment provider. Open Whitespace \
                 on a device you used before and go to “Receive money”. From there, go to the \
                 payment provider, enter the right bank account and secure your login there. Then \
                 look at the devices of your account.\n\n\
                 If you cannot get in, or the account is gone by then, write to Whitespace before \
                 that day. The app shows the address under “Contact points”, also to somebody who \
                 is not signed in. Whitespace can hold the money back.\n",
                at(found),
                at(opens)
            );
            (subject, text)
        }
    }
}

fn german(message: Message<'_>) -> (&'static str, String) {
    const NEVER: &str = "Gib ihn nur in der Whitespace-App ein. Niemand von Whitespace fragt dich \
                         je danach, nicht per Mail, nicht am Telefon und nicht in einer Nachricht.";
    /// As in [`english`].
    const NEW_KEY: &str = "Wenn nicht, hatte jemand den Schlüssel zu deinem Konto. Öffne Whitespace \
                           auf dem Gerät, auf dem du das Konto angelegt hast, oder auf einem, auf \
                           dem du dich vor mehr als 14 Tagen angemeldet hast. Leg dort unter „Geräte deines Kontos“ einen neuen Schlüssel an und wähle \
                           nur aus, was du kennst.";
    let at = |at| moment(at, Language::German);
    match message {
        Message::Confirm { code, until } => (
            "Dein Code, um diese Adresse zu bestätigen",
            format!(
                "Jemand will diese Adresse einem Whitespace-Konto hinzufügen.\n\n\
                 Der Code, um diese Adresse zu bestätigen: {code}\n\n\
                 Er gilt bis {}. {NEVER}\n\n\
                 Wenn du das nicht warst, musst du nichts tun. Ohne den Code kann niemand deine \
                 Adresse hinzufügen.\n",
                clock(until, Language::German)
            ),
        ),
        Message::WayBack { code, until } => (
            "Dein Code, um wieder in dein Konto zu kommen",
            format!(
                "Jemand will wieder in ein Whitespace-Konto mit dieser Adresse kommen.\n\n\
                 Der Code, um wieder in das Konto zu kommen: {code}\n\n\
                 Er gilt bis {}. {NEVER}\n\n\
                 Wenn du das nicht warst, tu nichts und gib den Code niemandem.\n",
                clock(until, Language::German)
            ),
        ),
        Message::Finish { code, until } => (
            "Dein Code für den letzten Schritt in dein Konto",
            format!(
                "Jemand will jetzt ein Whitespace-Konto mit dieser Adresse übernehmen. Die Zeit, \
                 es zu stoppen, ist fast vorbei.\n\n\
                 Der Code für den letzten Schritt: {code}\n\n\
                 Er gilt bis {}. {NEVER}\n\n\
                 Wenn du das nicht warst, gib den Code niemandem. Stoppe es auf einem Gerät, auf \
                 dem du angemeldet bist, oder auf der Seite in unseren Mails davor.\n",
                clock(until, Language::German)
            ),
        ),
        Message::NoAccount => (
            "Kein Whitespace-Konto hat diese Adresse",
            "Jemand will wieder in ein Whitespace-Konto mit dieser Adresse kommen.\n\n\
             Kein Konto hat diese Adresse. Wenn du eins hattest, wurde es gelöscht oder hat eine \
             andere Adresse.\n\n\
             Wenn du das nicht warst, musst du nichts tun.\n"
                .to_owned(),
        ),
        Message::NoWayBack => (
            "Diese Adresse öffnet keinen Weg zurück",
            "Jemand will wieder in ein Whitespace-Konto mit dieser Adresse kommen.\n\n\
             Ein Konto hat diese Adresse, aber nur für Nachrichten zu dem Konto. Per Mail kommt \
             niemand hinein. Dafür brauchst du einen Passkey, eine Schlüsseldatei oder ein \
             angemeldetes Gerät.\n\n\
             Wenn du das nicht warst, musst du nichts tun.\n"
                .to_owned(),
        ),
        Message::NewDevice(when) => (
            "Ein neues Gerät hat sich angemeldet",
            format!(
                "Ein neues Gerät hat sich am {} bei einem Whitespace-Konto mit dieser Adresse \
                 angemeldet.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 Wenn nicht, öffne Whitespace auf einem Gerät, das du schon länger nutzt. Geh zu \
                 den Geräten deines Kontos und sperre das neue.\n",
                at(when)
            ),
        ),
        Message::NewRootKey(when) => (
            "Dein Konto hat einen neuen Schlüssel",
            format!(
                "Ein Whitespace-Konto mit dieser Adresse hat am {} einen neuen Schlüssel bekommen. \
                 Von dem, was das Konto bisher geöffnet hat, öffnen es nur noch die Passkeys und \
                 Schlüsseldateien, die dabei ausgewählt wurden. Geräte, die nicht ausgewählt \
                 wurden, sind abgemeldet.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 Wenn nicht, öffne Whitespace auf einem Gerät, das du schon länger nutzt, und \
                 sieh dir die Geräte deines Kontos an.\n",
                at(when)
            ),
        ),
        Message::AddressChanged(when) => (
            "Deine Adresse wurde ersetzt",
            format!(
                "Ein Whitespace-Konto hatte diese Adresse. Seit dem {} hat es eine andere. An \
                 diese hier kommen keine Mails mehr zu dem Konto.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 {NEW_KEY} Der neue Schlüssel behält die andere Adresse. Trag deine deshalb danach \
                 unter „E-Mail-Adresse“ wieder ein.\n",
                at(when)
            ),
        ),
        Message::AddressRemoved(when) => (
            "Deine Adresse wurde entfernt",
            format!(
                "Ein Whitespace-Konto hatte diese Adresse. Jemand hat sie am {} entfernt. An sie \
                 kommen keine Mails mehr zu dem Konto.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 {NEW_KEY} Füge deine Adresse danach unter „E-Mail-Adresse“ wieder hinzu.\n",
                at(when)
            ),
        ),
        Message::WayBackOn(when) => (
            "Der Weg zurück per Mail ist an",
            format!(
                "Jemand hat am {} für ein Whitespace-Konto mit dieser Adresse den Weg zurück per \
                 Mail eingeschaltet. Wer dieses Postfach liest, kann ab jetzt nach dem Konto \
                 fragen. Wenn das niemand stoppt, bekommt diese Person es nach 14 Tagen.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 {NEW_KEY} Der neue Schlüssel schaltet den Weg zurück nicht aus. Tu das deshalb \
                 danach unter „E-Mail-Adresse“.\n",
                at(when)
            ),
        ),
        Message::WayBackOff(when) => (
            "Der Weg zurück per Mail ist aus",
            format!(
                "Jemand hat am {} für ein Whitespace-Konto mit dieser Adresse den Weg zurück per \
                 Mail ausgeschaltet. Mit dieser Adresse kommt niemand mehr in das Konto. Mails zu \
                 dem Konto kommen weiter an sie.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 {NEW_KEY} Den Weg zurück kannst du danach unter „E-Mail-Adresse“ wieder \
                 einschalten.\n",
                at(when)
            ),
        ),
        Message::AccountDeleted(when) => (
            "Dein Konto wurde gelöscht",
            format!(
                "Ein Whitespace-Konto mit dieser Adresse wurde am {} gelöscht. Whitespace löscht \
                 auch diese Adresse, innerhalb einer Stunde.\n\n\
                 Niemand kann das Konto zurückholen.\n\n\
                 Wenn du das nicht warst, schreib Whitespace sofort. Die App zeigt die Adresse \
                 unter „Kontaktstellen“, auch wenn du nicht angemeldet bist. Wenn Leute diesem \
                 Konto Geld gegeben haben, kann etwas davon noch warten, und Whitespace kann es \
                 zurückhalten.\n",
                at(when)
            ),
        ),
        Message::WayBackRuns { began, opens, link } => (
            "Jemand will dein Konto übernehmen",
            format!(
                "Am {} wollte jemand ein Whitespace-Konto mit dieser Adresse übernehmen. Dafür \
                 hatte die Person einen Code aus diesem Postfach.\n\n\
                 Wenn niemand es stoppt, kann sie das Konto ab dem {} haben. Bis dahin bleibt es, \
                 wie es ist.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 Wenn nicht, stoppe es auf einem Gerät, auf dem du angemeldet bist, oder auf \
                 dieser Seite: {link}\n\n\
                 Ändere dann das Passwort dieses Postfachs. Jemand anderes kann es lesen.\n",
                at(began),
                at(opens)
            ),
        ),
        Message::WayBackReady { began, ends, link } => (
            "Der letzte Schritt in dein Konto ist offen",
            format!(
                "Am {} wollte jemand ein Whitespace-Konto mit dieser Adresse übernehmen. Niemand \
                 hat es gestoppt, also kann die Person das Konto jetzt haben.\n\n\
                 Wenn du das warst, kannst du jetzt weitermachen, auf dem Gerät, auf dem du \
                 angefangen hast. Du hast Zeit bis zum {}.\n\n\
                 Wenn nicht, stoppe es sofort, auf einem Gerät, auf dem du angemeldet bist, oder \
                 auf dieser Seite: {link}\n\n\
                 Ändere dann das Passwort dieses Postfachs. Jemand anderes kann es lesen.\n",
                at(began),
                at(ends)
            ),
        ),
        Message::WayBackStopped(when) => (
            "Niemand übernimmt dein Konto",
            format!(
                "Jemand wollte ein Whitespace-Konto mit dieser Adresse übernehmen. Das wurde am {} \
                 gestoppt.\n\n\
                 Wenn jemand anderes damit angefangen hat, ändere das Passwort dieses Postfachs. \
                 Wer es lesen kann, kann wieder anfangen.\n",
                at(when)
            ),
        ),
        Message::WayBackLapsed(when) => (
            "Der Weg zurück in dein Konto ist abgelaufen",
            format!(
                "Jemand wollte wieder in ein Whitespace-Konto mit dieser Adresse kommen und wurde \
                 nicht rechtzeitig fertig. Das ist am {} abgelaufen. Das Konto ist, wie es war.\n\n\
                 Wenn du das warst, kannst du in der Whitespace-App neu anfangen.\n",
                at(when)
            ),
        ),
        Message::WayBackDone(when) => (
            "Ein neues Gerät hat dein Konto",
            format!(
                "Ein neues Gerät hat am {} ein Whitespace-Konto mit dieser Adresse übernommen, mit \
                 einem Code aus diesem Postfach. Alle Geräte, die vorher angemeldet waren, sind \
                 abgemeldet.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 Wenn nicht, ändere das Passwort dieses Postfachs. Hol dir dann das Konto in der \
                 Whitespace-App zurück.\n",
                at(when)
            ),
        ),
        Message::PayoutBank {
            found,
            opens,
            of_organisation,
        } => {
            let (subject, whose, was_you) = if of_organisation {
                (
                    "Deine Organisation hat ein neues Bankkonto für Geld",
                    "Das Geld einer Organisation, in der du mit einem Whitespace-Konto mit dieser \
                     Adresse Owner bist,",
                    "Wenn das jemand von euch Ownern war",
                )
            } else {
                (
                    "Dein Geld geht an ein neues Bankkonto",
                    "Das Geld für ein Whitespace-Konto mit dieser Adresse",
                    "Wenn du das warst",
                )
            };
            let text = format!(
                "{whose} geht an ein neues Bankkonto. Whitespace hat es am {} beim Zahlungsdienst \
                 gefunden. Vor dem {} geht kein Geld dorthin.\n\n\
                 {was_you}, musst du nichts tun.\n\n\
                 Wenn nicht, ist jemand anderes in den Zugang beim Zahlungsdienst gekommen. Öffne \
                 Whitespace auf einem Gerät, das du schon länger nutzt, und geh zu „Geld \
                 bekommen“. Von dort kommst du zum Zahlungsdienst. Gib da das richtige Bankkonto \
                 an und sichere deinen Zugang. Sieh dir dann die Geräte deines Kontos an.\n\n\
                 Wenn du nicht hineinkommst oder es das Konto dann nicht mehr gibt, schreib \
                 Whitespace vor diesem Tag. Die App zeigt die Adresse unter „Kontaktstellen“, auch \
                 wenn du nicht angemeldet bist. Whitespace kann das Geld zurückhalten.\n",
                at(found),
                at(opens)
            );
            (subject, text)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_mail_says_when_in_its_language_and_only_two_have_a_link() {
        let when = OffsetDateTime::from_unix_timestamp(1_804_410_360).unwrap();
        let code = "01234567";
        let codes = [
            Message::Confirm { code, until: when },
            Message::WayBack { code, until: when },
            Message::Finish { code, until: when },
        ];
        let notices = [
            Message::NewDevice(when),
            Message::NewRootKey(when),
            Message::AddressChanged(when),
            Message::AddressRemoved(when),
            Message::WayBackOn(when),
            Message::WayBackOff(when),
            Message::AccountDeleted(when),
            Message::WayBackStopped(when),
            Message::WayBackLapsed(when),
            Message::WayBackDone(when),
            Message::PayoutBank {
                found: when - time::Duration::days(14),
                opens: when,
                of_organisation: false,
            },
            Message::PayoutBank {
                found: when - time::Duration::days(14),
                opens: when,
                of_organisation: true,
            },
        ];
        let mut subjects = HashSet::new();
        for (language, time, day, never, new_key) in [
            (
                Language::English,
                "09:06 UTC",
                "7 March 2027 at",
                "Nobody from Whitespace ever asks",
                "make a new key",
            ),
            (
                Language::German,
                "09:06 Uhr UTC",
                "7. März 2027 um",
                "Niemand von Whitespace fragt",
                "einen neuen Schlüssel an",
            ),
        ] {
            let mut texts = Vec::new();
            for message in codes {
                let (subject, text) = words(message, language);
                assert!(text.contains(code) && text.contains(never), "{text}");
                assert!(text.contains(time) && !subject.contains(code), "{text}");
                texts.push((subject, text));
            }
            for message in notices {
                let (subject, text) = words(message, language);
                assert!(text.contains(&format!("{day} {time}")), "{text}");
                let needs_root_key = matches!(
                    message,
                    Message::AddressChanged(_)
                        | Message::AddressRemoved(_)
                        | Message::WayBackOn(_)
                        | Message::WayBackOff(_)
                );
                assert_eq!(text.contains(new_key), needs_root_key, "{text}");
                texts.push((subject, text));
            }
            texts.push(words(Message::NoAccount, language));
            texts.push(words(Message::NoWayBack, language));
            let link = "https://app.example/stop#abc";
            let (began, opens) = (when, when + time::Duration::days(14));
            for message in [
                Message::WayBackRuns { began, opens, link },
                Message::WayBackReady {
                    began: when - time::Duration::days(14),
                    ends: when,
                    link,
                },
            ] {
                let (subject, text) = words(message, language);
                assert_eq!(text.matches(link).count(), 1, "{text}");
                assert!(text.contains(&format!("{day} {time}")), "{text}");
                texts.push((subject, text.replace(link, "")));
            }
            for (subject, text) in texts {
                assert!(subjects.insert(subject), "{subject} twice");
                // A passkey or a key file opens an account without the 24 words.
                for not in ["http", "www.", "://", "  ", " words", "Wörter"] {
                    assert!(!text.contains(not), "{text}");
                }
            }
        }
    }
}

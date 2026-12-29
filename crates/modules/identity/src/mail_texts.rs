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
    /// Somebody asked for the way back, and no account has the address.
    NoAccount,
    /// Somebody asked for it, and the account with this address allows none.
    NoWayBack,
    NewDevice(OffsetDateTime),
    NewRootKey(OffsetDateTime),
    /// To the address before.
    AddressChanged(OffsetDateTime),
    AddressRemoved(OffsetDateTime),
    WayBackOff(OffsetDateTime),
    AccountDeleted(OffsetDateTime),
    /// Somebody began the way back by mail, and `link` stops it.
    WayBackRuns {
        began: OffsetDateTime,
        opens: OffsetDateTime,
        link: &'a str,
    },
    WayBackStopped(OffsetDateTime),
    WayBackLapsed(OffsetDateTime),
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
            "Your recovery words were replaced",
            format!(
                "The recovery words of a Whitespace account with this address were replaced on \
                 {}. The old words no longer open the account.\n\n\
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
                 If it was not you, open Whitespace on a device you used before and look at the \
                 devices of your account.\n",
                at(when)
            ),
        ),
        Message::AddressRemoved(when) => (
            "Your address was removed",
            format!(
                "A Whitespace account had this address. Somebody removed it on {}. It gets no more \
                 mails about the account.\n\n\
                 If this was you, do nothing.\n\n\
                 If it was not you, open Whitespace on a device you used before and look at the \
                 devices of your account.\n",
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
                 If it was not you, open Whitespace on a device you used before and look at the \
                 devices of your account.\n",
                at(when)
            ),
        ),
        Message::AccountDeleted(when) => (
            "Your account was deleted",
            format!(
                "A Whitespace account with this address was deleted on {}. Whitespace deletes \
                 this address too, within an hour.\n\n\
                 Nobody can bring the account back.\n",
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
    }
}

fn german(message: Message<'_>) -> (&'static str, String) {
    const NEVER: &str = "Gib ihn nur in der Whitespace-App ein. Niemand von Whitespace fragt dich \
                         je danach, nicht per Mail, nicht am Telefon und nicht in einer Nachricht.";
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
            "Deine Wörter zur Wiederherstellung wurden ersetzt",
            format!(
                "Die Wörter zur Wiederherstellung eines Whitespace-Kontos mit dieser Adresse \
                 wurden am {} ersetzt. Die alten Wörter öffnen das Konto nicht mehr.\n\n\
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
                 Wenn nicht, öffne Whitespace auf einem Gerät, das du schon länger nutzt, und \
                 sieh dir die Geräte deines Kontos an.\n",
                at(when)
            ),
        ),
        Message::AddressRemoved(when) => (
            "Deine Adresse wurde entfernt",
            format!(
                "Ein Whitespace-Konto hatte diese Adresse. Jemand hat sie am {} entfernt. An sie \
                 kommen keine Mails mehr zu dem Konto.\n\n\
                 Wenn du das warst, musst du nichts tun.\n\n\
                 Wenn nicht, öffne Whitespace auf einem Gerät, das du schon länger nutzt, und \
                 sieh dir die Geräte deines Kontos an.\n",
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
                 Wenn nicht, öffne Whitespace auf einem Gerät, das du schon länger nutzt, und \
                 sieh dir die Geräte deines Kontos an.\n",
                at(when)
            ),
        ),
        Message::AccountDeleted(when) => (
            "Dein Konto wurde gelöscht",
            format!(
                "Ein Whitespace-Konto mit dieser Adresse wurde am {} gelöscht. Whitespace löscht \
                 auch diese Adresse, innerhalb einer Stunde.\n\n\
                 Niemand kann das Konto zurückholen.\n",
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
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_mail_says_when_in_its_language_and_only_one_has_a_link() {
        let when = OffsetDateTime::from_unix_timestamp(1_804_410_360).unwrap();
        let code = "01234567";
        let codes = [
            Message::Confirm { code, until: when },
            Message::WayBack { code, until: when },
        ];
        let notices = [
            Message::NewDevice(when),
            Message::NewRootKey(when),
            Message::AddressChanged(when),
            Message::AddressRemoved(when),
            Message::WayBackOff(when),
            Message::AccountDeleted(when),
            Message::WayBackStopped(when),
            Message::WayBackLapsed(when),
        ];
        let mut subjects = HashSet::new();
        for (language, time, day, never) in [
            (
                Language::English,
                "09:06 UTC",
                "7 March 2027 at",
                "Nobody from Whitespace ever asks",
            ),
            (
                Language::German,
                "09:06 Uhr UTC",
                "7. März 2027 um",
                "Niemand von Whitespace fragt",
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
                texts.push((subject, text));
            }
            texts.push(words(Message::NoAccount, language));
            texts.push(words(Message::NoWayBack, language));
            let link = "https://app.example/stop#abc";
            let opens = when + time::Duration::days(14);
            let began = when;
            let runs = words(Message::WayBackRuns { began, opens, link }, language);
            assert_eq!(runs.1.matches(link).count(), 1, "{}", runs.1);
            assert!(runs.1.contains(&format!("{day} {time}")), "{}", runs.1);
            texts.push((runs.0, runs.1.replace(link, "")));
            for (subject, text) in texts {
                assert!(subjects.insert(subject), "{subject} twice");
                for link in ["http", "www.", "://", "  "] {
                    assert!(!text.contains(link), "{text}");
                }
            }
        }
    }
}

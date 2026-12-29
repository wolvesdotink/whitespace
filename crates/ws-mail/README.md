# ws-mail

`Smtp` hands the hub's emails to the server of a mail provider: a `MailSender` (`crates/ws-core/src/mail.rs`) that `ws-worker` holds when its settings are there. Who gets a mail, when and with which words is decided where the mail is written, not here. No module writes one yet: the hub's emails are step 7 of [decision 0016](../../docs/decisions/0016-sign-in.md#7-the-email-address).

- **Encrypted or not at all.** The connection starts in the clear, as port 587 asks, and says only the hub's own domain until TLS runs. A provider without `STARTTLS`, or without a certificate the system trusts for its name, gets no address and no password. There is no setting to allow it.
- **What the provider sees:** the address, the subject and the text of each mail. So the hub names no account in them.
- **What a mail is:** plain text from `Whitespace` at the address of `WS_MAIL_FROM`, marked as automatic, so that no mailbox answers it with a note about a holiday.
- **Again after an error:** a mail that is sent again is the same down to its `Message-ID` and date. The provider may have taken the first one, and then the person gets two.
- **An error** names the step and the provider's status number. The provider's own words stay out of it, since they often repeat the address.

| The step in an error | What to look at |
| --- | --- |
| `writing` | The hub wrote an address that no mail can go to. This is a fault of the hub |
| `connecting` | `WS_MAIL_HOST`, `WS_MAIL_PORT`, or a firewall between the two |
| `encrypting` | The port takes no `STARTTLS`, or the certificate is not for `WS_MAIL_HOST` |
| `signing in` | `WS_MAIL_USER` and `WS_MAIL_PASSWORD`. Without a status, the server takes neither `PLAIN` nor `LOGIN` |
| `handing over` | With a status from 500 on, the provider refuses `WS_MAIL_FROM` or the person's address |
| `waiting for the provider` | It did not take the mail within 30 seconds |

How to set it up: [docs/deploy.md](../../docs/deploy.md#emails).

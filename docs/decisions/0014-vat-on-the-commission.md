# 0014: VAT on the commission

Status: proposed, 2026-12-24. Built so far: step 2 of section 8, the accounts of a month and the commission by country, in the hub and in the admin app. The owner answers section 9 and the tax adviser section 10. Each answer picks a branch that stands here already.

It answers "Tax" in the [plan](../PLAN.md) and questions 1 and 2 for the tax adviser in [0006](0006-money.md). Money given to the platform itself (0006, question 6) and the report on what creators earn (0006, question 3) are not part of it.

Marks: **[R]** read in the linked source on 2026-12-24, **[code]** read in this repository at `10ae8c0596`, **[?]** not checked. Everything else is a decision or follows from the marked facts. This is our reading of the law for a company in Germany, not tax advice. "UStAE" is the ministry's own reading of the law, which I read in its [2024 edition](https://usth.bundesfinanzministerium.de/usth/2024/A-Umsatzsteuergesetz/I-Steuergegenstand-und-Geltungsbereich/Paragraf-3a/inhalt.html).

## Decision

**The rate that people see and sign is everything we keep, with any VAT inside it.** Whether we owe VAT, and how much, changes what is left for us. It never changes what a recipient gets, so no charge waits for a tax question or for a service that checks VAT IDs, and no signed terms change.

**Once a month the hub writes one invoice for each recipient** over the commission of that month, from the ledger as it is. What goes back later gets a correction that names the invoice.

**A small table in the code turns what we know of a recipient into a rule.** The adviser's answers fill it. A country without a row cannot be chosen when somebody sets up receiving money.

**A VAT ID matters only for a business in another EU country.** The hub asks for it, and checks it at the Bundeszentralamt für Steuern (BZSt), which German rules name for this.

## 1. What we know of each side when somebody pays

| | From the hub [code] | From the provider | Missing |
|---|---|---|---|
| Country of the recipient | Named once in the app, `payees.country` | Checks it. The account keeps it | Nothing |
| Private person or business | Only that an organisation receives as one. A person can be a business too, and many who get support each month may be one | `business_type`. The hub sets it to `individual` for every person when it creates the account, so there it says nothing [code] | Their own word |
| VAT ID | Nothing | Only `vat_id_provided`, yes or no. No field gives the number [R, [specification](https://github.com/stripe/openapi) of 2026-09-30]. This settles what 0006, section 10, left open | The number |
| Name and address for an invoice | Nothing. A page's legal notice is free text | `company.name`. Of the rest of `company` and `individual` the provider shows a platform like ours only a part after onboarding [R, [account object](https://docs.stripe.com/api/accounts/object)], and which part is [?] | Both |
| Who pays | A supporter's or an organisation's account | Card, name, billing address | Nothing. The recipient buys the commission, not the payer (question 2) |
| What was charged, kept and given back | The ledger, by payment | The platform's own reports | Nothing |

What this means for the four kinds of recipients:

- **Private person.** Nobody can tell one from a small business, and for most no difference follows.
- **Business in Germany.** Same tax as a private person in Germany. No VAT ID is needed, and the BZSt confirms only those of other countries ([§ 18e UStG](https://www.gesetze-im-internet.de/ustg_1980/__18e.html) [R]). Name and address are needed once a month's commission is above 250 euros.
- **Business in another EU country.** The VAT ID decides. Without one we may treat them as private ([Regulation (EU) 282/2011](https://eur-lex.europa.eu/eli/reg_impl/2011/282/oj), article 18(2) [R]).
- **Outside the EU.** Depends on what kind of service the commission pays for (question 1), and on the rules of their country (question 8).

**The hub asks for three things**, on the page where somebody sets up receiving money: a name and an address for invoices, which everybody can leave empty, and, in another EU country, a VAT ID with the sentence "I receive money here for this business, and this number holds for all of it". With a VAT ID the name and address are needed. The UStAE accepts one such statement when the data is first entered (3a.2(10) sentence 4 [R]). Each change is a new row with its time, and holds from then on.

This takes back a part of 0006, section 10, which rejected asking for the VAT ID at the hub because the provider has it. We cannot read it there, and both the invoice and the quarterly report need it. The hub still does not ask "are you a business?", because no rule below needs the answer. Rejected: a second provider account of type "customer" with a tax ID for each recipient. The provider would check the number at VIES [R], but we would hold the same data in two places and without the proof that German rules ask for.

## 2. The rules, one row for each kind of recipient

What the adviser says about question 1 picks a column. **A** is recommended.

| Recipient | A: an electronic service | B: another service of ours |
|---|---|---|
| Germany, anybody | 19 percent | 19 percent |
| Other EU country, VAT ID confirmed | No VAT from us. The recipient owes it at home, and the invoice says so | The same |
| Other EU country, no confirmed VAT ID | 19 percent until such sales pass 10,000 euros a year. After that the rate of their country, declared through the one-stop shop (OSS) | 19 percent |
| Outside the EU, proven business | Not taxable in Germany | Not taxable in Germany |
| Outside the EU, anybody else | Not taxable in Germany. Their country may want its own tax | 19 percent |

The sources: [§ 3a UStG](https://www.gesetze-im-internet.de/ustg_1980/__3a.html) paragraphs 1, 2 and 5, [§ 12](https://www.gesetze-im-internet.de/ustg_1980/__12.html), [§ 18j](https://www.gesetze-im-internet.de/ustg_1980/__18j.html), and [Directive 2006/112/EC](https://eur-lex.europa.eu/eli/dir/2006/112/oj), articles 44, 45, 58, 59c and 196 [R]. For A speaks UStAE 3a.12(2): automatic services of online markets that are "settled by commissions" count as electronic [R]. Against it speaks 3a.12(6), which takes the online brokering of services out [R]. A third answer has no column: if the commission is an agent's fee, the VAT for a private person is that of the place of the brokered sale (article 46 [R]). A gift is no sale, so the adviser would have to name the place. The table then gets that row.

Three answers lie across the table:

- **Small business ([§ 19 UStG](https://www.gesetze-im-internet.de/ustg_1980/__19.html) [R]).** Up to 25,000 euros of turnover in the year before and 100,000 in the running one, German sales are free of VAT. "19 percent" then reads "exempt, § 19 UStG", and the quarterly report falls away ([§ 18a(4)](https://www.gesetze-im-internet.de/ustg_1980/__18a.html) [R]). At 10 percent commission this holds up to about 250,000 euros of payments a year, less what else the company earns. The rule is a dated setting, because 100,000 euros end it in the middle of a year.
- **The provider's fee.** We pass it on at cost. That may make it a part of the price of our service: an amount is a pass-through only if the payer and the final receiver deal with each other directly (UStAE 10.4 [R]), and the contract with the provider is ours. Then VAT is due on commission plus fee. The rule names which ledger entries count: `commission` alone, or `commission` and `fee`.
- **We sell the whole thing ourselves.** Whoever takes part in an electronic service through a portal counts as its seller, and cannot name somebody else if they authorise the charge or set the terms ([§ 3(11a) UStG](https://www.gesetze-im-internet.de/ustg_1980/__3.html), regulation 282/2011, article 9a [R]). We do both. For support nothing is sold to the payer. For paid work it could mean VAT on the whole price and not on our share. Then paid work stays closed until step 12, in which the payer gets our invoice over the price and the creator a self-billed one.

What it costs us, for a payment of 10.00 euros with a commission of 1.00 and a fee of 0.55:

| | VAT | Left of the commission |
|---|---|---|
| Not taxable, exempt or owed by the recipient | 0.00 | 1.00 |
| 19 percent on the commission | 0.16 | 0.84 |
| 19 percent on commission and fee | 0.25 | 0.75 |

VAT is worked out for each line of an invoice from its sum, and not for each payment, so roundings do not add up.

## 3. With or without VAT, and when a rate changes

The rate is **with** any VAT, in the app, on the cost page and in signed terms. The field `commission` of the [collaborations protocol](../protocol/collaborations.md) is "what the platform keeps of each price", which says the same. Consumers must read a price with its VAT ([§ 3 PAngV](https://www.gesetze-im-internet.de/pangv_2022/__3.html) [R]). A business that can deduct VAT gets it back out of the same amount, and loses nothing by it.

Rejected: VAT on top. Ten percent would become 11.9 for some, the ceiling of the plan would no longer hold, and two people with the same terms would receive different amounts. Each charge would also need an answer on tax before it could be split.

| What changes | Signed terms | Support |
|---|---|---|
| The tax rate, § 19, or a rule of section 2 | Nothing. What is left for us changes, from the day of the change | The same |
| A recipient's VAT ID or address | Nothing | The same |
| The platform's commission rate | Nothing while the terms have prices (0011, section 4) | The rate at each charge, told before |

**The cost page.** The rate is worked out from costs (0006, section 6). VAT inside the commission is money we do not keep, so the calculation has to know it, or the rate stays too low forever. It enters as a cost of its own category, "VAT on the commission", once a month's invoices are written, and only when the page may show that month's commission. Rejected: showing the commission without VAT, which would no longer match what people paid. At the ceiling, 8.40 euros of each 10.00 are left if all recipients are in Germany. Costs that staff enter are without the VAT we get back as input tax, or with it under § 19. The README of the costs module says neither today [code].

## 4. Invoices

**One for each recipient and month, for everybody.** It covers the ledger's `commission` entries of that month, less what went back of them in the same month. Rejected: one for each charge, which gives somebody with 100 supporters 100 invoices. Rejected: invoices only for businesses, because the hub cannot tell who is one, and an invoice is always allowed ([§ 14(2) UStG](https://www.gesetze-im-internet.de/ustg_1980/__14.html) [R]). The payer gets none from us: the receipt says already that nothing was bought. What a creator invoices to whoever pays for their work is their own matter (question 15).

**When.** On the third day of the next month, or by the 12th if a check of section 5 is still open. For services to businesses in other EU countries the law gives until the 15th ([§ 14a(1)](https://www.gesetze-im-internet.de/ustg_1980/__14a.html)), for other businesses six months [R]. From 1 July 2030 it is 10 days after the month for the first kind ([Directive (EU) 2025/516](https://eur-lex.europa.eu/eli/dir/2025/516/oj), article 5(7) [R]). An invoice over a month needs the VAT of its sales to fall due in that month (directive 2006/112, article 223 [R]). It does, because the hub takes the commission with the charge, and money received before the service is done makes the tax due as well ([§ 13(1) no. 1](https://www.gesetze-im-internet.de/ustg_1980/__13.html) [R]). A part that waits for its approval is therefore in the month of its charge. Months are in UTC, as in the ledger and the yearly summary.

**What stands in it** (§ 14(4), § 14a(1), [§ 33](https://www.gesetze-im-internet.de/ustdv_1980/__33.html) and [§ 34a UStDV](https://www.gesetze-im-internet.de/ustdv_1980/__34a.html) [R]):

| | Always | Above 250 euros | Other EU country with VAT ID |
|---|---|---|---|
| Our name and address, date, number, month, "Commission for receiving payments", number of payments, their sum | Yes | Yes | Yes |
| Net amount, rate, VAT, or the reason why there is none | Yes | Yes | Net amount and "Steuerschuldnerschaft des Leistungsempfängers", in English "Reverse charge" |
| Our tax number or VAT ID | Yes | Yes | Our VAT ID |
| Name and address of the recipient | If they gave them | Needed, if a business | Yes |
| VAT ID of the recipient | No | No | Yes |

A month above 250 euros is one with about 2,500 euros of payments. The app then says that a business needs its name and address in the invoice. The invoice names no supporter. It points to the list of payments that the recipient can save already.

**Its form.** One HTML file in German and English without scripts, which every phone and browser opens and prints. The hub stores its bytes, so what was issued never changes. Rejected: a PDF, which needs a library and fonts, and no rule asks for one. An invoice in an electronic form needs the recipient's consent (§ 14(1) [R]), so the statement that a recipient makes gets one sentence. Between two German businesses a structured invoice becomes a duty. We may send others until the end of 2027 as long as our turnover of the year before is at most 800,000 euros ([§ 27(38)](https://www.gesetze-im-internet.de/ustg_1980/__27.html) [R]), and always up to 250 euros or under § 19 (§§ 33, 34a UStDV [R]). Step 10 adds that file.

**Its number.** A random code for each recipient and a running number, such as `7K4QF2-0012`. The rules allow any number of series, and gaps in them, as long as a number is unique and shows its series (UStAE 14.5(10) and (11) [R]). Rejected: one series for all, from which each recipient could read how many invoices we write.

**What happens to it afterwards:**

| What happens | In the ledger today | What follows |
|---|---|---|
| Refund, or a part of a collaboration goes back, in the same month | `commission_reversal` | The invoice is over what is left. If nothing is left, there is none |
| The same in a later month | `commission_reversal` | A **correction** in the month in which the money goes back ([§ 17(1)](https://www.gesetze-im-internet.de/ustg_1980/__17.html) sentence 8 [R]). It names the invoice, and takes its rule and rate |
| Dispute opened | Nothing on the commission | Nothing. It may be won |
| Dispute lost over the whole charge | `commission_reversal` | As a refund |
| Dispute lost below the charge | The commission stays | Nothing |
| Dispute won late | `undo` | The amount stands in the next invoice, under the first one's rule |
| Name, address or VAT ID was wrong | Nothing | A correction to zero and a new invoice. The amount kept stays the same |

We call this a correction and never a "Gutschrift", which in German VAT law is an invoice written by the buyer (UStAE 14.3 [R]). Rejected: a negative line in the next invoice, which leaves open which one it changes, and may never come.

**Projects.** One charge can have several recipients and one commission. Each buys the part of the commission that their part of the money bears: `floor(commission * part / N)`, with 0006's `N`, and the project's fund, which goes to the owner, bears the rest. If the provider's fee counts, it is shared the same way. All of it follows from the `split` and `split_reversal` entries. Rejected: an invoice to the owner over the whole commission, who would deduct VAT for money that others paid.

**How long.** Eight years from the end of the year ([§ 14b](https://www.gesetze-im-internet.de/ustg_1980/__14b.html) [R]), and ten for what we declare through the OSS ([§ 22(1)](https://www.gesetze-im-internet.de/ustg_1980/__22.html) [R]). Books and records are kept for ten ([§ 147(3) AO](https://www.gesetze-im-internet.de/ao_1977/__147.html) [R]), and the ledger probably counts as one. The hub deletes an invoice with its check at the end of its last year. The files must stay in Germany, or elsewhere in the EU with full online access and a word to the tax office (§ 14b(2) [R]). They lie in the database, so its backups have to keep to that too.

**A deleted account.** Before the deletion the app writes the invoice of the running month at once, so that the person can save it with their export. Afterwards the invoices stay, without a link to the account, and only staff with `Finance` can open them. Here 0006's sentence "the records left name nobody" ends: whoever gave a name and an address stands in their invoices until the years are over. The invoices of everybody else still name nobody. A correction after the deletion is written and kept, and nobody receives it.

## 5. Checking a VAT ID

**Where.** At the [interface of the BZSt](https://api.evatr.vies.bzst.de/api-docs) [R]. We may trust a VAT ID if we had its validity, name and address confirmed there (UStAE 3a.2(9) sentence 5, 282/2011 article 18(1)(a) [R]), and the record that the BZSt sends back is the proof (UStAE 18e.1(2) [R]). Rejected: [VIES](https://ec.europa.eu/taxation_customs/vies/) of the European Commission. It knows the same, because both ask the recipient's own country, but the German handbook does not name it as proof. Rejected: both, one as the spare of the other, since they fail together when that country does not answer.

**What we send**, in two requests, the second only after a "valid" (the BZSt wants this order [R]):

1. Our VAT ID and theirs.
2. The same with their name and town. Street and postcode are optional, so we leave them out, unless the adviser wants them (question 7).

No account, handle, amount or reason leaves the hub, and nothing goes out for people in Germany, outside the EU or without a VAT ID. Our own number has to be in it, so the BZSt and the other country learn that we deal with this business. The privacy text names both.

**What comes back** is a code, a time, an id, and for name and town "matches", "does not match", "not asked" or "not told by that country" [R].

| Answer | What follows |
|---|---|
| Valid, and nothing "does not match" | Confirmed for this calendar month |
| Valid, but name or town does not match | The person reads which, and corrects it. Until then as without a VAT ID |
| Unknown, not valid yet, or no longer | The person reads it. As without a VAT ID |
| The service or the country does not answer (500, 503, or no answer) | Not an answer. Asked again, see below |
| Our own number or request is refused | The operator hears of it. Counts as no answer |

**When.** As soon as somebody enters a number, and again in each month in which they are charged a commission, because it has to be valid at the time of the service. The hub keeps the number, name and town it sent, the time and the answer as it came, as long as the invoice that rests on them.

**While the service is down** nothing stops: charges and payouts do not ask it. Only the invoice waits. The hub asks again after an hour and then every six hours, never at once, which the BZSt asks for while it is slow [R], and not between 23:00 and 5:00, when it is maintained [R]. If there is still no answer on the 12th:

- A number that was confirmed in an earlier month and never refused since counts as confirmed. The hub keeps asking, and corrects the invoice if the answer is no.
- A new number counts as none. The invoice carries VAT and is corrected once the number is confirmed. The rules allow a number that is used later (UStAE 3a.2(10) sentences 7 to 9 [R]).

In both cases the amount that we kept stays as it was.

## 6. Tables

What suffices as it is [code]:

- `entries`: `commission`, `commission_reversal`, their `undo`, and `fee` and `fee_retained` if the fee counts. For projects `split` and `split_reversal`. The rate stands on each `commission`. Months of a partnership and monthly support are charges like any other.
- `payments` for the recipient, `parts` for what a payment was for, `payees` for the country and the random id.

The ledger stays append-only and learns nothing of VAT. Rejected: VAT entries beside each `commission`. They would have to be written before the check has an answer, and changed by the next one.

New, all in the payments module:

| Table | Holds |
|---|---|
| `tax_details` | Payee, name, address, VAT ID, from when. A change is a new row. Goes with the account |
| `vat_checks` | What was sent, when, the answer as it came, the outcome |
| `invoices` | Number, payee, month, invoice or correction and of which, issue time, the check it rests on, the bytes, until when it is kept |
| `invoice_lines` | Rule, country, rate, net, VAT, sum, number of payments |
| `invoiced` | Which ledger entry stands in which invoice, with its amount, unique by entry and payee. So a job that runs twice bills nothing twice, and what is not billed yet can be listed |

The rules of section 2 are code with a date, so that a change of them is a reviewed release with tests. Rejected: a table that staff edit, where one typing error reaches every invoice of a month.

## 7. What an accountant gets

A zip file for each month, from the admin app, for the role `Finance`. Each download is in the staff log, because the file names people. CSV, as the yearly summary, amounts in euros.

| File | For | Holds |
|---|---|---|
| `accounts.csv` | The books | For each kind of account of the ledger: opening balance, movements by kind, closing balance. The payees are one sum |
| `commission.csv` | VAT return, by the 10th | Net, VAT and sum by rule, country and rate |
| `invoices.csv` | The proof for each | Every invoice and correction with number, date, recipient, country, VAT ID, rule, net, VAT, sum |
| `eu-businesses.csv` | The quarterly report to the BZSt by the 25th ([§ 18a(2) and (7)](https://www.gesetze-im-internet.de/ustg_1980/__18a.html) [R]) | Net by VAT ID |
| `oss.csv` | The OSS return, a month after the quarter | Net and VAT by country and rate |
| `open.csv` | What to look at | Commission that stands in no invoice yet and why, and how near we are to 10,000, 25,000 and 100,000 euros |

The sum of `commission.csv` and `open.csv` has to equal what moved on `commission_earned` that month. If it does not, there is no file and the operator hears of it. What the provider bills us for its fees comes from the provider and not from the hub. Rejected: sending the returns from the hub, which the adviser does, and the format of one accounting program before somebody asks for it.

## 8. What is built when

Lines are source without tests.

| Step | What | Waits for | Lines |
|---|---|---|---|
| 1 | "Any VAT included" beside the rate, in the app, on the cost page and in the protocol | Owner, question 1 | 50 |
| 2 | `accounts.csv`, and the commission of a month by country, with the download in the admin app | Nothing | 450 |
| 3 | The rules of section 2 in code, and a country without one stays closed | Adviser 1, 3, 5, 8 | 200 |
| 4 | Name, address and VAT ID: table, routes, export, the page in the app | Owner 2, adviser 6 | 650 |
| 5 | The check: a crate that asks the BZSt, which reads bytes from strangers, and the job that repeats it | 4, adviser 7 | 550 |
| 6 | Invoices and corrections from the ledger, their numbers and their page | 3, 4, adviser 4, 9, 10, 12 | 1,050 |
| 7 | Reading and saving them in the app, also for owners of an organisation. The last one before a deletion, and the end after the years | 6, adviser 11 | 650 |
| 8 | The other files of section 7 | 5, 6, adviser 14 | 300 |
| 9 | VAT as a cost in the commission's calculation | 6 | 200 |
| | **Money can be taken live** (0006, step 18) | 3 to 9 | |
| 10 | The structured invoice for businesses in Germany above 250 euros | From 2028, or a year after more than 800,000 euros | 500 |
| 11 | The rates of the other EU countries and `oss.csv` | Before we near 10,000 euros of such sales | 250 |
| 12 | Selling paid work ourselves | Only if the adviser says so (question 2) | 900 |

Steps 1 and 2 can begin now, 500 lines. Steps 3 to 9 are 3,600. Built before the answers, they would be tested against guesses. Without step 5 we could open for Germany alone, 550 lines earlier.

## 9. Questions for the owner

1. **Is the rate with any VAT inside?** Recommendation: yes. We then keep at most 8.40 of each 10.00 euros of commission from Germany. The alternative adds it on top.
2. **May the hub ask for a VAT ID and, for invoices, a name and an address?** Recommendation: yes, optional but for a VAT ID. It changes an answer of 0006.
3. **Which countries open first?** Recommendation: Germany and the other EU countries. The United Kingdom, Switzerland, Norway, Liechtenstein, the United States and Canada follow once question 8 for the adviser has an answer for each.

## 10. Questions for the tax adviser

| | Question | Recommendation | What the answer picks |
|---|---|---|---|
| 1 | What service does the commission pay for: an electronic one, an agent's, or another? | Electronic | The column of section 2 |
| 2 | Is the recipient our customer, also for paid work, although we are the merchant of record, authorise the charge and set the terms? Or do we sell the work (§ 3(11), (11a) UStG)? | The recipient is our customer. The page of the payment and the receipt name who delivers | Step 12, or not |
| 3 | Is the provider's fee, which we pass on at cost, part of our price? | Reckon with yes | Which entries count |
| 4 | Is the commission due in the month of the charge, also for work whose money we hold up to 90 days? May months be in UTC? Shall we ask for tax by receipts (§ 20 UStG)? | Yes to all | The month of an entry |
| 5 | Do we use § 19 UStG, or waive it for five years? | Waive it: the input tax of servers comes back, and no invoice changes in the middle of a year | The setting of section 2 |
| 6 | May everybody get the same monthly invoice, without the name of whoever gave none, up to 250 euros and for private persons above it? Is the country that the provider checked enough proof of where a private person lives (282/2011, articles 24b and 24f)? | Yes to both | What step 4 makes a duty |
| 7 | Are name and town enough for the check, once a month? Is the way of section 5 right while the service is down? | Yes | The second request, the 12th |
| 8 | Where outside the EU must we register? The United Kingdom has no minimum for foreign firms ([notice 741A](https://www.gov.uk/guidance/vat-place-of-supply-of-services-notice-741a), 2.6 [R]). Switzerland counts from 100,000 francs worldwide ([ESTV](https://www.estv.admin.ch/en/vat-liability-foreign-companies) [R]). Norway, the United States and Canada [?] | Keep each closed until its row is clear | A row for each country |
| 9 | In a project, does each member buy their part of the commission? | Yes | The sums of section 4, "Projects" |
| 10 | Are our corrections right, in the month in which money goes back, and none for a dispute lost in part? | Yes | The table of section 4 |
| 11 | Eight years for invoices and checks, ten for the ledger and the OSS? May a name stay in them after an account is deleted? With question 9 for the lawyer in 0006 | Yes | The end date of `invoices` |
| 12 | Are a series for each recipient, an HTML file and a sentence of consent in the statement enough? Which description of our process do you need for an audit? | Yes. We write the description from this record | Step 6 |
| 13 | Do we owe VAT on the fees that the provider bills us, if it does so from another country? | None from us. The hub needs nothing for it | Nothing here |
| 14 | Do the files of section 7 suffice? | Yes, as CSV | Step 8 |
| 15 | Who writes the invoice to whoever pays for work, and must signed terms carry a tax number (0011, section 12, question 7)? | The creator writes it, and the terms carry none. Both can exchange it in their messages | Nothing here |

## Not checked

- Which name and address fields the provider shows a platform for accounts like ours. Step 17 of 0006 can look, and the app could then fill them in for the person to confirm.
- Whether the BZSt limits how often one may ask, and how good its answers are for small countries. Its page says at this time that it answers slowly.
- The UStAE after its 2024 edition, court rulings, and the tax law of any country but Germany beyond the pages linked above.
- Currencies other than the euro, in which nothing is taken today. The VAT in an invoice must then be in euros too ([§ 16(6)](https://www.gesetze-im-internet.de/ustg_1980/__16.html), directive 2006/112, article 230 [R]).

## Revisit when

- An answer of section 10 does not fit its branch.
- The company moves, becomes non-profit, or sells anything else to people in other EU countries: the limits of 10,000, 25,000 and 100,000 euros count all of it.
- 2028 and July 2030 come near, with structured invoices in Germany and digital reports in the EU.

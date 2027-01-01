# 0019: electricity people can see

Status: proposed, 1 January 2027. Built: the two settings of the operator, the hub's answer, and what the footprint screen and the cost page show. No server is rented yet, so the numbers for Whitespace below are a calculation for the servers that `infra/` declares.

People should see how much electricity Whitespace takes ([plan](../PLAN.md), principles 5 and 10). Nobody measures it for us, and many published figures do not fit what people would use them for. This page says which ones hold up, and what we therefore show.

**[R]** read in the linked source on 1 January 2027, **[C]** calculated here from such figures, **[?]** not found.

## Decision

1. **The whole platform gets a range in watts**, from the servers we rent and not from bytes. The operator works it out and enters it.
2. **An account gets a range for its storage**, from the disks that hold its files with every copy.
3. **An account gets no number for its traffic.** The screen says so, and why.
4. **No CO₂**, for anybody.
5. **The comparison is an LED lamp of 5 watts**, on both pages. Nothing compares people, sets a goal or keeps count.

Each number has its method and what it leaves out behind one button.

## What the figures are worth

### Storage: a range that holds

A disk takes about the same power whether its files are read or not, and more files need more disks. So power per terabyte is a fair measure.

| Source | Watts for a terabyte |
| --- | --- |
| [Study for the UK government, 2025](https://assets.publishing.service.gov.uk/media/689d9dc487bf475940723f6c/impact-of-growth-of-data-centres.pdf), section 3.2.1, from a report of Berkeley Lab [R] | 0.31 for a hard disk of 21 TB, 0.9 for an SSD of 10 TB. The disk alone |
| [Cloud Carbon Footprint](https://github.com/cloud-carbon-footprint/cloud-carbon-footprint/blob/e48c659f6dafc8b783e570053024f28b88aafc79/microsite/docs/Methodology.md), for 2020 [R] | 0.65 for a hard disk, 1.2 for an SSD. The disk alone |
| [Hetzner's storage servers](https://www.hetzner.com/dedicated-rootserver/matrix-sx), SX65 to SX295 [R] | The whole server with 88 to 308 TB of hard disks: 47 to 118 W idle, 166 to 273 W at most. That is 0.4 to 1.9 [C] |

Hetzner keeps [three copies](https://docs.hetzner.com/cloud/volumes/faq/) of every block of a volume [R], and we keep one more in the backup. Its data centres take [1.10 to 1.16 times](https://docs.hetzner.com/general/others/sustainability-faqs/) what the machines in them take [R].

- **Low:** 4 copies × 0.31 W × 1.10 × 720 hours = 1.0 kWh for a terabyte a month [C].
- **High:** 4 copies × 1.9 W × 1.16 × 720 hours = 6.3 kWh [C]. A volume also has to keep room: `check.sh` warns at 80 percent, and ours starts out nearly empty. We round up to 10.

So **1 to 10 Wh for a gigabyte a month**. An account with 5 GB takes 5 to 50 Wh, as much as the lamp in 1 to 10 hours. The range does not cover a volume that stays nearly empty for long: what that takes is in the number for the platform.

### Traffic: no number

| Source | kWh for a gigabyte |
| --- | --- |
| The UK study, for 2024 [R] | 0.0016 in fixed networks, 0.025 in mobile ones. It carries older trends forward |
| [Carbon Trust, 2021](https://ctprodstorageaccountp.blob.core.windows.net/prod-drupal-files/documents/resource/public/Carbon-impact-of-video-streaming.pdf), for 2020 [R] | 0.0065 in fixed networks, 0.1 in mobile ones |
| [Sustainable Web Design, version 4](https://sustainablewebdesign.org/estimating-digital-emissions/) [R] | 0.059 for networks, all electricity of the world's networks divided by all traffic |
| [Mytton, Lundén and Malmodin, 2024](https://doi.org/10.1111/jiec.13512), for what one more gigabyte adds [R] | 0.03 W for each Mbit/s in the core network, which is 0.00007 [C]. At the last mile of 4G 1.5 to 10 W for each Mbit/s, which is 0.003 to 0.022 [C] |

The averages alone are 60 times apart [C]. And an average answers another question. The last paper shows that a network takes nearly the same power at any load: an hour of video at 4 Mbit/s added 0.2 W to the 18 W that the line took anyway [R]. It accepts a figure per gigabyte for dividing up a year that is over, and not for what somebody's traffic causes.

A number would also be wrong for each person. It depends on whether a viewer is on fibre or 4G, which we do not record and will not (principle 3). And it would grow with every reader, as if being read were a fault.

What the hub itself takes to send a gigabyte is in the watts of the servers. We found no measured figure for it alone [?].

### The platform: from the servers

Servers take power day and night, so the watts of what we rent are the number that comes closest to the truth. Hetzner names the power of each dedicated server and not of a cloud server [R]. We take a cloud server as its share of a machine of the same kind: the [AX162](https://www.hetzner.com/dedicated-rootserver/matrix-ax) has 96 threads and 128 GB of memory and takes 61 W idle and 349 W at most [R].

For the hub and the database that `infra/` declares, 6 threads and 12 GB together:

| Part | Low | High |
| --- | --- | --- |
| Servers | 6 of 96 threads, idle: 3.8 W | 12 of 128 GB, at most: 32.7 W |
| Two volumes of 50 GB, three copies each | 0.1 W | 0.6 W |
| Backup space of 1 TB | 0.3 W | 1.9 W |
| With the cooling, × 1.10 and × 1.16 | 4.6 W | 40.8 W |

So **5 to 40 W** [C], or 3.6 to 29 kWh in 30 days: one to eight of the lamps that never go out. We do not know which hosts Hetzner runs its cloud on, nor what they take for each thread and GB of memory, so the high number is no upper bound that we could prove.

**Who enters it:** the operator, in the two settings beside the prices, and again whenever a server comes or goes. [deploy.md](../deploy.md#electricity-for-the-public-pages) has the steps.

**What Hetzner publishes:** the factor for cooling, and that it buys only renewable electricity. We found no total for its data centres and no figure for a cloud server [?].

## CO₂

There are two ways to count, and they disagree completely. By the contracts of the provider it is near zero: [Hetzner's certificate](https://cdn.hetzner.com/assets/oekostrom-zertifikat-2025-2.pdf) says hydropower for all of 2025. By the German grid it is 298 g for each kWh, a number from the same certificate [R]. We can check neither. So the cost page shows electricity, links the provider's statement as the provider's, and says why there is no CO₂.

## What it does not count

The networks, phones and computers, the network at home, and the making of the devices and servers. Both pages say so. For many people these are most of the whole, so the numbers must never read as "what Whitespace costs the planet".

## Rejected

- **A number for traffic with a wide range.** From 0.00007 to 0.1 it would span a factor of over 1,000. That informs nobody, and people would remember the high end.
- **An account's share of all servers**, by bytes. On a small hub it would put the idle servers on whoever posts most, and give away how much all others store, which the [costs module](../../crates/modules/costs/README.md) keeps back.
- **Electricity per account on the cost page.** It asks people to compare themselves.
- **Fixed numbers in the app.** Another operator has other disks and another number of copies.
- **A number for each month, in the ledger.** It is worth building once the servers change often. Until then the page says what they take now.
- **Reading the servers from the provider's interface.** It names no power, so somebody has to work it out anyway.
- **Kilometres by car, trees or phone charges.** Cars and trees speak of CO₂, and phones differ. A lamp of 5 watts is a fixed amount.
- **Colours, grades, tips or a history of the number.** They turn a fact into a score.

## For the owner

Enter the two settings when the servers are rented, and ask Hetzner for the power of its cloud servers and volumes. A figure from them would make both ranges much narrower.

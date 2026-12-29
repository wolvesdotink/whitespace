//! The closed sets the tables hold as text.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// What an entry is about. Section 2 of the decision says which object
/// names each kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = LedgerEntryKind)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Charge,
    Fee,
    Commission,
    /// A recipient's part of a payment to a project, and what they lose of it.
    Split,
    SplitReversal,
    Transfer,
    TransferReversal,
    ReversalFailed,
    Refund,
    RefundFailed,
    RefundSettled,
    FeeRetained,
    CommissionReversal,
    Dispute,
    DisputeFee,
    DisputeExcess,
    DisputeWon,
    Undo,
    PlatformPayout,
    PlatformPayoutFailed,
    ProviderFee,
    NegativeBalance,
    TopUp,
}

/// How far a refund or a dispute got. Each only moves down its part of this
/// list, so of two reads of it the one further down is the newer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    /// A refund that has taken no money.
    Pending,
    /// A refund that has taken its money.
    Taken,
    /// A refund that failed, whose money is back if it had taken any.
    Failed,
    /// An inquiry, which moves no money.
    Inquiry,
    InquiryClosed,
    /// An undecided dispute.
    Open,
    /// A dispute the platform lost and can still win.
    Lost,
    /// A dispute the platform won and whose money is back.
    Won,
}

/// The state of a transfer intent, as section 2 of the decision defines it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = TransferState)]
pub(crate) enum State {
    Scheduled,
    Held,
    Sent,
    Confirmed,
    Failed,
    Cancelled,
}

/// Why the hub asks for no refund of a payment by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoRefund {
    /// The provider refused one. The money waits for staff.
    Refused,
    /// Staff let the money go to the payee after a refusal.
    LetGo,
}

/// What staff can do about a payment. The README says when each is possible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = PaymentAction)]
pub(crate) enum Act {
    /// Give the supporter the charge back.
    Refund,
    /// Note that a failed refund is paid in another way. Do it before paying.
    SettleRefund,
    /// Send a transfer again that the provider refused, or send the money
    /// whose refund it refused.
    SendTransfer,
    /// Ask 90 days more for a transfer the provider refused to take back.
    ReverseTransfer,
    /// Hold back every transfer to the recipient, also of other payments. For a
    /// project that is each member's part and the fund.
    SuspendTransfers,
    ResumeTransfers,
    /// Note that the reasons are dealt with.
    CloseCase,
}

/// Who learns that a person supported another. The README says what each
/// choice means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Visibility {
    /// The recipient.
    Recipient,
    /// Nobody.
    Unnamed,
    /// Everybody, without the amount.
    Public,
}

/// Whether the goal a payment was given towards is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GoalState {
    Open,
    /// The recipient ended it. A monthly support goes on without a goal.
    Ended,
}

/// Whether a monthly support goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MonthlyState {
    /// The giver is charged again at `next_charge_at`.
    Active,
    /// The month could not be charged. The provider tries again for some
    /// weeks, and then it ends. The recipient does not learn of it.
    ChargeFailed,
    /// It is stopped, and the hub waits for the provider to say so too.
    Ending,
    /// Nothing is charged any more.
    Ended,
}

/// Why a monthly support ended, as its giver reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EndReason {
    /// The giver stopped it.
    Giver,
    /// The recipient cannot be given this any more, or not by this giver. The
    /// hub does not say why.
    CannotReceive,
    /// The payment of a month went back, or the giver's bank asks for it.
    MoneyBack,
    /// The provider could not charge the giver.
    ChargeFailed,
    /// The giver did not agree to the terms the hub serves now.
    TermsChanged,
    /// The hub did not ask for the next month, or the provider ended it.
    NotRenewed,
}

/// What became of a support payment, as its giver reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SupportState {
    /// The giver can pay until `expires_at`. After that the hub waits for
    /// the provider to say how it ended.
    Open,
    /// It ended unpaid, or the provider made no page to pay on yet.
    Ended,
    /// The giver paid.
    Paid,
    /// The giver has the whole amount back.
    GivenBack,
    /// The giver has a part of the amount back.
    PartlyGivenBack,
    /// The giver's bank asks about the payment or disputes it.
    Disputed,
}

/// Why money of a payment goes or went back to its giver, in words that both
/// sides may read. The reason staff write stays with staff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BackReason {
    /// The account of the giver or of the recipient was deleted.
    AccountDeleted,
    /// Nobody owns the project any more.
    NoOwner,
    /// The recipient could not receive it for 60 days.
    NotReceived,
    /// Whoever runs the hub gave it back.
    Operator,
    /// The giver's bank took it back.
    Bank,
}

/// Where the money of a support is, as its recipient reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReceivedState {
    /// It goes to the recipient's account at the provider at `due_at`, or
    /// any moment after that.
    Arriving,
    /// It is in the recipient's account at the provider.
    Transferred,
    /// The provider lets the recipient receive nothing now. It waits.
    CannotReceive,
    /// The giver's bank asks about the payment or disputes it. Money that
    /// is not transferred waits.
    Disputed,
    /// The operator has to look at it, or holds it back. It waits.
    Held,
    /// It goes back to the giver.
    GoingBack,
    /// It went back to the giver.
    GivenBack,
    /// It is a project's, and who reads this gets nothing of it. The README
    /// says when.
    NoPart,
}

/// Why money in a recipient's account at the provider is not on its way to
/// their bank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PayoutWait {
    /// It is less than `enough`.
    Sum,
    /// This month had its payout.
    Month,
    /// A payment is disputed or goes back, and what is there may be needed
    /// for it.
    Disputed,
    /// Whoever runs the hub holds the recipient's money back.
    Held,
    /// It is less than the provider pays out at all.
    Small,
    /// The bank returned the last payout. The recipient has to correct the
    /// bank details at the provider.
    Bank,
    /// The provider has another bank account for the recipient than before, or
    /// a first one, and no money goes there in the first 14 days.
    NewBank,
    /// The provider pays nothing out of the recipient's account now.
    Account,
}

/// An account of the ledger, as section 2 of the decision defines it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Account {
    ProviderBalance,
    /// What the platform owes this payee.
    Payable(Uuid),
    /// What it owes the owner of this project, as the project's fund.
    Fund(Uuid),
    /// What is not divided yet of this payment to a project.
    Split(Uuid),
    RefundsOwed,
    CommissionEarned,
    SupportPlatform,
    FeesPlatform,
    Losses,
    PlatformBank,
}

/// The accounts of the ledger without the ids, as an accountant reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(as = LedgerAccount)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AccountKind {
    /// The platform's balance at the payment provider.
    ProviderBalance,
    /// What the platform owes recipients.
    Payable,
    /// What it owes projects as their funds.
    Fund,
    /// What is not divided yet of payments to projects.
    Split,
    /// What it owes supporters after refunds that failed.
    RefundsOwed,
    CommissionEarned,
    /// What people gave to the platform itself.
    SupportPlatform,
    /// The provider's fees that the platform bears.
    FeesPlatform,
    Losses,
    /// The platform's account at its bank.
    PlatformBank,
}

impl From<Account> for String {
    fn from(account: Account) -> Self {
        let name = match account {
            Account::ProviderBalance => "provider_balance",
            Account::Payable(payee) => return format!("payable:{payee}"),
            Account::Fund(project) => return format!("fund:{project}"),
            Account::Split(payment) => return format!("split:{payment}"),
            Account::RefundsOwed => "refunds_owed",
            Account::CommissionEarned => "commission_earned",
            Account::SupportPlatform => "support_platform",
            Account::FeesPlatform => "fees_platform",
            Account::Losses => "losses",
            Account::PlatformBank => "platform_bank",
        };
        name.to_owned()
    }
}

impl TryFrom<String> for Account {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        if let Some((name, id)) = text.split_once(':')
            && let Ok(id) = id.parse()
        {
            return match name {
                "payable" => Ok(Self::Payable(id)),
                "fund" => Ok(Self::Fund(id)),
                "split" => Ok(Self::Split(id)),
                _ => Err("not an account of the ledger"),
            };
        }
        Ok(match text.as_str() {
            "provider_balance" => Self::ProviderBalance,
            "refunds_owed" => Self::RefundsOwed,
            "commission_earned" => Self::CommissionEarned,
            "support_platform" => Self::SupportPlatform,
            "fees_platform" => Self::FeesPlatform,
            "losses" => Self::Losses,
            "platform_bank" => Self::PlatformBank,
            _ => return Err("not an account of the ledger"),
        })
    }
}

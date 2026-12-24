//! What the operator states about the platform's hosting: who runs the
//! servers, and what a unit of storage and traffic costs.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The longest name of a provider, in characters.
const MAX_PROVIDER_CHARS: usize = 80;

/// The operator's statements. The binary puts them into the
/// [`AppState`](ws_core::AppState) as an extension, and the cost months
/// serve them as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stated {
    /// Where the platform runs.
    pub hosting: Option<Hosting>,
    /// What storage and traffic cost it.
    pub prices: Option<UnitPrices>,
}

/// Where the platform runs, as its operator states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Hosting {
    /// The name of the hosting provider.
    #[schema(example = "Example Hosting")]
    provider: String,
    /// The `https` address where the provider itself says which energy its
    /// data centres run on. The hub does not check what it says.
    #[schema(example = "https://hosting.example/energy")]
    energy_statement: String,
}

impl Hosting {
    /// The provider named `provider`, whose own statement on its energy is
    /// at `energy_statement`.
    ///
    /// # Errors
    ///
    /// What is wrong with the address or the name, for the operator.
    pub fn new(provider: &str, energy_statement: &str) -> Result<Self, &'static str> {
        let fits = (1..=MAX_PROVIDER_CHARS).contains(&provider.chars().count())
            && !provider.chars().any(char::is_control);
        if !fits {
            return Err("the name of the provider is 1 to 80 characters on one line");
        }
        let links = ws_core::text::parse_links(&[energy_statement.to_owned()]);
        let energy_statement = links
            .and_then(|links| links.into_iter().next())
            .ok_or("the provider's statement is an https:// address without credentials")?;
        Ok(Self {
            provider: provider.to_owned(),
            energy_statement,
        })
    }
}

/// What storage and traffic cost the platform, as its operator states it
/// from the provider's price list. Both are decimals in units of `currency`,
/// such as `0.044`. An account's estimate is its usage times these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UnitPrices {
    /// Keeping 10^9 bytes for 30 days.
    #[schema(example = "0.044")]
    stored_gb_month: String,
    /// Serving 10^9 bytes.
    #[schema(example = "0.001")]
    served_gb: String,
}

impl UnitPrices {
    /// The prices of keeping a gigabyte for a month and of serving one.
    ///
    /// # Errors
    ///
    /// The shape of a price, if one has another.
    pub fn new(stored_gb_month: &str, served_gb: &str) -> Result<Self, &'static str> {
        if !is_price(stored_gb_month) || !is_price(served_gb) {
            return Err(
                "a price is a decimal such as 0.044, below 1000 and with at most 6 digits \
                 after the point",
            );
        }
        Ok(Self {
            stored_gb_month: stored_gb_month.to_owned(),
            served_gb: served_gb.to_owned(),
        })
    }
}

fn is_price(text: &str) -> bool {
    let digits = |part: &str, most: usize| {
        (1..=most).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
    };
    match text.split_once('.') {
        Some((units, fraction)) => digits(units, 3) && digits(fraction, 6),
        None => digits(text, 3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_has_a_name_and_a_web_address_for_its_statement() {
        let address = "https://hosting.example/energy";
        assert!(Hosting::new("Example Hosting", address).is_ok());
        for (provider, address) in [
            ("", address),
            ("Example\nHosting", address),
            ("Example Hosting", "http://hosting.example/energy"),
            ("Example Hosting", "https://name@hosting.example/"),
            ("Example Hosting", "javascript:alert(1)"),
        ] {
            assert!(Hosting::new(provider, address).is_err(), "{address}");
        }
    }

    #[test]
    fn a_price_is_a_short_decimal() {
        for good in ["0", "0.044", "1.00", "999.999999"] {
            assert!(UnitPrices::new(good, "0.001").is_ok(), "{good}");
        }
        for bad in ["", "-1", "1,5", ".5", "5.", "1000", "0.0000001", "1e3"] {
            assert!(UnitPrices::new("0.044", bad).is_err(), "{bad}");
        }
    }
}

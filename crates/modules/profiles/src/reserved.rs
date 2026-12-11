//! Handles nobody can take.
//!
//! The list is here and nowhere else. It holds names that could pass for
//! the platform speaking, words that client code may confuse with a missing
//! value, and the names of routes the app and the API use. That includes
//! the names of modules that do not exist yet, because each module mounts
//! its routes under its name. Every entry is written as a handle: lowercase
//! and only characters a handle allows. A few, such as `me`, are shorter
//! than any handle and listed so that the list stays complete if the
//! minimum length ever drops. The list is sorted, so a lookup is a binary
//! search. Unit tests check both.
//!
//! A handle that is in use when it joins the list stays with its account.
//! The list only stops a new account, or a rename, from taking it.

/// The reserved handles, sorted.
pub const RESERVED_HANDLES: &[&str] = &[
    "about",
    "account",
    "accounts",
    "admin",
    "administrator",
    "api",
    "app",
    "brands",
    "collabs",
    "comments",
    "costs",
    "create",
    "explore",
    "feed",
    "healthz",
    "help",
    "home",
    "identity",
    "index",
    "legal",
    "login",
    "logout",
    "me",
    "messages",
    "messaging",
    "moderation",
    "moderator",
    "notifications",
    "null",
    "official",
    "openapi.json",
    "payments",
    "posts",
    "privacy",
    "profile",
    "profiles",
    "readyz",
    "root",
    "search",
    "security",
    "settings",
    "signin",
    "signup",
    "social",
    "staff",
    "stories",
    "support",
    "system",
    "terms",
    "undefined",
    "whitespace",
];

/// Whether `handle`, already in lowercase, is reserved.
pub(crate) fn is_reserved(handle: &str) -> bool {
    RESERVED_HANDLES.binary_search(&handle).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::Handle;

    #[test]
    fn the_list_is_sorted_and_has_no_duplicates() {
        assert!(RESERVED_HANDLES.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn every_entry_is_written_as_a_handle() {
        for &entry in RESERVED_HANDLES {
            match Handle::parse(entry) {
                Ok(handle) => assert_eq!(handle.as_str(), entry),
                Err(err) => assert_eq!(err.code(), crate::Code::TooShort, "{entry}"),
            }
            assert!(is_reserved(entry));
        }
    }

    #[test]
    fn the_platform_and_route_names_are_reserved() {
        for name in [
            "admin",
            "support",
            "help",
            "about",
            "api",
            "whitespace",
            "settings",
            "explore",
            "messages",
            "create",
            "profile",
            "me",
            "null",
            "undefined",
        ] {
            assert!(is_reserved(name), "{name}");
        }
        assert!(!is_reserved("quillfern"));
    }
}

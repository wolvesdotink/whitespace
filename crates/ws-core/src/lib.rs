//! Core domain types for Whitespace.
//!
//! This crate will hold the `Module` trait, the event bus and the outbox
//! that every backend module builds on. For now it only reports its own
//! version.

/// Returns the version of this crate, as set in `Cargo.toml`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn version_has_three_numeric_parts() {
        let parts: Vec<&str> = version().split('.').collect();
        assert_eq!(parts.len(), 3, "unexpected version {}", version());
        for part in parts {
            assert!(part.parse::<u64>().is_ok(), "non-numeric part {part:?}");
        }
    }
}

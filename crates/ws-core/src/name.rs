//! Validation for the names ws-core stores or turns into SQL identifiers.

use crate::Error;

/// Postgres truncates identifiers longer than this, which would let two
/// different module names map to the same schema.
const MAX_IDENTIFIER_LEN: usize = 63;

/// Topics are stored, not used as identifiers, so they may be longer.
const MAX_TOPIC_LEN: usize = 255;

/// Schema name that holds ws-core's own tables.
pub(crate) const CORE_SCHEMA: &str = "ws_core";

/// Checks that `name` can serve as a module name, which is also the name of
/// the module's Postgres schema.
///
/// A valid name starts with a lowercase ASCII letter, continues with
/// lowercase ASCII letters, digits or underscores, and is at most 63 bytes
/// long. Names that Postgres reserves (`pg_` prefix, `public`,
/// `information_schema`) and ws-core's own schema `ws_core` are rejected.
pub fn validate_module_name(name: &str) -> Result<(), Error> {
    validate_identifier(name)?;
    let reserved = name.starts_with("pg_")
        || name == "public"
        || name == "information_schema"
        || name == CORE_SCHEMA;
    if reserved {
        return Err(invalid_name(name, "name is reserved"));
    }
    Ok(())
}

/// Checks that `name` is a valid handler name: the same character rules as a
/// module name, without the reserved list.
pub fn validate_handler_name(name: &str) -> Result<(), Error> {
    validate_identifier(name)
}

/// Checks that `topic` is a valid event topic.
///
/// A topic is one or more segments separated by dots, for example
/// `posts.created`. Each segment follows the identifier rules of
/// [`validate_handler_name`]. The whole topic is at most 255 bytes.
pub fn validate_topic(topic: &str) -> Result<(), Error> {
    let invalid = |reason| Error::InvalidTopic {
        topic: topic.to_owned(),
        reason,
    };
    if topic.len() > MAX_TOPIC_LEN {
        return Err(invalid("longer than 255 bytes"));
    }
    for segment in topic.split('.') {
        if segment.is_empty() {
            return Err(invalid("empty segment"));
        }
        if check_identifier_chars(segment).is_err() {
            return Err(invalid(
                "each segment must start with a lowercase letter and contain only lowercase letters, digits and underscores",
            ));
        }
    }
    Ok(())
}

fn validate_identifier(name: &str) -> Result<(), Error> {
    if name.is_empty() {
        return Err(invalid_name(name, "name is empty"));
    }
    if name.len() > MAX_IDENTIFIER_LEN {
        return Err(invalid_name(name, "longer than 63 bytes"));
    }
    check_identifier_chars(name).map_err(|reason| invalid_name(name, reason))
}

fn check_identifier_chars(name: &str) -> Result<(), &'static str> {
    let mut bytes = name.bytes();
    match bytes.next() {
        Some(b'a'..=b'z') => {}
        _ => return Err("must start with a lowercase ASCII letter"),
    }
    if bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_')) {
        Ok(())
    } else {
        Err("may contain only lowercase ASCII letters, digits and underscores")
    }
}

fn invalid_name(name: &str, reason: &'static str) -> Error {
    Error::InvalidName {
        name: name.to_owned(),
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_module_names() {
        for name in [
            "a",
            "posts",
            "brand_collabs",
            "m2",
            "a_1_b",
            &"x".repeat(63),
        ] {
            assert!(validate_module_name(name).is_ok(), "{name} should be valid");
        }
    }

    #[test]
    fn rejects_invalid_module_names() {
        let long = "x".repeat(64);
        for name in [
            "",
            "Posts",
            "1posts",
            "_posts",
            "posts-feed",
            "posts.feed",
            "pösts",
            "posts ",
            long.as_str(),
        ] {
            assert!(
                matches!(validate_module_name(name), Err(Error::InvalidName { .. })),
                "{name:?} should be invalid"
            );
        }
    }

    #[test]
    fn rejects_reserved_module_names() {
        for name in [
            "ws_core",
            "public",
            "information_schema",
            "pg_catalog",
            "pg_x",
        ] {
            assert!(
                matches!(validate_module_name(name), Err(Error::InvalidName { .. })),
                "{name:?} should be reserved"
            );
        }
    }

    #[test]
    fn handler_names_skip_the_reserved_list() {
        assert!(validate_handler_name("public").is_ok());
        assert!(validate_handler_name("Public").is_err());
    }

    #[test]
    fn validates_topics() {
        for topic in ["posts", "posts.created", "a.b_c.d1"] {
            assert!(validate_topic(topic).is_ok(), "{topic} should be valid");
        }
        let long = format!("a.{}", "b".repeat(254));
        for topic in [
            "",
            ".",
            "posts.",
            ".posts",
            "posts..created",
            "Posts.created",
            "posts.1created",
            "posts created",
            long.as_str(),
        ] {
            assert!(
                matches!(validate_topic(topic), Err(Error::InvalidTopic { .. })),
                "{topic:?} should be invalid"
            );
        }
    }
}

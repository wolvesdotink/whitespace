//! Configuration from environment variables.
//!
//! The types and the shared settings live in [`ws_process::config`] and are
//! re-exported here, so every binary reaches them through the same path.
//! This module adds the settings of the comment reviewer, which only the
//! worker reads.

pub use ws_process::config::*;

use ws_reviewer_http::{HttpReviewer, InvalidSetting};

const REVIEWER_URL: &str = "WS_REVIEWER_URL";
const REVIEWER_MODEL: &str = "WS_REVIEWER_MODEL";
const REVIEWER_TOKEN: &str = "WS_REVIEWER_TOKEN";

/// The comment reviewer that `WS_REVIEWER_URL`, `WS_REVIEWER_MODEL` and
/// `WS_REVIEWER_TOKEN` name, or `None` without `WS_REVIEWER_URL`, so that
/// comments wait. The other two are read only with it.
///
/// # Errors
///
/// If the URL is not a plain `http` URL with a host, the model is not
/// set, or the token cannot go in a header. No error quotes the URL, which
/// may hold a password, or the token.
pub fn comment_reviewer(vars: &Vars<'_>) -> Result<Option<HttpReviewer>, ConfigError> {
    let Some(base) = vars.get(REVIEWER_URL) else {
        return Ok(None);
    };
    let model = vars.get(REVIEWER_MODEL).ok_or_else(|| ConfigError {
        var: REVIEWER_MODEL,
        reason: "is not set, and the reviewer needs it".to_owned(),
    })?;
    let token = vars.get(REVIEWER_TOKEN);
    HttpReviewer::new(&base, &model, token.as_deref())
        .map(Some)
        .map_err(|err| {
            let var = match err {
                InvalidSetting::Base => REVIEWER_URL,
                InvalidSetting::Token => REVIEWER_TOKEN,
            };
            ConfigError {
                var,
                reason: err.to_string(),
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vars<'static> {
        let map: std::collections::HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Vars::new(move |name| map.get(name).cloned())
    }

    #[test]
    fn reads_the_comment_reviewer_and_refuses_what_it_cannot_use() {
        let token = "t0ken-of-the-model-server";
        let url = "http://127.0.0.1:8000";
        let reviewer = |pairs: &[(&str, &str)]| comment_reviewer(&vars(pairs));
        assert!(matches!(reviewer(&[]), Ok(None)));
        assert!(matches!(reviewer(&[(REVIEWER_MODEL, "m")]), Ok(None)));
        assert!(matches!(
            reviewer(&[
                (REVIEWER_URL, url),
                (REVIEWER_MODEL, "m"),
                (REVIEWER_TOKEN, token),
            ]),
            Ok(Some(_))
        ));

        let with_password = concat!("http://app:", "hunter2", "@model.internal");
        let bad_token = "t0ken\nwith a line break";
        let cases = [
            (vec![(REVIEWER_URL, url)], REVIEWER_MODEL),
            (vec![(REVIEWER_URL, "https://model.internal")], REVIEWER_URL),
            (vec![(REVIEWER_URL, "model.internal:8000")], REVIEWER_URL),
            (vec![(REVIEWER_URL, with_password)], REVIEWER_URL),
            (
                vec![(REVIEWER_URL, "http://model.internal:99999")],
                REVIEWER_URL,
            ),
            (
                vec![(REVIEWER_URL, "http://model.internal/#part")],
                REVIEWER_URL,
            ),
            (
                vec![(REVIEWER_URL, "http://model.internal/?key=1")],
                REVIEWER_URL,
            ),
            (
                vec![(REVIEWER_URL, url), (REVIEWER_TOKEN, bad_token)],
                REVIEWER_TOKEN,
            ),
        ];
        for (mut pairs, var) in cases {
            if var != REVIEWER_MODEL {
                pairs.push((REVIEWER_MODEL, "m"));
            }
            let err = match reviewer(&pairs) {
                Ok(read) => panic!("{pairs:?}: expected an error, got {read:?}"),
                Err(err) => err,
            };
            assert_eq!(err.var, var, "{pairs:?}");
            let shown = format!("{err} {err:?}");
            assert!(
                !shown.contains("hunter2") && !shown.contains("t0ken"),
                "{shown}"
            );
        }
    }

    /// The root README lists the worker's own settings in the settings
    /// table, with `ws-worker` in the column "Used by".
    #[test]
    fn the_readme_lists_every_setting_of_the_reviewer_and_no_other() {
        const README: &str = include_str!("../../../README.md");
        let mut documented: Vec<&str> = README
            .lines()
            .filter_map(|line| {
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                (cells.get(3) == Some(&"ws-worker"))
                    .then(|| cells.get(1)?.strip_prefix('`')?.strip_suffix('`'))?
            })
            .collect();
        documented.sort_unstable();
        let asked = std::cell::RefCell::new(Vec::new());
        let all = |name: &str| {
            asked.borrow_mut().push(name.to_owned());
            Some(
                if name == REVIEWER_URL {
                    "http://127.0.0.1:8000"
                } else {
                    "x"
                }
                .to_owned(),
            )
        };
        assert!(matches!(comment_reviewer(&Vars::new(all)), Ok(Some(_))));
        let mut asked = asked.into_inner();
        asked.sort_unstable();
        assert_eq!(documented, asked);
    }
}

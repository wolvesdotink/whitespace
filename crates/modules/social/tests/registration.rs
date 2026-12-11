//! Every route of the module is registered in one place, `router` in
//! `src/routes.rs`, and only through `utoipa_axum::routes!`, so that every
//! route that answers is in the module's API description.
//!
//! `tests/privacy.rs` takes the routes it calls from that description. A
//! route added with `OpenApiRouter::route`, `nest`, `merge` or a fallback
//! would answer requests without being in it, and would escape the privacy
//! test. axum cannot list the routes of a built router, so this test reads
//! the crate's sources instead:
//!
//! - outside `router`, no source names a way to add a route or to build a
//!   router;
//! - `router` is `OpenApiRouter::default()` followed only by
//!   `.routes(routes!(...))` and `.layer(...)` calls;
//! - `routes!` is the macro of `utoipa_axum`.
//!
//! A layer could still answer a request on its own. The layers are all in
//! `router`, where a reviewer sees them next to the routes.

use std::path::{Path, PathBuf};

/// Names that add a route, or build or extend a router, in axum or
/// utoipa_axum. A call of a method can also be written as a path, as in
/// `OpenApiRouter::route(router, ...)`, so these are matched without the
/// dot.
const FORBIDDEN: [&str; 15] = [
    "route(",
    "route_service(",
    "route_layer(",
    "nest(",
    "nest_service(",
    "merge(",
    "fallback(",
    "fallback_service(",
    "method_not_allowed_fallback(",
    ".routes(",
    "routes!",
    "OpenApiRouter::",
    "Router::",
    "routing",
    "macro_rules! routes",
];

/// Every `.rs` file under `dir`.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display()));
    for entry in entries {
        let path = entry.unwrap_or_else(|err| panic!("{err}")).path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// The code of a source without its comments. A `//` inside a string
/// literal cuts the rest of that line too, which can only hide code from
/// the check if the string is on the same line as the code. The crate has
/// no block comments, and the check refuses them.
fn code(text: &str) -> Vec<String> {
    assert!(
        !text.contains("/*"),
        "a block comment hides code from the check"
    );
    text.lines()
        .map(|line| line.split("//").next().unwrap_or_default().to_owned())
        .collect()
}

/// The index of the `)` that closes the `(` at `open`.
fn closing(text: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (i, c) in text.char_indices().skip_while(|(i, _)| *i < open) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced parentheses in {text}")
}

/// Checks the body of `router`: `OpenApiRouter::default()` and then only
/// `.routes(routes!(...))` and `.layer(...)`. Returns the problems.
fn check_router(body: &str) -> Vec<String> {
    let body: String = body.split_whitespace().collect();
    let Some(mut rest) = body.strip_prefix("OpenApiRouter::default()") else {
        return vec![format!(
            "router does not start with OpenApiRouter::default(): {body}"
        )];
    };
    let mut problems = Vec::new();
    let mut routes = 0;
    while !rest.is_empty() {
        let Some(open) = rest.find('(') else {
            problems.push(format!("router ends in something else than a call: {rest}"));
            break;
        };
        let close = closing(rest, open);
        let (method, argument) = (&rest[..open], &rest[open + 1..close]);
        match method {
            ".routes"
                if argument.starts_with("routes!(")
                    && closing(argument, 7) + 1 == argument.len() =>
            {
                routes += 1;
            }
            ".layer" => {
                for name in FORBIDDEN {
                    if argument.contains(name) {
                        problems.push(format!("a layer of router names {name}: {argument}"));
                    }
                }
            }
            _ => problems.push(format!("router calls {method}({argument})")),
        }
        rest = &rest[close + 1..];
    }
    if routes == 0 {
        problems.push("router registers no routes".to_owned());
    }
    problems
}

/// The problems of the crate whose sources are under `src`.
fn problems(src: &Path) -> Vec<String> {
    let mut files = Vec::new();
    sources(src, &mut files);
    files.sort();
    let mut problems = Vec::new();
    let mut routers = 0;
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap_or_else(|err| panic!("{err}"));
        let lines = code(&text);
        let mut inside = false;
        let mut body = String::new();
        for (number, line) in lines.iter().enumerate() {
            if line.trim_start().starts_with("pub(crate) fn router(") {
                routers += 1;
                if !file.ends_with("src/routes.rs") {
                    problems.push(format!(
                        "{}: a router outside src/routes.rs",
                        file.display()
                    ));
                }
                inside = true;
                continue;
            }
            if inside {
                if line == "}" {
                    inside = false;
                    problems.extend(check_router(&body));
                } else {
                    body.push_str(line);
                }
                continue;
            }
            for name in FORBIDDEN {
                if line.contains(name)
                    && !(file.ends_with("src/routes.rs") && line == "use utoipa_axum::routes;")
                {
                    problems.push(format!(
                        "{}:{}: {name} outside router: {line}",
                        file.display(),
                        number + 1
                    ));
                }
            }
        }
    }
    if routers != 1 {
        problems.push(format!("{routers} functions named router, not one"));
    }
    let routes = std::fs::read_to_string(src.join("routes.rs")).unwrap_or_default();
    if !routes
        .lines()
        .any(|line| line == "use utoipa_axum::routes;")
    {
        problems.push("src/routes.rs does not use utoipa_axum::routes".to_owned());
    }
    problems
}

#[test]
fn every_route_is_registered_in_router_through_routes() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let problems = problems(&src);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_check_refuses_a_route_that_bypasses_the_api_description() {
    let good = "OpenApiRouter::default()
        .routes(routes!(a, b))
        .routes(routes!(c))
        .layer(DefaultBodyLimit::max(0))
        .layer(Extension(Shared { env }))";
    assert_eq!(check_router(good), Vec::<String>::new());
    for bad in [
        ".route(\"/hidden\", get(hidden))",
        ".nest(\"/more\", other())",
        ".merge(other())",
        ".fallback(hidden)",
        ".routes((vec![], paths, get(hidden)))",
        ".routes(routes!(a).with(get(hidden)))",
        ".layer(axum::routing::get(hidden))",
        ".route_layer(layer)",
    ] {
        assert!(
            !check_router(&format!("{good}{bad}")).is_empty(),
            "the check accepts {bad}"
        );
    }
}

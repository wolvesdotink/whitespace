//! Every route of the module is registered in one place, `router` in
//! `src/routes.rs`, and only through `utoipa_axum::routes!`, and
//! `Social::routes` passes that router to the app unchanged.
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
//!   `.routes(routes!(...))`, `.routes(limited(LimitClass::Name,
//!   routes!(...)))` and `.layer(...)` calls. `limited` of ws-core only
//!   marks the description with a rate limit class;
//! - `routes!` is the macro of `utoipa_axum`;
//! - `Social::routes` in `src/lib.rs` is `routes::router(self.env.clone())`
//!   and nothing else, so nothing takes a route out of the description
//!   after `router` put it there.
//!
//! A layer could still answer a request on its own. The layers are all in
//! `router`, where a reviewer sees them next to the routes.

use std::path::{Path, PathBuf};

/// Names that add a route, or build or extend a router, in axum or
/// utoipa_axum. A call of a method can also be written as a path, as in
/// `OpenApiRouter::route(router, ...)`, so these are matched without the
/// dot.
const FORBIDDEN: [&str; 19] = [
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
    "get_openapi_mut(",
    "into_openapi(",
    "split_for_parts(",
    "with_openapi(",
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

/// Whether `argument`, without whitespace, is `routes!(...)` alone.
fn is_routes(argument: &str) -> bool {
    argument.starts_with("routes!(") && closing(argument, 7) + 1 == argument.len()
}

/// Whether `argument`, without whitespace, is
/// `limited(LimitClass::Name,routes!(...))` and nothing else, with the
/// trailing comma rustfmt writes after the last argument of a call that
/// spans lines.
fn is_limited_routes(argument: &str) -> bool {
    let Some(rest) = argument.strip_prefix("limited(LimitClass::") else {
        return false;
    };
    let Some((class, inner)) = rest.split_once(',') else {
        return false;
    };
    !class.is_empty()
        && class.chars().all(|c| c.is_ascii_alphanumeric())
        && closing(argument, "limited".len()) + 1 == argument.len()
        && inner
            .strip_suffix(')')
            .map(|routes| routes.strip_suffix(',').unwrap_or(routes))
            .is_some_and(is_routes)
}

/// Checks the body of `router`: `OpenApiRouter::default()` and then only
/// `.routes(routes!(...))`, `.routes(limited(LimitClass::Name,
/// routes!(...)))` and `.layer(...)`. Returns the problems.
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
            ".routes" if is_routes(argument) || is_limited_routes(argument) => {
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

/// Checks that `Social::routes` passes `router` to the app as it is: the
/// one function named `routes` has the body
/// `routes::router(self.env.clone())` and nothing else. A body that
/// changed the router could take a route out of the API description and
/// leave it answering. Returns the problems.
fn check_entry(lib: &str) -> Vec<String> {
    let lines = code(lib);
    let lines: Vec<&str> = lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    let starts: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("fn routes("))
        .map(|(at, _)| at)
        .collect();
    let [at] = starts[..] else {
        return vec![format!(
            "{} functions named routes in src/lib.rs, not one",
            starts.len()
        )];
    };
    let body: Vec<&str> = lines.iter().skip(at).take(3).copied().collect();
    if body
        != [
            "fn routes(&self) -> OpenApiRouter<AppState> {",
            "routes::router(self.env.clone())",
            "}",
        ]
    {
        return vec![format!(
            "Social::routes is not routes::router(self.env.clone()) alone: {body:?}"
        )];
    }
    Vec::new()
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
    let lib = std::fs::read_to_string(src.join("lib.rs")).unwrap_or_default();
    problems.extend(check_entry(&lib));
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
        .routes(limited(LimitClass::Follow, routes!(d, e)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(f),
        ))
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
        ".routes(limited(LimitClass::Follow, (vec![], paths, get(hidden))))",
        ".routes(limited(LimitClass::Follow, routes!(a)).with(get(hidden)))",
        ".routes(limited(LimitClass::Follow, routes!(a).with(get(hidden))))",
        ".routes(limited(class(), routes!(a)))",
        ".routes(limited(LimitClass::Follow, routes!(a), get(hidden)))",
        ".routes(limited(LimitClass::Follow, routes!(a),, ))",
    ] {
        assert!(
            !check_router(&format!("{good}{bad}")).is_empty(),
            "the check accepts {bad}"
        );
    }
}

#[test]
fn the_check_refuses_an_entry_point_that_changes_the_router() {
    let good = "impl Module for Social {
    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
    }
}";
    assert_eq!(check_entry(good), Vec::<String>::new());
    for bad in [
        // Takes a registered route out of the description.
        "impl Module for Social {
    fn routes(&self) -> OpenApiRouter<AppState> {
        let mut router = routes::router(self.env.clone());
        router.get_openapi_mut().paths.paths.remove(\"/social/internal\");
        router
    }
}",
        "impl Module for Social {
    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone()).route(\"/hidden\", get(hidden))
    }
}",
        "impl Module for Social {
    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
            .route(\"/hidden\", get(hidden))
    }
}",
        "impl Module for Social {
    fn routes(&self) -> OpenApiRouter<AppState> {
        other::router(self.env.clone())
    }
}",
        "impl Module for Social {}",
    ] {
        assert!(!check_entry(bad).is_empty(), "the check accepts {bad}");
    }
}

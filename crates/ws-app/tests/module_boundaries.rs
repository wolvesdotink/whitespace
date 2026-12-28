//! The architecture test of docs/PLAN.md, "Pluggability": no module crate
//! depends on another module crate directly.
//!
//! A module crate is a workspace package whose manifest lies under
//! `crates/modules/`. The test reads the dependencies Cargo itself sees,
//! from `cargo metadata`, so it covers normal, dev and build dependencies,
//! target-specific ones and renamed ones alike. Modules talk to each other
//! through events, and through interfaces in ws-core such as
//! `SignedRequest`.
//!
//! It also holds the owner's rule on the hub media key and the franking key:
//! only the modules that sign a kind of record or tag messages name the
//! accessor of `AppState` that leads there, see [`SIGNERS`].

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// Runs `cargo metadata` for the workspace of `manifest`.
fn metadata(manifest: &Path) -> Value {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .arg("--manifest-path")
        .arg(manifest)
        .output()
        .unwrap_or_else(|err| panic!("cannot run cargo metadata: {err}"));
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| panic!("{err}"))
}

/// The module crates of a workspace and every dependency of one module
/// crate on another, as "`from` depends on `to` (kind)".
fn check(metadata: &Value) -> (Vec<String>, Vec<String>) {
    let root = metadata["workspace_root"]
        .as_str()
        .unwrap_or_else(|| panic!("no workspace_root"));
    let modules_dir = Path::new(root).join("crates").join("modules");
    let packages = metadata["packages"]
        .as_array()
        .unwrap_or_else(|| panic!("no packages"));
    let is_module = |package: &&Value| {
        package["manifest_path"]
            .as_str()
            .is_some_and(|path| Path::new(path).starts_with(&modules_dir))
    };
    let modules: Vec<String> = packages
        .iter()
        .filter(is_module)
        .filter_map(|package| package["name"].as_str().map(str::to_owned))
        .collect();

    let mut violations = Vec::new();
    for package in packages.iter().filter(is_module) {
        let from = package["name"].as_str().unwrap_or_default();
        for dependency in package["dependencies"].as_array().into_iter().flatten() {
            let to = dependency["name"].as_str().unwrap_or_default();
            let points_into_modules = dependency["path"]
                .as_str()
                .is_some_and(|path| Path::new(path).starts_with(&modules_dir));
            if to != from && (points_into_modules || modules.iter().any(|m| m == to)) {
                let kind = dependency["kind"].as_str().unwrap_or("normal");
                let target = dependency["target"]
                    .as_str()
                    .map(|target| format!(", for {target}"))
                    .unwrap_or_default();
                violations.push(format!("{from} depends on {to} ({kind}{target})"));
            }
        }
    }
    violations.sort();
    (modules, violations)
}

/// The accessors of `AppState` that lead to a signer with the hub media key
/// or to the franking keys, each with the modules allowed to name it: those
/// that sign its records, tag its messages or check a reported one.
const SIGNERS: [(&str, &[&str]); 5] = [
    ("record_signer", &["ws-comments", "ws-posts", "ws-stories"]),
    ("derivation_signer", &["ws-media"]),
    ("figures_signer", &["ws-collaborations"]),
    ("message_tagger", &["ws-messaging"]),
    ("message_checker", &["ws-moderation"]),
];

/// The Rust files under `dir`, recursively.
fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

/// The packages of a workspace whose `src` holds `needle`, sorted.
fn sources_holding(metadata: &Value, needle: &str) -> Vec<String> {
    let root = metadata["workspace_root"]
        .as_str()
        .unwrap_or_else(|| panic!("no workspace_root"));
    let mut found = Vec::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let Some(manifest) = package["manifest_path"].as_str().map(Path::new) else {
            continue;
        };
        if !manifest.starts_with(root) {
            continue;
        }
        let mut files = Vec::new();
        rust_files(
            &manifest.parent().unwrap_or(manifest).join("src"),
            &mut files,
        );
        let holds_it = files.iter().any(|file| {
            std::fs::read_to_string(file)
                .unwrap_or_else(|err| panic!("{}: {err}", file.display()))
                .contains(needle)
        });
        if holds_it {
            found.push(package["name"].as_str().unwrap_or_default().to_owned());
        }
    }
    found.sort();
    found
}

/// The module crates of a workspace whose sources or tests name
/// `accessor`, sorted.
fn signers(metadata: &Value, accessor: &str) -> Vec<String> {
    let root = metadata["workspace_root"]
        .as_str()
        .unwrap_or_else(|| panic!("no workspace_root"));
    let modules_dir = Path::new(root).join("crates").join("modules");
    let mut found = Vec::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let Some(manifest) = package["manifest_path"].as_str().map(Path::new) else {
            continue;
        };
        if !manifest.starts_with(&modules_dir) {
            continue;
        }
        let mut files = Vec::new();
        rust_files(manifest.parent().unwrap_or(manifest), &mut files);
        let names_it = files.iter().any(|file| {
            std::fs::read_to_string(file)
                .unwrap_or_else(|err| panic!("{}: {err}", file.display()))
                .contains(accessor)
        });
        if names_it {
            found.push(package["name"].as_str().unwrap_or_default().to_owned());
        }
    }
    found.sort();
    found
}

/// Whether the sources of the package `name` of a workspace define a
/// function `function`.
fn defines(metadata: &Value, name: &str, function: &str) -> bool {
    let manifest = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|package| package["name"] == name)
        .and_then(|package| package["manifest_path"].as_str())
        .map(Path::new)
        .unwrap_or_else(|| panic!("no package {name}"));
    let mut files = Vec::new();
    rust_files(
        &manifest.parent().unwrap_or(manifest).join("src"),
        &mut files,
    );
    files.iter().any(|file| {
        std::fs::read_to_string(file)
            .unwrap_or_else(|err| panic!("{}: {err}", file.display()))
            .contains(&format!("fn {function}("))
    })
}

fn workspace_manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml")
}

#[test]
fn no_module_crate_depends_on_another() {
    let (modules, violations) = check(&metadata(&workspace_manifest()));
    // The test is only worth something while it finds the module crates.
    for expected in [
        "ws-identity",
        "ws-profiles",
        "ws-social",
        "ws-posts",
        "ws-media",
        "ws-directory",
        "ws-comments",
        "ws-stories",
        "ws-moderation",
        "ws-notifications",
        "ws-organisations",
        "ws-projects",
        "ws-collaborations",
    ] {
        assert!(
            modules.iter().any(|m| m == expected),
            "module crate {expected} not found: {modules:?}"
        );
    }
    assert!(
        violations.is_empty(),
        "module crates must not depend on each other. Share through events or an \
         interface in ws-core instead:\n{}",
        violations.join("\n")
    );
}

#[test]
fn only_the_modules_that_sign_records_ask_for_the_signer() {
    let metadata = metadata(&workspace_manifest());
    for (accessor, allowed) in SIGNERS {
        // The scan looks for this name, so the name must still be the
        // accessor's: a rename would leave it finding nothing that matters.
        assert!(
            defines(&metadata, "ws-core", accessor),
            "ws-core no longer defines {accessor}; rename it in this test too"
        );
        assert_eq!(
            signers(&metadata, accessor),
            allowed,
            "only these modules may name {accessor}, which leads to a key of the hub"
        );
    }
}

/// The storage node reaches no module crate, directly or through another
/// crate of the workspace: it only serves the storage binding.
#[test]
fn the_storage_node_depends_on_no_module_crate() {
    let metadata = metadata(&workspace_manifest());
    let root = metadata["workspace_root"]
        .as_str()
        .unwrap_or_else(|| panic!("no workspace_root"));
    let modules_dir = Path::new(root).join("crates").join("modules");
    let packages = metadata["packages"]
        .as_array()
        .unwrap_or_else(|| panic!("no packages"));
    let package = |name: &str| packages.iter().find(|p| p["name"] == name);
    let mut reached = vec!["ws-node".to_owned()];
    let mut next = 0;
    while let Some(name) = reached.get(next).cloned() {
        next += 1;
        let from = package(&name).unwrap_or_else(|| panic!("{name} not found"));
        for dep in from["dependencies"].as_array().into_iter().flatten() {
            // A crate from outside the workspace cannot depend on one in it.
            if let Some(to) = dep["name"].as_str()
                && package(to).is_some()
                && !reached.iter().any(|seen| seen == to)
            {
                reached.push(to.to_owned());
            }
        }
    }
    let violations: Vec<&String> = reached
        .iter()
        .filter(|name| {
            package(name)
                .and_then(|p| p["manifest_path"].as_str())
                .is_some_and(|path| Path::new(path).starts_with(&modules_dir))
        })
        .collect();
    assert!(
        violations.is_empty(),
        "the storage node must reach no module crate, but reaches {violations:?} through \
         {reached:?}"
    );
    // The walk is only worth something while it leaves the node.
    assert!(reached.iter().any(|name| name == "ws-storage-http"));
}

/// A staff caller is what the installed verifier answered, and the staff
/// log takes it as the actor. So only the staff module may answer, and only
/// the two binaries that serve staff, the hub and ws-ops, may install a
/// verifier: a module that did either could write a log entry in a staff
/// member's name with no request behind it.
#[test]
fn only_the_staff_module_verifies_staff_requests_and_only_the_hub_and_ws_ops_install_it() {
    let metadata = metadata(&workspace_manifest());
    assert_eq!(
        sources_holding(&metadata, "StaffRequestVerifier for "),
        ["ws-staff"],
        "only ws-staff may implement StaffRequestVerifier"
    );
    assert_eq!(
        sources_holding(&metadata, ".with_staff_verifier("),
        ["ws-api", "ws-ops"],
        "only ws-api and ws-ops may install a staff verifier"
    );
}

/// With the payment double in it a hub would show payments that nobody made.
/// The feature `testing` of ws-core compiles it, so only tests and examples
/// may turn that on, and no shipped source names it.
#[test]
fn no_binary_can_install_the_payment_double() {
    let metadata = metadata(&workspace_manifest());
    only_tests_turn_on_testing_of(&metadata, "ws-core");
    assert_eq!(
        sources_holding(&metadata, "InMemoryProvider"),
        ["ws-core"],
        "only tests and examples may name the payment double"
    );
}

/// With the double of a bucket in it a node would keep people's photos in
/// memory. The feature `testing` of ws-s3 compiles it.
#[test]
fn no_binary_can_ship_the_bucket_double() {
    only_tests_turn_on_testing_of(&metadata(&workspace_manifest()), "ws-s3");
}

/// Asserts that no package depends on the feature `testing` of `owner`
/// outside its dev-dependencies, and that no feature passes it on.
fn only_tests_turn_on_testing_of(metadata: &Value, owner: &str) {
    let passed = [format!("{owner}/testing"), format!("{owner}?/testing")];
    let mut users = 0;
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let name = package["name"].as_str().unwrap_or_default();
        for dependency in package["dependencies"].as_array().into_iter().flatten() {
            let features = dependency["features"].as_array().into_iter().flatten();
            let mut features = features.filter_map(Value::as_str);
            if dependency["name"] == owner && features.any(|feature| feature == "testing") {
                assert_eq!(dependency["kind"], "dev", "{name} ships {owner}/testing");
                users += 1;
            }
        }
        for (feature, turns_on) in package["features"].as_object().into_iter().flatten() {
            let mut turns_on = turns_on.as_array().into_iter().flatten();
            let passes = turns_on.any(|other| {
                passed.iter().any(|passed| other == passed.as_str())
                    || name == owner && other == "testing"
            });
            assert!(!passes, "{name}: the feature {feature} passes it on");
        }
    }
    // The walk is only worth something while it finds who tests with it.
    assert!(users > 0, "nobody tests with {owner}/testing");
}

/// The empty signing context names no purpose, so a second use of it would
/// let a signature for one pass as the other. `ws-crypto` defines it.
#[test]
fn only_ws_mls_signs_with_the_empty_context() {
    assert_eq!(
        sources_holding(&metadata(&workspace_manifest()), "SigningContext::mls"),
        ["ws-crypto", "ws-mls"],
        "only ws-mls may use SigningContext::mls"
    );
}

/// Writes a workspace with module crates `a` to `f`, where every crate but
/// `a` depends on `a` in another way, and `f` also on a crate outside
/// `crates/modules`.
fn write_workspace(dir: &Path) {
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(dir)).unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(&path, text).unwrap_or_else(|err| panic!("{err}"));
    };
    write(
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/core\", \"crates/modules/*\"]\n",
    );
    let package = |name: &str, extra: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n{extra}")
    };
    write("crates/core/Cargo.toml", &package("core", ""));
    write("crates/core/src/lib.rs", "");
    let crates = [
        ("a", "[dependencies]\ncore = { path = \"../../core\" }\n"),
        ("b", "[dependencies]\na = { path = \"../a\" }\n"),
        ("c", "[dev-dependencies]\na = { path = \"../a\" }\n"),
        ("d", "[build-dependencies]\na = { path = \"../a\" }\n"),
        (
            "e",
            "[target.'cfg(unix)'.dependencies]\na = { path = \"../a\" }\n",
        ),
        (
            "f",
            "[dependencies]\nrenamed = { package = \"a\", path = \"../a\" }\n",
        ),
    ];
    for (name, dependencies) in crates {
        write(
            &format!("crates/modules/{name}/Cargo.toml"),
            &package(name, dependencies),
        );
        write(&format!("crates/modules/{name}/src/lib.rs"), "");
    }
    write(
        "crates/modules/c/tests/sign.rs",
        "fn sign(state: &AppState) { state.record_signer(); }\n",
    );
}

#[test]
fn the_check_finds_every_kind_of_dependency_between_modules() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("module-boundaries-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_workspace(&dir);
    let metadata = metadata(&dir.join("Cargo.toml"));
    let (modules, violations) = check(&metadata);
    let found = signers(&metadata, "record_signer");
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(found, ["c"]);
    assert_eq!(modules.len(), 6, "{modules:?}");
    assert_eq!(
        violations,
        [
            "b depends on a (normal)",
            "c depends on a (dev)",
            "d depends on a (build)",
            "e depends on a (normal, for cfg(unix))",
            "f depends on a (normal)",
        ]
    );
}

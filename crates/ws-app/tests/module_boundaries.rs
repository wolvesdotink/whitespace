//! The architecture test of docs/PLAN.md, "Pluggability": no module crate
//! depends on another module crate directly.
//!
//! A module crate is a workspace package whose manifest lies under
//! `crates/modules/`. The test reads the dependencies Cargo itself sees,
//! from `cargo metadata`, so it covers normal, dev and build dependencies,
//! target-specific ones and renamed ones alike. Modules talk to each other
//! through events, and through interfaces in ws-core such as
//! `SignedRequest`.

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
}

#[test]
fn the_check_finds_every_kind_of_dependency_between_modules() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("module-boundaries-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_workspace(&dir);
    let (modules, violations) = check(&metadata(&dir.join("Cargo.toml")));
    let _ = std::fs::remove_dir_all(&dir);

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

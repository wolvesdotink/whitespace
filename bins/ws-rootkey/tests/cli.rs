//! The `ws-rootkey` commands, run as the operator runs them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ws_crypto::{SigningKey, VerifyingKey};
use ws_protocol::KeyId;
use ws_protocol::UnixTime;
use ws_protocol::directory::{
    HUB_ROOT_KEY_ALGORITHM, HUB_WORKING_KEY_ALGORITHM, HubKeyRole, HubKeyState, HubKeyring,
    SignedHubKeyCertificate,
};
use ws_protocol::limits::MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS;

/// A directory under the system temp directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap();
        let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ws-rootkey-test-{hex}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ws-rootkey"))
        .args(args)
        .output()
        .unwrap()
}

fn ok(args: &[&str]) -> String {
    let out = run(args);
    assert!(
        out.status.success(),
        "{args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn refused(args: &[&str], code: i32) -> String {
    let out = run(args);
    assert_eq!(out.status.code(), Some(code), "{args:?}");
    assert!(out.stdout.is_empty());
    String::from_utf8(out.stderr).unwrap()
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// An obvious test seed: 32 bytes of `byte`.
fn write_seed(path: &Path, byte: u8) -> SigningKey {
    let hex: String = std::iter::repeat_n(format!("{byte:02x}"), 32).collect();
    std::fs::write(path, format!("{hex}\n")).unwrap();
    SigningKey::from_random_seed(HUB_WORKING_KEY_ALGORITHM, &[byte; 32])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A root key from `generate`, and the working key `0x07` with its public
/// key file.
struct Keys {
    dir: TempDir,
    root_secret: PathBuf,
    root_public: PathBuf,
    root: VerifyingKey,
    working_public: PathBuf,
    working: VerifyingKey,
}

fn keys() -> Keys {
    let dir = TempDir::new();
    ok(&["generate", s(&dir.join("root"))]);
    let root_secret = dir.join("root").join("root.secret");
    let root_public = dir.join("root").join("root.public");
    let root = VerifyingKey::from_bytes(&std::fs::read(&root_public).unwrap()).unwrap();
    let seed = dir.join("working.seed");
    let working = write_seed(&seed, 0x07).verifying_key().clone();
    let working_public = dir.join("working.public");
    ok(&["public-key", s(&seed), s(&working_public)]);
    Keys {
        dir,
        root_secret,
        root_public,
        root,
        working_public,
        working,
    }
}

fn certify(k: &Keys, out: &str, flags: &[&str]) -> Output {
    let out = k.dir.join(out);
    let mut args = vec!["certify", s(&k.root_secret), s(&k.working_public), s(&out)];
    args.extend_from_slice(flags);
    run(&args)
}

fn read_certificate(k: &Keys, name: &str) -> SignedHubKeyCertificate {
    let bytes = std::fs::read(k.dir.join(name)).unwrap();
    SignedHubKeyCertificate::from_bytes(&bytes).unwrap()
}

#[test]
fn generate_writes_a_root_key_pair() {
    let dir = TempDir::new();
    let out_dir = dir.join("root");
    let secret = out_dir.join("root.secret");
    let public = out_dir.join("root.public");
    let out = ok(&["generate", s(&out_dir)]);

    let text = std::fs::read_to_string(&secret).unwrap();
    assert_eq!(text.len(), 65);
    assert!(text.ends_with('\n'));
    let mut seed = [0u8; 32];
    for (i, byte) in seed.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap();
    }
    let key = SigningKey::from_random_seed(HUB_ROOT_KEY_ALGORITHM, &seed);
    let bytes = std::fs::read(&public).unwrap();
    assert_eq!(bytes.len(), 2593);
    assert_eq!(&bytes[..], key.verifying_key().as_bytes());
    let id = KeyId::of(key.verifying_key());
    assert!(out.contains(&hex(id.as_bytes())), "{out}");
    // The secret is printed nowhere.
    assert!(!out.contains(text.trim_end()));
    // The directory holds the two files and nothing else, and the command
    // left nothing next to it.
    assert_eq!(entries(&dir), ["root"]);
    let mut inside: Vec<String> = std::fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    inside.sort();
    assert_eq!(inside, ["root.public", "root.secret"]);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| {
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777
        };
        assert_eq!(mode(&out_dir), 0o700);
        assert_eq!(mode(&secret), 0o600);
    }
}

#[test]
fn generate_never_overwrites_a_path() {
    let dir = TempDir::new();
    let out_dir = dir.join("root");
    // A file, an empty directory and a full directory in its place: each
    // stops the command, stays as it was, and nothing else is left.
    std::fs::write(&out_dir, b"keep").unwrap();
    let err = refused(&["generate", s(&out_dir)], 1);
    assert!(err.contains("exists already"), "{err}");
    assert_eq!(std::fs::read(&out_dir).unwrap(), b"keep");
    assert_eq!(entries(&dir), ["root"]);

    std::fs::remove_file(&out_dir).unwrap();
    std::fs::create_dir(&out_dir).unwrap();
    let err = refused(&["generate", s(&out_dir)], 1);
    assert!(err.contains("exists already"), "{err}");
    assert_eq!(entries(&dir), ["root"]);
    assert!(std::fs::read_dir(&out_dir).unwrap().next().is_none());

    std::fs::write(out_dir.join("root.secret"), b"keep").unwrap();
    refused(&["generate", s(&out_dir)], 1);
    assert_eq!(std::fs::read(out_dir.join("root.secret")).unwrap(), b"keep");
    assert_eq!(entries(&dir), ["root"]);
}

/// The names in `dir`, so a test sees every file a command left behind.
fn entries(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn generate_leaves_nothing_when_its_output_cannot_be_created() {
    let dir = TempDir::new();
    // An output in a directory that does not exist.
    let out_dir = dir.join("missing").join("root");
    refused(&["generate", s(&out_dir)], 1);
    assert!(entries(&dir).is_empty(), "{:?}", entries(&dir));
    // An output that names no file.
    refused(&["generate", s(&dir.join("sub").join(".."))], 1);
    assert!(entries(&dir).is_empty(), "{:?}", entries(&dir));
}

#[test]
fn inputs_are_bounded_and_regular() {
    let k = keys();
    // A seed file far larger than a seed.
    let big = k.dir.join("big.seed");
    std::fs::write(&big, "2a".repeat(1 << 20)).unwrap();
    let out = k.dir.join("out.public");
    let err = refused(&["public-key", s(&big), s(&out)], 1);
    assert!(err.contains("is not a seed"), "{err}");
    // A public key file with one byte too many.
    let mut long = std::fs::read(&k.working_public).unwrap();
    long.push(0);
    let long_public = k.dir.join("long.public");
    std::fs::write(&long_public, &long).unwrap();
    let cert = k.dir.join("long.cert");
    let err = refused(
        &[
            "certify",
            s(&k.root_secret),
            s(&long_public),
            s(&cert),
            "--role",
            "media",
            "--valid-until",
            "2000000000",
            "--issued-at",
            "1999999000",
        ],
        1,
    );
    assert!(err.contains("is not an encoded ML-DSA-65"), "{err}");
    // A certificate larger than the envelope limit.
    let huge = k.dir.join("huge.cert");
    std::fs::write(&huge, vec![0u8; 600_000]).unwrap();
    let err = refused(&["show", s(&huge), s(&k.root_public)], 1);
    assert!(err.contains("is larger than"), "{err}");
    // A directory is not a seed file.
    let err = refused(&["public-key", s(&k.dir.0), s(&out)], 1);
    assert!(err.contains("is not a regular file"), "{err}");
    #[cfg(unix)]
    {
        let fifo = k.dir.join("seed.fifo");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        let err = refused(&["public-key", s(&fifo), s(&out)], 1);
        assert!(err.contains("is not a regular file"), "{err}");
    }
    assert!(!out.exists());
}

#[test]
fn certify_refuses_a_working_key_made_from_the_root_seed() {
    let k = keys();
    // The operator copied the root secret into a working seed setting.
    let copied = k.dir.join("copied.public");
    ok(&["public-key", s(&k.root_secret), s(&copied)]);
    let out = k.dir.join("copied.cert");
    let err = refused(
        &[
            "certify",
            s(&k.root_secret),
            s(&copied),
            s(&out),
            "--role",
            "directory",
            "--valid-until",
            "2000000000",
            "--issued-at",
            "1999999000",
        ],
        1,
    );
    assert!(err.contains("seed of its own"), "{err}");
    assert!(!out.exists());
    let secret = std::fs::read_to_string(&k.root_secret).unwrap();
    assert!(!err.contains(secret.trim_end()));
}

#[test]
fn public_key_derives_the_working_key() {
    let dir = TempDir::new();
    let seed = dir.join("seed");
    let key = write_seed(&seed, 0x2a);
    let public = dir.join("public");
    let out = ok(&["public-key", s(&seed), s(&public)]);
    let bytes = std::fs::read(&public).unwrap();
    assert_eq!(bytes.len(), 1953);
    assert_eq!(&bytes[..], key.verifying_key().as_bytes());
    assert!(out.contains(&hex(KeyId::of(key.verifying_key()).as_bytes())));

    // A seed without the line break reads the same.
    let bare = dir.join("bare");
    std::fs::write(&bare, "2a".repeat(32)).unwrap();
    let public2 = dir.join("public2");
    ok(&["public-key", s(&bare), s(&public2)]);
    assert_eq!(std::fs::read(&public2).unwrap(), bytes);
}

#[test]
fn public_key_refuses_a_bad_seed() {
    let dir = TempDir::new();
    let public = dir.join("public");
    for text in [
        "2a".repeat(31),
        "2a".repeat(33),
        "2A".repeat(32),
        format!("{}zz", "2a".repeat(31)),
        format!("{}\n\n", "2a".repeat(32)),
    ] {
        let seed = dir.join("seed");
        std::fs::write(&seed, &text).unwrap();
        let err = refused(&["public-key", s(&seed), s(&public)], 1);
        assert!(err.contains("is not a seed"), "{text:?}: {err}");
        assert!(!public.exists());
    }
}

#[test]
fn certify_signs_what_section_6_says() {
    let k = keys();
    let out = certify(
        &k,
        "active",
        &[
            "--role",
            "directory",
            "--issued-at",
            "1000",
            "--valid-until",
            "2000",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let signed = read_certificate(&k, "active");
    let verified = signed.verify(&k.root, UnixTime::from_secs(1000)).unwrap();
    let c = verified.contents();
    assert_eq!(c.role(), HubKeyRole::Directory);
    assert_eq!(c.key(), &k.working);
    assert_eq!(c.issued_at(), UnixTime::from_secs(1000));
    assert_eq!(c.valid_until(), UnixTime::from_secs(2000));
    assert_eq!(c.state(), HubKeyState::Active);
    assert!(c.extensions().is_empty());

    // A verifier that holds only the root key accepts it.
    let mut ring = HubKeyring::new(&k.root).unwrap();
    ring.add(signed.as_bytes(), UnixTime::from_secs(1500))
        .unwrap();
    let standing = ring.standing(&KeyId::of(&k.working)).unwrap();
    assert_eq!(standing.role(), HubKeyRole::Directory);

    for (role, want) in [("grant", HubKeyRole::Grant), ("media", HubKeyRole::Media)] {
        let name = format!("{role}.cert");
        let out = certify(
            &k,
            &name,
            &[
                "--role",
                role,
                "--issued-at",
                "1000",
                "--valid-until",
                "2000",
            ],
        );
        assert!(out.status.success());
        let c = read_certificate(&k, &name)
            .verify(&k.root, UnixTime::from_secs(1000))
            .unwrap();
        assert_eq!(c.contents().role(), want);
    }
}

#[test]
fn certify_writes_retired_and_revoked_states() {
    let k = keys();
    for (flag, want) in [
        ("--retired", HubKeyState::Retired(UnixTime::from_secs(1500))),
        ("--revoked", HubKeyState::Revoked(UnixTime::from_secs(1500))),
    ] {
        let out = certify(
            &k,
            flag,
            &[
                "--role",
                "media",
                "--issued-at",
                "1000",
                "--valid-until",
                "2000",
                flag,
                "1500",
            ],
        );
        assert!(out.status.success());
        let c = read_certificate(&k, flag)
            .verify(&k.root, UnixTime::from_secs(1000))
            .unwrap();
        assert_eq!(c.contents().state(), want);
    }
    // Time 0 is not a retirement time (section 6.2).
    let out = certify(
        &k,
        "zero",
        &[
            "--role",
            "media",
            "--issued-at",
            "1000",
            "--valid-until",
            "2000",
            "--revoked",
            "0",
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(!k.dir.join("zero").exists());
}

#[test]
fn certify_is_pinned_at_the_lifetime_limit() {
    let k = keys();
    let issued = 1_000_000u64;
    let limit = MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS;
    let at = |until: u64| {
        certify(
            &k,
            &format!("c{until}"),
            &[
                "--role",
                "grant",
                "--issued-at",
                &issued.to_string(),
                "--valid-until",
                &until.to_string(),
            ],
        )
    };
    assert!(at(issued + limit - 1).status.success());
    assert!(at(issued + limit).status.success());
    let over = at(issued + limit + 1);
    assert_eq!(over.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&over.stderr).contains("over_limit"));
    assert!(!k.dir.join(&format!("c{}", issued + limit + 1)).exists());

    // Valid until must come after issued at.
    assert!(at(issued + 1).status.success());
    let equal = at(issued);
    assert_eq!(equal.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&equal.stderr).contains("malformed"));
    assert_eq!(at(issued - 1).status.code(), Some(1));
}

#[test]
fn certify_takes_the_top_of_u64() {
    let k = keys();
    let max = u64::MAX;
    let out = certify(
        &k,
        "top",
        &[
            "--role",
            "grant",
            "--issued-at",
            &(max - 1).to_string(),
            "--valid-until",
            &max.to_string(),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let c = read_certificate(&k, "top")
        .verify(&k.root, UnixTime::NEVER)
        .unwrap();
    assert_eq!(c.contents().valid_until(), UnixTime::NEVER);
    // One past the top is not a time.
    let out = certify(
        &k,
        "over",
        &["--role", "grant", "--valid-until", "18446744073709551616"],
    );
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn certify_refuses_the_wrong_key() {
    let k = keys();
    // The root public key in place of a working key.
    let out = run(&[
        "certify",
        s(&k.root_secret),
        s(&k.root_public),
        s(&k.dir.join("c")),
        "--role",
        "grant",
        "--valid-until",
        "2000",
        "--issued-at",
        "1000",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ML-DSA-65"));
    // The working key's own seed in place of the root secret: refused,
    // since the key would then come from the seed that signs.
    let seed = k.dir.join("working.seed");
    let out = run(&[
        "certify",
        s(&seed),
        s(&k.working_public),
        s(&k.dir.join("d")),
        "--role",
        "grant",
        "--valid-until",
        "2000",
        "--issued-at",
        "1000",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("seed of its own"));
    // Another seed in place of the root secret signs nothing: the seed
    // reads, but the result does not verify under the root key.
    let other = k.dir.join("other.seed");
    write_seed(&other, 0x08);
    let out = run(&[
        "certify",
        s(&other),
        s(&k.working_public),
        s(&k.dir.join("d")),
        "--role",
        "grant",
        "--valid-until",
        "2000",
        "--issued-at",
        "1000",
    ]);
    assert!(out.status.success());
    let signed = read_certificate(&k, "d");
    assert!(signed.verify(&k.root, UnixTime::from_secs(1000)).is_err());
    let show = run(&["show", s(&k.dir.join("d")), s(&k.root_public)]);
    assert_eq!(show.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&show.stderr).contains("does not verify"));
}

#[test]
fn certify_never_overwrites_a_file() {
    let k = keys();
    std::fs::write(k.dir.join("c"), b"keep").unwrap();
    let out = certify(
        &k,
        "c",
        &[
            "--role",
            "grant",
            "--issued-at",
            "1000",
            "--valid-until",
            "2000",
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(std::fs::read(k.dir.join("c")).unwrap(), b"keep");
}

#[test]
fn bad_command_lines_exit_with_2() {
    let k = keys();
    for flags in [
        &["--valid-until", "2000"][..],
        &["--role", "grant"],
        &["--role", "root", "--valid-until", "2000"],
        &["--role", "grant", "--valid-until", "soon"],
        &[
            "--role",
            "grant",
            "--valid-until",
            "2000",
            "--role",
            "media",
        ],
        &[
            "--role",
            "grant",
            "--valid-until",
            "2000",
            "--retired",
            "5",
            "--revoked",
            "5",
        ],
        &["--role", "grant", "--valid-until", "2000", "--color", "red"],
        &["--role", "grant", "--valid-until"],
    ] {
        let out = certify(&k, "c", flags);
        assert_eq!(out.status.code(), Some(2), "{flags:?}");
        assert!(!k.dir.join("c").exists());
    }
    refused(&[], 2);
    refused(&["generate", "one", "two"], 2);
    refused(&["sign"], 2);
}

#[test]
fn show_prints_a_certificate() {
    let k = keys();
    let out = certify(
        &k,
        "c",
        &[
            "--role",
            "media",
            "--issued-at",
            "1000",
            "--valid-until",
            "2000",
            "--retired",
            "1500",
        ],
    );
    assert!(out.status.success());
    let shown = ok(&["show", s(&k.dir.join("c")), s(&k.root_public)]);
    assert_eq!(
        shown,
        format!(
            "key {}\nrole media\nissued at 1000\nvalid until 2000\nstate retired since 1500\n\
             signed by hub root key {}\n",
            hex(KeyId::of(&k.working).as_bytes()),
            hex(KeyId::of(&k.root).as_bytes()),
        )
    );
}

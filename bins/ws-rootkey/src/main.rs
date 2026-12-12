//! `ws-rootkey`: the tool for the offline hub root key
//! (section 6 of `docs/protocol/directory.md`).
//!
//! It generates the hub root key, derives the public key of a hub working
//! key from its seed, signs hub key certificates and shows them. It never
//! uses the network or a database, so it runs on a machine that has
//! neither. It writes a secret only to the file the operator names, and
//! never overwrites a file.
//!
//! ```text
//! ws-rootkey generate <root-secret-out> <root-public-out>
//! ws-rootkey public-key <working-seed-file> <working-public-out>
//! ws-rootkey certify <root-secret> <working-public> <certificate-out>
//!     --role grant|media|directory --valid-until <unix-seconds>
//!     [--issued-at <unix-seconds>] [--retired <since> | --revoked <since>]
//! ws-rootkey show <certificate> <root-public>
//! ```
//!
//! Formats:
//!
//! - A secret is a seed of 32 bytes, written as 64 lowercase hex digits
//!   and a line break, the format of the hub's `WS_HUB_*_KEY_SEED`
//!   settings. The root secret file is created readable by its owner only.
//! - A public key is the protocol's bytes: the encoded verifying key, 2593
//!   bytes for the ML-DSA-87 root key and 1953 bytes for an ML-DSA-65
//!   working key (section 5.3).
//! - A certificate is the hub key certificate envelope, structure type 48,
//!   exactly as signed (section 6.2).
//!
//! Every command prints what it did on standard output and exits with 0,
//! or prints the reason on standard error and exits with 1, or 2 for a
//! wrong command line.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::directory::{
    HUB_ROOT_KEY_ALGORITHM, HUB_WORKING_KEY_ALGORITHM, HubKeyCertificate, HubKeyRole, HubKeyState,
    SignedHubKeyCertificate,
};
use ws_protocol::{KeyId, UnixTime};
use zeroize::Zeroizing;

const USAGE: &str = "usage:
  ws-rootkey generate <root-secret-out> <root-public-out>
  ws-rootkey public-key <working-seed-file> <working-public-out>
  ws-rootkey certify <root-secret> <working-public> <certificate-out>
      --role grant|media|directory --valid-until <unix-seconds>
      [--issued-at <unix-seconds>] [--retired <since> | --revoked <since>]
  ws-rootkey show <certificate> <root-public>";

/// Why a command failed.
enum Failure {
    /// The command line is wrong.
    Usage(String),
    /// The command could not do what it was asked.
    Refused(String),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(out) => {
            print!("{out}");
            ExitCode::SUCCESS
        }
        Err(Failure::Usage(why)) => {
            eprintln!("ws-rootkey: {why}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Refused(why)) => {
            eprintln!("ws-rootkey: {why}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<String, Failure> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["generate", secret, public] => generate(Path::new(secret), Path::new(public)),
        ["public-key", seed, public] => public_key(Path::new(seed), Path::new(public)),
        ["certify", secret, working, out, flags @ ..] => {
            let flags = Flags::parse(flags)?;
            certify(
                Path::new(secret),
                Path::new(working),
                Path::new(out),
                &flags,
            )
        }
        ["show", certificate, root] => show(Path::new(certificate), Path::new(root)),
        ["--help" | "-h"] => Ok(format!("{USAGE}\n")),
        _ => Err(Failure::Usage("unknown command line".to_owned())),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn refused(path: &Path, what: impl std::fmt::Display) -> Failure {
    Failure::Refused(format!("{}: {what}", path.display()))
}

/// Creates `path`, which must not exist yet. A secret file is readable
/// and writable by its owner only, from the moment it exists.
fn create(path: &Path, secret: bool) -> Result<File, Failure> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if secret {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = secret;
    options.open(path).map_err(|err| refused(path, err))
}

fn write_new(path: &Path, bytes: &[u8], secret: bool) -> Result<(), Failure> {
    let mut file = create(path, secret)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|err| refused(path, err))
}

/// Reads a seed file: 64 lowercase hex digits, and at most one line break.
fn read_seed(path: &Path) -> Result<Zeroizing<[u8; SIGNING_SEED_LEN]>, Failure> {
    let text = Zeroizing::new(std::fs::read(path).map_err(|err| refused(path, err))?);
    let digits = text.strip_suffix(b"\n").unwrap_or(&text);
    let bad = || refused(path, "is not a seed: 64 lowercase hex digits");
    if digits.len() != 2 * SIGNING_SEED_LEN {
        return Err(bad());
    }
    let mut seed = Zeroizing::new([0u8; SIGNING_SEED_LEN]);
    for (byte, pair) in seed.iter_mut().zip(digits.chunks(2)) {
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        *byte = (digit(pair[0]).ok_or_else(bad)? << 4) | digit(pair[1]).ok_or_else(bad)?;
    }
    Ok(seed)
}

fn read_public(path: &Path, algorithm: SignatureAlgorithm) -> Result<VerifyingKey, Failure> {
    let bytes = std::fs::read(path).map_err(|err| refused(path, err))?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| key.algorithm() == algorithm)
        .ok_or_else(|| {
            refused(
                path,
                format!(
                    "is not an encoded {} verifying key of {} bytes",
                    match algorithm {
                        SignatureAlgorithm::MlDsa87 => "ML-DSA-87",
                        _ => "ML-DSA-65",
                    },
                    algorithm.verifying_key_len()
                ),
            )
        })
}

fn generate(secret: &Path, public: &Path) -> Result<String, Failure> {
    // Both files must be new before anything is written, so a mistake
    // never leaves a secret without its public key or the other way round.
    for path in [secret, public] {
        if path.exists() {
            return Err(refused(
                path,
                "exists already. ws-rootkey never overwrites a file",
            ));
        }
    }
    let seed = Zeroizing::new(
        ws_crypto::random_bytes::<SIGNING_SEED_LEN>()
            .map_err(|err| Failure::Refused(format!("the random source failed: {err}")))?,
    );
    let key = SigningKey::from_random_seed(HUB_ROOT_KEY_ALGORITHM, &seed);
    let mut text = Zeroizing::new(hex(&seed[..]));
    text.push('\n');
    write_new(secret, text.as_bytes(), true)?;
    write_new(public, key.verifying_key().as_bytes(), false)?;
    Ok(format!(
        "hub root key {}\nsecret: {}\npublic: {}\n",
        hex(KeyId::of(key.verifying_key()).as_bytes()),
        secret.display(),
        public.display()
    ))
}

fn public_key(seed: &Path, public: &Path) -> Result<String, Failure> {
    let seed = read_seed(seed)?;
    let key = SigningKey::from_random_seed(HUB_WORKING_KEY_ALGORITHM, &seed);
    write_new(public, key.verifying_key().as_bytes(), false)?;
    Ok(format!(
        "working key {}\npublic: {}\n",
        hex(KeyId::of(key.verifying_key()).as_bytes()),
        public.display()
    ))
}

/// The options of `certify`.
struct Flags {
    role: HubKeyRole,
    valid_until: UnixTime,
    issued_at: Option<UnixTime>,
    state: HubKeyState,
}

impl Flags {
    fn parse(words: &[&str]) -> Result<Self, Failure> {
        let mut role = None;
        let mut valid_until = None;
        let mut issued_at = None;
        let mut state = None;
        let mut rest = words;
        while let [flag, value, tail @ ..] = rest {
            let time = || {
                value
                    .parse::<u64>()
                    .map(UnixTime::from_secs)
                    .map_err(|_| Failure::Usage(format!("{flag} takes whole seconds since 1970")))
            };
            let twice = |flag: &str| Failure::Usage(format!("{flag} is given twice"));
            match *flag {
                "--role" => {
                    let parsed = match *value {
                        "grant" => HubKeyRole::Grant,
                        "media" => HubKeyRole::Media,
                        "directory" => HubKeyRole::Directory,
                        _ => {
                            return Err(Failure::Usage(
                                "--role is grant, media or directory".to_owned(),
                            ));
                        }
                    };
                    if role.replace(parsed).is_some() {
                        return Err(twice(flag));
                    }
                }
                "--valid-until" => {
                    if valid_until.replace(time()?).is_some() {
                        return Err(twice(flag));
                    }
                }
                "--issued-at" => {
                    if issued_at.replace(time()?).is_some() {
                        return Err(twice(flag));
                    }
                }
                "--retired" | "--revoked" => {
                    let since = time()?;
                    let parsed = if *flag == "--retired" {
                        HubKeyState::Retired(since)
                    } else {
                        HubKeyState::Revoked(since)
                    };
                    if state.replace(parsed).is_some() {
                        return Err(Failure::Usage(
                            "give at most one of --retired and --revoked".to_owned(),
                        ));
                    }
                }
                _ => return Err(Failure::Usage(format!("unknown option {flag}"))),
            }
            rest = tail;
        }
        if let [flag] = rest {
            return Err(Failure::Usage(format!("{flag} needs a value")));
        }
        Ok(Self {
            role: role.ok_or_else(|| Failure::Usage("--role is required".to_owned()))?,
            valid_until: valid_until
                .ok_or_else(|| Failure::Usage("--valid-until is required".to_owned()))?,
            issued_at,
            state: state.unwrap_or(HubKeyState::Active),
        })
    }
}

fn system_now() -> UnixTime {
    UnixTime::from_secs(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

fn role_name(role: HubKeyRole) -> String {
    match role {
        HubKeyRole::Grant => "grant".to_owned(),
        HubKeyRole::Media => "media".to_owned(),
        HubKeyRole::Directory => "directory".to_owned(),
        HubKeyRole::Other(code) => format!("unknown role {code}"),
    }
}

fn describe(certificate: &HubKeyCertificate) -> String {
    let state = match certificate.state() {
        HubKeyState::Active => "active".to_owned(),
        HubKeyState::Retired(since) => format!("retired since {}", since.as_secs()),
        HubKeyState::Revoked(since) => format!("revoked since {}", since.as_secs()),
    };
    format!(
        "key {}\nrole {}\nissued at {}\nvalid until {}\nstate {state}\n",
        hex(certificate.key_id().as_bytes()),
        role_name(certificate.role()),
        certificate.issued_at().as_secs(),
        certificate.valid_until().as_secs(),
    )
}

fn certify(secret: &Path, working: &Path, out: &Path, flags: &Flags) -> Result<String, Failure> {
    if out.exists() {
        return Err(refused(
            out,
            "exists already. ws-rootkey never overwrites a file",
        ));
    }
    let seed = read_seed(secret)?;
    let root = SigningKey::from_random_seed(HUB_ROOT_KEY_ALGORITHM, &seed);
    let key = read_public(working, HUB_WORKING_KEY_ALGORITHM)?;
    let issued_at = flags.issued_at.unwrap_or_else(system_now);
    let certificate =
        HubKeyCertificate::new(flags.role, &key, issued_at, flags.valid_until, flags.state)
            .map_err(|err| {
                Failure::Refused(format!(
                    "the certificate is refused with {}: valid until must be after issued at \
                     and at most 7776000 seconds (90 days) later, and a retirement or \
                     revocation needs a time other than 0",
                    err.code()
                ))
            })?;
    let signed = certificate
        .sign(&root)
        .map_err(|err| Failure::Refused(format!("signing failed: {err}")))?;
    write_new(out, signed.as_bytes(), false)?;
    Ok(format!(
        "{}signed by hub root key {}\ncertificate: {}\n",
        describe(&certificate),
        hex(KeyId::of(root.verifying_key()).as_bytes()),
        out.display()
    ))
}

fn show(certificate: &Path, root: &Path) -> Result<String, Failure> {
    let root_key = read_public(root, HUB_ROOT_KEY_ALGORITHM)?;
    let bytes = std::fs::read(certificate).map_err(|err| refused(certificate, err))?;
    let verified = SignedHubKeyCertificate::from_bytes(&bytes)
        .and_then(|signed| signed.verify(&root_key, UnixTime::NEVER))
        .map_err(|err| refused(certificate, format!("does not verify: {}", err.code())))?;
    Ok(format!(
        "{}signed by hub root key {}\n",
        describe(verified.contents()),
        hex(KeyId::of(&root_key).as_bytes())
    ))
}

//! `ws-rootkey`: the tool for the offline hub root key
//! (section 6 of `docs/protocol/directory.md`).
//!
//! It generates the hub root key, derives the public key of a hub working
//! key from its seed, signs hub key certificates and shows them. It never
//! uses the network or a database, so it runs on a machine that has
//! neither. It writes a secret only to the place the operator names, and
//! never replaces an existing path.
//!
//! Each command stages its output in a hidden sibling directory with a
//! random name of fixed length, which it
//! creates with owner-only permissions. `public-key` and `certify` publish
//! their one file with a hard link, which fails if the destination exists.
//! `generate` publishes its whole staging directory under the destination
//! name with a rename that fails if the destination exists, so the secret
//! and the public key appear together or not at all. On error a command
//! removes what it wrote inside its staging directory and then that
//! directory if it is empty. It never removes a destination path.
//!
//! ```text
//! ws-rootkey generate <root-key-dir-out>
//! ws-rootkey public-key <working-seed-file> <working-public-out>
//! ws-rootkey certify <root-secret> <working-public> <certificate-out>
//!     --role grant|media|directory --valid-until <unix-seconds>
//!     [--issued-at <unix-seconds>] [--retired <since> | --revoked <since>]
//! ws-rootkey show <certificate> <root-public>
//! ```
//!
//! Formats:
//!
//! - `generate` creates a new directory readable by its owner only, with
//!   two files: `root.secret` and `root.public`.
//! - A secret is a seed of 32 bytes, written as 64 lowercase hex digits
//!   and a line break, the format of the hub's `WS_HUB_*_KEY_SEED`
//!   settings. The root secret file is created readable by its owner only.
//! - A public key is the protocol's bytes: the encoded verifying key, 2593
//!   bytes for the ML-DSA-87 root key and 1953 bytes for an ML-DSA-65
//!   working key (section 5.3).
//! - A certificate is the hub key certificate envelope, structure type 48,
//!   exactly as signed (section 6.2).
//!
//! Inputs must be regular files, or symbolic links to them. They are opened
//! without blocking, so a FIFO in their place does not stall a command,
//! and the opened descriptor is checked before anything is read.
//!
//! Every command prints what it did on standard output and exits with 0,
//! or prints the reason on standard error and exits with 1, or 2 for a
//! wrong command line.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line program: its output goes to stdout, its errors to stderr"
)]

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::directory::{
    HUB_ROOT_KEY_ALGORITHM, HUB_WORKING_KEY_ALGORITHM, HubKeyCertificate, HubKeyRole, HubKeyState,
    SignedHubKeyCertificate,
};
use ws_protocol::limits::MAX_ENVELOPE_LEN;
use ws_protocol::{KeyId, UnixTime};
use zeroize::Zeroizing;

const USAGE: &str = "usage:
  ws-rootkey generate <root-key-dir-out>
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
        ["generate", out] => generate(Path::new(out)),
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

const EXISTS: &str = "exists already. ws-rootkey never replaces an existing path";

/// The name of the secret file in a directory `generate` writes.
const ROOT_SECRET_NAME: &str = "root.secret";
/// The name of the public key file in a directory `generate` writes.
const ROOT_PUBLIC_NAME: &str = "root.public";

/// The directory an output goes to: its parent, or the current directory
/// for a bare file name.
fn parent(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

/// A hidden directory next to a destination, which this command created
/// with owner-only permissions and writes its outputs into before it
/// publishes them. Dropping it removes the files this command wrote in it,
/// then the directory if it is empty, unless it was published as a whole.
/// It removes nothing outside it.
struct Staging {
    dir: PathBuf,
    written: Vec<PathBuf>,
    published: bool,
}

impl Staging {
    /// Creates the staging directory for `dest`, with a random name of a
    /// fixed length, so a destination name near the length limit of a
    /// path component still leaves room for it. It fails if a path of its
    /// name exists, so the directory is this command's own.
    fn new(dest: &Path) -> Result<Self, Failure> {
        dest.file_name()
            .ok_or_else(|| refused(dest, "names no file"))?;
        let tag: [u8; 16] = ws_crypto::random_bytes()
            .map_err(|err| Failure::Refused(format!("the random source failed: {err}")))?;
        let dir = parent(dest).join(format!(".ws-rootkey-{}", hex(&tag)));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).map_err(|err| refused(dest, err))?;
        Ok(Self {
            dir,
            written: Vec::new(),
            published: false,
        })
    }

    /// Writes `bytes` to the new file `name` in the staging directory and
    /// syncs it. A secret file is readable and writable by its owner only
    /// from the moment it exists.
    fn write(&mut self, name: &str, bytes: &[u8], secret: bool) -> Result<PathBuf, Failure> {
        let path = self.dir.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if secret {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = secret;
        let mut file = options.open(&path).map_err(|err| refused(&path, err))?;
        self.written.push(path.clone());
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|err| refused(&path, err))?;
        Ok(path)
    }

    /// Publishes the staged file `staged` under `dest` with a hard link,
    /// which fails if `dest` exists, also when another process created it
    /// after the command started. Then it makes the new entry durable.
    fn link(&self, staged: &Path, dest: &Path) -> Result<(), Failure> {
        std::fs::hard_link(staged, dest).map_err(|err| exists_or(dest, err))?;
        sync_directory(parent(dest)).map_err(|err| {
            refused(
                dest,
                format!("was published, but its directory could not be synced: {err}"),
            )
        })
    }

    /// Publishes the whole staging directory under `dest` with a rename
    /// that fails if `dest` exists, also an empty directory another
    /// process created. Then it makes the new entry durable.
    fn publish_directory(mut self, dest: &Path) -> Result<(), Failure> {
        sync_directory(&self.dir).map_err(|err| refused(dest, err))?;
        rename_no_replace(&self.dir, dest).map_err(|err| exists_or(dest, err))?;
        self.published = true;
        sync_directory(parent(dest)).map_err(|err| {
            refused(
                dest,
                format!("was published, but its directory could not be synced: {err}"),
            )
        })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        for path in &self.written {
            let _ = std::fs::remove_file(path);
        }
        // Removes only an empty directory.
        let _ = std::fs::remove_dir(&self.dir);
    }
}

/// The refusal for a publication that failed with `err`.
fn exists_or(dest: &Path, err: std::io::Error) -> Failure {
    if err.kind() == std::io::ErrorKind::AlreadyExists {
        refused(dest, EXISTS)
    } else {
        refused(dest, err)
    }
}

/// Renames `from` to `to` unless a path named `to` exists.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn rename_no_replace(_from: &Path, _to: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "generate needs a rename that never replaces a path, which this system lacks",
    ))
}

/// Writes `bytes` to a staging directory and publishes it as the file
/// `dest`. See the module docs.
fn publish_file(dest: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut staging = Staging::new(dest)?;
    let staged = staging.write("output", bytes, false)?;
    staging.link(&staged, dest)
}

/// Makes a new directory entry durable.
#[cfg(unix)]
fn sync_directory(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_directory(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Opens `path` for reading if it is a regular file, after following
/// symbolic links. Anything else, such as a FIFO that would block, is
/// refused.
///
/// It checks the path's metadata first, so it opens no device or FIFO
/// that is there from the start. A path replaced after that check is
/// opened without blocking, see [`open_validated`], and the opened
/// descriptor decides.
fn open_regular(path: &Path) -> Result<File, Failure> {
    let metadata = std::fs::metadata(path).map_err(|err| refused(path, err))?;
    if !metadata.is_file() {
        return Err(refused(path, "is not a regular file"));
    }
    open_validated(path)
}

/// Opens `path` for reading without blocking and returns it only if the
/// opened descriptor is a regular file. On Unix the open uses `O_NONBLOCK`,
/// so a FIFO without a writer does not block it, and `O_NOCTTY`.
fn open_validated(path: &Path) -> Result<File, Failure> {
    let file = open_nonblocking(path).map_err(|err| refused(path, err))?;
    let opened = file.metadata().map_err(|err| refused(path, err))?;
    if !opened.is_file() {
        return Err(refused(path, "is not a regular file"));
    }
    Ok(file)
}

#[cfg(unix)]
fn open_nonblocking(path: &Path) -> std::io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok(File::from(fd))
}

#[cfg(not(unix))]
fn open_nonblocking(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

/// Reads `path`, a regular file of at most `max` bytes, without reading
/// more than `max` plus one bytes.
fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, Failure> {
    read_at_most(path, max)?.ok_or_else(|| refused(path, format!("is larger than {max} bytes")))
}

/// Reads `path`, a regular file, if it holds at most `max` bytes, without
/// reading more than `max` plus one bytes. `None` if it holds more.
fn read_at_most(path: &Path, max: usize) -> Result<Option<Vec<u8>>, Failure> {
    let file = open_regular(path)?;
    let mut bytes = Vec::with_capacity(max.min(64 * 1024));
    file.take(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| refused(path, err))?;
    Ok((bytes.len() <= max).then_some(bytes))
}

/// The text of a seed file: 64 lowercase hex digits and a line break, in a
/// buffer of fixed size that is cleared when dropped.
type SeedLine = Zeroizing<[u8; 2 * SIGNING_SEED_LEN + 1]>;

fn seed_line(seed: &[u8; SIGNING_SEED_LEN]) -> SeedLine {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut line: SeedLine = Zeroizing::new([0u8; 2 * SIGNING_SEED_LEN + 1]);
    for (pair, byte) in line.as_chunks_mut::<2>().0.iter_mut().zip(seed) {
        pair[0] = DIGITS[usize::from(byte >> 4)];
        pair[1] = DIGITS[usize::from(byte & 0x0f)];
    }
    line[2 * SIGNING_SEED_LEN] = b'\n';
    line
}

/// Reads a seed file: 64 lowercase hex digits, and at most one line break.
/// The file is read into a buffer of fixed size and decoded in place into
/// cleared memory, also when it is malformed.
fn read_seed(path: &Path) -> Result<Zeroizing<[u8; SIGNING_SEED_LEN]>, Failure> {
    let mut file = open_regular(path)?;
    // One byte more than a valid file, so a longer one shows.
    let mut text: Zeroizing<[u8; 2 * SIGNING_SEED_LEN + 2]> =
        Zeroizing::new([0u8; 2 * SIGNING_SEED_LEN + 2]);
    let mut len = 0;
    while len < text.len() {
        match file.read(&mut text[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(refused(path, err)),
        }
    }
    let read = &text[..len];
    let digits = read.strip_suffix(b"\n").unwrap_or(read);
    let bad = || refused(path, "is not a seed: 64 lowercase hex digits");
    if digits.len() != 2 * SIGNING_SEED_LEN {
        return Err(bad());
    }
    let mut seed = Zeroizing::new([0u8; SIGNING_SEED_LEN]);
    for (byte, pair) in seed.iter_mut().zip(digits.as_chunks::<2>().0) {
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
    read_at_most(path, algorithm.verifying_key_len())?
        .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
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

fn generate(out: &Path) -> Result<String, Failure> {
    let seed = Zeroizing::new(
        ws_crypto::random_bytes::<SIGNING_SEED_LEN>()
            .map_err(|err| Failure::Refused(format!("the random source failed: {err}")))?,
    );
    let key = SigningKey::from_random_seed(HUB_ROOT_KEY_ALGORITHM, &seed);
    let mut staging = Staging::new(out)?;
    staging.write(ROOT_SECRET_NAME, &seed_line(&seed)[..], true)?;
    staging.write(ROOT_PUBLIC_NAME, key.verifying_key().as_bytes(), false)?;
    staging.publish_directory(out)?;
    Ok(format!(
        "hub root key {}\nsecret: {}\npublic: {}\n",
        hex(KeyId::of(key.verifying_key()).as_bytes()),
        out.join(ROOT_SECRET_NAME).display(),
        out.join(ROOT_PUBLIC_NAME).display()
    ))
}

fn public_key(seed: &Path, public: &Path) -> Result<String, Failure> {
    let seed = read_seed(seed)?;
    let key = SigningKey::from_random_seed(HUB_WORKING_KEY_ALGORITHM, &seed);
    publish_file(public, key.verifying_key().as_bytes())?;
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
        return Err(refused(out, EXISTS));
    }
    let seed = read_seed(secret)?;
    let root = SigningKey::from_random_seed(HUB_ROOT_KEY_ALGORITHM, &seed);
    let key = read_public(working, HUB_WORKING_KEY_ALGORITHM)?;
    // A working key made from the root secret would put the root seed on
    // the hub's servers.
    if SigningKey::from_random_seed(HUB_WORKING_KEY_ALGORITHM, &seed).verifying_key() == &key {
        return Err(refused(
            working,
            "is the working key of the hub root secret's seed. Give each working key a seed of \
             its own, and keep the root seed offline",
        ));
    }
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
    publish_file(out, signed.as_bytes())?;
    Ok(format!(
        "{}signed by hub root key {}\ncertificate: {}\n",
        describe(&certificate),
        hex(KeyId::of(root.verifying_key()).as_bytes()),
        out.display()
    ))
}

fn show(certificate: &Path, root: &Path) -> Result<String, Failure> {
    let root_key = read_public(root, HUB_ROOT_KEY_ALGORITHM)?;
    let bytes = read_bounded(certificate, MAX_ENVELOPE_LEN)?;
    let verified = SignedHubKeyCertificate::from_bytes(&bytes)
        .and_then(|signed| signed.verify(&root_key, UnixTime::NEVER))
        .map_err(|err| refused(certificate, format!("does not verify: {}", err.code())))?;
    Ok(format!(
        "{}signed by hub root key {}\n",
        describe(verified.contents()),
        hex(KeyId::of(&root_key).as_bytes())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory under the system temp directory, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let tag: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|e| panic!("{e}"));
            let path = std::env::temp_dir().join(format!("ws-rootkey-unit-{}", hex(&tag)));
            std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{e}"));
            Self(path)
        }

        fn entries(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.0)
                .unwrap_or_else(|e| panic!("{e}"))
                .map(|e| {
                    e.unwrap_or_else(|e| panic!("{e}"))
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn message(failure: Failure) -> String {
        match failure {
            Failure::Usage(m) | Failure::Refused(m) => m,
        }
    }

    #[test]
    fn a_file_created_after_staging_is_never_replaced() {
        let dir = Dir::new();
        let dest = dir.0.join("out.cert");
        let mut staging = Staging::new(&dest).unwrap_or_else(|f| panic!("{}", message(f)));
        let staged = staging
            .write("output", b"ours", false)
            .unwrap_or_else(|f| panic!("{}", message(f)));
        // Another process creates the destination between the check and
        // the publication.
        std::fs::write(&dest, b"theirs").unwrap_or_else(|e| panic!("{e}"));
        let err = staging.link(&staged, &dest).err().map(message);
        assert!(err.unwrap_or_default().contains(EXISTS));
        drop(staging);
        assert_eq!(
            std::fs::read(&dest).unwrap_or_else(|e| panic!("{e}")),
            b"theirs"
        );
        assert_eq!(dir.entries(), ["out.cert"]);
    }

    /// `generate` writes both files, then another process takes the
    /// destination name before the publication: with a file, a directory
    /// holding a file, or an empty directory. The publication fails, the
    /// other process's entry is kept as it was, and nothing of this
    /// command is left. The rename never replaces, so no rollback ever
    /// touches the destination.
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    #[test]
    fn a_destination_taken_during_generation_is_never_replaced_or_removed() {
        for taken in ["file", "full directory", "empty directory"] {
            let dir = Dir::new();
            let dest = dir.0.join("root");
            let mut staging = Staging::new(&dest).unwrap_or_else(|f| panic!("{}", message(f)));
            staging
                .write(ROOT_SECRET_NAME, b"secret", true)
                .unwrap_or_else(|f| panic!("{}", message(f)));
            staging
                .write(ROOT_PUBLIC_NAME, b"public", false)
                .unwrap_or_else(|f| panic!("{}", message(f)));
            match taken {
                "file" => std::fs::write(&dest, b"theirs"),
                "full directory" => std::fs::create_dir(&dest)
                    .and_then(|()| std::fs::write(dest.join("theirs"), b"theirs")),
                _ => std::fs::create_dir(&dest),
            }
            .unwrap_or_else(|e| panic!("{e}"));
            let err = staging.publish_directory(&dest).err().map(message);
            assert!(
                err.as_deref().unwrap_or_default().contains(EXISTS),
                "{taken}: {err:?}"
            );
            assert_eq!(dir.entries(), ["root"], "{taken}");
            match taken {
                "file" => assert_eq!(
                    std::fs::read(&dest).unwrap_or_else(|e| panic!("{e}")),
                    b"theirs"
                ),
                "full directory" => assert_eq!(
                    std::fs::read(dest.join("theirs")).unwrap_or_else(|e| panic!("{e}")),
                    b"theirs"
                ),
                _ => assert!(
                    std::fs::read_dir(&dest)
                        .unwrap_or_else(|e| panic!("{e}"))
                        .next()
                        .is_none()
                ),
            }
        }
    }

    /// A file destination whose name is 255 bytes long, the limit of a
    /// path component on common filesystems: the staging name does not
    /// grow with it, so the file is written and published.
    #[test]
    fn a_file_name_at_the_component_limit_is_staged_and_published() {
        let dir = Dir::new();
        let file = dir.0.join("f".repeat(255));
        publish_file(&file, b"bytes").unwrap_or_else(|f| panic!("{}", message(f)));
        assert_eq!(
            std::fs::read(&file).unwrap_or_else(|e| panic!("{e}")),
            b"bytes"
        );
        assert_eq!(dir.entries(), ["f".repeat(255)]);
    }

    /// A directory destination whose name is 255 bytes long. Publishing a
    /// directory needs the rename that never replaces, so the test runs
    /// only where `generate` is implemented.
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    #[test]
    fn a_directory_name_at_the_component_limit_is_staged_and_published() {
        let dir = Dir::new();
        let root = dir.0.join("r".repeat(255));
        let mut staging = Staging::new(&root).unwrap_or_else(|f| panic!("{}", message(f)));
        staging
            .write(ROOT_SECRET_NAME, b"secret", true)
            .unwrap_or_else(|f| panic!("{}", message(f)));
        staging
            .publish_directory(&root)
            .unwrap_or_else(|f| panic!("{}", message(f)));
        assert_eq!(dir.entries(), ["r".repeat(255)]);
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    #[test]
    fn staging_is_private_and_a_staged_secret_too() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new();
        let dest = dir.0.join("root");
        let mut staging = Staging::new(&dest).unwrap_or_else(|f| panic!("{}", message(f)));
        let mode = |path: &Path| {
            std::fs::metadata(path)
                .unwrap_or_else(|e| panic!("{e}"))
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(&staging.dir), 0o700);
        let secret = staging
            .write(ROOT_SECRET_NAME, b"secret", true)
            .unwrap_or_else(|f| panic!("{}", message(f)));
        assert_eq!(mode(&secret), 0o600);
        staging
            .publish_directory(&dest)
            .unwrap_or_else(|f| panic!("{}", message(f)));
        assert_eq!(mode(&dest), 0o700);
        assert_eq!(mode(&dest.join(ROOT_SECRET_NAME)), 0o600);
        assert_eq!(dir.entries(), ["root"]);
    }

    /// A path that passed the metadata check and was then replaced with a
    /// FIFO: the open returns at once, without a writer on the FIFO, and
    /// the descriptor is refused. The open runs on a thread of its own, so
    /// a blocking open fails the test instead of hanging it.
    #[cfg(unix)]
    #[test]
    fn a_fifo_behind_a_checked_path_is_opened_without_blocking_and_refused() {
        let dir = Dir::new();
        let fifo = dir.0.join("replaced.seed");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(made.success());
        let (sender, receiver) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let _ = sender.send(open_validated(&path).err().map(message));
        });
        let err = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("opening a FIFO blocked"));
        assert!(
            err.as_deref()
                .is_some_and(|e| e.contains("is not a regular file")),
            "{err:?}"
        );
    }

    #[test]
    fn a_seed_line_is_its_hex_and_a_line_break() {
        let line = seed_line(&[0xab; SIGNING_SEED_LEN]);
        let mut expected = "ab".repeat(SIGNING_SEED_LEN);
        expected.push('\n');
        assert_eq!(&line[..], expected.as_bytes());
    }
}

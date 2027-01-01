//! Sign in with publik, and the count of SplatCrab's use (cycle 18).
//!
//! publik (publikhq.com) lists SplatCrab, and asks every app it lists to
//! open with its sign-in. [`Publik::ensure_signed_in`] is that gate: every
//! mode of `main.rs` calls it before it does anything, and nothing starts
//! until publik answers that this computer is signed in. It follows
//! publik's reference module, <https://publikhq.com/sdk/publik.rs.md>, over
//! the crate's own `json.rs` and the standard library.
//!
//! What goes to publik, all of it here but the bug report, which is
//! `publik_report.rs`:
//!
//! | Call | When | What |
//! |---|---|---|
//! | `POST /api/v1/installs` | the person presses Enter to sign in | the app, its version, the system, the processor type and a random ID |
//! | `GET /api/v1/wallet` | every start | this computer's key |
//! | `POST /api/v1/telemetry` | once signed in, then every 30 minutes | the same as the first, with the telemetry ID and the key |
//!
//! HTTPS goes through the system's `curl`, so no crate is added. The key
//! reaches it in a configuration on its standard input, never in an
//! argument, where any program on the computer could read it.
//!
//! The address of publik is a constant in a release build. A debug build
//! reads `PUBLIK_ORIGIN` in its place, which is how the tests put a server
//! of their own there; that code is compiled out of a release build, where
//! it would be a way past the gate (`tests/publik.rs` holds a release build
//! to it).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::error::{self, MError, R};
use crate::json::{self, Json};

/// The slug of SplatCrab's listing on publik.
pub const APP_SLUG: &str = "splatcrab";

/// The version publik is told, without a `v`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// SplatCrab calls no model, so there is no plan to choose and no choice
/// to store.
pub const USES_AI: bool = false;

/// The token publik gave SplatCrab. It is public by design: all it can do
/// is ask for a key for this app. It is compiled in, so that `cargo install
/// --git` has it too. The file is always there; while it is empty, a
/// computer that is not signed in is told that the build has no token.
const APP_TOKEN: &str = include_str!("../publik-app-token.txt");

/// publik's address.
const ORIGIN: &str = "https://publikhq.com";

const INSTALLS: &str = "/api/v1/installs";
const WALLET: &str = "/api/v1/wallet";
const TELEMETRY: &str = "/api/v1/telemetry";

const OS: &str = if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(windows) {
    "windows"
} else {
    "linux"
};

/// How often, and how many times, a sign-in in the browser is looked for:
/// every 3 seconds for 10 minutes.
const LOOK_EVERY: Duration = Duration::from_secs(3);
const LOOKS: usize = if cfg!(test) { 3 } else { 200 };

/// How often `active_session` is sent.
const SESSION: Duration = Duration::from_secs(30 * 60);

/// The system as publik names it: `macos`, `windows` or `linux`.
pub fn os() -> &'static str {
    OS
}

/// The processor as publik names it, or `None` for one it has no name for.
fn arch() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "aarch64" => Some("arm64"),
        "x86_64" => Some("x64"),
        _ => None,
    }
}

/// The value of an environment variable that is set and not empty.
fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// publik's address: [`ORIGIN`], and in a debug build what `PUBLIK_ORIGIN`
/// says, for the tests.
fn origin() -> String {
    #[cfg(debug_assertions)]
    if let Ok(origin) = std::env::var("PUBLIK_ORIGIN") {
        return origin;
    }
    ORIGIN.to_string()
}

/// The folder publik's apps share on this computer:
/// `%LOCALAPPDATA%\publik`, `~/Library/Application Support/publik` or
/// `$XDG_CONFIG_HOME/publik`. `None` when the system names no such folder.
fn folder() -> Option<PathBuf> {
    let home = || var("HOME").or_else(|| var("USERPROFILE"));
    let base = if cfg!(target_os = "macos") {
        home()?.join("Library").join("Application Support")
    } else if cfg!(windows) {
        var("LOCALAPPDATA").or_else(|| Some(home()?.join("AppData").join("Local")))?
    } else {
        var("XDG_CONFIG_HOME").or_else(|| Some(home()?.join(".config")))?
    };
    Some(base.join("publik"))
}

/// The person asked not to be counted: `DO_NOT_TRACK` or `PUBLIK_TELEMETRY`
/// in the environment, as publik's modules read them.
fn counting_off() -> bool {
    let value = |name: &str| {
        std::env::var(name)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    };
    !["", "0", "false"].contains(&value("DO_NOT_TRACK").as_str())
        || ["0", "false", "off"].contains(&value("PUBLIK_TELEMETRY").as_str())
}

/// A file that only its owner can read, where the system has such a thing.
pub(crate) fn private_file() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// A string member of an object.
fn text<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Json::as_str)
}

fn string(s: &str) -> Json {
    Json::String(s.to_string())
}

/// The body of a call: `pairs`, and the processor when publik has a name
/// for it.
fn body(pairs: Vec<(&str, Json)>) -> Json {
    let arch = arch().map(|a| ("arch", string(a)));
    let pairs = pairs.into_iter().chain(arch);
    Json::Object(pairs.map(|(k, v)| (k.to_string(), v)).collect())
}

/// publik's own sentence about a failure, when its answer has one, without
/// the control characters that could move a terminal's cursor.
fn said(answer: &Json) -> Option<String> {
    let message = answer.get("error").and_then(|e| text(e, "message"))?;
    let plain: String = message
        .chars()
        .filter(|c| !c.is_control())
        .take(300)
        .collect();
    (!plain.trim().is_empty()).then_some(plain)
}

/// A random UUID of version 4.
fn uuid() -> String {
    let mut h = crate::server::new_token().into_bytes();
    h[12] = b'4';
    h[16] = match h[16] {
        b'0' | b'4' | b'8' | b'c' => b'8',
        b'1' | b'5' | b'9' | b'd' => b'9',
        b'2' | b'6' | b'a' | b'e' => b'a',
        _ => b'b',
    };
    let h = String::from_utf8_lossy(&h);
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

fn is_uuid_v4(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
        && b[14] == b'4'
        && b"89abAB".contains(&b[19])
}

// ---- curl --------------------------------------------------------------

/// Why a call got no answer publik gave.
#[derive(Debug, PartialEq, Eq)]
enum Fail {
    /// Trying again can help: no connection, or publik in trouble.
    Again(MError),
    /// It cannot: no `curl`, no token in the build, nowhere for the key.
    Never(MError),
}

impl Fail {
    fn error(self) -> MError {
        match self {
            Fail::Again(e) | Fail::Never(e) => e,
        }
    }
}

/// One line of a `curl` configuration: the option and its quoted value.
pub(crate) fn option(name: &str, value: &str) -> String {
    let mut line = format!("{name} = \"");
    for c in value.chars() {
        match c {
            '\\' => line.push_str("\\\\"),
            '"' => line.push_str("\\\""),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            '\t' => line.push_str("\\t"),
            c => line.push(c),
        }
    }
    line.push_str("\"\n");
    line
}

/// The line that carries the key.
pub(crate) fn authorization(key: &str) -> String {
    option("header", &format!("Authorization: Bearer {key}"))
}

/// Starts `curl`, its configuration, `config`, on its standard input. `-q`
/// first, so a `.curlrc` of the person's own cannot change what is read
/// back. Everything secret is in `config` and nothing of it in `args`.
pub(crate) fn curl(
    seconds: u32,
    args: &[&std::ffi::OsStr],
    config: &str,
    answer: Stdio,
) -> std::io::Result<Child> {
    let mut child = Command::new("curl")
        .args(["-q", "-sS", "-m", &seconds.to_string(), "-K", "-"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(answer)
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut to) = child.stdin.take() {
        // A `curl` that has stopped already says so with its exit code.
        let _ = to.write_all(config.as_bytes());
    }
    Ok(child)
}

/// Why `curl` could not be started at all.
pub(crate) fn no_curl(e: &std::io::Error) -> MError {
    match e.kind() {
        std::io::ErrorKind::NotFound => error::curl_missing(),
        _ => error::curl_failed(e),
    }
}

// ---- This computer's key -----------------------------------------------

/// What `apps/splatcrab.json` holds, in the form every publik module
/// writes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Credential {
    key: String,
    install_id: String,
    /// The page on which this computer is signed in.
    claim_url: Option<String>,
}

/// A key as publik makes them: `pk_`, then nothing that could mean
/// anything in a `curl` configuration.
fn is_key(key: &str) -> bool {
    key.starts_with("pk_")
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

/// What publik says of a key.
enum Wallet {
    SignedIn,
    /// Not yet, and the page to do it on, when the answer names it.
    SignedOut(Option<String>),
    /// publik does not know the key, or has withdrawn it.
    Unknown,
}

// ---- The screens -------------------------------------------------------

/// What the gate asks a person. Each question has one answer, Enter, and
/// the other way out is to leave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Sign in, with a line about the last attempt when there was one.
    SignIn(Option<&'static str>),
    /// Try again, after this went wrong.
    Retry(MError),
}

/// The person at the terminal, as the gate sees them.
pub trait GateUi {
    /// Asks, and answers whether to go on; `false` when the person leaves.
    fn ask(&mut self, ask: &Ask) -> bool;
    /// Opens the sign-in page.
    fn open(&mut self, url: &str);
    /// Waits before looking for the sign-in again.
    fn pause(&mut self);
    /// The person is signed in.
    fn done(&mut self);
}

/// The gate at a terminal: questions on `output`, which `main.rs` makes
/// standard error so that nothing of them mixes into a script's output,
/// and answers from `input`.
pub struct Terminal<I, O> {
    pub input: I,
    pub output: O,
    /// Opens a page in the browser; [`open_page`] but in a test.
    pub browser: fn(&str),
}

impl<I: BufRead, O: Write> Terminal<I, O> {
    /// A line of text; a terminal that has gone away takes none.
    fn say(&mut self, line: &str) {
        let _ = writeln!(self.output, "{line}");
    }
}

impl<I: BufRead, O: Write> GateUi for Terminal<I, O> {
    fn ask(&mut self, ask: &Ask) -> bool {
        let question = match ask {
            Ask::SignIn(note) => {
                self.say("\nSign in with publik\n");
                self.say("SplatCrab is listed on publik (publikhq.com) and opens once you are");
                self.say("signed in there. The sign-in page opens in your browser.\n");
                self.say("publik then counts that SplatCrab was opened, never what you do in it;");
                self.say("DO_NOT_TRACK=1 in the environment turns the counting off.");
                self.say("If you cannot sign in, `splatcrab report` tells us.\n");
                if let Some(note) = note {
                    self.say(note);
                }
                "Press Enter to sign in, or Ctrl+C to leave: "
            }
            Ask::Retry(why) => {
                let why = format!("\nSign in with publik\n\n{why}");
                self.say(&why);
                "Press Enter to try again, or Ctrl+C to leave: "
            }
        };
        let _ = write!(self.output, "{question}");
        let _ = self.output.flush();
        let mut line = String::new();
        let answered = self.input.read_line(&mut line).is_ok_and(|n| n > 0);
        if !answered {
            self.say("");
        }
        answered
    }

    fn open(&mut self, url: &str) {
        self.say("\nOpening the sign-in page. If your browser does not open, open this address:");
        self.say(url);
        self.say("\nWaiting for you to sign in in your browser...");
        (self.browser)(url);
    }

    fn pause(&mut self) {
        std::thread::sleep(LOOK_EVERY);
    }

    fn done(&mut self) {
        self.say("You are signed in.\n");
    }
}

/// Opens a page of publik's in the browser, ignoring a failure: its address
/// is on the screen. Not `server::open_browser`, whose `cmd /C start` would
/// read an `&` in the address as its own.
pub fn open_page(url: &str) {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    cmd.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = cmd.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

// ---- publik ------------------------------------------------------------

/// publik, as this process reaches it.
#[derive(Clone, Debug)]
pub struct Publik {
    /// The address, [`ORIGIN`].
    origin: String,
    /// The app token; empty when the build has none.
    token: String,
    /// The folder publik's apps share, when the system names one.
    folder: Option<PathBuf>,
    /// Whether the use is counted.
    counted: bool,
}

impl Publik {
    /// publik for this computer and this build. `PUBLIK_APP_TOKEN` takes
    /// the place of the token compiled in, as in publik's own modules; it
    /// is no way past the gate, since a key it asks for is signed in like
    /// any other.
    pub fn from_env() -> Publik {
        let token = std::env::var("PUBLIK_APP_TOKEN").unwrap_or_default();
        let token = [token.trim(), APP_TOKEN.trim()]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default()
            .to_string();
        Publik {
            origin: origin(),
            token,
            folder: folder(),
            counted: !counting_off(),
        }
    }

    /// The address of one of publik's calls.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{}", self.origin, path)
    }

    /// This computer's key, when it has one: a bug report carries it.
    pub(crate) fn key(&self) -> Option<String> {
        self.credential().map(|c| c.key)
    }

    fn credential_path(&self) -> Option<PathBuf> {
        let name = format!("{APP_SLUG}.json");
        Some(self.folder.as_ref()?.join("apps").join(name))
    }

    fn credential(&self) -> Option<Credential> {
        let saved = std::fs::read_to_string(self.credential_path()?).ok()?;
        let saved = json::parse(&saved).ok()?;
        Some(Credential {
            key: text(&saved, "key").filter(|k| is_key(k))?.to_string(),
            install_id: text(&saved, "install_id").unwrap_or_default().to_string(),
            claim_url: text(&saved, "claim_url").map(String::from),
        })
    }

    /// Writes the key, whole or not at all: to a file beside it that only
    /// its owner can read, and then into place.
    fn save(&self, answer: &Json, c: &Credential) -> Result<(), Fail> {
        let path = self
            .credential_path()
            .ok_or_else(|| Fail::Never(error::publik_no_folder()))?;
        let null = |key: &str| answer.get(key).cloned().unwrap_or(Json::Null);
        let saved = Json::object([
            ("key", string(&c.key)),
            ("base_url", string(&self.url("/api/v1"))),
            ("install_id", string(&c.install_id)),
            ("claim_url", null("claim_url")),
            ("embed_url", null("embed_url")),
            ("choice", Json::Null),
        ]);
        let part = path.with_extension(format!("{}.part", std::process::id()));
        let write = || {
            std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
            let _ = std::fs::remove_file(&part);
            let mut file = private_file().create_new(true).open(&part)?;
            writeln!(file, "{saved}")?;
            drop(file);
            std::fs::rename(&part, &path)
        };
        write().map_err(|e| {
            let _ = std::fs::remove_file(&part);
            Fail::Never(error::publik_cannot_save(&path, &e))
        })
    }

    /// Drops a key publik does not know.
    fn forget(&self) {
        if let Some(path) = self.credential_path() {
            let _ = std::fs::remove_file(path);
        }
    }

    /// One call whose answer is read: the status and the body, `null` when
    /// that is not JSON.
    fn call(&self, seconds: u32, path: &str, config: &str) -> Result<(u16, Json), Fail> {
        let url = self.url(path);
        let args = ["-w", "\n%{http_code}", &url].map(std::ffi::OsStr::new);
        let out = curl(seconds, &args, config, Stdio::piped())
            .and_then(Child::wait_with_output)
            .map_err(|e| Fail::Never(no_curl(&e)))?;
        let out = String::from_utf8_lossy(&out.stdout);
        let (body, status) = out.rsplit_once('\n').unwrap_or(("", &out));
        match status.trim().parse() {
            Ok(status) if status != 0 => Ok((status, json::parse(body).unwrap_or(Json::Null))),
            _ => Err(Fail::Again(error::publik_unreachable())),
        }
    }

    /// The configuration of a `POST` of `body`, with the key when given.
    fn post(key: Option<&str>, body: &Json) -> String {
        let mut config = key.map(authorization).unwrap_or_default();
        config.push_str(&option("header", "Content-Type: application/json"));
        config.push_str(&option("data-raw", &body.to_string()));
        config
    }

    /// `POST /api/v1/installs`: a key for this computer, saved before
    /// anything else sees it.
    fn provision(&self) -> Result<Credential, Fail> {
        if !self.token.starts_with("pat_") {
            return Err(Fail::Never(error::publik_no_token()));
        }
        // A second ID only when publik refuses the first.
        for _ in 0..2 {
            let id = uuid();
            let body = body(vec![
                ("app_token", string(&self.token)),
                ("app_slug", string(APP_SLUG)),
                ("app_version", string(APP_VERSION)),
                ("os", string(OS)),
                ("install_id", string(&id)),
                ("disclosure_version", Json::Number(1.0)),
                ("dialects", Json::Array(vec![string("chat_completions")])),
            ]);
            let config = Self::post(None, &body);
            let (status, answer) = self.call(20, INSTALLS, &config)?;
            let key = text(&answer, "key").filter(|k| is_key(k));
            if let (200 | 201, Some(key)) = (status, key) {
                let c = Credential {
                    key: key.to_string(),
                    install_id: text(&answer, "install_id").unwrap_or(&id).to_string(),
                    claim_url: text(&answer, "claim_url").map(String::from),
                };
                self.save(&answer, &c)?;
                return Ok(c);
            }
            let revoked = answer.get("error").and_then(|e| text(e, "type"));
            if status != 200 && revoked != Some("install_revoked") {
                return Err(Fail::Again(
                    said(&answer).map_or_else(|| error::publik_status(status), MError::new),
                ));
            }
        }
        Err(Fail::Again(error::publik_no_key()))
    }

    /// `GET /api/v1/wallet`: whether the key is signed in.
    fn wallet(&self, key: &str) -> Result<Wallet, Fail> {
        let (status, answer) = self.call(15, WALLET, &authorization(key))?;
        match (status, text(&answer, "claim_state")) {
            (200, Some("claimed")) => Ok(Wallet::SignedIn),
            (200, Some(_)) => Ok(Wallet::SignedOut(
                text(&answer, "claim_url").map(String::from),
            )),
            (401, _) => Ok(Wallet::Unknown),
            _ => Err(Fail::Again(
                said(&answer).map_or_else(|| error::publik_status(status), MError::new),
            )),
        }
    }

    /// The page to sign in on: the one publik named, when it is a page of
    /// publik's and safe to hand to another program, else the account page.
    fn page(&self, named: Option<String>) -> String {
        named
            .filter(|u| {
                u.strip_prefix(&self.origin)
                    .is_some_and(|rest| rest.starts_with('/'))
                    && u.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#&=%+".contains(&b))
            })
            .unwrap_or_else(|| self.url("/wallet"))
    }

    /// The gate: returns once this computer is signed in, and then counts
    /// the start. `ui` is the person to ask, and `None` when there is no
    /// terminal to ask at, when a computer that is not signed in is an
    /// error at once rather than a wait.
    ///
    /// With nobody to ask nothing is sent for a computer without a key,
    /// and with somebody nothing is sent before they press Enter.
    pub fn ensure_signed_in(&self, mut ui: Option<&mut dyn GateUi>) -> R<()> {
        // What the person was told last, and whether they have said yes to
        // the sign-in since.
        let mut note = None;
        let mut agreed = false;
        loop {
            let failed = match self.look(&mut ui, &mut note, &mut agreed) {
                Ok(true) => break,
                Ok(false) => continue,
                Err(Fail::Never(e)) => return Err(e),
                Err(Fail::Again(e)) => e,
            };
            let again = Ask::Retry(failed.clone());
            if !ui.as_mut().is_some_and(|ui| ui.ask(&again)) {
                return Err(failed);
            }
        }
        self.count_use();
        Ok(())
    }

    /// One pass of the gate: `true` once signed in, `false` to look again.
    fn look(
        &self,
        ui: &mut Option<&mut dyn GateUi>,
        note: &mut Option<&'static str>,
        agreed: &mut bool,
    ) -> Result<bool, Fail> {
        let saved = match self.credential() {
            Some(c) => c,
            None => {
                // Before the person is asked: they could not go on.
                if !self.token.starts_with("pat_") {
                    return Err(Fail::Never(error::publik_no_token()));
                }
                if !*agreed {
                    self.agree(ui, *note)?;
                    *agreed = true;
                }
                self.provision()?
            }
        };
        let named = match self.wallet(&saved.key)? {
            Wallet::SignedIn => return Ok(true),
            Wallet::SignedOut(named) => named,
            Wallet::Unknown => {
                self.forget();
                // Asked again, so that a key refused over and over is
                // never a loop that nobody is in.
                *agreed = false;
                *note = Some("This computer's sign-in is no longer valid. Sign in again.");
                return Ok(false);
            }
        };
        if !*agreed {
            self.agree(ui, *note)?;
        }
        *agreed = false;
        let Some(ui) = ui else {
            return Err(Fail::Never(error::publik_sign_in_first()));
        };
        ui.open(&self.page(named.or(saved.claim_url)));
        for _ in 0..LOOKS {
            ui.pause();
            // A look that fails is looked again: the connection may return.
            if let Ok(Wallet::SignedIn) = self.wallet(&saved.key) {
                ui.done();
                return Ok(true);
            }
        }
        *note = Some("There was no sign-in within 10 minutes.");
        Ok(false)
    }

    /// Asks the person to sign in; an error when they leave, or when there
    /// is nobody to ask.
    fn agree(
        &self,
        ui: &mut Option<&mut dyn GateUi>,
        note: Option<&'static str>,
    ) -> Result<(), Fail> {
        let Some(ui) = ui else {
            return Err(Fail::Never(error::publik_sign_in_first()));
        };
        if ui.ask(&Ask::SignIn(note)) {
            Ok(())
        } else {
            Err(Fail::Never(error::publik_not_signed_in()))
        }
    }

    /// `PUBLIK_SELF_TEST=1`, publik's check of a built app: the line to
    /// print and the exit code. It is no way past the gate, since the
    /// process ends with it.
    pub fn self_test(&self) -> (String, i32) {
        let result = self.credential().map_or_else(|| self.provision(), Ok);
        match result.and_then(|c| self.wallet(&c.key)) {
            Ok(Wallet::SignedIn | Wallet::SignedOut(_)) => {
                (format!("publik self-test: ok {APP_SLUG} {APP_VERSION}"), 0)
            }
            Ok(Wallet::Unknown) => {
                let e = error::publik_status(401);
                (format!("publik self-test: failed: {e}"), 1)
            }
            Err(e) => (format!("publik self-test: failed: {}", e.error()), 1),
        }
    }

    // ---- The count of its use ------------------------------------------

    /// Counts this start, and every 30 minutes of the session after it.
    /// Nothing waits for it and no failure of it is shown. `curl` is
    /// started here, so that a script that ends at once is counted too; the
    /// rest is on a thread of its own, which ends with the process.
    fn count_use(&self) {
        let publik = self.clone();
        let first = publik.count("app_opened");
        let _ = std::thread::Builder::new()
            .name("publik".to_string())
            .spawn(move || {
                let mut sent = first;
                loop {
                    if let Some(mut child) = sent {
                        let _ = child.wait();
                    }
                    std::thread::sleep(SESSION);
                    sent = publik.count("active_session");
                }
            });
    }

    /// `POST /api/v1/telemetry`: one event, under way when this returns.
    /// `None` when counting is off or `curl` does not start.
    fn count(&self, event: &str) -> Option<Child> {
        // Judged first, so that with the counting off no ID is ever made.
        if !self.counted || self.consent_refused() {
            return None;
        }
        let body = body(vec![
            ("v", Json::Number(1.0)),
            ("app", string(APP_SLUG)),
            ("install_id", string(&self.telemetry_id())),
            ("event", string(event)),
            ("app_version", string(APP_VERSION)),
            ("os", string(OS)),
        ]);
        let config = Self::post(self.key().as_deref(), &body);
        let url = self.url(TELEMETRY);
        curl(5, &[url.as_ref()], &config, Stdio::null()).ok()
    }

    /// publik's own setting for every app on the computer, `"usage": false`
    /// in its `consent.json`.
    fn consent_refused(&self) -> bool {
        let read = || {
            let file = self.folder.as_ref()?.join("consent.json");
            json::parse(&std::fs::read_to_string(file).ok()?).ok()
        };
        read().is_some_and(|v| v.get("usage") == Some(&Json::Bool(false)))
    }

    /// The random ID every publik app on this account counts with, in
    /// publik's `telemetry.json`, made when there is none. One that cannot
    /// be saved lasts for this run only.
    fn telemetry_id(&self) -> String {
        let Some(folder) = &self.folder else {
            return uuid();
        };
        let file = folder.join("telemetry.json");
        let saved = || {
            let v = json::parse(&std::fs::read_to_string(&file).ok()?).ok()?;
            text(&v, "install_id")
                .map(str::to_ascii_lowercase)
                .filter(|id| is_uuid_v4(id))
        };
        if let Some(id) = saved() {
            return id;
        }
        let fresh = uuid();
        let _ = std::fs::create_dir_all(folder);
        // Never over another app's file.
        match private_file().create_new(true).open(&file) {
            Ok(mut f) => {
                let made = Json::object([
                    ("install_id", string(&fresh)),
                    ("created_at", string(&crate::builtins::environ::utc_stamp())),
                ]);
                let _ = writeln!(f, "{made}");
                fresh
            }
            // Another app made its own in the meantime.
            Err(_) => saved().unwrap_or(fresh),
        }
    }
}

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(test)]
mod tests {
    use super::common::{FakePublik, KEY, TOKEN};
    use super::*;

    /// publik through the stand-in, as a person who is counted.
    fn publik(at: &FakePublik) -> Publik {
        Publik {
            origin: at.origin.clone(),
            token: TOKEN.to_string(),
            folder: Some(at.shared()),
            counted: true,
        }
    }

    /// A person at the terminal: the answers they give, what they are
    /// shown, and the moment they sign in in the browser.
    struct Person<'a> {
        at: &'a FakePublik,
        /// How many questions they say yes to before they leave.
        yes: usize,
        /// The look at which they have signed in.
        signs_in_at: usize,
        looks: usize,
        asked: Vec<Ask>,
        /// How many requests had been sent at each question.
        sent: Vec<usize>,
        opened: Vec<String>,
        done: bool,
    }

    impl<'a> Person<'a> {
        fn new(at: &'a FakePublik, yes: usize, signs_in_at: usize) -> Person<'a> {
            Person {
                at,
                yes,
                signs_in_at,
                looks: 0,
                asked: Vec::new(),
                sent: Vec::new(),
                opened: Vec::new(),
                done: false,
            }
        }
    }

    impl GateUi for Person<'_> {
        fn ask(&mut self, ask: &Ask) -> bool {
            self.asked.push(ask.clone());
            self.sent.push(self.at.requests().len());
            self.asked.len() <= self.yes
        }
        fn open(&mut self, url: &str) {
            self.opened.push(url.to_string());
        }
        fn pause(&mut self) {
            self.looks += 1;
            if self.looks == self.signs_in_at {
                self.at.answers.lock().unwrap().wallet =
                    (200, r#"{"claim_state":"claimed"}"#.to_string());
            }
        }
        fn done(&mut self) {
            self.done = true;
        }
    }

    fn waits_for(at: &FakePublik, part: &str) {
        let began = std::time::Instant::now();
        while at.sent(part).is_empty() {
            assert!(began.elapsed() < Duration::from_secs(10), "no {part}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_first_start_signs_in_and_nothing_is_sent_before_enter() {
        let at = FakePublik::signed_out();
        let mut person = Person::new(&at, 1, 2);
        publik(&at).ensure_signed_in(Some(&mut person)).unwrap();
        assert_eq!(person.asked, [Ask::SignIn(None)]);
        assert_eq!(person.sent, [0]);
        assert!(person.done);
        // The stand-in names no page of its own, so it is the account page.
        assert_eq!(person.opened, [format!("{}/wallet", at.origin)]);
        assert_eq!(publik(&at).key().as_deref(), Some(KEY));
        waits_for(&at, "telemetry");

        let requests = at.requests();
        assert_eq!(requests[0].line, "POST /api/v1/installs");
        let body = json::parse(&requests[0].text()).unwrap();
        assert_eq!(text(&body, "app_token"), Some(TOKEN));
        assert_eq!(text(&body, "app_slug"), Some("splatcrab"));
        assert!(is_uuid_v4(text(&body, "install_id").unwrap()));
        assert!(body.get("device_name").is_none());
        // Once before the page opens, and once for each look.
        assert_eq!(at.sent("GET /api/v1/wallet").len(), 3);

        // The next start asks nobody.
        let mut person = Person::new(&at, 0, 0);
        publik(&at).ensure_signed_in(Some(&mut person)).unwrap();
        assert!(person.asked.is_empty() && !person.done);
        publik(&at).ensure_signed_in(None).unwrap();
    }

    #[test]
    fn a_person_can_leave_and_nothing_was_sent() {
        let at = FakePublik::signed_out();
        let left = publik(&at).ensure_signed_in(Some(&mut Person::new(&at, 0, 0)));
        assert_eq!(left, Err(error::publik_not_signed_in()));
        assert!(at.requests().is_empty() && !at.key_file().exists());
    }

    /// The wait ends and the person is asked again, told why.
    #[test]
    fn a_sign_in_that_never_comes_is_asked_for_again() {
        let at = FakePublik::signed_out();
        let mut person = Person::new(&at, 1, usize::MAX);
        let left = publik(&at).ensure_signed_in(Some(&mut person));
        assert_eq!(left, Err(error::publik_not_signed_in()));
        let note = Some("There was no sign-in within 10 minutes.");
        assert_eq!(person.asked, [Ask::SignIn(None), Ask::SignIn(note)]);
        assert_eq!(person.looks, LOOKS);
        // The key is kept, and no second one is asked for.
        assert_eq!(at.sent("installs").len(), 1);
        assert!(at.key_file().exists());
    }

    /// A key publik refuses each time is a question each time, never a
    /// loop with nobody in it.
    #[test]
    fn a_key_publik_does_not_know_is_asked_for_again() {
        let at = FakePublik::signed_in();
        at.answers.lock().unwrap().wallet = (401, "{}".to_string());
        let mut person = Person::new(&at, 1, usize::MAX);
        let left = publik(&at).ensure_signed_in(Some(&mut person));
        assert_eq!(left, Err(error::publik_not_signed_in()));
        assert_eq!(person.asked.len(), 2);
        assert!(!at.key_file().exists());
    }

    #[test]
    fn publik_in_trouble_offers_to_try_again_in_its_own_words() {
        let at = FakePublik::signed_in();
        let busy = r#"{"error":{"message":"publik is resting.\u001b[2J"}}"#;
        at.answers.lock().unwrap().wallet = (503, busy.to_string());
        let mut person = Person::new(&at, 1, usize::MAX);
        let left = publik(&at).ensure_signed_in(Some(&mut person));
        // Without the control character that would clear the screen.
        let why = MError::new("publik is resting.[2J");
        assert_eq!(left, Err(why.clone()));
        assert_eq!(person.asked, [Ask::Retry(why.clone()), Ask::Retry(why)]);

        let away = Publik {
            origin: "http://127.0.0.1:9".to_string(),
            ..publik(&at)
        };
        let gone = Err(error::publik_unreachable());
        assert_eq!(away.ensure_signed_in(None), gone);
        assert!(at.key_file().exists());
    }

    #[test]
    fn a_build_without_a_token_signs_nobody_in_and_keeps_who_is() {
        let at = FakePublik::signed_out();
        let bare = Publik {
            token: String::new(),
            ..publik(&at)
        };
        let mut person = Person::new(&at, 9, 1);
        let refused = bare.ensure_signed_in(Some(&mut person));
        assert_eq!(refused, Err(error::publik_no_token()));
        assert!(person.asked.is_empty() && at.requests().is_empty());
        let at = FakePublik::signed_in();
        let bare = Publik {
            token: String::new(),
            ..publik(&at)
        };
        assert_eq!(bare.ensure_signed_in(None), Ok(()));
    }

    #[test]
    fn nowhere_to_keep_the_key_is_said() {
        let at = FakePublik::signed_out();
        let homeless = Publik {
            folder: None,
            ..publik(&at)
        };
        let refused = homeless.ensure_signed_in(Some(&mut Person::new(&at, 1, 1)));
        assert_eq!(refused, Err(error::publik_no_folder()));
        // A file where the folder should be.
        std::fs::write(at.folder.join("file"), "").unwrap();
        let blocked = Publik {
            folder: Some(at.folder.join("file")),
            ..publik(&at)
        };
        let refused = blocked.ensure_signed_in(Some(&mut Person::new(&at, 1, 1)));
        let why = refused.unwrap_err().msg;
        assert!(
            why.starts_with("The publik sign-in could not be saved in "),
            "{why}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_key_is_its_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let at = FakePublik::signed_out();
        let mut person = Person::new(&at, 1, 1);
        publik(&at).ensure_signed_in(Some(&mut person)).unwrap();
        let mode = std::fs::metadata(at.key_file()).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }

    #[test]
    fn the_terminal_asks_shows_the_address_and_ends_with_its_input() {
        let mut shown = Vec::new();
        let mut ui = Terminal {
            input: &b"\n"[..],
            output: &mut shown,
            browser: |_| {},
        };
        assert!(ui.ask(&Ask::SignIn(Some("Once more."))));
        ui.open("https://publikhq.com/claim/1");
        ui.done();
        assert!(!ui.ask(&Ask::Retry(error::publik_unreachable())));
        let shown = String::from_utf8(shown).unwrap();
        for part in [
            "\nSign in with publik\n",
            "counts that SplatCrab was opened",
            "DO_NOT_TRACK=1",
            "`splatcrab report`",
            "\nOnce more.\nPress Enter to sign in",
            "\nhttps://publikhq.com/claim/1\n",
            "You are signed in.\n",
            "publik is not reachable.",
            "Press Enter to try again",
        ] {
            assert!(shown.contains(part), "{part:?} in {shown}");
        }
    }

    #[test]
    fn only_a_page_of_publiks_is_opened() {
        let at = FakePublik::signed_out();
        let p = publik(&at);
        let page = |u: &str| p.page(Some(u.to_string()));
        let own = format!("{}/claim/a-b_1?x=1&y=2", at.origin);
        assert_eq!(page(&own), own);
        let account = format!("{}/wallet", at.origin);
        for bad in [
            "https://example.org/claim/1".to_string(),
            format!("{}.example.org/claim", at.origin),
            format!("{}/claim/\" & calc", at.origin),
            "file:///etc/passwd".to_string(),
        ] {
            assert_eq!(page(&bad), account, "{bad}");
        }
        assert_eq!(p.page(None), account);
    }

    #[test]
    fn an_event_says_what_the_documents_say_and_no_more() {
        let at = FakePublik::signed_in();
        let p = publik(&at);
        for event in ["app_opened", "active_session"] {
            let mut child = p.count(event).expect("curl starts");
            child.wait().unwrap();
        }
        let sent = at.sent("telemetry");
        assert_eq!(sent.len(), 2);
        let (first, second) = (sent[0].text(), sent[1].text());
        let Json::Object(pairs) = json::parse(&first).unwrap() else {
            panic!("{first}");
        };
        let mut names: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
        names.retain(|n| *n != "arch");
        assert_eq!(
            names,
            ["v", "app", "install_id", "event", "app_version", "os"]
        );
        // One ID for the computer, kept.
        assert_eq!(first.replace("app_opened", "active_session"), second);
        let kept = std::fs::read_to_string(at.shared().join("telemetry.json")).unwrap();
        let kept = json::parse(&kept).unwrap();
        let id = text(&kept, "install_id").unwrap();
        assert!(first.contains(id) && is_uuid_v4(id));
    }

    #[test]
    fn nobody_is_counted_who_does_not_want_it() {
        let at = FakePublik::signed_in();
        let off = Publik {
            counted: false,
            ..publik(&at)
        };
        assert!(off.count("app_opened").is_none());
        std::fs::write(at.shared().join("consent.json"), r#"{"usage":false}"#).unwrap();
        assert!(publik(&at).count("app_opened").is_none());
        assert!(!at.shared().join("telemetry.json").exists());
        std::fs::write(at.shared().join("consent.json"), r#"{"usage":true}"#).unwrap();
        assert!(publik(&at).count("app_opened").is_some());
    }

    #[test]
    fn a_configuration_line_cannot_be_broken_out_of() {
        assert_eq!(
            option("data-raw", "{\"a\":\"\\n\"}\r\nurl = x\t"),
            "data-raw = \"{\\\"a\\\":\\\"\\\\n\\\"}\\r\\nurl = x\\t\"\n"
        );
        assert!(is_key("pk_live_aB-9"));
        for bad in ["", "pk", "sk_1", "pk_\"\nurl = \"x", "pk_a b"] {
            assert!(!is_key(bad), "{bad:?}");
        }
    }

    #[test]
    fn ids_are_uuids_of_version_4_and_differ() {
        for _ in 0..50 {
            assert!(is_uuid_v4(&uuid()), "{}", uuid());
        }
        assert_ne!(uuid(), uuid());
        assert!(!is_uuid_v4("00000000-0000-1000-8000-000000000000"));
    }

    /// The names publik's listing check looks for.
    #[test]
    fn the_listing_is_splatcrabs() {
        assert_eq!(APP_SLUG, "splatcrab");
        assert_eq!(ORIGIN, "https://publikhq.com");
        const { assert!(!USES_AI) };
    }
}

//! "Report a Bug" (cycle 18): a report to the people who build SplatCrab,
//! through publik (publikhq.com), which lists it.
//!
//! Two front ends make the same call, [`send`]: `splatcrab report`, which
//! asks its questions at the terminal ([`ask`]), and the desktop's page
//! (`src/ui/publik-report.js`), whose `POST /report` is answered by
//! [`answer`]. Both show everything that goes with a report before it is
//! sent, and neither needs the sign-in, so a person who cannot sign in can
//! say so.
//!
//! What goes: the text, the pictures and the email address the person gave,
//! the version of SplatCrab and of the system, the size of the page's
//! window and its last error messages, and this computer's publik key when
//! there is one. Never a script, a variable, an entry of the history or the
//! name of a file.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::error::{self, MError, R};
use crate::json::{self, Json};
use crate::publik::{self, APP_SLUG, APP_VERSION, Publik};

/// The name of the page, the button and the command's first line.
pub const TITLE: &str = "Report a Bug";

const REPORT: &str = "/api/report";

/// The text is from 10 to 4000 characters, counted as a browser counts
/// them, in UTF-16 units.
const LEAST: usize = 10;
const MOST: usize = 4000;
/// What goes with it, at most, so that the two fit publik's 5000.
const MOST_ALSO: usize = 950;
/// The screenshots: how many, and how many bytes together, so that the
/// whole form is under publik's 4 MB.
const PICTURES: usize = 3;
const PICTURE_BYTES: usize = 3_900_000;
/// The longest address a mail server takes, and a little more.
const MOST_EMAIL: usize = 320;

/// A screenshot, by its content and never by the name of its file, which
/// does not go with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    bytes: Vec<u8>,
    /// `png`, `jpeg` or `webp`.
    kind: &'static str,
}

impl Picture {
    /// The three formats publik takes, each told by its first bytes.
    pub fn new(bytes: Vec<u8>) -> R<Picture> {
        let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            "jpeg"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "webp"
        } else {
            return Err(error::report_picture());
        };
        Ok(Picture { bytes, kind })
    }
}

/// A report, as the person saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// What the person wrote.
    pub text: String,
    /// What was shown under "Also sent".
    pub also: String,
    /// Empty when they gave none.
    pub email: String,
    pub pictures: Vec<Picture>,
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The text, trimmed, when it is long enough and not too long.
fn checked_text(text: &str) -> R<&str> {
    let text = text.trim();
    if (LEAST..=MOST).contains(&units(text)) {
        Ok(text)
    } else {
        Err(error::report_length())
    }
}

/// An email address, or nothing: something, an `@`, and a name with a dot.
fn checked_email(email: &str) -> R<&str> {
    let email = email.trim();
    let fine = match email.split_once('@') {
        None => email.is_empty(),
        Some((who, host)) => {
            !who.is_empty()
                && !host.contains('@')
                && host.contains('.')
                && !host.starts_with('.')
                && !host.ends_with('.')
                && !email.chars().any(|c| c.is_whitespace() || c.is_control())
                && email.len() <= MOST_EMAIL
        }
    };
    if fine {
        Ok(email)
    } else {
        Err(error::report_email())
    }
}

fn checked_pictures(pictures: &[Picture]) -> R<()> {
    let bytes: usize = pictures.iter().map(|p| p.bytes.len()).sum();
    if pictures.len() > PICTURES || bytes > PICTURE_BYTES {
        return Err(error::report_pictures());
    }
    Ok(())
}

// ---- The call ----------------------------------------------------------

/// The form of `POST /api/report`, its parts parted by `edge`.
fn form(report: &Report, edge: &str) -> R<Vec<u8>> {
    let text = checked_text(&report.text)?;
    let email = checked_email(&report.email)?;
    checked_pictures(&report.pictures)?;
    let mut also = report.also.trim().to_string();
    while units(&also) > MOST_ALSO {
        also.pop();
    }
    let description = format!("{text}\n\n{also}");
    let mut out = Vec::new();
    for (name, value) in [
        ("appSlug", APP_SLUG),
        ("surface", "in_app"),
        ("appVersion", APP_VERSION),
        ("platform", publik::os()),
        ("description", description.trim_end()),
        ("email", email),
    ] {
        if !value.is_empty() {
            let part = format!(
                "--{edge}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            );
            out.extend_from_slice(part.as_bytes());
        }
    }
    for (k, picture) in report.pictures.iter().enumerate() {
        let (n, kind) = (k + 1, picture.kind);
        let part = format!(
            "--{edge}\r\nContent-Disposition: form-data; name=\"screenshots\"; \
             filename=\"screenshot-{n}.{kind}\"\r\nContent-Type: image/{kind}\r\n\r\n"
        );
        out.extend_from_slice(part.as_bytes());
        out.extend_from_slice(&picture.bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{edge}--\r\n").as_bytes());
    Ok(out)
}

/// A file that is gone again however the call ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `POST /api/report`. The form is handed to `curl` in a file that only its
/// owner can read, since the key has its standard input; without a key the
/// report goes too.
pub fn send(publik: &Publik, report: &Report) -> R<()> {
    let edge = format!("splatcrab-{}", crate::server::new_token());
    let form = form(report, &edge)?;
    let scratch = Scratch(std::env::temp_dir().join(format!("{edge}.report")));
    let written = publik::private_file()
        .create_new(true)
        .open(&scratch.0)
        .and_then(|mut f| f.write_all(&form));
    written.map_err(|e| error::report_not_written(&e))?;

    let mut config = publik
        .key()
        .map(|k| publik::authorization(&k))
        .unwrap_or_default();
    let kind = format!("Content-Type: multipart/form-data; boundary={edge}");
    config.push_str(&publik::option("header", &kind));
    config.push_str(&publik::option("header", "Expect:"));
    let mut file = std::ffi::OsString::from("@");
    file.push(&scratch.0);
    let url = publik.url(REPORT);
    let args = ["--data-binary".as_ref(), file.as_os_str(), url.as_ref()];
    let out = publik::curl(60, &args, &config, Stdio::piped())
        .and_then(Child::wait_with_output)
        .map_err(|e| publik::no_curl(&e))?;
    if !out.status.success() {
        return Err(error::report_unreachable());
    }
    let answer = json::parse(&String::from_utf8_lossy(&out.stdout)).unwrap_or(Json::Null);
    if answer.get("ok") == Some(&Json::Bool(true)) {
        return Ok(());
    }
    // publik's own sentence, when it is one and not a name such as
    // `invalid_app`.
    let said = answer.get("error").and_then(Json::as_str);
    let said = said.filter(|e| e.trim().contains(' ')).map(|e| {
        let plain = e.chars().filter(|c| !c.is_control());
        plain.take(200).collect::<String>()
    });
    Err(said.map_or_else(error::report_refused, MError::new))
}

/// SplatCrab, its version and the system's: what every report says it came
/// from.
pub fn about() -> String {
    let first_line = |program: &str, args: &[&str]| {
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
        Some(line.to_string())
    };
    let system = match publik::os() {
        "windows" => first_line("cmd", &["/C", "ver"]).map(|v| v.replace("Microsoft ", "")),
        "macos" => first_line("sw_vers", &["-productVersion"]).map(|v| format!("macOS {v}")),
        _ => std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|f| {
                let name = f.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
                Some(name.trim_matches('"').to_string())
            }),
    };
    format!(
        "SplatCrab {} on {} ({})",
        APP_VERSION,
        system.as_deref().unwrap_or(publik::os()),
        std::env::consts::ARCH
    )
}

// ---- The desktop -------------------------------------------------------

/// The bytes of base64 text, with its padding, or `None` when it is not.
fn base64(s: &str) -> Option<Vec<u8>> {
    let digits = s.trim_end_matches('=');
    if s.len() % 4 != 0 || s.len() - digits.len() > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for b in digits.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = (held << 6 | u32::from(v)) & 0xFFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    Some(out)
}

/// The report in a `send` request of the page's.
fn read_report(request: &Json) -> R<Report> {
    let text = |key: &str| {
        let value = request.get(key).and_then(Json::as_str);
        value.map(String::from).ok_or_else(error::report_malformed)
    };
    let Some(Json::Array(pictures)) = request.get("screenshots") else {
        return Err(error::report_malformed());
    };
    let pictures = pictures.iter().map(|p| {
        let bytes = p.as_str().and_then(base64);
        Picture::new(bytes.ok_or_else(error::report_malformed)?)
    });
    Ok(Report {
        text: text("text")?,
        also: text("also")?,
        email: text("email")?,
        pictures: pictures.collect::<R<Vec<_>>>()?,
    })
}

/// The answer to the page's `POST /report`, whose body is one of two
/// requests: `{"op":"details"}`, what goes with a report, for the page to
/// show; and `{"op":"send","text":...,"also":...,"email":...,
/// "screenshots":[...]}`, the report, its pictures in base64. A failure is
/// an answer, `{"ok":false,"error":...}`, and the page keeps the text.
pub fn answer(publik: &Publik, body: &str) -> Json {
    let request = json::parse(body).unwrap_or(Json::Null);
    let done = match request.get("op").and_then(Json::as_str) {
        Some("details") => {
            return Json::object([
                ("ok", Json::Bool(true)),
                ("about", Json::String(about())),
                ("key", Json::Bool(publik.key().is_some())),
            ]);
        }
        Some("send") => read_report(&request).and_then(|r| send(publik, &r)),
        _ => Err(error::report_malformed()),
    };
    match done {
        Ok(()) => Json::object([("ok", Json::Bool(true))]),
        Err(e) => Json::object([("ok", Json::Bool(false)), ("error", Json::String(e.msg))]),
    }
}

// ---- The terminal ------------------------------------------------------

/// One line of the person's, without its line end; an error when the input
/// has ended or failed.
fn line(input: &mut impl BufRead) -> R<String> {
    let mut bytes = Vec::new();
    match input.read_until(b'\n', &mut bytes) {
        Ok(n) if n > 0 => {
            let text = String::from_utf8_lossy(&bytes);
            Ok(text.trim_end_matches(['\r', '\n']).to_string())
        }
        _ => Err(error::report_not_sent()),
    }
}

/// `splatcrab report`: asks at the terminal, shows what goes, and sends it
/// when the person says so. `Ok` once it is sent or they decide against
/// it, `Err` when the input ends first.
pub fn ask(publik: &Publik, mut input: impl BufRead, mut out: impl Write) -> R<()> {
    // A terminal that has gone away ends the input too.
    macro_rules! say {
        ($($t:tt)*) => {{ let _ = writeln!(out, $($t)*); }};
    }
    macro_rules! prompt {
        ($t:expr) => {{
            let _ = write!(out, "{}", $t);
            let _ = out.flush();
        }};
    }
    say!("{TITLE}");
    say!("It goes to the people who build SplatCrab, through publikhq.com.\n");

    let text = loop {
        say!("What went wrong, or what is your idea?");
        say!("What did you do? What happened? What do you want to see?");
        say!("An empty line ends it.");
        let mut text = String::new();
        loop {
            prompt!("> ");
            let l = line(&mut input)?;
            if l.trim().is_empty() {
                break;
            }
            text.push_str(&l);
            text.push('\n');
        }
        match checked_text(&text) {
            Ok(text) => break text.to_string(),
            Err(e) => say!("{e}\n"),
        }
    };

    let mut pictures = Vec::new();
    while pictures.len() < PICTURES {
        prompt!(format!(
            "\nScreenshot {} of {PICTURES} (optional): the path of a picture, or Enter to go on: ",
            pictures.len() + 1
        ));
        let path = line(&mut input)?;
        // A path dropped on a terminal arrives in quotes.
        let path = path.trim().trim_matches(['"', '\'']);
        if path.is_empty() {
            break;
        }
        match read_picture(Path::new(path)) {
            Ok(picture) => {
                pictures.push(picture);
                if let Err(e) = checked_pictures(&pictures) {
                    pictures.pop();
                    say!("{e}");
                }
            }
            Err(e) => say!("{e}"),
        }
    }

    let email = loop {
        prompt!("\nEmail (optional). We may reply to this address: ");
        let email = line(&mut input)?;
        match checked_email(&email) {
            Ok(email) => break email.to_string(),
            Err(e) => say!("{e}"),
        }
    };

    let report = Report {
        text,
        also: format!("{}, in a terminal", about()),
        email,
        pictures,
    };
    say!("\nAlso sent:\n  {}", report.also);
    if publik.key().is_some() {
        say!("  This computer's publik key, so that the report belongs to your account.");
    }
    if !report.pictures.is_empty() {
        say!("  The pictures as they are, without their names but with any details a");
        say!("  camera or a program wrote into them.");
    }
    prompt!("\nSend it? Type y and press Enter: ");
    loop {
        let yes = line(&mut input)?;
        if !["y", "yes"].contains(&yes.trim().to_lowercase().as_str()) {
            say!("The report was not sent.");
            return Ok(());
        }
        say!("Sending...");
        match send(publik, &report) {
            Ok(()) => break,
            Err(e) => {
                say!("{e}");
                prompt!("\nSend it again? Type y and press Enter: ");
            }
        }
    }
    say!("\nReport sent. Thank you. It is now with the people who build SplatCrab.");
    if !report.email.is_empty() {
        say!("We may reply to this address: {}", report.email);
    }
    Ok(())
}

/// A picture from a file, read no further than one past what a report
/// takes.
fn read_picture(path: &Path) -> R<Picture> {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| {
        let most = PICTURE_BYTES as u64 + 1;
        std::io::Read::read_to_end(&mut std::io::Read::take(f, most), &mut bytes)
    });
    read.map_err(|e| error::cannot_read(&path.to_string_lossy(), &e))?;
    Picture::new(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(text: &str) -> Report {
        Report {
            text: text.to_string(),
            ..Report::default()
        }
    }

    fn bytes(n: usize) -> Picture {
        let mut bytes = b"\xff\xd8\xff".to_vec();
        bytes.resize(n, 0);
        Picture::new(bytes).unwrap()
    }

    #[test]
    fn a_form_holds_the_fields_publik_names() {
        let r = Report {
            text: "  It broke.\nTwice.  ".to_string(),
            also: "SplatCrab on Test".to_string(),
            email: " a@example.org ".to_string(),
            pictures: vec![Picture::new(b"RIFF1234WEBPx".to_vec()).unwrap()],
        };
        let form = String::from_utf8(form(&r, "EDGE").unwrap()).unwrap();
        let platform = publik::os();
        let part = |name: &str, value: &str| {
            format!("--EDGE\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
        };
        let expected = [
            part("appSlug", "splatcrab"),
            part("surface", "in_app"),
            part("appVersion", APP_VERSION),
            part("platform", platform),
            part("description", "It broke.\nTwice.\n\nSplatCrab on Test"),
            part("email", "a@example.org"),
            "--EDGE\r\nContent-Disposition: form-data; name=\"screenshots\"; \
             filename=\"screenshot-1.webp\"\r\nContent-Type: image/webp\r\n\r\n\
             RIFF1234WEBPx\r\n--EDGE--\r\n"
                .to_string(),
        ];
        assert_eq!(form, expected.concat());
    }

    #[test]
    fn the_text_has_its_two_lengths() {
        for (text, fine) in [
            ("123456789".to_string(), false),
            ("  123456789  ".to_string(), false),
            ("1234567890".to_string(), true),
            ("x".repeat(4000), true),
            ("x".repeat(4001), false),
            // Two UTF-16 units each.
            ("😀".repeat(5), true),
            ("😀".repeat(2001), false),
        ] {
            let units = units(&text);
            assert_eq!(form(&report(&text), "E").is_ok(), fine, "{units}");
        }
        // What goes with it is cut to its own length, so the two fit 5000.
        let long = Report {
            also: "é".repeat(2000),
            ..report(&"x".repeat(4000))
        };
        let form = String::from_utf8(form(&long, "E").unwrap()).unwrap();
        assert_eq!(form.matches('é').count(), 950);
    }

    #[test]
    fn an_email_address_is_one_or_nothing() {
        for fine in ["", "  ", "a@b.org", "a.b+c@d.e.org"] {
            assert!(checked_email(fine).is_ok(), "{fine:?}");
        }
        for bad in [
            "a",
            "@b.org",
            "a@b",
            "a@.org",
            "a@b.",
            "a@b@c.org",
            "a b@c.org",
            "a@b.org\r\nx: y",
        ] {
            assert_eq!(checked_email(bad), Err(error::report_email()), "{bad:?}");
        }
    }

    #[test]
    fn screenshots_are_told_by_their_content_and_bounded() {
        for (bytes, kind) in [
            (&b"\x89PNG\r\n\x1a\n.."[..], Some("png")),
            (b"\xff\xd8\xff\xe0", Some("jpeg")),
            (b"RIFF\0\0\0\0WEBPVP8 ", Some("webp")),
            (b"RIFF\0\0\0\0WAVE", None),
            (b"GIF89a", None),
            (b"", None),
        ] {
            let found = Picture::new(bytes.to_vec()).ok().map(|p| p.kind);
            assert_eq!(found, kind, "{bytes:?}");
        }
        assert!(checked_pictures(&vec![bytes(1_300_000); 3]).is_ok());
        for bad in [vec![bytes(10); 4], vec![bytes(2_000_000); 2]] {
            assert_eq!(checked_pictures(&bad), Err(error::report_pictures()));
        }
    }

    #[test]
    fn base64_reads_what_a_browser_writes() {
        for (text, bytes) in [
            ("", &b""[..]),
            ("Zg==", b"f"),
            ("Zm8=", b"fo"),
            ("Zm9v", b"foo"),
            ("Zm9vYmFy", b"foobar"),
            ("+/+/", b"\xfb\xff\xbf"),
        ] {
            assert_eq!(base64(text).as_deref(), Some(bytes), "{text}");
        }
        for bad in ["Zg", "Z===", "Zm9\n", "Zm-_", "=Zm9"] {
            assert!(base64(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_request_that_is_not_a_report_is_an_answer() {
        let nobody = Publik::from_env();
        for body in [
            "",
            "[1]",
            r#"{"op":"eval","code":"x"}"#,
            r#"{"op":"send"}"#,
            r#"{"op":"send","text":"long enough text","also":"","email":""}"#,
            r#"{"op":"send","text":"long enough text","also":"","email":"","screenshots":["!"]}"#,
        ] {
            assert_eq!(
                answer(&nobody, body).to_string(),
                r#"{"ok":false,"error":"Not a report."}"#,
                "{body}"
            );
        }
    }

    #[test]
    fn a_report_says_which_splatcrab_and_which_system() {
        let about = about();
        let start = format!("SplatCrab {APP_VERSION} on ");
        assert!(about.starts_with(&start), "{about}");
        assert!(about.len() > start.len() + 5 && !about.contains('\n'));
    }
}

//! The sign-in with publik, the count of its use and `splatcrab report`
//! (cycle 18), as a person meets them: through the built binary, against
//! the stand-in of `tests/common/`. Nothing here contacts publikhq.com and
//! nothing reads this computer's own sign-in.
//!
//!   cargo test --test publik              # a debug build, every test here
//!   cargo test --release --test publik    # a release build: no way past it
//!
//! The release build has no `PUBLIK_ORIGIN`, so its tests are those that
//! need none: they show that it refuses, and whom it asks.

mod common;

use std::process::{Command, Output, Stdio};

use common::FakePublik;

/// The sentence for a computer that is not signed in, with no terminal.
const SIGN_IN_FIRST: &str = "Error: SplatCrab opens once you are signed in with publik. \
                             Run splatcrab once in a terminal to sign in, then run this again.";

/// Every mode that needs the sign-in, `script` standing for a script.
const MODES: [&[&str]; 5] = [
    &["script.m"],
    &[],
    &["--protocol"],
    &["--http-stdio", "--port", "8123", "--token", "t"],
    &["--ui", "--no-browser", "--port", "0"],
];

/// A script that leaves a file behind, in `publik`'s folder.
fn script(publik: &FakePublik) {
    let text = "fid = fopen('ran.txt', 'w');\nfclose(fid);\ndisp('ran')\n";
    std::fs::write(publik.folder.join("script.m"), text).expect("write the script");
}

/// Runs the binary with no terminal, `input` on its standard input.
fn run(mut cmd: Command, publik: &FakePublik, args: &[&str], input: &str) -> Output {
    let mut child = cmd
        .args(args)
        .current_dir(&publik.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary runs");
    let mut stdin = child.stdin.take().expect("piped");
    // One that refuses reads nothing, and its end of the pipe is closed.
    let _ = std::io::Write::write_all(&mut stdin, input.as_bytes());
    drop(stdin);
    child.wait_with_output().expect("the binary ends")
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n")
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).replace("\r\n", "\n")
}

/// Checks that `cmd`, made afresh for each mode, does nothing but say why.
fn every_mode_refuses(publik: &FakePublik, cmd: impl Fn() -> Command, why: &str) {
    script(publik);
    for args in MODES {
        let request = "{\"id\":1,\"op\":\"eval\",\"code\":\"disp(1)\"}\n";
        let o = run(cmd(), publik, args, request);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", err(&o));
        assert!(o.stdout.is_empty(), "{args:?} wrote {:?}", out(&o));
        assert_eq!(err(&o), format!("{why}\n"), "{args:?}");
    }
    assert!(!publik.folder.join("ran.txt").exists(), "the script ran");
}

/// Whether the built binary holds `text`.
fn binary_holds(text: &str) -> bool {
    let bytes = std::fs::read(env!("CARGO_BIN_EXE_splatcrab")).expect("read the binary");
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

/// The release check: the token publik gave SplatCrab is in place. Ignored
/// by `cargo test`, and run by CI as `-- --ignored`, so that a build
/// without it fails there and not only in front of a person.
#[test]
#[ignore = "the release check: fails while publik-app-token.txt is empty"]
fn the_build_has_its_publik_app_token() {
    let token = include_str!("../publik-app-token.txt").trim();
    assert!(
        token.starts_with("pat_") && !token.contains(char::is_whitespace),
        "publik-app-token.txt has no publik app token: a build without one \
         cannot sign anyone in"
    );
}

#[cfg(not(debug_assertions))]
mod release {
    use super::*;

    /// The binary with everything in the environment that could be thought
    /// to point it elsewhere or past the gate.
    fn tempted(publik: &FakePublik) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_splatcrab"));
        publik.point(&mut cmd);
        cmd.env("PUBLIK_API_KEY", common::KEY)
            .env("PUBLIK_API_BASE_URL", &publik.origin)
            .env("PUBLIK_SKIP", "1")
            .env("CI", "1");
        cmd
    }

    /// The stand-in says this computer is signed in, and is never asked.
    #[test]
    fn a_release_build_refuses_whatever_the_environment_says() {
        let publik = FakePublik::signed_in();
        std::fs::remove_file(publik.key_file()).unwrap();
        every_mode_refuses(&publik, || tempted(&publik), SIGN_IN_FIRST);
        assert!(publik.requests().is_empty(), "{:?}", publik.requests());
    }

    /// With a key, it asks publikhq.com over TLS and nobody else. The
    /// stand-in is its proxy here, and lets nothing through, so the real
    /// server is never reached.
    #[test]
    fn a_release_build_asks_publikhq_com_alone() {
        let publik = FakePublik::signed_in();
        let cmd = || {
            let mut cmd = tempted(&publik);
            for name in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
                cmd.env(name, &publik.origin);
            }
            cmd
        };
        let why = "Error: publik is not reachable. Check your internet connection: \
                   SplatCrab asks publik each time it starts.";
        every_mode_refuses(&publik, cmd, why);
        let asked = publik.requests();
        assert_eq!(asked.len(), MODES.len());
        for request in asked {
            assert_eq!(request.line, "CONNECT publikhq.com:443");
        }
    }

    #[test]
    fn a_release_build_does_not_know_the_tests_address() {
        assert!(binary_holds("https://publikhq.com"));
        assert!(!binary_holds("PUBLIK_ORIGIN"));
    }
}

#[cfg(debug_assertions)]
mod debug {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_debug_build_is_the_one_the_tests_can_point() {
        assert!(binary_holds("PUBLIK_ORIGIN"));
    }

    #[test]
    fn signed_out_with_no_terminal_every_mode_says_so_and_ends() {
        let publik = FakePublik::signed_out();
        every_mode_refuses(&publik, || publik.splatcrab(), SIGN_IN_FIRST);
        assert!(publik.requests().is_empty(), "{:?}", publik.requests());
        assert!(!publik.shared().exists(), "nothing is kept either");
    }

    /// A key whose sign-in was never finished, which publik is asked about.
    #[test]
    fn a_key_that_is_not_signed_in_is_refused() {
        let publik = FakePublik::signed_out();
        publik.save_key();
        every_mode_refuses(&publik, || publik.splatcrab(), SIGN_IN_FIRST);
        assert_eq!(publik.sent("GET /api/v1/wallet").len(), MODES.len());
        assert_eq!(publik.requests().len(), MODES.len(), "and nothing else");
    }

    #[test]
    fn a_key_publik_does_not_know_is_dropped() {
        let publik = FakePublik::signed_in();
        publik.answers.lock().unwrap().wallet = (401, "{}".to_string());
        every_mode_refuses(&publik, || publik.splatcrab(), SIGN_IN_FIRST);
        assert!(!publik.key_file().exists());
    }

    #[test]
    fn publik_out_of_reach_or_in_trouble_says_so() {
        let publik = FakePublik::signed_in();
        let unreachable = || {
            let mut cmd = publik.splatcrab();
            // Port 9 of the loopback, where nothing listens.
            cmd.env("PUBLIK_ORIGIN", "http://127.0.0.1:9");
            cmd
        };
        let why = "Error: publik is not reachable. Check your internet connection: \
                   SplatCrab asks publik each time it starts.";
        every_mode_refuses(&publik, unreachable, why);
        publik.answers.lock().unwrap().wallet = (503, "busy".to_string());
        let why = "Error: publik could not answer (status 503). Try again in a few minutes.";
        every_mode_refuses(&publik, || publik.splatcrab(), why);
        assert!(publik.key_file().exists(), "the sign-in is kept");
    }

    /// The system's folders are searched for `curl` before the path, so
    /// only elsewhere can a path without it stand for a computer without.
    #[cfg(unix)]
    #[test]
    fn a_computer_without_curl_is_told_to_install_it() {
        let publik = FakePublik::signed_in();
        let cmd = || {
            let mut cmd = publik.splatcrab();
            cmd.env("PATH", &publik.folder);
            cmd
        };
        let why = "Error: SplatCrab reaches publik through the program curl, which is not on \
                   this computer. Install curl, then run splatcrab again.";
        every_mode_refuses(&publik, cmd, why);
    }

    #[test]
    fn signed_in_a_script_prints_its_own_output_and_is_counted_once() {
        let publik = FakePublik::signed_in();
        script(&publik);
        let mut cmd = publik.splatcrab();
        cmd.env("PUBLIK_TELEMETRY", "1").env("DO_NOT_TRACK", "0");
        let o = run(cmd, &publik, &["script.m"], "");
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        assert_eq!((out(&o).as_str(), err(&o).as_str()), ("ran\n", ""));

        // The count is under way when the script ends, and not waited for.
        let began = Instant::now();
        while publik.sent("telemetry").is_empty() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let counted = publik.sent("POST /api/v1/telemetry");
        assert_eq!(counted.len(), 1);
        assert_eq!(counted[0].key, format!("Bearer {}", common::KEY));
        let body = counted[0].text();
        for part in [
            r#""app":"splatcrab""#,
            r#""event":"app_opened""#,
            concat!(r#""app_version":""#, env!("CARGO_PKG_VERSION"), "\""),
        ] {
            assert!(body.contains(part), "{part} in {body}");
        }
        assert!(publik.shared().join("telemetry.json").exists());
    }

    #[test]
    fn a_slow_count_does_not_hold_a_script_or_its_output() {
        let publik = FakePublik::signed_in();
        script(&publik);
        publik.answers.lock().unwrap().count_delay = Duration::from_secs(4);
        let mut cmd = publik.splatcrab();
        cmd.env("PUBLIK_TELEMETRY", "1");
        let began = Instant::now();
        let o = run(cmd, &publik, &["script.m"], "");
        let took = began.elapsed();
        assert_eq!(out(&o), "ran\n");
        assert!(took < Duration::from_secs(3), "ended after {took:?}");
    }

    #[test]
    fn a_person_who_says_so_is_not_counted() {
        for (name, value) in [("DO_NOT_TRACK", "1"), ("PUBLIK_TELEMETRY", "0")] {
            let publik = FakePublik::signed_in();
            script(&publik);
            let mut cmd = publik.splatcrab();
            cmd.env("PUBLIK_TELEMETRY", "1").env(name, value);
            let o = run(cmd, &publik, &["script.m"], "");
            assert_eq!(out(&o), "ran\n");
            std::thread::sleep(Duration::from_millis(500));
            assert!(publik.sent("telemetry").is_empty(), "{name}");
            assert!(!publik.shared().join("telemetry.json").exists(), "{name}");
        }
    }

    #[test]
    fn the_self_test_prints_its_line_and_ends() {
        let publik = FakePublik::signed_out();
        script(&publik);
        let self_test = || {
            let mut cmd = publik.splatcrab();
            cmd.env("PUBLIK_SELF_TEST", "1");
            run(cmd, &publik, &["script.m"], "")
        };
        let o = self_test();
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            out(&o),
            format!("publik self-test: ok splatcrab {version}\n")
        );
        publik.answers.lock().unwrap().wallet = (503, "{}".to_string());
        let o = self_test();
        assert_eq!(o.status.code(), Some(1));
        assert!(
            out(&o).starts_with("publik self-test: failed: "),
            "{}",
            out(&o)
        );
        assert!(!publik.folder.join("ran.txt").exists(), "the script ran");
    }

    /// The answers of a person at `splatcrab report`, one a line.
    fn report(publik: &FakePublik, answers: &[&str]) -> Output {
        let input = answers.join("\n") + "\n";
        run(publik.splatcrab(), publik, &["report"], &input)
    }

    /// Signed out, as a person is who cannot sign in.
    #[test]
    fn a_report_is_asked_for_shown_and_sent() {
        let publik = FakePublik::signed_out();
        std::fs::write(
            publik.folder.join("my holiday.png"),
            b"\x89PNG\r\n\x1a\nrest",
        )
        .unwrap();
        std::fs::write(publik.folder.join("notes.txt"), b"not a picture").unwrap();
        let o = report(
            &publik,
            &[
                "too short",
                "",
                "I cannot sign in.",
                "The page stays empty.",
                "",
                "notes.txt",
                "\"my holiday.png\"",
                "",
                "not an address",
                "a@example.org",
                "y",
            ],
        );
        let shown = out(&o);
        assert_eq!(o.status.code(), Some(0), "{shown}{}", err(&o));
        for part in [
            "Report a Bug\n",
            "Write 10 to 4000 characters about what went wrong.\n",
            "A screenshot is a PNG, JPEG or WebP picture.\n",
            "Check the email address.\n",
            "Report sent. Thank you.",
            "We may reply to this address: a@example.org\n",
        ] {
            assert!(shown.contains(part), "{part:?} in {shown}");
        }
        let (_, also) = shown
            .split_once("Also sent:\n  ")
            .expect("what goes with it");
        let also = also.lines().next().unwrap();
        assert!(also.ends_with(", in a terminal"), "{also}");

        let sent = publik.requests();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(
            (sent[0].line.as_str(), sent[0].key.as_str()),
            ("POST /api/report", "")
        );
        let form = sent[0].text();
        let description = format!(
            "name=\"description\"\r\n\r\nI cannot sign in.\nThe page stays empty.\n\n{also}\r\n"
        );
        assert!(form.contains(&description), "{form}");
        assert!(form.contains("filename=\"screenshot-1.png\""), "{form}");
        assert!(!form.contains("holiday"), "{form}");
    }

    #[test]
    fn a_signed_in_report_says_that_the_key_goes() {
        let publik = FakePublik::signed_in();
        let o = report(&publik, &["The plot is upside down.", "", "", "", "y"]);
        assert!(
            out(&o).contains("This computer's publik key"),
            "{}",
            out(&o)
        );
        assert!(!out(&o).contains("\nWe may reply to this address:"));
        let sent = publik.sent("POST /api/report");
        assert_eq!(sent[0].key, format!("Bearer {}", common::KEY));
        assert!(!sent[0].text().contains("name=\"email\""));
    }

    #[test]
    fn a_report_is_not_sent_without_a_yes() {
        let publik = FakePublik::signed_out();
        let o = report(&publik, &["The plot is upside down.", "", "", "", "n"]);
        assert_eq!(o.status.code(), Some(0));
        assert!(
            out(&o).ends_with("The report was not sent.\n"),
            "{}",
            out(&o)
        );
        // The input ends before the last answer.
        let o = report(&publik, &["The plot is upside down.", "", ""]);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("Error: The report was not sent."));
        assert!(publik.requests().is_empty());
    }

    /// publik's own sentence when it has one, never a bare code of its own.
    #[test]
    fn a_report_that_fails_can_be_sent_again() {
        let publik = FakePublik::signed_out();
        publik.answers.lock().unwrap().report =
            (400, r#"{"ok":false,"error":"invalid_app"}"#.to_string());
        let o = report(
            &publik,
            &["The plot is upside down.", "", "", "", "y", "y", "n"],
        );
        let why = "publik could not take the report. Try again in a few minutes.";
        assert_eq!(out(&o).matches(why).count(), 2, "{}", out(&o));
        let sent = publik.sent("POST /api/report");
        assert_eq!(sent.len(), 2);
        assert!(sent[1].text().contains("The plot is upside down."));
    }
}

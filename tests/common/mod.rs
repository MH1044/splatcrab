//! A stand-in for publik (cycle 18), so the tests that run the built binary
//! pass its sign-in without a network and without touching this computer's
//! own sign-in.
//!
//! It is a server on `127.0.0.1` that answers publik's four calls and keeps
//! what it was sent, and a folder of its own in the place of the one
//! publik's apps share. A debug build is pointed at the two by
//! `PUBLIK_ORIGIN` and the folder variables; the binary then goes through
//! the whole gate, `curl` included. A release build has no `PUBLIK_ORIGIN`,
//! so the tests that need it run in a debug build only.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// The built binary; the unit tests that share this module have none.
pub const BINARY: Option<&str> = option_env!("CARGO_BIN_EXE_splatcrab");

/// The key the stand-in knows, and the app token the binary is given.
pub const KEY: &str = "pk_test_0123456789";
pub const TOKEN: &str = "pat_test_only";

/// One request it was sent.
#[derive(Clone, Debug)]
pub struct Request {
    /// `GET /api/v1/wallet`.
    pub line: String,
    /// The value of `Authorization`, empty without one.
    pub key: String,
    pub body: Vec<u8>,
}

impl Request {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// How it answers, which a test changes as it goes.
#[derive(Clone, Debug)]
pub struct Answers {
    /// Each a status and a JSON body.
    pub wallet: (u16, String),
    pub report: (u16, String),
    /// How long a counted event waits for its answer.
    pub count_delay: std::time::Duration,
}

pub struct FakePublik {
    pub origin: String,
    /// The folder in the place of `%LOCALAPPDATA%` and its like.
    pub folder: PathBuf,
    requests: Arc<Mutex<Vec<Request>>>,
    pub answers: Arc<Mutex<Answers>>,
}

impl Drop for FakePublik {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn wallet(state: &str) -> (u16, String) {
    (200, format!(r#"{{"claim_state":"{state}"}}"#))
}

impl FakePublik {
    /// A stand-in and a computer that has never signed in.
    pub fn signed_out() -> FakePublik {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let folder = std::env::temp_dir().join(format!(
            "splatcrab-publik-{}-{}",
            std::process::id(),
            MADE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("make the folder");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stand-in");
        let port = listener.local_addr().expect("its port").port();
        let publik = FakePublik {
            origin: format!("http://127.0.0.1:{port}"),
            folder,
            requests: Arc::default(),
            answers: Arc::new(Mutex::new(Answers {
                wallet: wallet("unclaimed"),
                report: (200, r#"{"ok":true,"statusPath":"/reports/test"}"#.into()),
                count_delay: std::time::Duration::ZERO,
            })),
        };
        let (requests, answers) = (publik.requests.clone(), publik.answers.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (requests, answers) = (requests.clone(), answers.clone());
                std::thread::spawn(move || serve(stream, &requests, &answers));
            }
        });
        publik
    }

    /// A stand-in and a computer that is signed in.
    pub fn signed_in() -> FakePublik {
        let publik = FakePublik::signed_out();
        publik.answers.lock().unwrap().wallet = wallet("claimed");
        publik.save_key();
        publik
    }

    /// Where the binary keeps the key, under this folder.
    pub fn key_file(&self) -> PathBuf {
        self.shared().join("apps").join("splatcrab.json")
    }

    /// The folder publik's apps share, under this one.
    pub fn shared(&self) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.folder.join("Library/Application Support/publik")
        } else {
            self.folder.join("publik")
        }
    }

    pub fn save_key(&self) {
        let file = self.key_file();
        std::fs::create_dir_all(file.parent().unwrap()).expect("make the key's folder");
        let saved = format!(r#"{{"key":"{KEY}","install_id":"test"}}"#);
        std::fs::write(file, saved).expect("save the key");
    }

    /// Points `cmd` at the stand-in, with the counting off: a test that is
    /// about the counting turns it on.
    pub fn point(&self, cmd: &mut Command) {
        cmd.env("PUBLIK_ORIGIN", &self.origin)
            .env("PUBLIK_APP_TOKEN", TOKEN)
            .env("PUBLIK_TELEMETRY", "0")
            .env("LOCALAPPDATA", &self.folder)
            .env("XDG_CONFIG_HOME", &self.folder)
            .env("HOME", &self.folder)
            .env("NO_PROXY", "127.0.0.1")
            .env("no_proxy", "127.0.0.1")
            .env_remove("DO_NOT_TRACK")
            .env_remove("PUBLIK_SELF_TEST");
    }

    /// The built binary, pointed here.
    pub fn splatcrab(&self) -> Command {
        needs_a_debug_build();
        let mut cmd = Command::new(BINARY.expect("an integration test"));
        self.point(&mut cmd);
        cmd
    }

    /// What it was sent, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// The requests whose line holds `part`.
    pub fn sent(&self, part: &str) -> Vec<Request> {
        let mut requests = self.requests();
        requests.retain(|r| r.line.contains(part));
        requests
    }
}

/// A release build asks the real publik and nothing else, so these tests
/// cannot run in one; `tests/publik.rs` has the ones that do.
pub fn needs_a_debug_build() {
    if cfg!(debug_assertions) {
        return;
    }
    panic!(
        "these tests need a debug build: a release build can only ask publikhq.com. \
         Run `cargo test`, and `cargo test --release --test publik` for the release build."
    );
}

fn serve(stream: TcpStream, requests: &Mutex<Vec<Request>>, answers: &Mutex<Answers>) {
    let mut input = BufReader::new(&stream);
    let mut line = String::new();
    if input.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let (mut key, mut length) = (String::new(), 0);
    loop {
        let mut header = String::new();
        if input.read_line(&mut header).unwrap_or(0) == 0 {
            return;
        }
        let Some((name, value)) = header.trim_end().split_once(": ") else {
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "authorization" => key = value.to_string(),
            "content-length" => length = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    if input.read_exact(&mut body).is_err() {
        return;
    }
    let line = line.trim_end().trim_end_matches(" HTTP/1.1").to_string();
    requests.lock().unwrap().push(Request {
        line: line.clone(),
        key,
        body,
    });
    let answers = answers.lock().unwrap().clone();
    let (status, text) = match line.as_str() {
        "POST /api/v1/installs" => (
            201,
            format!(r#"{{"key":"{KEY}","install_id":"made","claim_url":"x"}}"#),
        ),
        "GET /api/v1/wallet" => answers.wallet,
        "POST /api/v1/telemetry" => {
            std::thread::sleep(answers.count_delay);
            (202, "{}".to_string())
        }
        "POST /api/report" => answers.report,
        _ => (404, "{}".to_string()),
    };
    let reply = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = (&stream).write_all(reply.as_bytes());
}

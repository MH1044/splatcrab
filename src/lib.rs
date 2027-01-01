//! SplatCrab: a MATLAB-compatible numerical language.
//!
//! The pipeline is `lexer` -> `parser` -> `interp`, with `value` holding the
//! column-major matrix runtime. The binary in `main.rs` is the CLI and REPL;
//! it, and the terminal line editor's `term.rs` that the binary owns, are the
//! only places in the project allowed to use `print!`.
//!
//! `error` holds `MError` and every message text the other modules raise.
//!
//! Since cycle U0, `protocol` is the evaluation protocol behind
//! `splatcrab --protocol`, built on `json` (a hand-written JSON value, parser
//! and writer), `syntax` (whether an entry is complete, shared with the REPL)
//! and `env` (name completions).
//!
//! Since cycle U1, `http` turns the bytes of one HTTP request into the bytes
//! of its response, and `server` is the loopback socket around it behind
//! `splatcrab --ui`; the page it serves is embedded from `src/ui/`.
//!
//! Since cycle 12, `plot` holds the figures, the SVG writer, and the PNG
//! rasterizer and encoder.
//!
//! Since cycle 13, `editor` is the terminal line editor's key-event state
//! machine and `history` the history file; the raw-mode terminal around
//! them is the binary's own `term.rs`, which alone writes to the terminal.
//!
//! Since cycle U2, `files` lists one folder under the file root for the
//! desktop's file browser, by the confinement rule its module comment
//! records; since cycle U3 it also reads, writes and runs one file there
//! for the desktop's editor, by the same rule.
//!
//! Since cycle 18, `publik` is the sign-in every mode of the binary asks
//! for before it starts, and the count of its use, and `publik_report` the
//! bug report of `splatcrab report` and the desktop: the only two modules
//! that reach the network, both through the system's `curl`.

pub mod builtins;
pub mod editor;
pub mod env;
pub mod error;
pub mod files;
pub mod history;
pub mod http;
pub mod interp;
pub mod json;
pub mod lexer;
pub mod parser;
pub mod plot;
pub mod protocol;
pub mod publik;
pub mod publik_report;
pub mod server;
pub mod syntax;
pub mod value;

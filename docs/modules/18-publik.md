# 18 — Sign in with publik, and Report a Bug

## Goal

SplatCrab is listed on [publik](https://publikhq.com), a directory of
open-source apps, and publik asks two things of every app it lists: the app
opens with **Sign in with publik** and counts its use, and it has a
**Report a Bug** page that reaches the people who build it. Until this cycle
SplatCrab used no network at all; this cycle adds both, and says plainly in
every document what is now sent, and when.

After this module a user can do things that were not possible before; every
bullet in Scope must be demonstrable by at least one acceptance test below.

## Scope

- **The gate.** The REPL, a script, `--protocol`, `--http-stdio` and `--ui`
  each ask publik whether this computer is signed in before they do
  anything: before a script is read, a request is answered or a port is
  bound. `--help`, `--version`, `report` and a refused option are answered
  without it. Signed in, the mode starts and nothing is printed. In a
  release build there is no way past it: no option, no environment variable
- **Signing in.** When standard input and standard error are both a
  terminal, SplatCrab shows `Sign in with publik` on standard error and
  waits for Enter; nothing is sent before that. Then it asks publik for
  this computer's key (`POST /api/v1/installs`), opens the sign-in page in
  the browser, prints its address, and looks every 3 seconds, for at most
  10 minutes, whether the sign-in is done (`GET /api/v1/wallet`). A failure
  to reach publik says so and offers to try again
- **With nobody to ask.** When either is not a terminal and this computer
  is not signed in, one sentence on standard error says to run `splatcrab`
  once in a terminal, and the exit code is 1. Nothing waits, nothing is
  sent, and standard output stays empty. The same holds when publik cannot
  be reached, with that reason
- **The key.** The key is kept where publik's apps keep theirs:
  `%LOCALAPPDATA%\publik\apps\splatcrab.json`,
  `~/Library/Application Support/publik/apps/splatcrab.json` or
  `$XDG_CONFIG_HOME/publik/apps/splatcrab.json` (`~/.config` without it),
  readable by its owner alone on Unix. A key publik no longer knows (`401`)
  is dropped and the person is asked again
- **The network is `curl`'s.** HTTPS goes through the system's `curl`, so no
  crate is added. The key reaches it in a configuration on its standard
  input, never in an argument. Without `curl`, a message says to install it
- **The app token.** `publik-app-token.txt`, beside `Cargo.toml`, is
  compiled in with `include_str!`, so `cargo install --git` carries it. It
  is public by design. While the file is empty the build still succeeds,
  and a computer that is not signed in is told that the build has no token;
  a release check fails until it is there
- **Counting.** Once the gate is passed, `app_opened` is sent, and
  `active_session` every 30 minutes (`POST /api/v1/telemetry`), in the
  background: no run waits for it and no failure of it is shown.
  `DO_NOT_TRACK=1` or `PUBLIK_TELEMETRY=0` turns it off
- **`PUBLIK_SELF_TEST=1`** makes the gate print `publik self-test: ok
  splatcrab <version>`, or `publik self-test: failed: <why>`, on standard
  output and exit, 0 or 1, as publik's listing check expects
- **`splatcrab report`** asks at the terminal for what went wrong, for up to
  three pictures and for an email address, shows everything else that goes
  with the report, asks whether to send it, and sends it
  (`POST /api/report`). It works before the sign-in
- **Report a Bug in the desktop.** A round button with a bug at the top
  right of the `--ui` page opens a page that asks the same. The pictures
  are made smaller in the page and lose their file's name and details. The
  text stays until it is sent
- **The docs.** README, HANDBOOK, FEATURES, ARCHITECTURE, TESTING and the
  ROADMAP say what is sent and when, and what happens offline

## Out of scope

- Anything not listed in Scope. Features named in a later module's Goal belong
  to that module; if this cycle needs one of them, shrink this spec instead of
  borrowing from the next.
- Calling a model: SplatCrab uses no AI, so there is no plan, no price and no
  choice to store.
- Working offline. publik is asked at every start, as its module does; a
  start that cannot reach it is refused, and the documents say so.
- Updates through publik, and a release of SplatCrab: it is built from the
  latest commit.
- "Report a Bug" on the program's icon: a command-line program has none.

## Design notes

Recorded as decisions are made. Start from the
"Key designs to preserve" section of docs/ARCHITECTURE.md and record here:
which files and types changed, which invariants were preserved (column-major
storage, 1-based to 0-based conversion at the index boundary, the `end` stack,
name resolution order, the output sink), and any deviation from this spec
that was accepted deliberately.

Settled at planning:

- **Two modules.** `src/publik.rs` is the gate, the key and the counting,
  after publik's reference module; `src/publik_report.rs` is the report.
  Neither prints: `main.rs` hands them the streams.
- **The address is a constant in a release build.** A debug build reads
  `PUBLIK_ORIGIN`, so the tests can put a server of their own in publik's
  place; the code that reads it is under `cfg(debug_assertions)` and is not
  in a release build, where pointing the gate at such a server would be a
  way past it. The tests therefore go through the whole gate, `curl`
  included, and nothing skips it, in any build.
- **The computer's name is not sent.** publik's reference module sends it;
  it is a person's own, and publik does not need it.
- **`curl`, and not a TLS of its own.** The dependency rule stands, and a
  TLS written by hand would be the one part of SplatCrab whose bugs are a
  danger to its users.
- **No promise of an answer.** The report page says "We may reply to this
  address", since nobody has agreed to answer within a day.

Recorded during implementation:

- **Files and types.** New: `src/publik.rs` (`Publik`, `GateUi`, `Ask`,
  `Terminal`), `src/publik_report.rs` (`Report`, `Picture`, `send`, `ask`,
  `answer`), `src/ui/publik-report.js`, `publik-app-token.txt`. `main.rs` has
  `gate`, `bug_report` and `keep_streams`, and reads the options of `--ui` and
  `--http-stdio` before the gate. `http.rs` has the routes, its checks shared
  by `/api` and `/report` (`admit`, `refused_post`); `server.rs` answers a
  report on its connection's thread. Every message is in `error.rs`, whose
  scan covers the two modules. No type of the language changed, and no output
  of an evaluation.
- **A computer with a key that is not signed in yet** asks publik, with
  nobody to ask as well: only publik knows whether the sign-in was finished
  since. "Nothing is sent" holds for a computer without a key.
- **The count is started, and not waited for.** publik's module sends it from
  a thread, and a script of a few milliseconds ends before that; here `curl`
  is started and given its input before the mode starts, and waited for on the thread.
  On Windows that `curl` held the pipe of SplatCrab's output open until
  publik answered, so a reader of the pipe waited; `keep_streams` ends that.
- **The wait for the sign-in is not a question.** publik's terminal screen
  waits for Enter and looks for the sign-in at once, and asks for one more
  Enter when it comes. Here the wait only looks, and goes on by itself.
- **The report's form is handed over in a file** only its owner can read,
  removed after the call, since the key has `curl`'s standard input.
- **A screenshot at the terminal goes as its file is**, since the crate
  decodes no picture; the questions say so before it is sent. In the desktop
  the browser draws it again.
- **The page's errors go by kind and place** (`TypeError at app.js:120`), not
  by their text, so nothing of the user's has to be looked for in one.
- **The page's script is not in `app.js`**, whose requests go through a queue
  that an entry holds while it runs, and which makes no SVG by a rule of
  cycle U4's.
- **The onboarding step** publik's page offers ("Found a bug? Have an
  idea?") is left out: publik asks only for the button.
- **Invariants preserved.** The output sink: neither module prints, and
  nothing is added to an evaluation's output. Invariant 6: every failure is an
  `MError`, no answer of publik's is trusted to have a form, `curl` has a time
  limit on every call, and a report is bounded before it is built.
- **In testing**, a start signed in took about a fifth of a second more than
  before against a server on the same computer, the time of starting `curl`;
  over a network it is that and a round trip. The golden runner therefore
  runs up to four modules at once.

## Acceptance tests

No golden case can reach the gate refused, since every case runs signed in
against the harness's own server; these are `tests/publik.rs` unless they
say otherwise. None of them contacts publikhq.com.

1. Signed out with no terminal: a script, the REPL, `--protocol`,
   `--http-stdio` and `--ui` each print the one sentence, exit 1, leave
   standard output empty and send nothing; the script does not run.
2. `--help`, `--version` and a refused option answer signed out.
3. Signed in: a script's output is its own, byte for byte, with nothing on
   standard error; `app_opened` is counted once, with the key; with
   `DO_NOT_TRACK=1` or `PUBLIK_TELEMETRY=0` it is not, and no ID is made.
4. The sign-in, through a person's answers: nothing sent before Enter, the
   page opened, the key stored, the mode started. Unit tests.
5. publik out of reach, a key it does not know, a key not signed in yet, a
   build without a token and a computer without `curl` each give their own
   sentence.
6. A release build refuses signed out, whatever `PUBLIK_ORIGIN` and its
   like say, and does not contact the address they name.
7. `splatcrab report` sends the fields it showed, signed in and signed out;
   nothing when the answer is no; a refusal or a failure is said and the
   text kept.
8. `POST /report`: the token and the other checks of `/api`, the report
   sent as shown, a bad one refused. `tests/cases/18-publik/` and
   `tests/ui_server.rs`.
9. Every existing case passes unchanged. Cases: the whole golden suite.

## Status

Done (2027-01-01)

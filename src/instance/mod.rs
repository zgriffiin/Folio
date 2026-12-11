//! Opens files from Windows Explorer as tabs in a Folio window that is already open.
//!
//! Every Folio listens on a pipe named after its session and process ID. A Folio started with
//! files first looks for an open Folio: the one with the top-most window, which is the one the
//! user used last, or else one that is still opening its window. It sends the paths there and
//! ends without a window. When that fails for any reason, it opens its own window with the
//! files, as before, so no file is lost.
//!
//! A Folio run as administrator neither sends nor receives files.
//!
//! A sender only trusts a pipe that this user's own folio.exe serves in this session, and every
//! wait on a pipe, on either side, has a deadline, so a stuck program costs a few seconds.
//! The receiver answers twice: "received" once it has read the message, and later whether the
//! window took the files. A receiver whose window is closing declines at once. Otherwise the
//! sender waits longer than the receiver does, and the receiver takes back files its window did
//! not take, so a file opens once. One gap is left: a sender that gives up before the first
//! answer still has its end of the pipe open until its `send` returns, so a "received" that
//! comes in that moment is written without error, and the receiver may post files that the
//! sender then opens itself. That needs a receiver that is more than three seconds late.
//!
//! Explorer starts one Folio per file for a multiple selection. A named mutex makes those
//! Folios look in turn: the first one finds none open and creates its pipe before it lets go
//! of the mutex, so the others find it and send their files there.

mod inbox;
pub mod message;
mod pipe;
mod win;

pub use inbox::{Inbox, Postbox, Ticket, inbox};
use pipe::{Connection, Pipe, PipeServer};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Selects a separate group of Folios, so tests never send files to the user's own Folio.
pub const GROUP_VARIABLE: &str = "FOLIO_INSTANCE_GROUP";
/// How long a Folio started with files waits for others started at the same moment.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// How long a receiving Folio waits for its window to take the files. Its first frame can
/// still be on the way when Explorer started it a moment earlier.
const WINDOW_WAIT: Duration = Duration::from_secs(4);
/// How long a sender waits for a receiver that is busy with another sender.
const PIPE_WAIT: Duration = Duration::from_secs(2);
/// How many open Folios a sender tries before it opens its own window.
const MAX_TRIES: usize = 2;
/// How long a receiver gives a sender to write its message.
const READ_WAIT: Duration = Duration::from_secs(2);
/// How long a receiver gives a sender to read an answer and close its end.
const REPLY_WAIT: Duration = Duration::from_secs(2);
/// How long a sender takes to write its message and learn that it arrived. It is longer than
/// the receiver's `READ_WAIT`, so a receiver that read the message has said so by then.
const RECEIPT_WAIT: Duration = Duration::from_secs(5);
/// How long a sender waits, after its message arrived, for the window to take the files. It is
/// longer than the receiver's `WINDOW_WAIT`, which takes the files back after that.
const TAKEN_WAIT: Duration = Duration::from_secs(7);
/// How long a sender waits in all. It is longer than all tries can take, so the sender never
/// gives up while a try could still end with the files taken.
const ANSWER_WAIT: Duration = Duration::from_secs(30);
/// The answer of a receiver that did not take the files.
const DECLINED: u8 = 0;
/// The answer of a receiver whose window took the files.
const ACCEPTED: u8 = 1;
/// The answer of a receiver that has read the message, before its window took the files.
const RECEIVED: u8 = 2;

/// What this Folio does after it looked for an open one.
pub enum Launch {
    /// An open Folio took the files; this one ends.
    HandedOver,
    /// Open a window; files sent by other Folios arrive in the inbox.
    Open(Inbox),
}

/// Sends `files` to an open Folio, or else prepares this one to receive files.
pub fn start(files: &[PathBuf]) -> Launch {
    let names = Names::current();
    let (postbox, inbox) = inbox();
    // A Folio run as administrator keeps to itself: a normal program of this user could
    // otherwise make it open any file, and Windows keeps such windows apart too.
    if pipe::elevated() {
        return Launch::Open(inbox);
    }
    if files.is_empty() {
        // A Folio started without files always opens a window, so it need not wait for
        // anyone: the pipe is made on the receiving thread, off the start-up path.
        let pipe = names.pipe(std::process::id());
        spawn_receiver(move || PipeServer::create(&pipe), postbox);
        return Launch::Open(inbox);
    }
    let lock = win::LaunchLock::acquire(&names.mutex, LOCK_WAIT);
    if hand_over(&names, files) {
        return Launch::HandedOver;
    }
    // Made before the mutex is released, so a Folio started with the next file finds this one.
    let server = PipeServer::create(&names.pipe(std::process::id()));
    spawn_receiver(move || server, postbox);
    drop(lock);
    Launch::Open(inbox)
}

/// The names of the pipes and the mutex of one group of Folios in this session.
#[derive(Clone)]
struct Names {
    pipe_prefix: String,
    mutex: String,
}

impl Names {
    fn current() -> Self {
        let base = match std::env::var(GROUP_VARIABLE) {
            Ok(group) if valid_group(&group) => format!("Folio.{group}"),
            _ => "Folio".to_string(),
        };
        Self {
            pipe_prefix: format!("{base}-{}-", win::session_id()),
            // Local\ is the namespace of this session only.
            mutex: format!(r"Local\{base}-launch"),
        }
    }

    fn pipe(&self, pid: u32) -> String {
        format!(r"\\.\pipe\{}{pid}", self.pipe_prefix)
    }

    /// The processes, other than this one, that listen for files in this group and session.
    fn listeners(&self) -> BTreeSet<u32> {
        let Ok(pipes) = std::fs::read_dir(r"\\.\pipe\") else {
            return BTreeSet::new();
        };
        let own = std::process::id();
        pipes
            .filter_map(|entry| {
                let name = entry.ok()?.file_name();
                name.to_str()?.strip_prefix(&self.pipe_prefix)?.parse().ok()
            })
            .filter(|&pid| pid != own)
            .collect()
    }
}

/// True when `group` is a usable value of `GROUP_VARIABLE`. Any other value is ignored, and the
/// Folio then belongs to the user's own group.
pub fn valid_group(group: &str) -> bool {
    (1..=32).contains(&group.len()) && group.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Sends `files` to an open Folio. True when one took them.
fn hand_over(names: &Names, files: &[PathBuf]) -> bool {
    // The receiver runs in another folder, so relative paths are made absolute here.
    let paths: Vec<PathBuf> = files
        .iter()
        .map(|file| std::path::absolute(file).unwrap_or_else(|_| file.clone()))
        .collect();
    let Ok(message) = message::encode(&paths) else {
        return false;
    };
    let receivers = receivers(names);
    if receivers.is_empty() {
        return false;
    }
    // On a thread of its own, so a receiver that stopped answering cannot hold up this start.
    let (answer, answers) = channel();
    let names = names.clone();
    let sender = std::thread::Builder::new().name("hand-over".into()).spawn(move || {
        let taken = receivers
            .iter()
            .any(|&pid| send(&names, pid, &message).unwrap_or(false));
        let _ = answer.send(taken);
    });
    sender.is_ok() && answers.recv_timeout(ANSWER_WAIT).unwrap_or(false)
}

/// The Folios to try, best first: those with windows, top-most first, then those still opening
/// their window.
fn receivers(names: &Names) -> Vec<u32> {
    let mut listeners = names.listeners();
    if listeners.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<u32> = win::window_owners()
        .into_iter()
        .filter(|pid| listeners.remove(pid))
        .collect();
    order.extend(listeners);
    choose(order, pipe::runs_this_program)
}

/// The first `MAX_TRIES` of `order` that `ours` accepts. Others are left out before the count,
/// so Folios of another install cannot hide this one.
fn choose(order: Vec<u32>, ours: impl Fn(u32) -> bool) -> Vec<u32> {
    order.into_iter().filter(|&pid| ours(pid)).take(MAX_TRIES).collect()
}

/// Sends the message to process `pid`. True when its window took the files. A receiver that
/// does not answer in time costs at most `RECEIPT_WAIT`.
fn send(names: &Names, pid: u32, message: &[u8]) -> io::Result<bool> {
    let mut pipe = pipe::connect(&names.pipe(pid), pid, PIPE_WAIT)?;
    // Only a verified Folio may bring its window to the front.
    win::allow_foreground(pid);
    let deadline = Instant::now() + RECEIPT_WAIT;
    let length = u32::try_from(message.len()).map_err(io::Error::other)?;
    pipe.write_all(&length.to_le_bytes(), deadline)?;
    pipe.write_all(message, deadline)?;
    let mut answer = [DECLINED];
    pipe.read_exact(&mut answer, deadline)?;
    if answer[0] != RECEIVED {
        return Ok(false);
    }
    pipe.read_exact(&mut answer, Instant::now() + TAKEN_WAIT)?;
    Ok(answer[0] == ACCEPTED)
}

/// Starts the thread that receives files for this Folio's window. Without a pipe, this Folio
/// cannot receive files; it still works on its own.
fn spawn_receiver(server: impl FnOnce() -> io::Result<PipeServer> + Send + 'static, postbox: Postbox) {
    let _ = std::thread::Builder::new().name("receiver".into()).spawn(move || {
        if let Ok(mut server) = server() {
            receive(&mut server, &postbox);
        }
    });
}

fn receive(server: &mut PipeServer, postbox: &Postbox) {
    let session = win::session_id();
    loop {
        match server.accept() {
            Ok(mut connection) => {
                if connection.client_session() == Some(session) {
                    serve(&mut connection, postbox);
                }
            }
            // A sender that left before it was accepted; wait a little, so a pipe that keeps
            // failing does not keep this thread busy.
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Answers one sender. Every wait on it is bounded, so one that stops reading or writing
/// holds up this thread for a few seconds at most.
fn serve(connection: &mut Connection<'_>, postbox: &Postbox) {
    // A sender that does not hear that the message arrived gives up and opens its own window;
    // then its files must not be opened here too, so none is posted after a failed answer.
    let taken = read_request(connection.pipe(), Instant::now() + READ_WAIT)
        .is_ok_and(|paths| reply(connection, RECEIVED) && deliver(postbox, paths));
    reply(connection, if taken { ACCEPTED } else { DECLINED });
    connection.wait_for_close(Instant::now() + REPLY_WAIT);
}

/// Writes one answer byte. False when the sender did not take it in time.
fn reply(connection: &mut Connection<'_>, answer: u8) -> bool {
    connection
        .pipe()
        .write_all(&[answer], Instant::now() + REPLY_WAIT)
        .is_ok()
}

/// Reads one message. Its length comes first and is checked before anything else is read.
fn read_request(pipe: &mut Pipe, deadline: Instant) -> io::Result<Vec<PathBuf>> {
    let mut length = [0u8; 4];
    pipe.read_exact(&mut length, deadline)?;
    let length = usize::try_from(u32::from_le_bytes(length)).map_err(io::Error::other)?;
    if length > message::MAX_BYTES {
        return Err(io::Error::other("message too large"));
    }
    let mut bytes = vec![0u8; length];
    pipe.read_exact(&mut bytes, deadline)?;
    message::decode(&bytes).map_err(|invalid| io::Error::other(format!("{invalid:?}")))
}

/// Gives the paths to the window. True when it took them; it then comes to the front.
fn deliver(postbox: &Postbox, paths: Vec<PathBuf>) -> bool {
    let taken = postbox.post(paths).is_some_and(|ticket| ticket.wait(WINDOW_WAIT));
    if taken {
        win::bring_own_window_to_front();
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folios_of_another_install_do_not_use_up_the_tries() {
        // Three Folios of another install come first; two of this install are behind them.
        let ours = |pid| pid == 4 || pid == 5;
        assert_eq!(choose(vec![1, 2, 3, 4, 5, 6], ours), [4, 5]);
        assert_eq!(choose(vec![4, 1, 5, 2, 3], ours), [4, 5]);
        assert!(choose(vec![1, 2], ours).is_empty());
    }
}

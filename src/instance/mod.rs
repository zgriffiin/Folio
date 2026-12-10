//! Opens files from Windows Explorer as tabs in a Folio window that is already open.
//!
//! Every Folio listens on a pipe named after its session and process ID. A Folio started with
//! files first looks for an open Folio: the one with the top-most window, which is the one the
//! user used last, or else one that is still opening its window. It sends the paths there and
//! ends without a window. When that fails for any reason, it opens its own window with the
//! files, as before, so no file is lost.
//!
//! Explorer starts one Folio per file for a multiple selection. A named mutex makes those
//! Folios look in turn: the first one finds none open and creates its pipe before it lets go
//! of the mutex, so the others find it and send their files there.

mod inbox;
pub mod message;
mod win;

pub use inbox::{Inbox, Postbox, Ticket, inbox};
use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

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
/// How long a sender waits for an answer in all. It is longer than all tries can take, so a
/// receiver that took the files has always said so before the sender gives up.
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// The answer of a receiver whose window took the files.
const ACCEPTED: u8 = 1;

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
    if files.is_empty() {
        // A Folio started without files always opens a window, so it need not wait for
        // anyone: the pipe is made on the receiving thread, off the start-up path.
        let pipe = names.pipe(std::process::id());
        spawn_receiver(move || win::PipeServer::create(&pipe), postbox);
        return Launch::Open(inbox);
    }
    let lock = win::LaunchLock::acquire(&names.mutex, LOCK_WAIT);
    if hand_over(&names, files) {
        return Launch::HandedOver;
    }
    // Made before the mutex is released, so a Folio started with the next file finds this one.
    let server = win::PipeServer::create(&names.pipe(std::process::id()));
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

fn valid_group(group: &str) -> bool {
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
    order.truncate(MAX_TRIES);
    order
}

/// Sends the message to process `pid`. True when its window took the files.
fn send(names: &Names, pid: u32, message: &[u8]) -> io::Result<bool> {
    win::allow_foreground(pid);
    let mut pipe = win::connect(&names.pipe(pid), pid, PIPE_WAIT)?;
    let length = u32::try_from(message.len()).map_err(io::Error::other)?;
    pipe.write_all(&length.to_le_bytes())?;
    pipe.write_all(message)?;
    let mut answer = [0u8];
    pipe.read_exact(&mut answer)?;
    Ok(answer[0] == ACCEPTED)
}

/// Starts the thread that receives files for this Folio's window. Without a pipe, this Folio
/// cannot receive files; it still works on its own.
fn spawn_receiver(server: impl FnOnce() -> io::Result<win::PipeServer> + Send + 'static, postbox: Postbox) {
    let _ = std::thread::Builder::new().name("receiver".into()).spawn(move || {
        if let Ok(server) = server() {
            receive(&server, &postbox);
        }
    });
}

fn receive(server: &win::PipeServer, postbox: &Postbox) {
    let session = win::session_id();
    loop {
        match server.accept() {
            Ok(connection) => {
                if connection.client_session() == Some(session) {
                    let taken = read_request(connection.file()).is_ok_and(|paths| deliver(postbox, paths));
                    let _ = connection.file().write_all(&[u8::from(taken)]);
                }
            }
            // A sender that left before it was accepted; wait a little, so a pipe that keeps
            // failing does not keep this thread busy.
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Reads one message. Its length comes first and is checked before anything else is read.
fn read_request(mut pipe: &std::fs::File) -> io::Result<Vec<PathBuf>> {
    let mut length = [0u8; 4];
    pipe.read_exact(&mut length)?;
    let length = usize::try_from(u32::from_le_bytes(length)).map_err(io::Error::other)?;
    if length > message::MAX_BYTES {
        return Err(io::Error::other("message too large"));
    }
    let mut bytes = vec![0u8; length];
    pipe.read_exact(&mut bytes)?;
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

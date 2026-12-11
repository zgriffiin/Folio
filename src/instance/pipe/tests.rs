use super::*;
use std::sync::mpsc::channel;

const SECOND: Duration = Duration::from_secs(1);

fn pipe_name(test: &str) -> String {
    format!(r"\\.\pipe\Folio.unit-{}-{test}", std::process::id())
}

fn in_a_while(millis: u64) -> Instant {
    Instant::now() + Duration::from_millis(millis)
}

#[test]
fn only_a_pipe_of_this_program_and_this_user_passes_the_checks() {
    let name = pipe_name("checks");
    let server = PipeServer::create(&name).unwrap();
    assert!(
        connect(&name, std::process::id(), SECOND).is_ok(),
        "a Folio pipe passes"
    );
    // A pipe serves one sender at a time, so this one is another pipe.
    let other = pipe_name("checks-other");
    let _other = PipeServer::create(&other).unwrap();
    let wrong = connect(&other, std::process::id() + 1, SECOND).err().unwrap();
    assert_eq!(
        wrong.kind(),
        io::ErrorKind::PermissionDenied,
        "another process serves it"
    );

    // Another user's pipe, which is not owned by this user, is turned away. Everyone is
    // S-1-1-0: revision 1, one sub-authority, authority 1, and the sub-authority 0.
    let mut everyone: Buffer = [0; 16];
    everyone[0] = 0x0100_0000_0000_0101;
    let mut buffer: Buffer = [0; 16];
    assert!(owned_by(server.0.raw(), &[token_sid(TokenOwner, &mut buffer).unwrap()]).unwrap());
    assert!(!owned_by(server.0.raw(), &[everyone.as_mut_ptr().cast()]).unwrap());
}

#[test]
fn a_sender_that_writes_nothing_holds_up_the_receiver_only_until_its_deadline() {
    let name = pipe_name("silent");
    let mut server = PipeServer::create(&name).unwrap();
    let (first_done, first_ended) = channel();
    let client_name = name.clone();
    let clients = std::thread::spawn(move || {
        let _silent = connect(&client_name, std::process::id(), SECOND).unwrap();
        first_ended.recv().unwrap();
        let mut next = connect(&client_name, std::process::id(), SECOND).unwrap();
        next.write_all(b"hi", in_a_while(2000)).unwrap();
    });

    let started = Instant::now();
    {
        let mut connection = server.accept().unwrap();
        let error = connection.pipe().read_exact(&mut [0; 2], in_a_while(200)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the wait ended at the deadline"
    );

    first_done.send(()).unwrap();
    let mut connection = server.accept().unwrap();
    let mut text = [0; 2];
    connection.pipe().read_exact(&mut text, in_a_while(2000)).unwrap();
    assert_eq!(&text, b"hi", "the next sender was served");
    clients.join().unwrap();
}

#[test]
fn a_sender_that_left_before_the_first_accept_does_not_block_the_next_one() {
    let name = pipe_name("early-leaver");
    let mut server = PipeServer::create(&name).unwrap();
    // Opens the pipe and closes it again before the receiver ever listens.
    drop(connect(&name, std::process::id(), SECOND).unwrap());

    let client_name = name.clone();
    let client = std::thread::spawn(move || {
        let mut next = connect(&client_name, std::process::id(), Duration::from_secs(3)).unwrap();
        next.write_all(b"hi", in_a_while(2000)).unwrap();
    });
    let mut connection = server.accept().unwrap();
    let mut text = [0; 2];
    connection.pipe().read_exact(&mut text, in_a_while(2000)).unwrap();
    assert_eq!(&text, b"hi", "the next sender was served");
    client.join().unwrap();
}

#[test]
fn a_sender_that_never_reads_the_answer_is_waited_for_only_until_the_deadline() {
    let name = pipe_name("deaf");
    let mut server = PipeServer::create(&name).unwrap();
    let (done, ended) = channel();
    let client_name = name.clone();
    let client = std::thread::spawn(move || {
        let _deaf = connect(&client_name, std::process::id(), SECOND).unwrap();
        ended.recv().unwrap();
    });

    let mut connection = server.accept().unwrap();
    connection.pipe().write_all(&[1], in_a_while(2000)).unwrap();
    let started = Instant::now();
    connection.wait_for_close(in_a_while(300));
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(250) && waited < Duration::from_secs(3),
        "{waited:?}"
    );
    done.send(()).unwrap();
    client.join().unwrap();
}

#[test]
fn a_receiver_that_does_not_answer_costs_the_sender_only_its_deadline() {
    let name = pipe_name("mute");
    let mut server = PipeServer::create(&name).unwrap();
    let mut sender = connect(&name, std::process::id(), SECOND).unwrap();
    let _connection = server.accept().unwrap();

    let error = sender.read_exact(&mut [0; 1], in_a_while(200)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "no answer");
    // More than the pipe holds, to a receiver that does not read.
    let error = sender.write_all(&vec![0; 1 << 20], in_a_while(200)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "no reader");
}

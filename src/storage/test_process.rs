//! Child tests only operate in a disposable directory selected by the parent.
//! Neither test paths nor crash instructions are inherited from the shell.

use std::{
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
};

const MARKER: &str = "storage-subprocess-v1";

pub(super) fn payload() -> Option<String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args
        != [
            "--exact",
            std::thread::current().name().unwrap(),
            "--skip",
            MARKER,
        ]
    {
        return None;
    }
    let mut handshake = String::new();
    std::io::stdin()
        .take(128)
        .read_to_string(&mut handshake)
        .unwrap();
    let (marker, payload) = handshake.split_once('\n').unwrap();
    assert_eq!(marker, MARKER);
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    assert_eq!(
        cwd.parent().unwrap(),
        std::env::temp_dir().canonicalize().unwrap()
    );
    Some(payload.to_owned())
}

pub(super) fn spawn(directory: &Path, payload: &str) -> Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            std::thread::current().name().unwrap(),
            "--skip",
            MARKER,
        ])
        .current_dir(directory)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    write!(child.stdin.take().unwrap(), "{MARKER}\n{payload}").unwrap();
    child
}

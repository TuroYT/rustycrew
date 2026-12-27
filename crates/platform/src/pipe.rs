//! Pipes whose far end is given to one program by the number of its handle, which is how
//! browsers take the DevTools protocol on Windows. Unix has numbered files for that.

use crate::win32;
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::io::{AsHandle, AsRawHandle},
};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

/// The end that a program is to inherit. Close it once the program has started, so that the
/// end of the program is seen at ours.
#[derive(Debug)]
pub struct Lent(File);

impl Lent {
    /// What to tell the program.
    pub fn number(&self) -> usize {
        self.0.as_raw_handle() as usize
    }

    /// Runs `spawn` while programs inherit these ends. Others started at the same moment
    /// would too, so this holds for no longer than it takes.
    pub fn during<T>(ends: [&Self; 2], spawn: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let set = |inherited| {
            ends.iter()
                .try_for_each(|end| win32::set_inherited(end.0.as_handle(), inherited))
        };
        let started = set(true).and_then(|()| spawn());
        set(false)?;
        started
    }
}

/// A pipe this server writes to and the program reads from. `name` must not be guessable.
pub async fn to_child(name: &str) -> io::Result<(NamedPipeServer, Lent)> {
    let ours = options().access_inbound(false).create(full(name))?;
    connected(ours, OpenOptions::new().read(true), name).await
}

/// A pipe the program writes to and this server reads from.
pub async fn from_child(name: &str) -> io::Result<(NamedPipeServer, Lent)> {
    let ours = options().access_outbound(false).create(full(name))?;
    connected(ours, OpenOptions::new().write(true), name).await
}

/// Nobody else can have made the pipe before, nor take its only far end after us.
fn options() -> ServerOptions {
    const BUFFER: u32 = 256 * 1024;
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(true)
        .max_instances(1)
        .reject_remote_clients(true)
        .in_buffer_size(BUFFER)
        .out_buffer_size(BUFFER);
    options
}

async fn connected(
    ours: NamedPipeServer,
    open: &OpenOptions,
    name: &str,
) -> io::Result<(NamedPipeServer, Lent)> {
    let theirs = open.open(full(name))?;
    ours.connect().await?;
    Ok((ours, Lent(theirs)))
}

fn full(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn both_ways_carry_bytes_and_the_name_is_taken_once() {
        let name = format!("rustycrew-test-{}", std::process::id());
        let (mut ours, mut theirs) = to_child(&name).await.unwrap();
        assert!(to_child(&name).await.is_err(), "the name is in use");
        ours.write_all(b"hello").await.unwrap();
        let mut read = [0; 5];
        theirs.0.read_exact(&mut read).unwrap();
        assert_eq!(&read, b"hello");

        let (mut ours, mut theirs) = from_child(&format!("{name}-2")).await.unwrap();
        theirs.0.write_all(b"bye").unwrap();
        drop(theirs);
        let mut read = Vec::new();
        // The far end closed: an error on Windows, the end elsewhere.
        let _ = ours.read_to_end(&mut read).await;
        assert_eq!(read, b"bye");
    }
}

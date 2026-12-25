//! Asking a server to end by itself, and hearing it: signals on Unix, what happens to its
//! console on Windows, and there also an event, for a program that has another console.

use std::io;

/// Asks the server `pid` to end by itself. Only a program with [`Asks`] does on Windows.
pub fn ask(pid: u32) -> io::Result<()> {
    imp::ask(pid)
}

/// Every time this program is asked to end. Nothing else ends it then, except that Windows
/// leaves it five seconds when its console closes or the user logs off.
pub struct Asks(imp::Asks);

impl Asks {
    pub fn new() -> io::Result<Self> {
        imp::Asks::new().map(Self)
    }

    pub async fn next(&mut self) {
        self.0.next().await;
    }
}

#[cfg(unix)]
mod imp {
    use rustix::process::{Pid, Signal, kill_process};
    use std::io;
    use tokio::signal::unix::{self, SignalKind};

    pub struct Asks {
        terminate: unix::Signal,
        interrupt: unix::Signal,
    }

    impl Asks {
        pub fn new() -> io::Result<Self> {
            Ok(Self {
                terminate: unix::signal(SignalKind::terminate())?,
                interrupt: unix::signal(SignalKind::interrupt())?,
            })
        }

        pub async fn next(&mut self) {
            tokio::select! {
                _ = self.terminate.recv() => {}
                _ = self.interrupt.recv() => {}
            }
        }
    }

    pub fn ask(pid: u32) -> io::Result<()> {
        let pid = i32::try_from(pid).ok().and_then(Pid::from_raw);
        let pid = pid.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(kill_process(pid, Signal::TERM)?)
    }
}

#[cfg(windows)]
mod imp {
    use crate::win32::Event;
    use std::{io, thread};
    use tokio::{signal::windows, sync::mpsc};

    pub struct Asks {
        ctrl_c: windows::CtrlC,
        ctrl_break: windows::CtrlBreak,
        close: windows::CtrlClose,
        logoff: windows::CtrlLogoff,
        shutdown: windows::CtrlShutdown,
        event: mpsc::UnboundedReceiver<()>,
    }

    impl Asks {
        pub fn new() -> io::Result<Self> {
            let event = Event::create(&name(std::process::id()))?;
            let (asked, heard) = mpsc::unbounded_channel();
            // Not a thread of the runtime, which would wait for it at the end.
            thread::Builder::new()
                .name("stop".into())
                .spawn(move || while event.wait().is_ok() && asked.send(()).is_ok() {})?;
            Ok(Self {
                ctrl_c: windows::ctrl_c()?,
                ctrl_break: windows::ctrl_break()?,
                close: windows::ctrl_close()?,
                logoff: windows::ctrl_logoff()?,
                shutdown: windows::ctrl_shutdown()?,
                event: heard,
            })
        }

        pub async fn next(&mut self) {
            tokio::select! {
                _ = self.ctrl_c.recv() => {}
                _ = self.ctrl_break.recv() => {}
                _ = self.close.recv() => {}
                _ = self.logoff.recv() => {}
                _ = self.shutdown.recv() => {}
                Some(()) = self.event.recv() => {}
            }
        }
    }

    pub fn ask(pid: u32) -> io::Result<()> {
        Event::open(&name(pid))?.set()
    }

    fn name(pid: u32) -> String {
        format!(r"Local\rustycrew-stop-{pid}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn a_program_hears_that_it_is_asked_to_end() {
        let mut asks = Asks::new().unwrap();
        for _ in 0..2 {
            ask(std::process::id()).unwrap();
            let heard = tokio::time::timeout(Duration::from_secs(10), asks.next());
            heard.await.expect("it was heard");
        }
        assert!(ask(u32::MAX).is_err());
    }
}

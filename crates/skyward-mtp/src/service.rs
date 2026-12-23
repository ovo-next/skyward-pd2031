//! Serving MTP on a thread of its own: the function's endpoints, the
//! responder answering the computer over the storage offered, and what the
//! phone asks of the thread meanwhile.

use crate::codes::{op, response};
use crate::dataset::Command;
use crate::responder::{
    DATASET_MAX, Device, Incoming, Outgoing, Received, Reply, Responder, Storage,
};
use crate::usb::{Halt, Next, Port};
use anyhow::{Context, Result, anyhow, ensure};
use jiff::tz::TimeZone;
use skyward_sys::kmsg;
use skyward_sys::worker::{self, Teller, Told};
use std::collections::VecDeque;
use std::io;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// What init waits for, beside adbd's own, before it binds the function:
/// its descriptors are written.
const READY: &str = "sys.usb.ffs.mtp.ready";

/// How long the phone waits for the thread to give a storage back.
const GIVE_BACK: Duration = Duration::from_secs(10);

/// How long init may take to hand the port to what it offers without file
/// transfer.
const PORT_SWITCH: Duration = Duration::from_secs(5);

/// How long stopping waits for the thread before leaving it detached.
/// The thread can be stuck in the kernel giving up a USB request whose
/// completion never comes (the gadget going away under it is exactly
/// when that happens); whoever asked for the stop — the pages, through
/// their switch — must not freeze with it. A detached thread keeps the
/// function's endpoints until the kernel lets it go, and the stop says
/// so instead of pretending file transfer is cleanly off.
const STOP_WAIT: Duration = Duration::from_secs(3);

/// The transaction an event that no command asked for carries, as the
/// standard names it and the stock system sends it. An event carrying
/// the last command's transaction, or none, is one a computer may pass
/// over: internal storage offered when the screen lock opens, while the
/// computer already has the function configured, then never appears on
/// it until the cable is pulled and put back.
const EVENT_TRANSACTION: u32 = 0xFFFF_FFFF;

enum Message {
    /// Offer this storage, or none; the sender hears once nothing is under
    /// way in the storage offered before.
    Offer(Option<Storage>, Sender<()>),
    Zone(TimeZone),
    Stop,
}

/// What the phone has asked of the thread, kept until it can be done.
struct Mailbox {
    /// Readable while messages wait.
    asked: Told<Message>,
    pending: VecDeque<Message>,
    /// Set while the storage is wanted back, which ends long work on files.
    stop: Arc<AtomicBool>,
}

impl Mailbox {
    /// Take in what came.
    fn collect(&mut self) {
        self.pending.extend(self.asked.take());
    }

    /// Whether what came ends a transfer under way: the storage changes, or
    /// the service stops.
    fn urgent(&self) -> bool {
        self.pending
            .iter()
            .any(|m| matches!(m, Message::Offer(..) | Message::Stop))
    }
}

/// MTP served on a thread of its own.
pub struct Service {
    /// What the phone asks of the thread, each of which wakes it.
    messages: Teller<Message>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// How serving ended, told by the thread itself, so stopping can
    /// wait a bounded time instead of joining without limit.
    done: Option<Receiver<Result<(), String>>>,
}

impl Service {
    /// Set the MTP function up and serve it: init can bind it from now on,
    /// and the computer finds no storage until one is offered.
    pub fn start(device: Device, zone: TimeZone) -> Result<Service> {
        let (messages, asked) = worker::telling().context("make the MTP thread's wake pipe")?;
        let port = Port::open(asked.fd())?;
        let stop = Arc::new(AtomicBool::new(false));
        let responder = Responder::new(device, zone, stop.clone());
        let mail = Mailbox {
            asked,
            pending: VecDeque::new(),
            stop: stop.clone(),
        };
        skyward_sys::set_prop(READY, "1")?;
        let (done_tell, done) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("mtp".into())
            .spawn(move || {
                let mut port = port;
                let served = serve(&mut port, responder, mail);
                if let Err(e) = &served {
                    let _ = kmsg(&format!("mtp: file transfer stops: {e:#}"));
                    // The port loses the function with its descriptors, and
                    // with it adb, unless it goes to what it offers without
                    // file transfer first.
                    skyward_sys::usb::set_mtp(false);
                    if skyward_sys::prop("sys.usb.state").is_some_and(|state| skyward_sys::usb::offers_mtp(&state))
                        && let Err(e) = skyward_sys::usb::come_to_rest(PORT_SWITCH)
                    {
                        let _ = kmsg(&format!("mtp: the port kept file transfer: {e:#}"));
                    }
                }
                drop(port);
                let _ = done_tell.send(served.map_err(|e| format!("{e:#}")));
            })
            .context("start the MTP thread")?;
        Ok(Service {
            messages,
            stop,
            thread: Some(thread),
            done: Some(done),
        })
    }

    /// Whether the thread still serves; one that failed says why once
    /// stopped.
    pub fn running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    fn send(&self, message: Message) -> Result<()> {
        ensure!(self.messages.tell(message), "the MTP thread has ended");
        Ok(())
    }

    /// Offer `storage`, or none. Once this returns, nothing the computer
    /// had under way in the storage offered before goes on: a transfer is
    /// broken off and long work on files stops.
    pub fn offer(&self, storage: Option<Storage>) -> Result<()> {
        let (done, given) = mpsc::channel();
        self.stop.store(true, Ordering::Relaxed);
        self.send(Message::Offer(storage, done))?;
        given
            .recv_timeout(GIVE_BACK)
            .map_err(|_| anyhow!("the MTP thread has not let go of the storage"))
    }

    /// The zone the times of files are told in.
    pub fn set_zone(&self, zone: TimeZone) -> Result<()> {
        self.send(Message::Zone(zone))
    }

    /// Stop serving. The function's descriptors go with the thread, so the
    /// port must offer the function no longer before.
    pub fn stop(mut self) -> Result<()> {
        self.end()
    }

    fn end(&mut self) -> Result<()> {
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        let done = self.done.take().expect("the thread tells how it ended");
        self.stop.store(true, Ordering::Relaxed);
        // A thread that has ended already has said why.
        let _ = self.send(Message::Stop);
        let served = match bounded(&done, STOP_WAIT) {
            Some(served) => {
                // It told how it ended, so joining cannot wait on the
                // kernel; a panic after telling is still only its own.
                let _ = thread.join();
                served.map_err(|why| anyhow!(why))
            }
            None if thread.is_finished() => match thread.join() {
                Ok(()) => Err(anyhow!("the file transfer thread ended without saying why")),
                Err(_) => Err(anyhow!("the file transfer thread panicked")),
            },
            None => {
                // Never join without limit: a thread stuck giving up a
                // USB request would freeze whoever turned the switch.
                // Leave it detached, say so, and take the function out
                // of what init may bind.
                let _ = kmsg(&format!(
                    "mtp: the thread did not stop within {}s and is left detached; \
                     it keeps the function's endpoints until the kernel lets it go",
                    STOP_WAIT.as_secs()
                ));
                drop(thread);
                Err(anyhow!(
                    "the file transfer thread did not stop within {}s and was left detached",
                    STOP_WAIT.as_secs()
                ))
            }
        };
        skyward_sys::set_prop(READY, "0")?;
        served
    }
}

/// What `done` tells within `wait`, or nothing: stopping never waits
/// longer than that on a thread the kernel may be holding.
fn bounded<T>(done: &Receiver<T>, wait: Duration) -> Option<T> {
    match done.recv_timeout(wait) {
        Ok(told) => Some(told),
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Err(e) = self.end() {
            let _ = kmsg(&format!("mtp: {e:#}"));
        }
    }
}

/// How a session with the computer ended.
enum Ended {
    Disconnected,
    /// The phone asked the thread to stop.
    Stop,
}

/// The thread: wait for the computer, answer it while it stays, and do what
/// the phone asks in between, until it asks the thread to stop.
fn serve(port: &mut Port, mut r: Responder, mut mail: Mailbox) -> Result<()> {
    loop {
        if !port.enabled() && !port.wait_enabled()? {
            mail.collect();
            if attend(port, &mut r, &mut mail)? {
                return Ok(());
            }
            continue;
        }
        kmsg("mtp: the computer configured the function")?;
        let began = std::time::Instant::now();
        let ended = session(port, &mut r, &mut mail);
        if matches!(ended, Ok(Ended::Disconnected)) {
            port.mark_gone();
        }
        r.disconnected();
        port.disconnected().context("give up what was under way")?;
        match ended? {
            Ended::Stop => return Ok(()),
            Ended::Disconnected => {
                kmsg("mtp: the computer let the function go")?;
                // A function that is configured and let go again at
                // once, over and over, must not spin this thread or
                // fill the log with the pair of lines: wait before
                // waiting for the computer again.
                if began.elapsed() < Duration::from_secs(1) {
                    thread::sleep(Duration::from_millis(500));
                }
            }
        }
    }
}

/// Do what the phone asked; whether it asked the thread to stop.
fn attend(port: &mut Port, r: &mut Responder, mail: &mut Mailbox) -> Result<bool> {
    while let Some(message) = mail.pending.pop_front() {
        match message {
            Message::Offer(storage, done) => {
                let offered = storage.is_some();
                let told = r.offer(storage).context("offer the storage")?;
                let _ = kmsg(if offered {
                    "mtp: internal storage is offered to the computer"
                } else {
                    "mtp: internal storage is withheld from the computer"
                });
                mail.stop.store(false, Ordering::Relaxed);
                for e in told {
                    port.event(e.code, EVENT_TRANSACTION, e.param)?;
                }
                // The phone may have given up waiting.
                let _ = done.send(());
            }
            Message::Zone(zone) => r.set_zone(zone),
            Message::Stop => return Ok(true),
        }
    }
    Ok(false)
}

/// Answer the computer's commands until it lets the function go or the
/// phone stops the thread. Changes other programs make to the folders the
/// computer has read are told as they come.
fn session(port: &mut Port, r: &mut Responder, mail: &mut Mailbox) -> Result<Ended> {
    let mut transaction = 0;
    let mut broken_reads = 0u32;
    loop {
        let bytes = match port.command(r.fd()) {
            Ok(Next::Command(bytes)) => bytes,
            Ok(Next::Changed) => {
                for e in r.changes() {
                    port.event(e.code, EVENT_TRANSACTION, e.param)?;
                }
                continue;
            }
            Ok(Next::Woken) => {
                mail.collect();
                if attend(port, r, mail)? {
                    return Ok(Ended::Stop);
                }
                continue;
            }
            Err(Halt::Disconnected) => return Ok(Ended::Disconnected),
            // A read the bus broke off is started again.
            Err(Halt::Aborted(e)) => {
                // The phone may have asked for the thread to stop
                // while the read was breaking off; that ask is only
                // heard where the wake pipe is waited on, and a read
                // that fails at once never waits there.
                mail.collect();
                if attend(port, r, mail)? {
                    return Ok(Ended::Stop);
                }
                broken_reads += 1;
                if broken_reads == 1 {
                    kmsg(&format!("mtp: reading a command broke off: {e}"))?;
                }
                if broken_reads >= 20 {
                    // Twenty in a row is not a bus hiccup: the
                    // function is gone from under the thread. End
                    // the session instead of spinning on it — the
                    // loop this replaces logged ENODEV ~55k times a
                    // second (PD2031, 2026-12-23).
                    kmsg("mtp: command reads keep breaking off; the session ends")?;
                    return Ok(Ended::Disconnected);
                }
                if broken_reads > 5 {
                    thread::sleep(Duration::from_millis(250));
                }
                continue;
            }
            Err(Halt::Failed(e)) => return Err(e).context("read a command"),
            Err(halt @ (Halt::Cancelled | Halt::Stopped)) => {
                unreachable!("waiting for a command is no transaction to end: {halt:?}")
            }
        };
        broken_reads = 0;
        let Some(cmd) = Command::read(&bytes) else {
            kmsg(&format!(
                "mtp: {} bytes came that are no command",
                bytes.len()
            ))?;
            continue;
        };
        transaction = cmd.transaction;
        match answer(port, r, mail, &cmd) {
            Ok(()) => {}
            Err(Halt::Cancelled) => {
                kmsg(&format!("mtp: the computer cancelled {:#06x}", cmd.code))?
            }
            Err(Halt::Stopped) => kmsg(&format!("mtp: {:#06x} stopped for the storage", cmd.code))?,
            Err(Halt::Aborted(e)) if e.raw_os_error() == Some(libc::ENODEV) => {
                return Ok(Ended::Disconnected);
            }
            Err(Halt::Aborted(e)) => kmsg(&format!("mtp: {:#06x} given up: {e}", cmd.code))?,
            Err(Halt::Disconnected) => return Ok(Ended::Disconnected),
            Err(Halt::Failed(e)) => {
                return Err(e).with_context(|| format!("answer {:#06x}", cmd.code));
            }
        }
        mail.collect();
        if attend(port, r, mail)? {
            return Ok(Ended::Stop);
        }
    }
}

/// One transaction: the data that comes with the command, the answer and
/// its data, and the response.
fn answer(
    port: &mut Port,
    r: &mut Responder,
    mail: &mut Mailbox,
    cmd: &Command,
) -> Result<(), Halt> {
    let mut stop = || {
        mail.collect();
        mail.urgent()
    };
    let reply = match r.incoming(cmd) {
        Incoming::None => r.answer(cmd, None),
        Incoming::Dataset => {
            let mut data = Vec::new();
            let (_, _, failed) = port.receive(&mut stop, false, &mut |piece| {
                if data.len() + piece.len() > DATASET_MAX {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the dataset is longer than any the phone takes",
                    ));
                }
                data.extend_from_slice(piece);
                Ok(())
            })?;
            match failed {
                Some(e) => Reply::failed(response::INVALID_DATASET, e),
                None => r.answer(cmd, Some(&data)),
            }
        }
        Incoming::File {
            file,
            offset,
            unbounded,
        } => {
            let mut at = offset;
            let came = port.receive(&mut stop, unbounded, &mut |piece| {
                file.write_all_at(piece, at)?;
                at += piece.len() as u64;
                Ok(())
            });
            drop(file);
            let outcome = match came {
                Ok((_, n, None)) => Received::Done(n),
                Ok((_, _, Some(e))) => Received::Failed(e),
                Err(halt) => {
                    r.received(cmd, Received::Stopped);
                    return Err(halt);
                }
            };
            match r.received(cmd, outcome) {
                Some(reply) => reply,
                None => return Ok(()),
            }
        }
        Incoming::Refused(reply) => {
            port.receive(&mut stop, false, &mut |_| Ok(()))?;
            reply
        }
    };
    if let Some(why) = &reply.why {
        kmsg(&format!(
            "mtp: {:#06x} answered {:#06x}: {why}",
            cmd.code, reply.code
        ))
        .map_err(|e| Halt::Failed(io::Error::other(e)))?;
    }
    if cmd.code == op::OPEN_SESSION && reply.code == response::OK {
        kmsg("mtp: the computer opened a session")
            .map_err(|e| Halt::Failed(io::Error::other(e)))?;
    }
    match reply.data {
        Some(Outgoing::Dataset(bytes)) => {
            port.send_data(cmd.code, cmd.transaction, &bytes, &mut stop)?
        }
        Some(Outgoing::File {
            file,
            offset,
            length,
        }) => port.send_file(cmd.code, cmd.transaction, &file, offset, length, &mut stop)?,
        None => {}
    }
    port.send_response(reply.code, cmd.transaction, &reply.params, &mut stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::{container, event};
    use crate::dataset;

    #[test]
    fn an_event_no_command_asked_for_carries_no_transaction() {
        let bytes = dataset::short(
            container::EVENT,
            event::STORE_ADDED,
            EVENT_TRANSACTION,
            &[0x0001_0001],
        );
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[8..12], &[0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn stopping_waits_only_as_long_as_it_is_given() {
        let (tell, done) = mpsc::channel::<u8>();
        // Nothing told: the wait ends at its bound, not with the thread.
        let started = std::time::Instant::now();
        assert_eq!(bounded(&done, Duration::from_millis(50)), None);
        assert!(started.elapsed() < Duration::from_secs(2));
        // Told in time: the telling comes back.
        tell.send(7).unwrap();
        assert_eq!(bounded(&done, Duration::from_secs(2)), Some(7));
        // The teller gone without telling is not a wait either.
        drop(tell);
        assert_eq!(bounded(&done, Duration::from_secs(2)), None);
    }
}

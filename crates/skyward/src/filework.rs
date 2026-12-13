//! Copying, moving, deleting and relabeling on a thread of its own, telling
//! the screen how far it has come.

use crate::relabel;
use anyhow::Result;
use skyward_files::{Cancelled, Clash, Ownership, Progress, Relabeling};
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The most often how far the work has come is told.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

pub enum Task {
    Copy { from: Vec<PathBuf>, into: PathBuf, clash: Clash, ownership: Ownership },
    Move { from: Vec<PathBuf>, into: PathBuf, clash: Clash, ownership: Ownership },
    Delete { paths: Vec<PathBuf> },
    /// Give the data partition's files the labels the rules in `rules`
    /// give them.
    Relabel {
        rules: Vec<PathBuf>,
    },
}

#[derive(Clone)]
pub enum End {
    /// Done; this many special files were left out on the way.
    Done(u64),
    /// Stopped as asked.
    Stopped,
    Failed(String),
}

#[derive(Clone)]
pub enum Event {
    Progress(Progress),
    Relabeling(Relabeling),
    Ended(End),
}

pub struct Worker {
    cancel: Arc<AtomicBool>,
    /// The screen lets it go once the work has ended.
    worker: skyward_sys::worker::Worker<Event>,
}

impl Worker {
    pub fn start(task: Task) -> Result<Worker> {
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let worker = skyward_sys::worker::Worker::start("files", move |tell| {
            let mut told = Instant::now() - PROGRESS_EVERY;
            let mut last = None;
            let skipped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
            let seen = skipped.clone();
            let mut report = |event: Event| {
                if let Event::Progress(p) = &event {
                    seen.store(p.skipped, Ordering::Relaxed);
                }
                if told.elapsed() >= PROGRESS_EVERY {
                    told = Instant::now();
                    tell.tell(event.clone());
                }
                last = Some(event);
            };
            let mut progress = |p: Progress| report(Event::Progress(p));
            // The log is told what work on files was asked and how it
            // ended: the page's word of a failure is gone with the page,
            // and a log pulled afterwards otherwise says nothing of it.
            let asked = match &task {
                Task::Copy { from, into, .. } => format!("copy {from:?} into {}", into.display()),
                Task::Move { from, into, .. } => format!("move {from:?} into {}", into.display()),
                Task::Delete { paths } => format!("delete {paths:?}"),
                Task::Relabel { rules } => format!("relabel by {rules:?}"),
            };
            let _ = skyward_sys::kmsg(&format!("files: {asked}"));
            let ended = match task {
                Task::Copy { from, into, clash, ownership } => skyward_files::copy(&from, &into, clash, ownership, &stop, &mut progress),
                Task::Move { from, into, clash, ownership } => {
                    skyward_files::move_into(&from, &into, clash, ownership, &stop, &mut progress)
                }
                Task::Delete { paths } => skyward_files::delete(&paths, &stop, &mut progress),
                Task::Relabel { rules } => relabel::run(&rules, &stop, &mut |r| report(Event::Relabeling(r))),
            };
            // Work that stops or fails shows how far it came in the end.
            if let Some(event) = last {
                tell.tell(event);
            }
            let skipped = skipped.load(Ordering::Relaxed);
            let end = match ended {
                Ok(()) => End::Done(skipped),
                Err(e) if e.is::<Cancelled>() => End::Stopped,
                Err(e) => End::Failed(format!("{e:#}")),
            };
            let _ = skyward_sys::kmsg(&match &end {
                End::Done(skipped) => format!("files: {asked}: done, {skipped} special files skipped"),
                End::Stopped => format!("files: {asked}: stopped"),
                End::Failed(why) => format!("files: {asked}: failed: {why}"),
            });
            tell.tell(Event::Ended(end));
        })?;
        Ok(Worker { cancel, worker })
    }

    /// Readable while events wait.
    pub fn fd(&self) -> RawFd {
        self.worker.fd()
    }

    /// The events since the last call.
    pub fn events(&self) -> Vec<Event> {
        self.worker.events()
    }

    /// Ask the work to stop; it does between two chunks of a file.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

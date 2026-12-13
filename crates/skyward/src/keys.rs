//! The phone's own programs that use the keys its secure world keeps.
//! Which they are and how each is started is read from the installed
//! system's own partitions, as its init and its service directories read
//! them, so no phone is told of them by hand, and a system that names them
//! otherwise after an update is followed as it is.

use anyhow::{Context, Result};
use skyward_config::Service;
use skyward_programs::naming::{self, Does};
use skyward_programs::phone::{self, PARTITIONS, Partition, Phone};
use skyward_programs::secure::{self, Driver, Step};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the partitions of an installed system say that the recovery acts
/// on.
pub struct Found {
    /// Every service of the newer kind the phone describes: what its own
    /// service directory takes from the programs that register them, and
    /// what the recovery's is told of, so that each of the phone's
    /// programs registers there all it registers on the phone.
    pub described: Vec<String>,
    /// What to do to use the phone's keys, in order, or why the partitions
    /// do not say.
    pub steps: Result<Vec<Step>>,
}

/// What the partitions of the slot's installed system say. Which build of
/// the hardware a partition describes the phone's init may name itself as
/// the phone starts; where it does and the build has no name yet, the
/// recovery names it first, as the phone's scripts have init name it, and
/// reads the partitions as the phone so named.
///
/// `libraries` is where the libraries the phone's partitions were built
/// against are opened, on a phone that carries them as a bundle of their
/// own: each of its programs is given the folder among its own.
pub fn found(slot: skyward_vab::Slot, libraries: Option<&Path>) -> Result<Found> {
    let mut phone = read(slot, libraries)?;
    let unnamed = naming::steps(&phone)?;
    if !unnamed.is_empty() {
        name(&unnamed)?;
        phone = read(slot, libraries)?;
    }
    // Say how many programs were read, and from which partition, so the
    // log shows at once whether the system's scripts were found: where
    // the system's count is none, its programs were never read, and the
    // steps that follow came from the binary alone.
    let mut counts = PARTITIONS
        .iter()
        .map(|name| (*name, 0usize))
        .collect::<Vec<_>>();
    let mut unknown = 0;
    for program in &phone.programs {
        match phone::partition_of(PARTITIONS.iter().copied(), &program.script) {
            Some((name, _)) => {
                if let Some((_, count)) = counts.iter_mut().find(|(n, _)| *n == name) {
                    *count += 1;
                }
            }
            None => unknown += 1,
        }
    }
    let mut said = format!("read {} programs:", phone.programs.len());
    for (name, count) in &counts {
        said.push_str(&format!(" {name} {count},"));
    }
    said.pop();
    if unknown > 0 {
        said.push_str(&format!(", {unknown} from no partition"));
    }
    skyward_sys::kmsg(&said)?;
    Ok(Found {
        described: phone.told_of(),
        steps: secure::steps(&phone),
    })
}

/// The phone as the partitions of the slot's installed system describe it,
/// read with the properties its init has as it reads them: the
/// bootloader's, with those the recovery has set beside them as the
/// phone's init sets them, and the installed build's. `libraries` is as
/// [`found`] takes it.
fn read(slot: skyward_vab::Slot, libraries: Option<&Path>) -> Result<Phone> {
    let properties = skyward_info::installed_props(slot)?;
    let mounted = skyward_vab::mounted_partitions(slot)?;
    let mut partitions = Vec::new();
    // A phone has only the partitions its own table names: one without a
    // system_ext or an odm partition has no scripts on them, and there is
    // nothing to read there. What the phone's key service needs is asked
    // for further down, where a system or a vendor partition missing
    // still says so.
    for name in PARTITIONS {
        let named = format!("{name}{}", slot.suffix());
        let Some(partition) = mounted.iter().find(|m| m.partition == named) else {
            continue;
        };
        partitions.push(Partition::mounted(name, &partition.mount_point));
    }
    Phone::read(partitions, properties, libraries)
}

/// Do what the phone's init does to name the builds its partitions
/// describe: run each program to its end, and set each property to its
/// value as the properties stand by then, the programs having set theirs.
/// Init goes on however a program ends, and a property whose value names
/// one nobody has set stays unset, as init leaves it.
fn name(does: &[Does]) -> Result<()> {
    for one in does {
        match one {
            Does::Run(program) => {
                let status = crate::services::once(program)?;
                skyward_sys::kmsg(&format!(
                    "ran {} {}, which ended: {status}",
                    program.service.path,
                    program.service.args.join(" ")
                ))?;
            }
            Does::Set { name, value } => match phone::expand(value, skyward_sys::prop) {
                Some(value) => {
                    skyward_sys::set_prop(name, &value)?;
                    skyward_sys::kmsg(&format!("{name} is {value}, as the phone's init sets it"))?;
                }
                None => skyward_sys::kmsg(&format!(
                    "{name} stays unset, as the phone's init leaves it: nothing has set what {value} names"
                ))?,
            },
        }
    }
    Ok(())
}

/// The programs among `steps`, as the recovery keeps them running.
pub fn programs(steps: &[Step]) -> Vec<Service> {
    secure::programs(steps)
        .into_iter()
        .map(|started| started.service.clone())
        .collect()
}

/// Whether the recovery serves the secure element service among `steps`.
pub fn serves_elements(steps: &[Step]) -> bool {
    steps.contains(&Step::ServeElements)
}

/// How long a driver may take to have its node made once its module is
/// loaded: it makes its device as it takes its chip up, and ueventd makes
/// the node once the kernel has told it of the device.
const NODE_MADE: Duration = Duration::from_secs(5);

/// Load the module of `driver` from the first of the `modules` folders
/// that has it, wait for the node it makes, and give the node the owner
/// and permissions the phone's own rules give it, which the secure
/// element's service opens it by.
fn drive(driver: &Driver, modules: &[PathBuf]) -> Result<()> {
    for path in skyward_modules::load(modules, &[driver.module.to_string()])? {
        skyward_sys::kmsg(&format!("loaded {}", path.display()))?;
    }
    skyward_sys::wait_file(Path::new(driver.node), NODE_MADE)
        .with_context(|| format!("wait for the node {} makes", driver.module))?;
    skyward_sys::ueventd::apply_to(driver.node)?;
    skyward_sys::kmsg(&format!(
        "{} is given the owner its phone describes",
        driver.node
    ))
}

/// How long the maker of the secure world's node may take to appear once
/// its program is started: it makes its device as it takes its secure
/// world up, and ueventd makes the node once the kernel has told it of the
/// device.
const TEE_NODE: Duration = Duration::from_secs(10);

/// How long the maker of the secure world must stay up without a break
/// before the key service is started against it: its copy keeps ending
/// for about a second at a time where it cannot stay up, so one that has
/// stayed up this long is past that.
const STEADY: Duration = Duration::from_secs(3);

/// How long the key service waits for its maker to steady before it
/// starts without it: the maker that never steadies is left to its own
/// words, and the key service starts against it as it did before.
const WAIT_STEADY: Duration = Duration::from_secs(20);

/// Give the device node `path` the owner the phone describes, and say
/// what it is: the maker of the secure world and the key service give up
/// being root, so a node left as the kernel made it (root, read and write
/// for its owner alone) cannot be opened by them. Where the phone names
/// no rule for the node, it is given to the system account, group read
/// and write, so the programs that run as system can open it. Only noted,
/// never fatal: a node that cannot be given an owner is left as the kernel
/// made it, and the log says so.
fn own_node(path: &str) {
    match skyward_sys::ueventd::apply_to(path) {
        Ok(()) => {
            let _ = skyward_sys::kmsg(&format!("{path} is given the owner its phone describes"));
        }
        Err(e) => {
            let known = skyward_sys::ueventd::accounts(&[]);
            let id = known.get("system").copied().unwrap_or(1000);
            let owned = (|| -> std::io::Result<()> {
                let node = std::ffi::CString::new(path).map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "a path that is not a name",
                    )
                })?;
                if unsafe { libc::chown(node.as_ptr(), id, id) } != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if unsafe { libc::chmod(node.as_ptr(), 0o660) } != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            })();
            match owned {
                Ok(()) => {
                    let _ = skyward_sys::kmsg(&format!(
                        "{path} is given to the system account, group read and write: no rule of the phone names it ({e:#})"
                    ));
                }
                Err(io) => {
                    let _ = skyward_sys::kmsg(&format!(
                        "{path} keeps the owner the kernel gave it: no rule of the phone names it ({e:#}), and giving it to the system account failed ({io})"
                    ));
                }
            }
        }
    }
    // Say what the node is now, so the log shows whether the key service
    // can open it.
    match std::fs::metadata(path) {
        Ok(meta) => {
            use std::os::unix::fs::MetadataExt;
            let _ = skyward_sys::kmsg(&format!(
                "{path} is {:o}, {}:{}",
                meta.mode() & 0o7777,
                meta.uid(),
                meta.gid()
            ));
        }
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!("{path} is not there ({e})"));
        }
    }
}

/// Say what the registry the maker of the secure world keeps its trusted
/// applications in holds, and what its folders are: the key service opens
/// its trusted application from that registry, so where the trusted
/// application is not there, no session opens and every call is refused.
/// Only noted, never fatal: a registry that cannot be read says so, and
/// the key service starts without it.
fn list_registry(registry: &str) {
    // Say what the folders are first: a registry the maker cannot read
    // holds its trusted applications from no one.
    for folder in [
        registry,
        Path::new(registry)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("/"),
    ] {
        match std::fs::metadata(folder) {
            Ok(meta) => {
                use std::os::unix::fs::MetadataExt;
                let _ = skyward_sys::kmsg(&format!(
                    "{folder} is {:o}, {}:{}",
                    meta.mode() & 0o7777,
                    meta.uid(),
                    meta.gid()
                ));
            }
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!("{folder} is not there ({e})"));
            }
        }
    }
    // Then what it holds, names and sizes, so the log shows which trusted
    // applications are there to be opened.
    match std::fs::read_dir(registry) {
        Ok(entries) => {
            let mut held: Vec<(String, u64)> = entries
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    entry.metadata().ok().map(|meta| (name, meta.len()))
                })
                .collect();
            held.sort();
            held.truncate(64);
            if held.is_empty() {
                let _ = skyward_sys::kmsg(&format!("{registry} holds nothing"));
            } else {
                for chunk in held.chunks(8) {
                    let names: Vec<String> = chunk
                        .iter()
                        .map(|(name, size)| format!("{name} ({size})"))
                        .collect();
                    let _ = skyward_sys::kmsg(&format!("{registry} holds: {}", names.join(", ")));
                }
            }
        }
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!("{registry} is not read ({e})"));
        }
    }
}

/// How long the key service is given to finish opening its trusted
/// application before its own words are read: it tries again and again,
/// and words written while it still tries say nothing settled.
const WORDS_WAIT: Duration = Duration::from_secs(3);

/// How long reading the phone's own log may take: the reader dumps what
/// the log holds and leaves, and one that never leaves is ended.
const WORDS_TIMEOUT: Duration = Duration::from_secs(10);

/// The reader of the phone's own log, which keeps what its programs log.
const LOGCAT: &str = "/system/bin/logcat";

/// Hear what the key service and its maker say of themselves, from the
/// phone's own log, which the recovery's first program keeps: where the
/// key service cannot open its trusted application, its own words say so
/// ("Failed to open session to Keymaster TA."), and the maker's say why
/// it would not load it. Only noted, never fatal: a log that cannot be
/// read says so, and the key service starts without it.
fn hear_words() {
    // Let the key service finish trying to open its trusted application:
    // words written while it still tries say nothing settled.
    std::thread::sleep(WORDS_WAIT);
    let file = format!("{}/logcat.txt", skyward_sys::RUN);
    let dumped = (|| -> Result<()> {
        if let Some(run) = Path::new(&file).parent() {
            std::fs::create_dir_all(run)?;
        }
        let mut child = std::process::Command::new(LOGCAT)
            .args(["-b", "all", "-d", "-v", "time", "-f", &file])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| format!("run {LOGCAT}"))?;
        let status = skyward_sys::wait::child(&mut child, WORDS_TIMEOUT)
            .with_context(|| format!("read the phone's log with {LOGCAT}"))?;
        if !status.success() {
            anyhow::bail!("{LOGCAT} ended {status}");
        }
        Ok(())
    })();
    if let Err(e) = dumped {
        let _ = skyward_sys::kmsg(&format!("the phone's own words were not read: {e:#}"));
        return;
    }
    let words = match std::fs::read_to_string(&file) {
        Ok(words) => words,
        Err(e) => {
            let _ = skyward_sys::kmsg(&format!(
                "the phone's own words were not read: {file} is not read ({e})"
            ));
            return;
        }
    };
    let said = secure::words_of(&words);
    if said.is_empty() {
        let _ = skyward_sys::kmsg("the phone's log holds no words of the key service or its maker");
        return;
    }
    for line in said {
        let _ = skyward_sys::kmsg(&format!("the phone's own words: {line}"));
    }
}

/// How long after the phone's keys have started the later words are
/// heard: the key service opens its trusted application only when a call
/// first reaches it, which is after the keys have started — when the
/// recovery asks it to unwrap a key, a dozen seconds after the start.
/// A reader that runs with the start hears only the start; one that
/// waits hears the opening, and whether the parcel the key service
/// reads is one it cannot read.
const LATER_WAIT: Duration = Duration::from_secs(15);

/// Hear what the key service and its maker say of themselves later, once
/// a call has first reached the key service: the first ask to unwrap a
/// key is when the key service opens its trusted application, and its
/// own words then say whether the opening failed ("Failed to open
/// session to Keymaster TA.") and what the opening returned, and the
/// maker's say why it would not load it. Only noted, never fatal: a log
/// that cannot be read says so, and the key service starts without it.
/// The hearing runs on its own thread, so the keys start without
/// waiting for it, and it says its words under "the phone's later
/// words", beside the first hearing's "the phone's own words".
fn hear_later_words() {
    std::thread::spawn(|| {
        // Let a call first reach the key service: words written before
        // one does say nothing of the opening.
        std::thread::sleep(LATER_WAIT);
        let file = format!("{}/logcat-late.txt", skyward_sys::RUN);
        let dumped = (|| -> Result<()> {
            if let Some(run) = Path::new(&file).parent() {
                std::fs::create_dir_all(run)?;
            }
            let mut child = std::process::Command::new(LOGCAT)
                .args(["-b", "all", "-d", "-v", "time", "-f", &file])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .with_context(|| format!("run {LOGCAT}"))?;
            let status = skyward_sys::wait::child(&mut child, WORDS_TIMEOUT)
                .with_context(|| format!("read the phone's log with {LOGCAT}"))?;
            if !status.success() {
                anyhow::bail!("{LOGCAT} ended {status}");
            }
            Ok(())
        })();
        if let Err(e) = dumped {
            let _ = skyward_sys::kmsg(&format!("the phone's later words were not read: {e:#}"));
            return;
        }
        let words = match std::fs::read_to_string(&file) {
            Ok(words) => words,
            Err(e) => {
                let _ = skyward_sys::kmsg(&format!(
                    "the phone's later words were not read: {file} is not read ({e})"
                ));
                return;
            }
        };
        let said = secure::words_of(&words);
        if said.is_empty() {
            let _ = skyward_sys::kmsg(
                "the phone's log holds no later words of the key service or its maker",
            );
            return;
        }
        for line in said {
            let _ = skyward_sys::kmsg(&format!("the phone's later words: {line}"));
        }
    });
}

/// Do `steps` in order: start each program and wait until it is ready,
/// load the driver of the chip a secure element is in where one stands
/// among them, from the `modules` folders, and serve the secure element
/// service where it stands among them, which is after the secure elements'
/// own services have registered and before the weaver that reaches its
/// secure element through it starts. Each program names every folder its
/// libraries are looked for in.
///
/// A step that does not go through is logged and the ones after it are
/// still done: each starts a program or loads a driver of its own, and one
/// that will not come up leaves the rest no worse. The first failure is
/// answered at the end, where whoever brought the phone up logs it; the
/// programs that did start keep being supervised all the while.
pub fn start(steps: &[Step], modules: &[PathBuf]) -> Result<()> {
    // Say which step is starting, as it starts: where a step never comes
    // back, the log names the one it was on, and the next run can say why
    // that one did not.
    let described = describe(steps);
    let mut failed: Option<anyhow::Error> = None;
    for (index, step) in steps.iter().enumerate() {
        let first = described[index].lines().next().unwrap_or("");
        skyward_sys::kmsg(&format!(
            "for the phone's keys: starting step {} of {}: {first}",
            index + 1,
            steps.len()
        ))?;
        let outcome = match step {
            Step::Start(program) => {
                // Make the registry the maker of the secure world keeps its
                // state in, where it names one: the copy started anew after
                // persist is mounted needs the path to exist on the real
                // persist. A failure is only noted, never fatal.
                if let Some(registry) = secure::registry_of(&program.service.args)
                    && let Err(e) = std::fs::create_dir_all(registry)
                {
                    skyward_sys::kmsg(&format!(
                        "{registry} is not made: {e:#}; the maker of the secure world starts without it"
                    ))?;
                }
                crate::services::start(std::slice::from_ref(program.as_ref()), None)
            }
            Step::Drive(driver) => drive(driver, modules),
            Step::ServeElements => skyward_omapi::start().and_then(|readers| {
                skyward_sys::kmsg(&format!(
                    "{} is served, with a reader for each of {} secure elements: {}",
                    skyward_omapi::SERVICE,
                    readers.len(),
                    readers.join(", ")
                ))
            }),
            Step::PatchLevel => {
                let patch = skyward_crypto::patchlevel::run();
                skyward_sys::kmsg(&format!(
                    "the installed system was built at patch level {patch}, and the key service is told of it"
                ))?;
                Ok(())
            }
            Step::WaitFile { path } => {
                skyward_sys::wait_file(Path::new(path), TEE_NODE)
                    .with_context(|| format!("wait for {path}"))?;
                skyward_sys::kmsg(&format!("{path} is there"))?;
                own_node(path);
                Ok(())
            }
            Step::OwnNode { path } => {
                // A node that never appears is only noted, never fatal:
                // the key service starts without it, and the log says the
                // node was not there.
                match skyward_sys::wait_file(Path::new(path), TEE_NODE) {
                    Ok(()) => {
                        skyward_sys::kmsg(&format!("{path} is there"))?;
                        own_node(path);
                    }
                    Err(e) => {
                        skyward_sys::kmsg(&format!(
                            "{path} did not appear in {} seconds ({e:#}); the key service starts without it",
                            TEE_NODE.as_secs()
                        ))?;
                    }
                }
                Ok(())
            }
            Step::WaitSteady { path } => {
                match skyward_sys::wait::steady(
                    || crate::services::running(path),
                    STEADY,
                    WAIT_STEADY,
                ) {
                    Some(pid) => skyward_sys::kmsg(&format!("{path} is steady, pid {pid}"))?,
                    None => skyward_sys::kmsg(&format!(
                        "{path} did not steady in {} seconds; the key service starts without it",
                        WAIT_STEADY.as_secs()
                    ))?,
                }
                Ok(())
            }
        };
        if let Err(e) = outcome {
            let _ = skyward_sys::kmsg(&format!(
                "a step of the phone's keys did not go through: {e:#}"
            ));
            if failed.is_none() {
                failed = Some(e);
            }
        }
    }
    // Say what the maker of the secure world and the key service are
    // doing now that they are started: a maker that is up but not
    // serving, and a key service that is up but not answering, look the
    // same from the outside, and only what they wait in tells them apart.
    for step in steps {
        if let Step::Start(program) = step {
            let path = program.service.path.as_str();
            if path.ends_with("mcDriverDaemon") || path.contains("keymaster") {
                match crate::services::state_of(path) {
                    Some(state) => skyward_sys::kmsg(&format!("{path}: {state}"))?,
                    None => skyward_sys::kmsg(&format!("{path} is not running"))?,
                }
            }
            if path.ends_with("mcDriverDaemon") {
                if let Some(registry) = secure::registry_of(&program.service.args) {
                    list_registry(registry);
                }
                // Say what the maker's own folder holds too: the maker is
                // started with the trusted applications it is to load
                // named from that folder, and where one is not there the
                // maker says so on its own log — but the log only names
                // the ones it tries, and the ones it never tries are
                // silent. The folder's own list says which are there.
                list_registry("/vendor/app/mcRegistry");
            }
        }
    }
    // Hear what the key service and its maker say of themselves, so the
    // log names why the key service answers none of its calls where it
    // does not.
    hear_words();
    // Hear them again later, once a call has first reached the key
    // service: the opening of its trusted application is only then
    // attempted, and only then heard.
    hear_later_words();
    match failed {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// What `steps` are, a line each, as the `keys` command prints them.
pub fn describe(steps: &[Step]) -> Vec<String> {
    let mut lines = Vec::new();
    for step in steps {
        let program = match step {
            Step::Start(program) => program,
            Step::Drive(driver) => {
                lines.push(format!(
                    "load {}, which makes {}",
                    driver.module, driver.node
                ));
                continue;
            }
            Step::ServeElements => {
                lines.push(format!("serve {}", skyward_omapi::SERVICE));
                continue;
            }
            Step::PatchLevel => {
                lines.push("read the installed system's security patch level, and set it where the key service reads it".to_string());
                continue;
            }
            Step::WaitFile { path } => {
                lines.push(format!("wait for {path}"));
                continue;
            }
            Step::OwnNode { path } => {
                lines.push(format!("give {path} the owner its phone describes"));
                continue;
            }
            Step::WaitSteady { path } => {
                lines.push(format!("wait for {path} to steady"));
                continue;
            }
        };
        let s = &program.service;
        let mut line = format!("start {}", s.path);
        for word in &s.args {
            line.push_str(&format!(" {word}"));
        }
        line.push_str(&format!(
            "\n  as {} in {}",
            s.user.as_deref().unwrap_or("root"),
            if s.groups.is_empty() {
                "root".to_string()
            } else {
                s.groups.join(" ")
            }
        ));
        if !s.capabilities.is_empty() {
            line.push_str(&format!(", keeping {}", s.capabilities.join(" ")));
        }
        for socket in &program.sockets {
            let owner = format!(
                "{}:{}",
                socket.user.as_deref().unwrap_or("root"),
                socket.group.as_deref().unwrap_or("root")
            );
            line.push_str(&format!(
                "\n  with the socket {} ({:?}, {:o}, {owner})",
                socket.name, socket.kind, socket.mode
            ));
        }
        for (name, value) in &program.environment {
            line.push_str(&format!("\n  with {name}={value}"));
        }
        for ready in s
            .ready_property
            .iter()
            .chain(&s.ready_service)
            .chain(&s.ready_hardware_service)
        {
            line.push_str(&format!("\n  ready with {ready}"));
        }
        for name in &s.registers {
            line.push_str(&format!("\n  registering {name} as well"));
        }
        if program.anew {
            line.push_str("\n  started anew where an earlier recovery service left it running");
        }
        lines.push(line);
    }
    lines
}

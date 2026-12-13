//! The programs a recovery starts to use the keys the phone keeps in its
//! secure world, found in what the phone's own partitions say: which
//! program serves each service the recovery asks, and how the phone's init
//! starts it.

use crate::description::{Described, Kind};
use crate::phone::{Happens, Phone};
use crate::script::{Program, Socket};
use anyhow::{Context, Result, bail, ensure};
use skyward_config::Service;
use std::path::Path;

/// The key service, and the packages whose services it serves besides: it
/// is one program behind them all.
const KEYS: &str = "android.hardware.security.keymint.IKeyMintDevice/default";
const KEY_PACKAGES: [&str; 3] = [
    "android.hardware.security.keymint",
    "android.hardware.security.secureclock",
    "android.hardware.security.sharedsecret",
];

/// The credential service and the boot control, each by its package and
/// its interface; a phone has either as a service of the newer kind or of
/// the older.
const CREDENTIALS: (&str, &str) = ("android.hardware.gatekeeper", "IGatekeeper");
const BOOT: (&str, &str) = ("android.hardware.boot", "IBootControl");

/// The key service of the older kind, by its package and its interface.
const HIDL_KEYS: (&str, &str) = ("android.hardware.keymaster", "IKeymasterDevice");

/// The weaver, on phones that keep a part of each user's secret in a
/// secure element.
const WEAVER: &str = "android.hardware.weaver.IWeaver/default";

/// The programs a phone with a key service of the older kind starts for
/// its secure world: the maker of the secure world's driver, and the node
/// it makes; the program that waits for the key service once it is
/// started, which a recovery's own wait for the service already covers
/// where it is not among the programs the phone's partitions describe; and
/// the guardian angle, which the phone starts beside them and whose part
/// in the keys is not known — the keys are used without it where it is not
/// described.
const MOBICORE: &str = "mcDriverDaemon";
const MOBICORE_NODE: &str = "/dev/mobicore";
/// The node the key service reaches the secure world through, as the
/// maker of the secure world makes it once its secure world is up.
const MOBICORE_USER_NODE: &str = "/dev/mobicore-user";
/// Where the maker of the secure world runs from: the program the key
/// service is waited on through is this path, and it is the one whose
/// staying up the key service is waited on through.
const MOBICORE_PATH: &str = "/vendor/bin/mcDriverDaemon";
const WAIT_FOR_KEYMASTER: &str = "wait_for_keymaster";
const GUARDIANANGLE: &str = "guardianangle";

/// The service of one secure element, by its package and its interface,
/// and what the ones built into the phone are named after, as opposed to
/// the SIM cards'.
const ELEMENT: (&str, &str) = ("android.hardware.secure_element", "ISecureElement");
const EMBEDDED: &str = "eSE";

/// Android's secure element service, which in the system an app serves and
/// in a recovery the recovery does.
const ELEMENT_SERVICE: &str = "android.se.omapi.ISecureElementService/default";

/// Which of a service the recovery asks: the one every phone has.
const INSTANCE: &str = "default";

/// What a weaver reaches its secure element through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Through {
    /// Android's secure element service.
    ElementService,
    /// A service of the secure element's maker's own, by its interface.
    Own(&'static str),
}

/// The driver of the chip a secure element is in: the kernel module it is,
/// which the phone loads as it boots and a recovery leaves out, and the
/// device node it makes, which the secure element's own service opens as
/// the account the phone's rules for its nodes give it to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Driver {
    pub module: &'static str,
    pub node: &'static str,
}

/// The driver of NXP's NFC controller, which NXP's secure element is in.
const NXP_CONTROLLER: Driver = Driver {
    module: "nxp-nci",
    node: "/dev/nq-nci",
};

/// The driver of STMicroelectronics' and Thales' secure element: the chip
/// sits behind a switch the driver drives, and the node it makes is the one
/// the secure element's service opens. Without it the service connects to
/// no chip, and its `init` is refused with an IO error however plainly the
/// service itself registered.
const ST54: Driver = Driver {
    module: "stm_st54se_gpio",
    node: "/dev/st54spi_gpio",
};

/// The makes of weaver, each by what the name of its program ends in, the
/// longer endings first, with the driver its secure element takes where a
/// recovery has to load one: Thales' and NXP's go through Android's secure
/// element service, and Goodix's, whose program is named after no maker,
/// through Goodix's own.
const WEAVERS: [(&str, Through, Option<Driver>); 3] = [
    (".thales", Through::ElementService, Some(ST54)),
    (".nxp-qti", Through::ElementService, Some(NXP_CONTROLLER)),
    (
        "weaver-service",
        Through::Own("vendor.goodix.hardware.secure_element_aidl.IGdxEse"),
        None,
    ),
];

/// Qualcomm's programs between Android and the secure world, by the names
/// of their files: the one that registers the listeners the secure world
/// calls back through, with the property it sets once they are registered,
/// and the ones the secure world's apps are opened through.
const LISTENERS: &str = "qseecomd";
const LISTENERS_READY: &str = "vendor.sys.listeners.registered";
const OPENERS: [&str; 2] = ["ssgtzd", "hlosminkdaemon"];

/// The directory for hardware services of the older kind, by the name init
/// knows it under, and the property it sets once it takes calls.
const HARDWARE_DIRECTORY: &str = "hwservicemanager";
const HARDWARE_DIRECTORY_READY: &str = "hwservicemanager.ready";

/// The folders a program's libraries are looked for in, by the partition
/// the program is on: the recovery's own come before the vendor
/// partition's, which carries its own copies of the lowest of them, and a
/// program loading those would not be understood by the recovery's service
/// directory; with the vendor partition's comes its folder of hardware
/// libraries, where Android has a program on either partition look too.
/// The directory for hardware services is the installed system's own
/// program and runs on its libraries alone.
const VENDOR_LIBRARIES: [&str; 3] = ["/system/lib64", "/vendor/lib64", "/vendor/lib64/hw"];
const ODM_LIBRARIES: [&str; 4] = [
    "/system/lib64",
    "/vendor/lib64",
    "/vendor/lib64/hw",
    "/odm/lib64",
];
const SYSTEM_LIBRARIES: [&str; 3] = [
    "/mnt/system/system/lib64/bootstrap",
    "/mnt/system/system/lib64",
    "/mnt/system_ext/lib64",
];

/// The installed system's folders, where a program on the vendor or the
/// odm partition finds the few libraries it asks for that none of its own
/// folders has: the ones Android lets such a program share with the
/// system, which a recovery may not carry.
const SHARED_LIBRARIES: [&str; 2] = [
    "/mnt/system/system/lib64",
    "/mnt/system/system/lib64/bootstrap",
];

/// The folders the program a script names `path` finds its libraries in,
/// in the order they are looked in: those of its partition, then `bundle`,
/// where a recovery has opened the libraries the phone's partitions were
/// built against, then, for a program on the vendor or the odm partition,
/// the installed system's. The bundle comes before those: the installed
/// system carries libraries under the names of the bundle's, built for its
/// own programs.
pub(crate) fn libraries_of(path: &str, bundle: Option<&Path>) -> Vec<String> {
    let (own, shared): (&[&str], &[&str]) = match path.split('/').nth(1) {
        Some("vendor") => (&VENDOR_LIBRARIES, &SHARED_LIBRARIES),
        Some("odm") => (&ODM_LIBRARIES, &SHARED_LIBRARIES),
        _ => (&SYSTEM_LIBRARIES, &[]),
    };
    let bundle = bundle.map(|dir| dir.to_string_lossy().into_owned());
    own.iter()
        .map(|l| l.to_string())
        .chain(bundle)
        .chain(shared.iter().map(|l| l.to_string()))
        .collect()
}

/// A program to start, with what init gives it that a recovery has to
/// give it too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub service: Service,
    pub sockets: Vec<Socket>,
    pub environment: Vec<(String, String)>,
    /// It holds on to a service the recovery serves itself, which goes
    /// when the recovery's own program ends: one an earlier run of the
    /// recovery left running is ended and started anew — as is one init
    /// started before the partitions it needs were mounted.
    pub anew: bool,
    /// The name the phone's init knows it by, where its script names
    /// one: stopping the copy init started takes that name, and init
    /// does not always say which process is its service.
    pub init_name: Option<String>,
}

impl From<Service> for Started {
    /// A program init gives nothing besides what `service` says.
    fn from(service: Service) -> Started {
        Started {
            service,
            sockets: Vec::new(),
            environment: Vec::new(),
            anew: false,
            init_name: None,
        }
    }
}

/// One thing to do, in the order they are done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Start a program of the phone's and wait until it is ready.
    Start(Box<Started>),
    /// Load the driver of the chip a secure element is in, and give the
    /// node it makes to whom the phone's own rules give it.
    Drive(Driver),
    /// Serve Android's secure element service, with a reader for each
    /// secure element whose own service has registered by then.
    ServeElements,
    /// Read the installed system's security patch level, and set it where
    /// the key service reads it. The key service binds the keys it unwraps
    /// to the level the system was built at, so this is done before the key
    /// service is started, on a phone whose key service is of the older
    /// kind.
    PatchLevel,
    /// Wait for the node `path` to appear, which a program already started
    /// makes once it is up.
    WaitFile { path: &'static str },
    /// Wait for the device node `path` to appear, give it the owner the
    /// phone describes (or, where the phone names none, the system
    /// account, group read and write), and say what it is. A node that
    /// never appears is only noted, never fatal: the key service starts
    /// without it, and the log says the node was not there. The maker of
    /// the secure world makes its user node only once its secure world is
    /// up, later than its own node, and the key service reaches the secure
    /// world through that user node as system — so a user node left as the
    /// kernel made it cannot be opened by it.
    OwnNode { path: &'static str },
    /// Wait for the program at `path` to stay up without a break: one that
    /// keeps ending and starting again is not one to build on, and the key
    /// service is started only once the maker of the secure world has
    /// stayed up, so that it opens its trusted application against a
    /// secure world that is there.
    WaitSteady { path: &'static str },
}

/// What a program is ready with.
enum Ready {
    Nothing,
    Property(&'static str),
    Service(String),
    HardwareService(String),
}

/// What to do, in order: start the listeners and the openers of the secure
/// world, the key service, the directory for hardware services where the
/// phone has services of the older kind, and the credential service; on a
/// phone with a weaver, load the driver its secure element takes, start
/// what the weaver reaches its secure element through, serving Android's
/// secure element service where that is what it goes through, and the
/// weaver; and start the boot control.
///
/// On a phone whose key service is of the older kind, the patch level is
/// read first, then the maker of the secure world is started and its node
/// waited for, then the key service, and the program that waits for the
/// key service and the guardian angle where the phone's partitions describe
/// them. The key service waited for is the one the phone describes, which
/// is the instance its own key store reaches for; the key service itself is
/// reached by trying the maker's instance first, then that one.
pub fn steps(phone: &Phone) -> Result<Vec<Step>> {
    let mut out = Vec::new();
    let start = |out: &mut Vec<Step>, started: Started| out.push(Step::Start(Box::new(started)));
    if let Some(listeners) = named(phone, LISTENERS)? {
        start(
            &mut out,
            started(
                phone,
                listeners,
                Ready::Property(LISTENERS_READY),
                Vec::new(),
            ),
        );
    }
    for opener in OPENERS {
        if let Some(program) = named(phone, opener)? {
            start(
                &mut out,
                started(phone, program, Ready::Nothing, Vec::new()),
            );
        }
    }

    if described(phone, Kind::Aidl, KEYS).is_some() {
        let keys = behind(phone, "the key service", KEYS, |file| {
            file.contains("keymint") && !file.contains("strongbox")
        })?;
        let with_keys =
            |d: &Described| d.instance == INSTANCE && KEY_PACKAGES.contains(&d.package.as_str());
        start(
            &mut out,
            started(
                phone,
                keys,
                Ready::Service(KEYS.into()),
                besides(phone, keys, KEYS, with_keys),
            ),
        );
    } else if let Some((keys_name, _)) = offered(phone, HIDL_KEYS) {
        out.push(Step::PatchLevel);
        if let Some(mobicore) = named(phone, MOBICORE)? {
            // Init starts the maker of the secure world before persist is
            // mounted, with its registry pointing at an empty directory on
            // the ramdisk; persist is mounted under it only later. So the
            // copy init started is ended and started anew once persist is
            // mounted, with the registry on the real persist.
            let mut started_mobicore = started(phone, mobicore, Ready::Nothing, Vec::new());
            started_mobicore.anew = true;
            started_mobicore.init_name = Some(mobicore.name.clone());
            // Its own words are kept, under the recovery's run directory:
            // where it ends, its exit status says nothing, and only its
            // own words say why it would not stay up.
            started_mobicore.service.log = Some("mcDriverDaemon.log".to_string());
            start(&mut out, started_mobicore);
        }
        out.push(Step::WaitFile {
            path: MOBICORE_NODE,
        });
        // The key service reaches the secure world through the maker's
        // user node, which the maker makes only once its secure world is
        // up — later than its own node, and after the recovery's own
        // giving of owners has already run. So the user node is waited
        // for here and given its owner now, before the key service is
        // started against it.
        out.push(Step::OwnNode {
            path: MOBICORE_USER_NODE,
        });
        // The key service opens its trusted application once, as it
        // starts, against the secure world as it then is. Init starts
        // it at boot, while its maker keeps ending, so the copy init
        // started answers none of its calls ever after, though its
        // maker stays up at last — waiting for the maker to steady
        // does not help it, since it is already running. So it is
        // ended and started anew here, once its maker has stayed up
        // without a break, and the new copy opens its trusted
        // application against the maker as it now is.
        out.push(Step::WaitSteady {
            path: MOBICORE_PATH,
        });
        let keys = behind(phone, "the key service", &keys_name, |file| {
            file.contains("keymaster") && file.contains("trustonic")
        })?;
        let registers = besides(phone, keys, &keys_name, |_| false);
        let mut started_keys = started(phone, keys, Ready::HardwareService(keys_name), registers);
        started_keys.anew = true;
        started_keys.init_name = Some(keys.name.clone());
        start(&mut out, started_keys);
    } else {
        bail!(
            "the phone describes no key service: neither {KEYS} nor a keymaster of the older kind"
        );
    }

    let (credentials, credentials_kind) =
        offered(phone, CREDENTIALS).context("the phone describes no credential service")?;
    // The boot control only marks slots bootable or successful, and a phone
    // that describes none of it has no slots to mark: a non-A/B phone whose
    // bootloader keeps no slot state starts without it.
    let boot = offered(phone, BOOT);
    let boot_kind = boot.as_ref().map(|(_, kind)| *kind);
    if credentials_kind == Kind::Hidl || boot_kind == Some(Kind::Hidl) {
        let directory = phone
            .programs
            .iter()
            .find(|p| p.name == HARDWARE_DIRECTORY && phone.carries(p))
            .cloned()
            .or_else(|| hardware_directory(phone))
            .context("the phone has hardware services of the older kind, and no directory for them among the programs its scripts name")?;
        start(
            &mut out,
            started(
                phone,
                &directory,
                Ready::Property(HARDWARE_DIRECTORY_READY),
                Vec::new(),
            ),
        );
    }
    let ready = |name: String, kind: Kind| match kind {
        Kind::Aidl => Ready::Service(name),
        Kind::Hidl => Ready::HardwareService(name),
    };
    let alone = |_: &Described| false;
    // The phone may run two programs for the credential service — the
    // hardware service and the legacy daemon — and the matcher alone
    // cannot say which the phone means where both run, so the preference
    // is made here, before the match: the hardware service is the one
    // the phone describes, and the stock recovery's own init starts it.
    // A phone with no hardware service has only the daemon, and starts
    // that.
    let hidl = phone
        .programs
        .iter()
        .any(|p| file_name(p).starts_with("android.hardware.gatekeeper"));
    let program = if hidl {
        behind(phone, "the credential service", &credentials, |file| {
            file.starts_with("android.hardware.gatekeeper")
        })?
    } else {
        behind(phone, "the credential service", &credentials, |file| {
            file == "gatekeeperd"
        })?
    };
    let registers = besides(phone, program, &credentials, alone);
    start(
        &mut out,
        started(
            phone,
            program,
            ready(credentials, credentials_kind),
            registers,
        ),
    );

    // On a phone whose key service is of the older kind, the key service is
    // waited for once it and the credential service are started, and the
    // guardian angle is started with them. Neither is described on a phone
    // whose key service is of the newer kind, and neither is missed where
    // the phone's partitions do not describe them: the wait for the key
    // service is already done by starting it, and the guardian angle's part
    // in the keys is not known.
    if let Some(wait) = named(phone, WAIT_FOR_KEYMASTER)? {
        let mut waited = started(phone, wait, Ready::Nothing, Vec::new());
        waited.service.oneshot = true;
        // The system's own wait for the key service aborts where the key
        // service does not answer — on this phone it ends with SIGABRT a
        // tenth of a second in, though the key service is registered —
        // and its abort must not fail the whole key setup: the services
        // are already started, the key service's readiness is already
        // waited for by starting it, and the decrypt flow reports the
        // key service's own failure. Let it go.
        waited.service.optional = true;
        start(&mut out, waited);
    }
    if let Some(angle) = named(phone, GUARDIANANGLE)? {
        start(&mut out, started(phone, angle, Ready::Nothing, Vec::new()));
    }

    if described(phone, Kind::Aidl, WEAVER).is_some() {
        out.extend(weaver(phone)?);
    }

    // A phone that describes no boot control has no slots for it to mark,
    // and starts without it; one that does starts it as before.
    if let Some((boot, boot_kind)) = boot {
        let program = behind(phone, "the boot control", &boot, |file| {
            file.starts_with(BOOT.0)
        })?;
        let registers = besides(phone, program, &boot, alone);
        start(
            &mut out,
            started(phone, program, ready(boot, boot_kind), registers),
        );
    }
    Ok(out)
}

/// The description that tells of the service `name`, where it is the one
/// of `program` alone: a description named as the program's script is
/// tells of what that program registers and of nothing else. One named
/// otherwise may tell of what several programs register, as the one a
/// whole partition shares does, or one that tells of an NFC chip's service
/// and of the secure element's in the chip.
fn own_description<'a>(phone: &'a Phone, program: &Program, name: &str) -> Option<&'a str> {
    let told = described(phone, Kind::Aidl, name)?;
    (!program.script.is_empty() && stem(&program.script) == stem(&told.file))
        .then_some(told.file.as_str())
}

/// What `program`, ready with the service `name`, registers besides it,
/// which the service directory takes only when it is told of them too:
/// every other service of the newer kind its own description tells of, and
/// whichever of all the phone describes `also` takes.
fn besides(
    phone: &Phone,
    program: &Program,
    name: &str,
    also: impl Fn(&Described) -> bool,
) -> Vec<String> {
    let own = own_description(phone, program, name);
    let mut out = Vec::new();
    for service in phone
        .services
        .iter()
        .filter(|s| s.described.kind == Kind::Aidl)
    {
        let other = service.described.name();
        if (own == Some(service.file.as_str()) || also(&service.described))
            && other != name
            && !out.contains(&other)
        {
            out.push(other);
        }
    }
    out
}

/// The programs among `steps`, in order.
pub fn programs(steps: &[Step]) -> Vec<&Started> {
    steps
        .iter()
        .filter_map(|step| match step {
            Step::Start(started) => Some(started.as_ref()),
            Step::Drive(_)
            | Step::ServeElements
            | Step::PatchLevel
            | Step::WaitFile { .. }
            | Step::OwnNode { .. }
            | Step::WaitSteady { .. } => None,
        })
        .collect()
}

/// The registry the maker of the secure world keeps its state in, where
/// the program names one after `--P1`: init starts the maker before
/// persist is mounted, so the path does not exist on the real persist yet,
/// and the copy started anew after the mount needs it there.
pub fn registry_of(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find(|w| w[0] == "--P1")
        .map(|w| w[1].as_str())
}

/// What the key service's and its maker's own words are worth hearing
/// for: the log lines that name them. The parcel the key service reads
/// is heard too: where it cannot be read, the reader of parcels says so
/// under its own name, and the opening of a session is heard under its
/// own name, so neither is lost among the rest of the log.
const WORDS_MATCH: [&str; 7] = [
    "keymaster",
    "mobicore",
    "trustonic",
    "mcdriver",
    "mcclient",
    "hw-parcel",
    "opensession",
];

/// How many of the phone's own words are said, at most: the log holds
/// much else besides, and only the latest of what names the key service
/// and its maker matters.
const WORDS_SAID: usize = 20;

/// The lines of the phone's own log that name the key service and its
/// maker, the latest ones, at most how many are said.
pub fn words_of(words: &str) -> Vec<&str> {
    let said: Vec<&str> = words
        .lines()
        .filter(|line| {
            let lower = line.to_lowercase();
            WORDS_MATCH.iter().any(|want| lower.contains(want))
        })
        .collect();
    said[said.len().saturating_sub(WORDS_SAID)..].to_vec()
}

/// What starting the weaver takes: the driver of the chip its secure
/// element is in, what it reaches the secure element through, and then the
/// weaver itself.
fn weaver(phone: &Phone) -> Result<Vec<Step>> {
    let mut out = Vec::new();
    let program = behind(phone, "the weaver", WEAVER, |file| {
        file.contains("weaver-service")
    })?;
    let file = file_name(program);
    let (_, through, driver) = WEAVERS
        .iter()
        .find(|(ending, ..)| file.ends_with(ending))
        .with_context(|| {
            format!(
                "{} is a weaver of a make the recovery does not know",
                program.path
            )
        })?;
    out.extend(driver.map(Step::Drive));
    match through {
        Through::Own(interface) => {
            let own = phone
                .services
                .iter()
                .find(|s| {
                    s.described.kind == Kind::Aidl
                        && format!("{}.{}", s.described.package, s.described.interface)
                            == *interface
                })
                .with_context(|| {
                    format!(
                        "{} goes through {interface}, which the phone does not describe",
                        program.path
                    )
                })?;
            out.push(Step::Start(Box::new(element(
                phone,
                &own.described.name(),
            )?)));
        }
        Through::ElementService => {
            ensure!(
                described(phone, Kind::Aidl, ELEMENT_SERVICE).is_some(),
                "{} goes through {ELEMENT_SERVICE}, which the phone does not describe",
                program.path
            );
            let embedded: Vec<String> = phone
                .services
                .iter()
                .map(|s| &s.described)
                .filter(|d| {
                    d.kind == Kind::Aidl
                        && (d.package.as_str(), d.interface.as_str()) == ELEMENT
                        && d.instance.starts_with(EMBEDDED)
                })
                .map(Described::name)
                .collect();
            ensure!(
                !embedded.is_empty(),
                "{} goes through a secure element built into the phone, and the phone describes the service of none",
                program.path
            );
            for name in embedded {
                let started = element(phone, &name)?;
                if !out.iter().any(
                    |step| matches!(step, Step::Start(s) if s.service.path == started.service.path),
                ) {
                    out.push(Step::Start(Box::new(started)));
                }
            }
            out.push(Step::ServeElements);
        }
    }
    let mut weaver = started(
        phone,
        program,
        Ready::Service(WEAVER.into()),
        besides(phone, program, WEAVER, |_| false),
    );
    weaver.anew = *through == Through::ElementService;
    out.push(Step::Start(Box::new(weaver)));
    Ok(out)
}

/// The program behind the service of a secure element registered as
/// `name`: it is ready with the secure element's own service, which is
/// `name` itself or the one the program's own description tells of beside
/// it.
fn element(phone: &Phone, name: &str) -> Result<Started> {
    let program = behind(phone, "a secure element's service", name, |file| {
        file.contains("secure_element")
    })?;
    let told =
        described(phone, Kind::Aidl, name).expect("the service was found among those described");
    let of_an_element = |d: &Described| (d.package.as_str(), d.interface.as_str()) == ELEMENT;
    let own = match of_an_element(&told.described) {
        true => name.to_string(),
        false => {
            let beside = own_description(phone, program, name).and_then(|file| {
                phone.services.iter().find(|s| {
                    s.file == file && s.described.kind == Kind::Aidl && of_an_element(&s.described)
                })
            });
            beside.with_context(|| format!("{} registers {name}, and its description tells of the service of no secure element beside it", program.path))?.described.name()
        }
    };
    let registers = besides(phone, program, &own, |_| false);
    Ok(started(phone, program, Ready::Service(own), registers))
}

/// The description of the service `name` of `kind`, where the phone
/// describes it.
fn described<'a>(phone: &'a Phone, kind: Kind, name: &str) -> Option<&'a crate::phone::Service> {
    phone
        .services
        .iter()
        .find(|s| s.described.kind == kind && s.described.name() == name)
}

/// The name the phone has the default service of `interface` under, and
/// its kind: the newer kind where it has it, else the older at the highest
/// version it describes.
fn offered(phone: &Phone, (package, interface): (&str, &str)) -> Option<(String, Kind)> {
    let of = |kind: Kind| {
        phone
            .services
            .iter()
            .map(|s| &s.described)
            .filter(move |d| {
                d.kind == kind
                    && d.package == package
                    && d.interface == interface
                    && d.instance == INSTANCE
            })
    };
    if let Some(newer) = of(Kind::Aidl).next() {
        return Some((newer.name(), Kind::Aidl));
    }
    let version = |d: &&Described| -> Vec<u32> {
        d.version
            .iter()
            .flat_map(|v| v.split('.'))
            .filter_map(|n| n.parse().ok())
            .collect()
    };
    of(Kind::Hidl)
        .max_by_key(version)
        .map(|older| (older.name(), Kind::Hidl))
}

/// The name of a program's file.
fn file_name(program: &Program) -> &str {
    program.path.rsplit('/').next().unwrap_or(&program.path)
}

/// The name of a file without what follows its last dot, which a script
/// and a description that belong to one program share.
fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// The one program the phone runs whose file is named `file`; none where
/// the phone has none.
fn named<'a>(phone: &'a Phone, file: &str) -> Result<Option<&'a Program>> {
    one(
        phone,
        file,
        phone
            .programs
            .iter()
            .filter(|p| file_name(p) == file)
            .collect(),
    )
}

/// Whether init starts `program` only when a service its section says it
/// registers is asked for. Nothing can count on such a program for any
/// other service, which would be there only while something else had
/// asked for one of those.
fn on_demand(program: &Program) -> bool {
    program.disabled && !program.interfaces.is_empty()
}

/// The one program the phone runs that serves `name`: one whose script
/// says it registers it; else one whose script is named as the description
/// that tells of the service is; else one whose file `matches`. A program
/// started only on demand is one of the first kind or none.
fn behind<'a>(
    phone: &'a Phone,
    what: &str,
    name: &str,
    matches: impl Fn(&str) -> bool,
) -> Result<&'a Program> {
    let saying: Vec<&Program> = phone
        .programs
        .iter()
        .filter(|p| p.interfaces.iter().any(|i| i == name))
        .collect();
    let may: Vec<&Program> = phone.programs.iter().filter(|p| !on_demand(p)).collect();
    let described_with: Vec<&Program> =
        match phone.services.iter().find(|s| s.described.name() == name) {
            Some(service) => may
                .iter()
                .copied()
                .filter(|p| !p.script.is_empty() && stem(&p.script) == stem(&service.file))
                .collect(),
            None => Vec::new(),
        };
    let matching: Vec<&Program> = may
        .iter()
        .copied()
        .filter(|p| matches(file_name(p)))
        .collect();
    for candidates in [saying, described_with, matching] {
        if let Some(program) = one(phone, what, candidates)? {
            return Ok(program);
        }
    }
    bail!("no script of the phone's runs {what}, which would register {name}")
}

/// The one of `candidates` the phone's init runs: those it runs for
/// certain before those it may run. More than one is refused, as nothing
/// here tells which the phone means.
fn one<'a>(phone: &Phone, what: &str, candidates: Vec<&'a Program>) -> Result<Option<&'a Program>> {
    for wanted in [Happens::Yes, Happens::Maybe] {
        let running: Vec<&Program> = candidates
            .iter()
            .copied()
            .filter(|p| phone.runs(p) == wanted)
            .collect();
        match running[..] {
            [] => continue,
            [program] => return Ok(Some(program)),
            _ => bail!(
                "the phone runs more than one program for {what}: {}",
                running
                    .iter()
                    .map(|p| p.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
    Ok(None)
}

/// `program` as it is started: from where its partition is mounted, as the
/// user, in the groups and with the capabilities its script gives it, with
/// the libraries of its partition. It is kept running whatever its script
/// says of starting it once: what a recovery starts it for is the service
/// it registers.
fn started(phone: &Phone, program: &Program, ready: Ready, registers: Vec<String>) -> Started {
    let (ready_property, ready_service, ready_hardware_service) = match ready {
        Ready::Nothing => (None, None, None),
        Ready::Property(name) => (Some(name.to_string()), None, None),
        Ready::Service(name) => (None, Some(name), None),
        Ready::HardwareService(name) => (None, None, Some(name)),
    };
    let service = Service {
        path: phone.started_from(&program.path),
        args: program.args.clone(),
        libraries: libraries_of(&program.path, phone.bundle.as_deref()),
        oneshot: false,
        optional: false,
        ready_property,
        ready_service,
        registers,
        ready_hardware_service,
        when: None,
        user: program.user.clone(),
        groups: program.groups.clone(),
        capabilities: program.capabilities.clone().unwrap_or_default(),
        log: None,
    };
    Started {
        service,
        sockets: program.sockets.clone(),
        environment: program.environment.clone(),
        anew: false,
        init_name: None,
    }
}

/// The directory for hardware services, as the phone's own init starts
/// it, where no script of the phone's names it: the binary is where the
/// corrected layout says it is, and the directory is the binary itself.
/// None where even the binary is not there — the phone then has no
/// directory for its hardware services at all.
fn hardware_directory(phone: &Phone) -> Option<Program> {
    let at = phone.locate("/system/bin/hwservicemanager")?;
    at.symlink_metadata().ok()?;
    Some(Program {
        name: HARDWARE_DIRECTORY.to_string(),
        path: "/system/bin/hwservicemanager".to_string(),
        args: Vec::new(),
        classes: vec!["animation".to_string()],
        user: Some("system".to_string()),
        groups: vec!["system".to_string(), "readproc".to_string()],
        capabilities: None,
        sockets: Vec::new(),
        environment: Vec::new(),
        interfaces: Vec::new(),
        oneshot: false,
        disabled: true,
        overrides: false,
        script: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phone::{PARTITIONS, Partition};
    use std::collections::HashMap;

    /// The phone as a vivo Y73s describes it: a key service of the older
    /// kind behind the maker's name, a credential service of the older kind,
    /// and the directory for hardware services. The phone describes no boot
    /// control — its manifest has no `android.hardware.boot`, and no boot
    /// control service file exists in its init dump — so the steps must
    /// come out without one: a non-A/B phone has no slots to mark. The
    /// fixture mirrors the phone's own scripts where they are known, and
    /// stands the two programs the phone's system partition describes where
    /// the scan can see them; on the phone itself they live in the system
    /// partition's init, which the scan now reads. The wait for the key
    /// service is given a class rather than the trigger that starts it on
    /// the phone, since the trigger is an `exec_start` the scan does not
    /// count as starting it. The phone runs the legacy daemon beside the
    /// hardware service for the credential service, so the fixture stands
    /// both: the steps must take the hardware service.
    fn pd2031() -> Phone {
        pd2031_with(true, true)
    }

    /// The phone as a vivo Y73s describes it, with the directory for
    /// hardware services named by its script or not: where its script is
    /// absent, the directory is still its binary, where the binary is
    /// where the corrected layout says it is. Where `gatekeeper_hidl` is
    /// false the phone has no hardware service for the credential service
    /// at all, only the legacy daemon.
    fn pd2031_with(hwservicemanager_script: bool, gatekeeper_hidl: bool) -> Phone {
        // A fresh directory per call: the tests run side by side, and two
        // fixtures in one directory would take each other's files away.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("skyward-pd2031-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, text).unwrap();
        };
        let touch = |path: &str| {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, "").unwrap();
        };
        write(
            "vendor/etc/init/hw/init.mt6853.rc",
            "on boot\n    start hwservicemanager\n",
        );
        write(
            "vendor/etc/init/trustonic.rc",
            "service mobicore /vendor/bin/mcDriverDaemon --P1 /mnt/vendor/persist/mcRegistry\n    class core\n    user system\n",
        );
        write(
            "vendor/etc/init/android.hardware.keymaster@4.0-service.trustonic.rc",
            "service vendor.keymaster-4-0-trustonic /vendor/bin/hw/android.hardware.keymaster@4.0-service.trustonic\n    class early_hal\n    user system\n    group system drmrpc\n",
        );
        if gatekeeper_hidl {
            write(
                "vendor/etc/init/android.hardware.gatekeeper@1.0-service.rc",
                "service vendor.gatekeeper-1-0 /vendor/bin/hw/android.hardware.gatekeeper@1.0-service\n    class hal\n    user system\n    group system\n",
            );
        }
        // The legacy daemon's script is the AOSP-standard `class
        // late_start` one, with no `interface` line — the phone runs it
        // beside the hardware service, and neither script says which
        // registers the credential service.
        write(
            "system/system/etc/init/gatekeeperd.rc",
            "service gatekeeperd /system/bin/gatekeeperd\n    class late_start\n    user system\n    group system\n",
        );
        // The installed system keeps its files under a `system/`
        // directory of its own: the partition is mounted at /mnt/system,
        // and its files are read at /mnt/system/system. The fixture
        // mirrors that: the system's scripts and binaries live under
        // root/system/system/.
        if hwservicemanager_script {
            write(
                "system/system/etc/init/hwservicemanager.rc",
                "service hwservicemanager /system/bin/hwservicemanager\n    user system\n    disabled\n    group system readproc\n    class animation\n    onrestart setprop hwservicemanager.ready false\n",
            );
        }
        write(
            "system/system/etc/init/wait_for_keymaster.rc",
            "service wait_for_keymaster /system/bin/wait_for_keymaster\n    class core\n    user root\n",
        );
        write(
            "system/system/etc/init/guardianangle.rc",
            "service guardianangle /system/bin/guardianangle\n    class core\n    user root\n",
        );
        write(
            "vendor/etc/vintf/manifest.xml",
            "<manifest version=\"1.0\" type=\"device\">\n  <hal format=\"hidl\">\n    <name>android.hardware.keymaster</name>\n    <transport>hwbinder</transport>\n    <version>4.0</version>\n    <interface><name>IKeymasterDevice</name><instance>default</instance></interface>\n  </hal>\n  <hal format=\"hidl\">\n    <name>android.hardware.gatekeeper</name>\n    <transport>hwbinder</transport>\n    <version>1.0</version>\n    <interface><name>IGatekeeper</name><instance>default</instance></interface>\n  </hal>\n</manifest>\n",
        );
        for bin in [
            "vendor/bin/mcDriverDaemon",
            "vendor/bin/hw/android.hardware.keymaster@4.0-service.trustonic",
            "system/system/bin/hwservicemanager",
            "system/system/bin/wait_for_keymaster",
            "system/system/bin/guardianangle",
            "system/system/bin/gatekeeperd",
        ] {
            touch(bin);
        }
        if gatekeeper_hidl {
            touch("vendor/bin/hw/android.hardware.gatekeeper@1.0-service");
        }
        let partitions = PARTITIONS
            .iter()
            .map(|name| Partition {
                name: name.to_string(),
                mounted: match *name {
                    "vendor" | "odm" => format!("/{name}"),
                    other => format!("/mnt/{other}"),
                }
                .into(),
                at: match *name {
                    "system" => root.join(name).join("system"),
                    _ => root.join(name),
                },
            })
            .collect();
        let properties: HashMap<String, String> = [("ro.boot.hardware", "mt6853")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Phone::read(partitions, properties, None).unwrap()
    }

    /// The steps, each as the name of the program's file, or as what a step
    /// that starts no program does.
    fn names(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|step| match step {
                Step::Start(started) => {
                    started.service.path.rsplit('/').next().unwrap().to_string()
                }
                Step::Drive(driver) => driver.module.to_string(),
                Step::ServeElements => "(the secure element service)".to_string(),
                Step::PatchLevel => "(the patch level)".to_string(),
                Step::WaitFile { path } => format!("(wait for {path})"),
                Step::OwnNode { path } => format!("(own {path})"),
                Step::WaitSteady { path } => format!("(wait for {path} to steady)"),
            })
            .collect()
    }

    /// A phone with no boot control described starts its keys without one.
    #[test]
    fn a_phone_with_a_key_service_of_the_older_kind_reads_its_patch_level_first() {
        let phone = pd2031();
        let steps = steps(&phone).unwrap();
        assert_eq!(
            names(&steps),
            [
                "(the patch level)",
                "mcDriverDaemon",
                "(wait for /dev/mobicore)",
                "(own /dev/mobicore-user)",
                "(wait for /vendor/bin/mcDriverDaemon to steady)",
                "android.hardware.keymaster@4.0-service.trustonic",
                "hwservicemanager",
                "android.hardware.gatekeeper@1.0-service",
                "wait_for_keymaster",
                "guardianangle",
            ]
        );
        // Both the hardware service and the legacy daemon are named for
        // the credential service; the steps take the hardware service,
        // never the daemon.
        assert!(!names(&steps).contains(&"gatekeeperd".to_string()));
        // The wait for the key service runs once, to its end.
        let waited = steps
            .iter()
            .find_map(|step| match step {
                Step::Start(started) if started.service.path.ends_with("wait_for_keymaster") => {
                    Some(started)
                }
                _ => None,
            })
            .unwrap();
        assert!(waited.service.oneshot);
        // And its abort does not fail the key setup: the system's own
        // wait ends with SIGABRT where the key service does not answer,
        // though the key service is registered.
        assert!(waited.service.optional);
        // The maker of the secure world is started anew: init starts it
        // before persist is mounted, with its registry on an empty
        // directory, and the copy that serves the keys must be one started
        // once persist is mounted.
        let mobicore = steps
            .iter()
            .find_map(|step| match step {
                Step::Start(started) if started.service.path.ends_with("mcDriverDaemon") => {
                    Some(started)
                }
                _ => None,
            })
            .unwrap();
        assert!(mobicore.anew);
        // And init is told to stop its own copy by the name its script
        // gives it, lest it bring the maker back beside this one.
        assert_eq!(mobicore.init_name.as_deref(), Some("mobicore"));
        // Its own words are kept, under the recovery's run directory, so
        // that where it ends its reason is read back with it.
        assert_eq!(mobicore.service.log.as_deref(), Some("mcDriverDaemon.log"));
        // The key service is waited for under the name the phone describes.
        let keys = steps
            .iter()
            .find_map(|step| match step {
                Step::Start(started) if started.service.path.contains("keymaster") => Some(started),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            keys.service.ready_hardware_service.as_deref(),
            Some("android.hardware.keymaster@4.0::IKeymasterDevice/default")
        );
        // The key service is started anew: init starts it at boot while
        // its maker keeps ending, so the copy init started answers none
        // of its calls ever after; the copy that serves the keys must be
        // one started once its maker has stayed up without a break.
        assert!(keys.anew);
    }

    /// Where no script names the directory for hardware services, it is
    /// the binary itself, where the binary is where the corrected layout
    /// says it is: the steps still come out with it.
    #[test]
    fn a_phone_with_no_script_for_its_hardware_directory_still_finds_it() {
        let phone = pd2031_with(false, true);
        assert!(
            phone.programs.iter().all(|p| p.name != "hwservicemanager"),
            "no script names it"
        );
        let read = steps(&phone).unwrap();
        assert!(names(&read).contains(&"hwservicemanager".to_string()));
        // And where even the binary is not there, there is no directory
        // for the phone's hardware services at all.
        let at = phone
            .partitions
            .iter()
            .find(|p| p.name == "system")
            .unwrap()
            .at
            .clone();
        std::fs::remove_file(at.join("bin/hwservicemanager")).unwrap();
        let phone = Phone::read(phone.partitions.clone(), phone.properties.clone(), None).unwrap();
        assert!(steps(&phone).is_err());
    }

    /// A phone with no hardware service for the credential service starts
    /// the legacy daemon instead: where the hardware service is absent,
    /// the daemon is the only program for it.
    #[test]
    fn a_phone_with_no_hardware_gatekeeper_starts_the_legacy_daemon() {
        let phone = pd2031_with(true, false);
        let steps = steps(&phone).unwrap();
        assert!(names(&steps).contains(&"gatekeeperd".to_string()));
        assert!(!names(&steps).contains(&"android.hardware.gatekeeper@1.0-service".to_string()));
    }

    /// The registry is the path after the maker's `--P1` word, and there
    /// is none where the program names no such word.
    #[test]
    fn the_maker_s_registry_is_the_path_after_its_p1_word() {
        let args: Vec<String> = ["--P1", "/mnt/vendor/persist/mcRegistry"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(registry_of(&args), Some("/mnt/vendor/persist/mcRegistry"));
        assert_eq!(registry_of(&["--other".to_string()]), None);
        assert_eq!(registry_of(&["--P1".to_string()]), None);
    }

    /// Only the log lines that name the key service and its maker are
    /// heard, and only the latest ones: the rest of the phone's log says
    /// nothing of why the key service answers none of its calls.
    #[test]
    fn only_the_key_services_own_words_are_heard() {
        let words = "01-01 00:00:00.000  1000  1000 I keymaster: Trustonic Keymaster 4.0 Service starts\n\
            01-01 00:00:01.000  1000  1000 D wifi: the chip is up\n\
            01-01 00:00:02.000  1000  1000 E keymaster: Failed to open session to Keymaster TA.\n\
            01-01 00:00:03.000  1000  1000 I mcDriverDaemon: the maker is steady\n";
        let said = words_of(words);
        assert_eq!(said.len(), 3);
        assert!(said[0].contains("Trustonic Keymaster"));
        assert!(said[1].contains("Failed to open session"));
        assert!(said[2].contains("mcDriverDaemon"));
    }
}

//! What the pages show and the user changes, all in one place.

use super::*;

/// The sound the timer's end makes until another is chosen: the one the
/// ramdisk carries and `sfx.toml` names 恋爱裁判.
pub const DEFAULT_TIMER_SOUND: &str = "love_trial";

/// The wallpapers a ramdisk without a names file still draws: the pages
/// have always read these two files. Only a ramdisk carrying no names at
/// all falls back to them; otherwise the first name the file writes is the
/// default, so changing its order changes the starting picture.
pub const DEFAULT_DESK_WALLPAPER: &str = "bluearchive";
pub const DEFAULT_LOCK_WALLPAPER: &str = "night";
pub const DEFAULT_RING: &str = "love_trial";
pub const DEFAULT_NOTIFICATION: &str = "basic";

/// Something the recovery started without, as it could not be opened or
/// read: the pages come up all the same, and the home page tells of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The vibration motor.
    Vibration,
    /// The panel's backlight, so its brightness stays as it is.
    Brightness,
    /// The settings kept from the starts before.
    Settings,
    /// The phone's details, but for what its configuration tells.
    Details,
}

/// Choices the pages show and the user changes, and where installing
/// stands.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// The language the pages speak.
    pub lang: Lang,
    /// The language was chosen on the language page, now or at an earlier
    /// start, where otherwise it is the one the system names.
    pub language_chosen: bool,
    pub dark: bool,
    /// The screen's brightness, as a share of the panel's normal maximum.
    pub brightness: f32,
    /// How long the screen stays on with nothing touched, by its place in
    /// [`SCREEN_OFF`].
    pub screen_off: usize,
    /// The clock and the times on the pages keep the time zone the
    /// installed system is set to, where that is known.
    pub follow_system_zone: bool,
    /// The time zone chosen on its pages, by its place in [`TIME_ZONES`],
    /// which the clock keeps while the system's is not followed or not
    /// known.
    pub time_zone: usize,
    /// The time zone the installed system is set to, as far as it is
    /// known: read from the data partition once it opens, and until then
    /// the one read at an earlier start, or the one the system is built to
    /// start in.
    pub system_zone: Option<SystemZone>,
    /// The time, in Unix seconds and to the minute, at which the time zone
    /// pages tell how far each zone is from UTC.
    pub now: i64,
    pub vibrate: bool,
    /// How strongly the motor taps, from 0 at the slider's left end to 1
    /// at its right.
    pub vibration: f32,
    /// The volume keys move the light from control to control when on, and
    /// turn the volume up and down when off. Off by default: almost nobody
    /// steers with them here. Turned on in Settings by whoever wants it.
    /// The power menu is always reachable — a short press takes the lit
    /// control, a long press brings the menu, and the two-key chords work
    /// whichever way the keys are set. Fastboot is its own exception: it
    /// always takes the keys, whatever this says.
    pub volume_keys: bool,
    /// The system volume (the ringtone and the sound effects), in steps of
    /// a fifteen-step span.
    pub system_volume: u8,
    /// The media volume (the apps and the music), in steps of the same
    /// fifteen-step span.
    pub media_volume: u8,
    /// The panel has the media volume in hand: its track is the accent and
    /// the system one grey, the other way round once a finger moves the
    /// system one.
    pub volume_media: bool,
    /// The phone is set silent. Nothing sounds either way yet: it is what
    /// the panel's switch shows.
    pub muted: bool,
    /// A computer connected over USB is offered internal storage.
    pub file_transfer: bool,
    /// Whether the phone's bootloader knows the download mode the reboot
    /// page offers: Qualcomm's EDL, entered by `reboot,edl`. A phone whose
    /// bootloader knows no such mode — a MediaTek phone — offers no such
    /// target, and rebooting to it would only boot the system.
    pub edl: bool,
    /// A computer connected over USB gets a root shell over adb.
    pub adb: bool,
    pub reboot: usize,
    /// What the wipe page has chosen, by place in [`WIPES`].
    pub wipe: [bool; WIPES.len()],
    /// Wiping internal storage leaves the backups kept in it.
    pub keep_backups: bool,
    /// What the factory reset page has chosen to leave of internal
    /// storage; nothing is chosen until the user chooses.
    pub reset_keep: Option<Keep>,
    /// A factory reset that keeps files leaves the second system too.
    pub keep_systems: bool,
    /// The update that holds a factory reset back, where one does.
    pub reset_hold: Option<Hold>,
    /// A factory reset that keeps files stopped once files had gone, and
    /// is still to be gone on with.
    pub reset_unfinished: bool,
    /// What the wipe pages know of the data partition.
    pub sizes: Sizes,
    /// What the recovery started without, in the order the home page tells
    /// of it.
    pub missing: Vec<Missing>,
    /// The phone has a cache partition, which the wipe page then offers.
    pub cache_partition: bool,
    /// How many folders of its own the phone keeps logs in on the data
    /// partition, which erasing the logs takes in.
    pub phone_logs: usize,
    pub pattern: Vec<usize>,
    /// How far the swipe-to-confirm knob is dragged, 0 to 1.
    pub confirm: f32,
    /// Which page of the desktop's icons is showing, counted from the left.
    /// The icons past one screen's worth wait on the pages to its right, as
    /// a phone's desktop turns sideways rather than scrolling down.
    pub desk_page: usize,
    /// How far the desktop has been pulled towards the page beside it, in
    /// pixels: negative while a finger drags the icons leftwards.
    pub desk_drag: f32,
    /// How far the desktop's icons have risen, as a share of the screen's
    /// height, while a finger pulls them up from the glass: the wallpaper
    /// stays where it is and darkens instead, leaving the band at the foot
    /// where the cards of a background would stand. Nought at rest, and
    /// never past [`crate::pages::DESK_LIFT`].
    pub desk_lift: f32,
    pub install: Install,
    /// Where the package being installed comes from.
    pub source: Source,
    /// The name of the file being installed, when it is one on the phone.
    pub package_name: Option<String>,
    /// What the install script last run showed, its latest lines.
    pub script_output: Vec<String>,
    /// A zip's install script runs only if the zip was signed with one of
    /// the phone's update keys.
    pub check_signature: bool,
    /// The phone keeps its recovery in a partition of each slot, which the
    /// install page then offers to keep Skyward in.
    pub recovery_partitions: bool,
    /// The phone keeps its recovery in one partition, with no slots,
    /// which its own update then writes.
    pub recovery_single: bool,
    /// Skyward goes back into the recovery partitions an install writes
    /// over.
    pub keep_recovery: bool,
    /// How Skyward went back into the recovery partitions the install
    /// wrote over, where it did.
    pub reflash: Option<Reflash>,
    /// The mount page's partitions, as the runtime last read them, or why
    /// it could not.
    pub mounts: Result<Vec<MountRow>, String>,
    pub mount_failure: Option<MountFailure>,
    /// Which of [`BACKUP_PARTS`] a backup takes.
    pub backup: [bool; 5],
    /// Where a backup goes.
    pub backup_to: Place,
    pub compress: bool,
    pub verify: bool,
    /// What the backup made next is called, and what is noted of it; none
    /// where nothing was typed.
    pub backup_name: Option<String>,
    pub backup_note: Option<String>,
    /// A backup's name and note as they are typed on their page.
    pub naming: Option<Naming>,
    /// The backups found, newest first, those that cannot be read last.
    pub backups: Vec<BackupEntry>,
    /// The Magisk modules installed, as the runtime last read them, or why
    /// they could not be read; none until the modules page has asked.
    pub magisk_modules:
        Option<Result<Vec<crate::magisk::MagiskModule>, crate::magisk::MagiskError>>,
    /// The Magisk module the module page shows, by its place in the list.
    pub magisk_selected: Option<usize>,
    /// The vivo anti-su patch's three patches, as the user switched them:
    /// su, the mount fix, do_mount_check. All three are on at first.
    pub vivo_patches: [bool; 3],
    /// How flashing the vivo anti-su patch last went, where it has run.
    pub vivo_result: Option<String>,
    /// The backup the restore page shows, as it was found, and which of its
    /// parts to restore.
    pub restore: Option<(BackupEntry, [bool; 5])>,
    /// Backing up or restoring under way, or how it last ended.
    pub backup_job: Option<BackupJob>,
    /// Which logs to export, by place in [`LOGS`].
    pub logs: [bool; LOGS.len()],
    /// Which of the logs that are not always there the phone has now.
    pub log_sources: LogSources,
    /// Where the logs go: 0 for the temporary folder, 1 for internal
    /// storage.
    pub logs_to: usize,
    /// An export of the logs under way on the runtime's own thread, as
    /// how many of its steps are done of how many there are: the phone's
    /// details, then each log chosen. None while no export runs, which
    /// is also when the page offers to start one.
    pub logs_exporting: Option<(usize, usize)>,
    /// What the phone's boot control holds of the slots, as the runtime
    /// last read it for the slot or reboot page, or why it could not.
    pub boot_slots: Option<Result<BootSlots, String>>,
    /// The slot picked on the slot page to start next; with none picked,
    /// the page shows the one the boot control starts next.
    pub next_slot: Option<Slot>,
    /// The phone has what a second system needs: boot and init_boot
    /// partitions in both slots, which a switch writes, and recovery
    /// partitions apart from them, which keep Skyward through it.
    pub dual_boot: bool,
    /// The systems, as the runtime last read them, or why it could not;
    /// none until it has.
    pub systems: Option<Result<Overview, String>>,
    /// The system picked on the systems page to start next; with none
    /// picked, the page shows the one that starts.
    pub system_pick: Option<Who>,
    /// Work on the systems under way.
    pub systems_work: Option<SystemsWork>,
    /// Why the second system's start stopped, as its first program told
    /// it, which the systems page shows.
    pub system_notice: Option<String>,
    /// Where the data partition stands, and what is typed at the screen
    /// lock its users' own files wait on.
    pub data: Data,
    pub code: String,
    /// How the phone's secure hardware turned down the last try at that
    /// screen lock, until another is begun or the wait it asks for is
    /// over.
    pub turned_down: Option<TurnedDown>,
    /// What is typed in the search field.
    pub search: Line,
    /// How far the search page's results have been swiped up, in pixels:
    /// the results scroll under the fixed field, the keyboard staying put
    /// at the bottom.
    pub search_scroll: f32,
    /// Whether the search page shows its keyboard: scrolling the results
    /// hides it (and the pinyin bar with it) so the results take the
    /// freed room; tapping the search field shows it again. Shown when
    /// the page opens.
    pub search_keyboard: bool,
    /// Whether the keyboard's hide key has put it away on a page
    /// other than search (which has `search_keyboard`): the page
    /// takes the whole screen, a pill at its foot and a tap on the
    /// field bring the keyboard back, and opening another page
    /// shows it again.
    pub keyboard_hidden: bool,
    /// The on-screen keyboard's layer.
    pub layer: Layer,
    /// The pinyin input method: whether it is on, and the letters typed
    /// so far, not yet committed.
    pub pinyin: crate::pinyin::Pinyin,
    /// The keys of the on-screen keyboard fingers hold down, and the choice
    /// of a list open over the page a finger holds down.
    pub held: Vec<Action>,
    /// The folder the file manager shows.
    pub files: Folder,
    /// The folder of internal storage a file to install is chosen in, its
    /// path from the top of the storage.
    pub storage: Folder,
    /// The USB drive plugged in, as the runtime last found it, and the
    /// folder of it a file to install is chosen in, its path from the top
    /// of the drive.
    pub usb_drive: Option<UsbDrive>,
    pub drive: Folder,
    /// The entry the file page describes.
    pub file: Option<FileRow>,
    pub fastboot: Fastboot,
    pub erase: Erase,
    pub asked: Asked,
    /// The entries of the folder shown that are ticked, by name, while the
    /// file manager has its entries ticked to copy, move or delete several
    /// at once.
    pub ticked: Option<BTreeSet<String>>,
    /// The list of what can be done in the folder shown is open under the
    /// round button that opens it.
    pub folder_menu: bool,
    /// The entries picked to copy or move, while a folder for them is
    /// looked for.
    pub clip: Option<Clip>,
    /// What is typed as an entry's new name, or as the name of a folder or
    /// a file to make.
    pub new_name: Line,
    /// The text file the editor page shows, as typed so far.
    pub editor: Option<Editor>,
    /// The text last cut or copied in the editor, kept to put in again
    /// there or in another file.
    pub text_clip: Option<String>,
    /// Deleting the entry the file page shows, or the backup the restore
    /// page shows, was asked for; a swipe confirms it.
    pub asking_delete: bool,
    /// A copy or move waiting on what to do with the names taken where it
    /// goes, and those names.
    pub clash: Option<Clash>,
    /// Work on files under way, or how it last ended.
    pub job: Option<FileJob>,
    /// Giving the data partition's files their SELinux labels under way, or
    /// how it last ended.
    pub relabel: Option<RelabelJob>,
    /// The filesystem page's partitions, as the runtime last read them, or
    /// why it could not; none until it has.
    pub filesystems: Option<Result<Vec<FsRow>, String>>,
    /// Which of them the page for one shows, and what it is to do to it:
    /// a repair, which leaves what it holds as it is, until another is
    /// chosen.
    pub fs_chosen: usize,
    pub fs_action: FsAction,
    /// Work on whole partitions under way, or how it last ended.
    pub part_work: Option<PartWork>,
    /// Where an update the system installed stands, as the runtime last
    /// read it.
    pub update: Standing,
    /// The WLAN, as the runtime last told it; none on a phone whose WLAN the
    /// recovery does not bring up.
    pub wlan: Option<Wlan>,
    /// The WLAN's switch as it was last turned, which is kept between
    /// starts: the WLAN comes on again with the recovery where it was on.
    pub wlan_on: bool,
    /// The networks joined before, kept between starts with what each was
    /// joined with, the one joined last first.
    pub saved: SavedNetworks,
    /// The networks kept that are not joined by themselves again until the
    /// recovery starts anew: those the user left, and those that refused
    /// the password kept for them.
    pub left: Vec<Vec<u8>>,
    /// The network the pages last asked the runtime to join, while it is
    /// the one being joined or the runtime has yet to tell of it; no other
    /// is joined by itself meanwhile.
    pub asked_join: Option<AskedJoin>,
    /// The network the password page is for, and what is typed there.
    pub joining: Option<Network>,
    /// The network the details page is of, as it was found.
    pub details: Option<Network>,
    /// The network the page that adds one is adding.
    pub adding: Option<Adding>,
    /// The password typed on the password page or the page that adds a
    /// network, and whether it shows.
    pub password: Line,
    pub show_password: bool,
    /// The phone maker's update server is known, and the update page asks
    /// it.
    pub update_server: bool,
    pub check: Check,
    pub have: Have,
    /// Downloading the newest system's full package, or how that last
    /// ended.
    pub download: Option<DownloadJob>,
    pub skyward_check: SkywardCheck,
    /// Updating Skyward, or how that last ended.
    pub skyward_job: Option<SkywardJob>,
    /// How fast data went over the network joined in the last second.
    pub traffic: Traffic,
    /// The calculator's sum, as the keys last left it.
    pub calc: Calc,
    /// Which of the calculator's two faces the page shows. Kept apart from
    /// the sum itself because the keys rewrite the sum whole: clearing it
    /// puts the figures back to nothing and must not turn the page.
    pub calc_face: CalcFace,
    /// Which of the player's two faces the page shows: the songs, or the one
    /// being played.
    pub music_face: MusicFace,
    /// Which shelf the player's list looks at: every song, or the albums,
    /// the artists or the folders it keeps them by.
    pub music_filter: MusicFilter,
    /// The songs the runtime found in the phone's music folders,
    /// empty until the first scan lands.
    pub music_songs: Vec<MusicSong>,
    /// Whether a scan has landed, so the list can tell "none found"
    /// from "not read yet".
    pub music_scanned: bool,
    /// The song playing or paused, by place in `music_songs`.
    pub music_current: Option<usize>,
    /// Whether that song is sounding (not paused, not ended).
    pub music_playing: bool,
    /// Online search results, and what the online shelf says
    /// about them (searching, failed, source credit).
    pub music_online: Vec<MusicSong>,
    /// The queue prev/next walk: the list the playing song
    /// was picked from (local or online), media45.
    pub music_queue: Vec<MusicSong>,
    /// Online list page (rows shown a screen at a time).
    pub music_online_page: usize,
    pub music_online_status: String,
    /// The online search words, typed on the player's keyboard.
    pub music_query: Line,
    /// Where the playing song stands, and how long it is
    /// (seconds; duration 0 until known).
    pub music_pos_sec: u32,
    pub music_dur_sec: u32,
    /// Which of the tasks page's three faces the page shows: the processes,
    /// the services or the performance.
    pub tasks_face: TasksFace,
    /// What the performance face reads off the phone: the processor's use,
    /// its cores' clocks and its warmth, sampled while that face shows.
    pub perf: skyward_info::perf::Reading,
    /// Which of the Aether store's three faces the page shows: the front,
    /// everything it lists, or what the phone already has.
    pub store_face: StoreFace,
    /// The Aether catalogue as last fetched (media49); empty
    /// until the store page first loads it over WiFi.
    pub store_apps: Vec<skyward_net::store::App>,
    /// Ids the registries (/data, and the temp one while
    /// /data is encrypted) say are installed.
    pub store_installed: Vec<String>,
    /// Where each installed store app's file sits: (id, path).
    pub store_paths: Vec<(String, String)>,
    /// The store's status line: loading, offline, errors.
    pub store_status: String,
    /// Whether a catalogue load or a download is running.
    pub store_busy: bool,
    /// Download progress of the app being installed: id and
    /// the share done, 0..=1.
    pub store_progress: Option<(String, f32)>,
    /// The app whose detail the page shows, by catalogue id.
    pub store_detail: Option<String>,
    /// The store search words, typed on the page keyboard.
    pub store_query: Line,
    /// The category the All face is filtered to; empty = all.
    pub store_category: String,
    /// A downloaded zip/update waiting for the owner's
    /// explicit confirm before the installer is handed it:
    /// (app id, saved path).
    pub store_pending: Option<(String, String)>,
    /// Whether the store search keyboard stands open.
    pub store_search: bool,
    /// The clock's own state: which of its two faces the page shows.
    pub clock: Clock,
    /// The sound the timer's end makes: the key of one of the sounds the
    /// ramdisk carries, [`DEFAULT_TIMER_SOUND`] until another is chosen.
    pub timer_sound: String,
    /// The clock ticks as it runs.
    pub clock_ticking: bool,
    /// The ticking goes on with the clock's page left behind.
    pub clock_ticking_background: bool,
    /// The wallpapers' names in the two languages the pages speak, read
    /// from the ramdisk: the「个性化选项」page shows the one in use by
    /// them.
    pub wallpaper_names: skyward_config::WallpaperNames,
    /// The names of the ring and of the notification in the two languages
    /// the pages speak, read from the ramdisk beside the wallpapers' own:
    /// the「个性化选项」page shows the ones in use by them.
    pub sound_names: skyward_config::SoundNames,
    /// Which wallpaper each place shows, by its key in the ramdisk's table.
    /// Empty means no choice was made: the names file's first entry is the
    /// one drawn, and stays the default as long as no choice is saved. A
    /// set key is a real choice, kept in the settings file across restarts.
    /// The key [`crate::app::CUSTOM_WALLPAPER_KEY`] means a picture of the
    /// owner's own, kept on /metadata rather than in the ramdisk.
    pub desk_wallpaper: String,
    pub lock_wallpaper: String,
    /// Which picture the file chooser is picking, where one is open for it:
    /// `Some(true)` for the desktop's wallpaper, `Some(false)` for the lock
    /// screen's, and `None` where the chooser is picking a file to install.
    /// Set when the chooser opens for a wallpaper, cleared when it is left
    /// or a picture is picked, so a later install never mistakes a file
    /// for a wallpaper.
    pub choose_wallpaper: Option<bool>,
    /// Which sound the phone plays for a ring and a notification, by its key
    /// in the ramdisk's table. Also held ready for the picker to come.
    pub ring_sound: String,
    pub notification_sound: String,
    /// The WPE browser's default page zoom, in percent of the
    /// mobile layout's own zoom (100 is the layout as designed).
    pub browser_zoom_percent: u32,
    /// Two fingers pinch-zoom the browser page.
    pub browser_pinch: bool,
    /// The browser asks sites for their desktop layout (desktop
    /// user-agent, no mobile zoom) instead of the mobile one.
    pub browser_desktop: bool,
    /// The home page's arrangement: which entries are shown, in what order
    /// and under which headings. Held here rather than read at every draw;
    /// the page that changes it writes the file and keeps this in step.
    pub home: crate::rechome::Rechome,
    /// The entry in hand on the arrangement page and the place it would be
    /// let go into. `None` when nothing is in hand; the page leaves the
    /// entry out of the list while it is carried, so the rows close up
    /// under the finger, and marks where it would land.
    pub home_held: Option<HomeHeld>,
}

/// An entry taken up by a long hold: the name it is kept under, and the
/// group and place on the page it would be let go into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HomeHeld {
    pub id: &'static str,
    pub to: (usize, usize),
}

impl Default for State {
    fn default() -> Self {
        State {
            lang: Lang::Hans,
            language_chosen: false,
            dark: false,
            brightness: START_BRIGHTNESS,
            // Two minutes.
            screen_off: 3,
            follow_system_zone: true,
            time_zone: listed(FIRST_ZONE).expect("the first zone is one listed"),
            system_zone: None,
            now: 0,
            vibrate: true,
            vibration: SLIDER_START,
            // Off, so the volume keys work the volume and the power menu
            // can always be held: steering the light with them is opt-in.
            volume_keys: false,
            system_volume: 8,
            media_volume: 8,
            // The media one is the one shown in hand until a finger says
            // otherwise.
            volume_media: true,
            muted: false,
            file_transfer: true,
            edl: true,
            adb: true,
            reboot: 0,
            wipe: [false; WIPES.len()],
            keep_backups: true,
            reset_keep: None,
            keep_systems: true,
            reset_hold: None,
            reset_unfinished: false,
            sizes: Sizes::default(),
            missing: Vec::new(),
            cache_partition: false,
            phone_logs: 0,
            pattern: Vec::new(),
            confirm: 0.0,
            desk_page: 0,
            desk_drag: 0.0,
            desk_lift: 0.0,
            install: Install::Idle,
            source: Source::Computer,
            package_name: None,
            script_output: Vec::new(),
            check_signature: false,
            recovery_partitions: false,
            recovery_single: false,
            keep_recovery: true,
            reflash: None,
            mounts: Ok(Vec::new()),
            mount_failure: None,
            backup: [true, true, false, false, true],
            backup_to: Place::Storage,
            compress: false,
            verify: true,
            backup_name: None,
            backup_note: None,
            naming: None,
            backups: Vec::new(),
            magisk_modules: None,
            magisk_selected: None,
            vivo_patches: [true, true, true],
            vivo_result: None,
            restore: None,
            backup_job: None,
            logs: [true; LOGS.len()],
            log_sources: LogSources::default(),
            logs_to: 0,
            logs_exporting: None,
            boot_slots: None,
            next_slot: None,
            dual_boot: false,
            systems: None,
            system_pick: None,
            systems_work: None,
            system_notice: None,
            data: Data::Closed,
            code: String::new(),
            turned_down: None,
            search: Line::default(),
            search_scroll: 0.0,
            search_keyboard: true,
            keyboard_hidden: false,
            layer: Layer::Letters,
            pinyin: crate::pinyin::Pinyin::new(),
            held: Vec::new(),
            files: Folder::new("/"),
            storage: Folder::new(""),
            usb_drive: None,
            drive: Folder::new(""),
            file: None,
            fastboot: Fastboot {
                running: false,
                link: UsbLink::Unplugged,
            },
            erase: Erase::default(),
            asked: Asked::default(),
            ticked: None,
            folder_menu: false,
            clip: None,
            new_name: Line::default(),
            editor: None,
            text_clip: None,
            asking_delete: false,
            clash: None,
            job: None,
            relabel: None,
            filesystems: None,
            fs_chosen: 0,
            fs_action: FsAction::Repair,
            part_work: None,
            update: Standing::None,
            wlan: None,
            wlan_on: false,
            saved: SavedNetworks::default(),
            left: Vec::new(),
            asked_join: None,
            joining: None,
            details: None,
            adding: None,
            password: Line::default(),
            show_password: false,
            update_server: false,
            check: Check::Idle,
            have: Have::Nothing,
            download: None,
            skyward_check: SkywardCheck::Idle,
            skyward_job: None,
            traffic: Traffic::default(),
            calc: Calc::default(),
            calc_face: CalcFace::Sum,
            music_face: MusicFace::List,
            music_filter: MusicFilter::All,
            music_songs: Vec::new(),
            music_scanned: false,
            music_current: None,
            music_playing: false,
            music_online: Vec::new(),
            music_queue: Vec::new(),
            music_online_page: 0,
            music_online_status: String::new(),
            music_query: Line::default(),
            music_pos_sec: 0,
            music_dur_sec: 0,
            tasks_face: TasksFace::Process,
            perf: skyward_info::perf::Reading::default(),
            store_face: StoreFace::Home,
            store_apps: Vec::new(),
            store_installed: Vec::new(),
            store_paths: Vec::new(),
            store_status: String::new(),
            store_busy: false,
            store_progress: None,
            store_detail: None,
            store_query: Line::default(),
            store_category: String::new(),
            store_pending: None,
            store_search: false,
            clock: Clock::default(),
            timer_sound: DEFAULT_TIMER_SOUND.to_string(),
            clock_ticking: true,
            clock_ticking_background: false,
            wallpaper_names: skyward_config::WallpaperNames::default(),
            sound_names: skyward_config::SoundNames::default(),
            desk_wallpaper: String::new(),
            lock_wallpaper: String::new(),
            choose_wallpaper: None,
            ring_sound: DEFAULT_RING.to_string(),
            notification_sound: DEFAULT_NOTIFICATION.to_string(),
            browser_zoom_percent: 100,
            browser_pinch: true,
            browser_desktop: false,
            home: crate::rechome::Rechome::of(&crate::rechome::HOME_ENTRIES),
            home_held: None,
        }
    }
}

impl State {
    /// The wallpaper key a place actually draws with. A saved choice wins;
    /// with none saved the first name in the file is the default, and only
    /// a ramdisk with no names at all falls back to the built-in file.
    pub fn wallpaper_key(&self, desk: bool) -> &str {
        let chosen = if desk {
            &self.desk_wallpaper
        } else {
            &self.lock_wallpaper
        };
        if !chosen.is_empty() {
            return chosen;
        }
        self.default_wallpaper_key(desk)
    }

    /// The key a place draws with when no choice was saved: the first name
    /// in the file, and only a ramdisk with no names at all falls back to
    /// the built-in file. The runtime falls back to this where a saved
    /// custom picture can no longer be read, so the desk is never bare.
    pub fn default_wallpaper_key(&self, desk: bool) -> &str {
        self.wallpaper_names.first(desk).unwrap_or(if desk {
            DEFAULT_DESK_WALLPAPER
        } else {
            DEFAULT_LOCK_WALLPAPER
        })
    }

    /// The key of the on-screen keyboard a finger holds down.
    pub fn key_held(&self) -> Option<Cap> {
        self.held.iter().find_map(|held| match held {
            Action::Type(cap) => Some(*cap),
            _ => None,
        })
    }

    /// The backups found in internal storage: how many, and the bytes
    /// those that read take.
    pub fn storage_backups(&self) -> (usize, u64) {
        let there = self.backups.iter().filter(|b| b.place == Place::Storage);
        there.fold((0, 0), |(n, bytes), b| {
            (n + 1, bytes + b.held.as_ref().map_or(0, |h| h.size))
        })
    }

    /// Whether wiping internal storage leaves its backups: there are some,
    /// and the wipe page's switch keeps them.
    pub fn keeps_backups(&self) -> bool {
        self.keep_backups && self.storage_backups().0 > 0
    }

    /// The second system, where the phone holds one.
    pub fn second_system(&self) -> Option<&Other> {
        match &self.systems {
            Some(Ok(Overview {
                other: Some(other), ..
            })) => Some(other),
            _ => None,
        }
    }

    /// Whether a factory reset as the page has it set leaves the second
    /// system: there is one, files are kept, and the switch keeps it.
    pub fn keeps_systems(&self) -> bool {
        self.keep_systems
            && self.second_system().is_some()
            && matches!(self.reset_keep, Some(Keep::Storage | Keep::Backups))
    }

    /// Why the factory reset the page has set does not start yet, where
    /// anything stands in its way.
    pub fn reset_waits(&self) -> Option<ResetWaits> {
        match self.reset_keep {
            None => Some(ResetWaits::Choice),
            Some(_) if self.reset_hold.is_some() => Some(ResetWaits::Update),
            Some(Keep::Storage | Keep::Backups) if !self.data.storage_open() => {
                Some(ResetWaits::Decrypt)
            }
            Some(_) => None,
        }
    }

    /// The bytes wiping what the wipe page has chosen frees, as far as
    /// they are measured, and how many parts are chosen.
    pub fn wipe_chosen(&self) -> (usize, u64) {
        let chosen = WIPES.iter().zip(self.wipe).filter(|(_, on)| *on);
        chosen.fold((0, 0), |(n, bytes), (&w, _)| {
            (n + 1, bytes + self.wipe_size(w).unwrap_or(0))
        })
    }

    /// The bytes wiping `w` frees, once measured: of internal storage, all
    /// but the backups that stay.
    pub fn wipe_size(&self, w: Wipe) -> Option<u64> {
        let bytes = self.sizes.of(w.part())?;
        Some(match w {
            Wipe::Media if self.keeps_backups() => bytes.saturating_sub(self.storage_backups().1),
            _ => bytes,
        })
    }

    /// The logs the page offers: the recovery's and the kernel's always,
    /// the others where the phone has them now.
    pub fn logs_offered(&self) -> Vec<Log> {
        let there = |log: &Log| match log {
            Log::Recovery | Log::Kernel => true,
            Log::System => self.log_sources.system,
            Log::LastStart => self.log_sources.kept > 0,
        };
        LOGS.into_iter().filter(there).collect()
    }

    /// The logs an export takes: those offered that are ticked.
    pub fn logs_chosen(&self) -> Vec<Log> {
        let ticked = |log: &Log| LOGS.iter().zip(self.logs).any(|(l, on)| l == log && on);
        self.logs_offered().into_iter().filter(ticked).collect()
    }

    /// The keys of the on-screen keyboard fingers hold down.
    pub fn keys_held(&self) -> Vec<Cap> {
        self.held
            .iter()
            .filter_map(|action| match action {
                Action::Type(cap) => Some(*cap),
                _ => None,
            })
            .collect()
    }

    /// The folder the list on page `screen` shows: the file manager's, or
    /// a place's to choose a file to install in.
    pub fn folder(&self, screen: Screen) -> &Folder {
        match screen {
            Screen::Files => &self.files,
            Screen::Choose(Place::Storage) => &self.storage,
            Screen::Choose(Place::UsbDrive) => &self.drive,
            other => unreachable!("{other:?} lists no folder"),
        }
    }

    pub(super) fn folder_mut(&mut self, screen: Screen) -> &mut Folder {
        match screen {
            Screen::Files => &mut self.files,
            Screen::Choose(Place::Storage) => &mut self.storage,
            Screen::Choose(Place::UsbDrive) => &mut self.drive,
            other => unreachable!("{other:?} lists no folder"),
        }
    }

    /// Whether the files of `place` can be read: internal storage once it
    /// is open, a USB drive once the runtime shows it.
    pub fn place_open(&self, place: Place) -> bool {
        match place {
            Place::Storage => self.data.storage_open(),
            Place::UsbDrive => self.usb_drive == Some(UsbDrive::Shown),
        }
    }

    /// Whether a network is joined and has given an address.
    pub fn online(&self) -> bool {
        matches!(&self.wlan, Some(Wlan { joined: Some(j), .. }) if matches!(j.stage, Joining::Connected(_)))
    }

    /// The newest system the update server told of.
    pub fn newest(&self) -> Option<&Release> {
        match &self.check {
            Check::Answered(Some(r)) => Some(r),
            _ => None,
        }
    }

    /// Whether the full package is being downloaded.
    pub fn downloading(&self) -> bool {
        self.download.as_ref().is_some_and(|d| d.outcome.is_none())
    }

    /// Skyward's newest release, as GitHub told of it.
    pub fn skyward_newest(&self) -> Option<&Newest> {
        match &self.skyward_check {
            SkywardCheck::Answered(n) => Some(n),
            _ => None,
        }
    }

    /// Whether Skyward is being updated.
    pub fn updating_skyward(&self) -> bool {
        self.skyward_job
            .as_ref()
            .is_some_and(|j| j.outcome.is_none())
    }

    /// What the list open under the file manager's round button offers in
    /// the folder shown, from the top: having its entries ticked, where it
    /// lists any and none is picked already, and making a folder or a file
    /// in it.
    pub fn folder_menu_items(&self) -> Vec<Action> {
        let listed = self
            .files
            .entries
            .as_ref()
            .is_ok_and(|entries| !entries.is_empty());
        let tick = (listed && self.clip.is_none()).then_some(Action::TickEntries);
        tick.into_iter()
            .chain([Action::NewFolder, Action::NewFile])
            .collect()
    }

    /// What the list open under the editor's round button offers, from
    /// the top: finding and replacing, going to a line, selecting all the
    /// text, and putting in what was cut or copied, once something was.
    pub fn editor_menu_items(&self) -> Vec<EditAct> {
        let paste = self.text_clip.is_some().then_some(EditAct::Paste);
        [EditAct::Find, EditAct::Goto, EditAct::SelectAll]
            .into_iter()
            .chain(paste)
            .collect()
    }

    /// Whether the phone has the page `screen`: the WLAN page where the
    /// recovery brings the phone's WLAN up, and updating Skyward where the
    /// phone also keeps its recovery in a partition of each slot, or in
    /// the one partition it has where it has no slots.
    pub fn offers(&self, screen: Screen) -> bool {
        match screen {
            Screen::Wlan => self.wlan.is_some(),
            Screen::SkywardUpdate => {
                self.wlan.is_some() && (self.recovery_partitions || self.recovery_single)
            }
            Screen::Systems => self.dual_boot,
            _ => true,
        }
    }
}

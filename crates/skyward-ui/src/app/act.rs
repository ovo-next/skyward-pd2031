//! What a control does once it is tapped, typed on or swiped.

use super::*;
use crate::texts;

/// What the owner is told where the picture they picked for a wallpaper is
/// not a PNG: the runtime decodes nothing else, so the wallpaper stays as
/// it was.
const PNG_ONLY: Text = texts::personalization::PNG_ONLY;

/// The exit code an app that is named and not built stops the system
/// with: one code for all such apps, which one it was said in words.
const NOT_READY: i32 = 67;

impl App {
    /// Carry out a tapped control.
    pub(super) fn act(&mut self, action: Action, now: u64) -> Vec<Effect> {
        let l = self.state.lang;
        match action {
            Action::Open(s) => {
                if s == Screen::Search && self.screen() == Screen::Home && !self.split_active() {
                    // The bar moves up from where it stands unfolded: a
                    // page easing there for the keys gets there at once.
                    if let Some((rest, _)) = self.seek.take() {
                        self.top_mut().1 = rest;
                    }
                    self.start_morph(true, now);
                    self.push(s);
                } else {
                    self.open(s);
                }
                return self.arrive_at(s);
            }
            Action::NotReady(tag) => {
                return vec![Effect::Stop {
                    code: NOT_READY,
                    reason: Some(tag),
                }];
            }
            Action::Browser => return vec![Effect::Browser],
            Action::BrowserCancel => return vec![Effect::BrowserCancel],
            Action::BrowserRetry => return vec![Effect::BrowserRetry],
            Action::BrowserTempConfirm => return vec![Effect::BrowserTempConfirm],
            Action::OpenData => return self.open_data(),
            Action::Skip => {
                if self.stack.len() > self.min_stack() {
                    if matches!(self.screen(), Screen::Choose(_)) {
                        self.state.choose_wallpaper = None;
                    }
                    self.leave(true);
                    self.stack.pop();
                    self.settle_page();
                    self.refresh();
                } else if self.split_active() {
                    self.leave(true);
                    *self.top_mut() = (Screen::About, 0.0, Focus::Unset);
                    self.settle_page();
                    self.refresh();
                } else {
                    if self.split.is_none() {
                        self.leave(true);
                    }
                    self.go_home();
                }
            }
            Action::Back | Action::CloseSearch => return self.back(now),
            Action::Theme { dark } => {
                if self.state.dark != dark {
                    self.state.dark = dark;
                    self.refresh();
                }
            }
            Action::Calc(key) => {
                self.state.calc.press(key);
                self.refresh();
            }
            // Tapping a tab gives way to the face it names, the one coming
            // in fading up over the one shown — the same small turn on every
            // page whose top words are tabs. A finger's swipe is the other
            // way: `start_face_swipe` draws both faces and lets the finger
            // move them instead.
            Action::CalcFace(face) => {
                if self.state.calc_face != face {
                    self.face_turn = self.face_snapshot(now);
                    self.state.calc_face = face;
                    self.refresh();
                }
            }
            Action::MusicFace(face) => {
                if self.state.music_face != face {
                    self.face_turn = self.face_snapshot(now);
                    self.state.music_face = face;
                    self.refresh();
                }
            }
            // The shelf a touch names is the one the list looks at; the page
            // stays where it is, its face untouched.
            Action::MusicFilter(filter) => {
                self.state.music_filter = filter;
                self.refresh();
                // The online shelf loads a first page by itself
                // so it never stands blank; typing + Enter
                // searches for real.
                if filter == MusicFilter::Online
                    && self.state.music_online.is_empty()
                    && self.state.music_online_status.is_empty()
                {
                    self.state.music_online_status =
                        "正在搜索 GD音乐台（非官方免费源）…".to_string();
                    return vec![Effect::MusicSearch(self.state.music_query.to_string())];
                }
            }
            Action::MusicOnlinePick(at) => {
                if let Some(song) = self.state.music_online.get(at).cloned() {
                    // Queue = the online list, so prev/next walk
                    // it instead of the local songs (media45;
                    // before, next wrapped into local/same).
                    self.state.music_queue = self.state.music_online.clone();
                    self.state.music_current = Some(at);
                    self.state.music_playing = true;
                    self.state.music_pos_sec = 0;
                    self.state.music_dur_sec = song.dur_sec;
                    self.state.music_face = MusicFace::Play;
                    self.refresh();
                    return vec![Effect::MusicPlay(song.path)];
                }
            }
            Action::MusicOnlinePage(delta) => {
                let page = self.state.music_online_page as i32 + delta;
                self.state.music_online_page = page.max(0) as usize;
                self.refresh();
            }
            Action::MusicPick(at) => {
                if let Some(song) = self.state.music_songs.get(at) {
                    let path = song.path.clone();
                    self.state.music_queue = self.state.music_songs.clone();
                    self.state.music_current = Some(at);
                    self.state.music_playing = true;
                    self.state.music_pos_sec = 0;
                    self.state.music_dur_sec = self.state.music_songs[at].dur_sec;
                    self.state.music_face = MusicFace::Play;
                    self.refresh();
                    return vec![Effect::MusicPlay(path)];
                }
            }
            Action::MusicToggle => {
                if self.state.music_current.is_some() {
                    self.state.music_playing = !self.state.music_playing;
                    let paused = !self.state.music_playing;
                    self.refresh();
                    return vec![Effect::MusicPause(paused)];
                }
            }
            Action::MusicNext | Action::MusicPrev => {
                let count = self.state.music_queue.len();
                if count > 0 {
                    let at = match self.state.music_current {
                        Some(cur) if action == Action::MusicNext => (cur + 1) % count,
                        Some(cur) => (cur + count - 1) % count,
                        None => 0,
                    };
                    if let Some(song) = self.state.music_queue.get(at).cloned() {
                        self.state.music_current = Some(at);
                        self.state.music_playing = true;
                        self.state.music_pos_sec = 0;
                        self.state.music_dur_sec = song.dur_sec;
                        self.state.music_face = MusicFace::Play;
                        self.refresh();
                        return vec![Effect::MusicPlay(song.path)];
                    }
                }
            }
            Action::TasksFace(face) => {
                if self.state.tasks_face != face {
                    self.face_turn = self.face_snapshot(now);
                    self.state.tasks_face = face;
                    self.refresh();
                }
            }
            // Nothing on the list can be ended yet: the apps on it are demo
            // ones, so the page says where it stands rather than swallowing
            // the touch.
            Action::EndTask(_) => {
                let said = self.state.lang.pick(texts::tasks::CANNOT_END);
                self.say(said, now);
            }
            Action::StoreFace(face) => {
                if self.state.store_face != face {
                    let from = StoreFace::ALL
                        .iter()
                        .position(|f| *f == self.state.store_face)
                        .unwrap_or(0);
                    let to = StoreFace::ALL.iter().position(|f| *f == face).unwrap_or(0);
                    self.face_turn = self.face_snapshot(now);
                    self.state.store_face = face;
                    // The pill goes to the face just touched at the pace the
                    // page turns at, so the two read as one move.
                    self.slide_foot(now, from, to);
                    self.refresh();
                }
            }
            Action::StorePick(at) => {
                if let Some(app) = self.state.store_apps.get(at) {
                    self.state.store_detail = Some(app.id.clone());
                    self.refresh();
                }
            }
            Action::StoreDetailBack => {
                self.state.store_detail = None;
                self.refresh();
            }
            Action::StoreInstall => {
                if self.state.store_busy {
                    return Vec::new();
                }
                if let Some(app) = self
                    .state
                    .store_detail
                    .as_ref()
                    .and_then(|id| self.state.store_apps.iter().find(|a| &a.id == id))
                    .cloned()
                {
                    self.state.store_busy = true;
                    self.state.store_status = format!("正在下载 {}…", app.name);
                    self.refresh();
                    return vec![Effect::StoreInstall(app)];
                }
            }
            Action::StoreConfirmFlash => {
                // The one explicit confirm a zip/update needs:
                // only now is the installer handed the file,
                // and its own swipe-confirm still gates it.
                if let Some((_, path)) = self.state.store_pending.take() {
                    self.state.store_detail = None;
                    self.refresh();
                    return vec![Effect::InstallPath(path)];
                }
            }
            Action::StoreUninstall => {
                if self.state.store_busy {
                    return Vec::new();
                }
                if let Some(app) = self
                    .state
                    .store_detail
                    .as_ref()
                    .and_then(|id| self.state.store_apps.iter().find(|a| &a.id == id))
                    .cloned()
                {
                    self.state.store_busy = true;
                    self.refresh();
                    return vec![Effect::StoreUninstall(app)];
                }
            }
            Action::StoreCancel => {
                return vec![Effect::StoreCancel];
            }
            Action::StoreRetry => {
                if !self.state.store_busy {
                    self.state.store_busy = true;
                    self.state.store_status = "正在连接 ovo1179 商店…".to_string();
                    self.refresh();
                    return vec![Effect::StoreLoad];
                }
            }
            Action::StoreCategory(at) => {
                let cats = skyward_net::store::categories(&self.state.store_apps);
                self.state.store_category = if at == 0 {
                    String::new()
                } else {
                    cats.get(at - 1).cloned().unwrap_or_default()
                };
                self.refresh();
            }
            Action::StoreSearchToggle => {
                self.state.store_search = true; // tap opens; Enter/hide closes (down+up must not toggle twice)
                self.refresh();
            }
            Action::ClockFace(face) => {
                if self.state.clock.face != face {
                    self.face_turn = self.face_snapshot(now);
                    self.state.clock.face = face;
                    self.refresh();
                }
            }
            // The face shown goes on counting, or stops where it is. The
            // stopwatch keeps what it counted; the timer keeps what it has
            // left, and one that has run out starts again from its length.
            Action::ClockGo => {
                let clock = &mut self.state.clock;
                match clock.face {
                    ClockFace::Stopwatch => match clock.stop_since {
                        Some(_) => {
                            clock.stop = clock.stopwatch(now);
                            clock.stop_since = None;
                            clock.hand.follow(false, now);
                        }
                        None => {
                            clock.stop_since = Some(now);
                            clock.hand.follow(true, now);
                        }
                    },
                    ClockFace::Timer => match clock.left_since {
                        Some(_) => {
                            clock.left = clock.timer(now);
                            clock.left_since = None;
                            // A count held here stays held if the ruler is
                            // moved while it is paused.
                            clock.timer_paused = true;
                            clock.timer_hand.follow(false, now);
                        }
                        None if clock.span == 0 => {}
                        None => {
                            if clock.left == 0 {
                                clock.left = clock.span;
                            }
                            clock.left_since = Some(now);
                            clock.timer_paused = false;
                            clock.timer_hand.follow(true, now);
                        }
                    },
                }
                self.refresh();
            }
            Action::ClockReset => {
                let clock = &mut self.state.clock;
                match clock.face {
                    ClockFace::Stopwatch => {
                        // Sweep the hand back from where it stands before
                        // the count is cleared: the angle comes from `stop`,
                        // which is about to go to nothing.
                        let from = clock.hand_deg(now);
                        clock.hand.reset(from, now);
                        clock.stop = 0;
                        clock.stop_since = None;
                        clock.laps.clear();
                        clock.paper = 0;
                    }
                    ClockFace::Timer => {
                        // The hand and the ruler are both carried home
                        // rather than put there: the hand's angle comes from
                        // the count, which is about to go, and the two
                        // sweeps run together.
                        clock.reset_timer_hand(now);
                        clock.sweep_ruler(now);
                        clock.span = 0;
                        clock.left = 0;
                        clock.left_since = None;
                        clock.timer_paused = false;
                    }
                }
                self.refresh();
            }
            // The timer's notice is put away by its own key: the long motor
            // note stops, and the timer goes back to nothing on its ruler.
            Action::TimerDoneOk => {
                self.close_sheet(now);
                let clock = &mut self.state.clock;
                clock.reset_timer_hand(now);
                clock.sweep_ruler(now);
                clock.span = 0;
                clock.left = 0;
                clock.left_since = None;
                clock.timer_paused = false;
                self.refresh();
                return vec![Effect::TimerAlarm { on: false }];
            }
            // A power-menu entry: the menu goes, and the key asks for a word
            // first. Putting the menu away is a tap on the ground, not a key.
            Action::PowerMenuChoice(choice) => {
                self.hide_power_menu();
                let (title, body, rows) = power::power_confirm(choice, l);
                self.show_sheet(title, body, rows, now);
            }
            // The cancelling key of a sheet: it goes, and whatever was under
            // it — desktop, app or lock — carries on untouched.
            Action::SheetCancel => self.close_sheet(now),
            // A running stopwatch takes an entry: the run since the entry
            // before, and the whole of what it has counted.
            Action::ClockLap => {
                let clock = &mut self.state.clock;
                if clock.stop_since.is_some() {
                    let total = clock.stopwatch(now);
                    let split = total - clock.laps.last().map_or(0, |lap| lap.total);
                    if clock.laps.len() == CLOCK_LAPS {
                        clock.laps.remove(0);
                    }
                    clock.laps.push(Lap { split, total });
                    // The entry just taken is the one to see: the paper
                    // drops to its foot as a till's paper comes out.
                    clock.paper = clock.laps.len();
                    self.refresh();
                }
            }
            // The timer is set by the minute, up to the ruler's three hours,
            // while it is stopped; what it has left follows the length set.
            Action::ClockSpan(minutes) => {
                let minutes = minutes.clamp(CLOCK_LEAST, CLOCK_MOST);
                let clock = &mut self.state.clock;
                clock.ruler = minutes as u32 * RULER_UNITS;
                clock.ruler_slide = None;
                clock.ruler_land = None;
                clock.span = minutes * 60_000;
                if clock.left_since.is_none() {
                    clock.left = clock.span;
                    clock.timer_paused = false;
                }
                self.refresh();
            }
            // The sound chosen is kept by its key; the page lists the keys
            // in the order it shows them, so the place is all there is. The
            // page stays, as the language page's does, with its tick moved.
            Action::ClockSound(at) => {
                let l = self.state.lang;
                if let Some((key, _)) = crate::pages::timer_sounds(&self.state, l).get(at) {
                    self.state.timer_sound = key.clone();
                    self.refresh();
                }
            }
            // A wallpaper is kept by its key and shown at once: the pages
            // list the keys in the order the pick page shows them, so the
            // place is all the touch needs to carry. The runtime decodes
            // the picture the key names.
            Action::Wallpaper { desk, at } => {
                let pick = if desk {
                    crate::pages::PersonalPick::Desk
                } else {
                    crate::pages::PersonalPick::Lock
                };
                if let Some(key) = crate::pages::pick_keys(&self.state, pick).get(at).cloned() {
                    if desk {
                        self.state.desk_wallpaper = key.clone();
                    } else {
                        self.state.lock_wallpaper = key.clone();
                    }
                    self.refresh();
                    return vec![Effect::Wallpaper { desk, key }];
                }
            }
            // A picture of the owner's own: open the file chooser for that
            // wallpaper. Storage is the only place it looks, and it needs
            // the data partition decrypted first — without it there is
            // nothing to pick from, and the chooser would only say it
            // cannot be read.
            Action::WallpaperCustom { desk } => {
                if !self.state.place_open(Place::Storage) {
                    self.say(self.state.lang.pick(texts::decrypt::NEEDED), now);
                    return Vec::new();
                }
                self.state.choose_wallpaper = Some(desk);
                return self.act(Action::Open(Screen::Choose(Place::Storage)), now);
            }
            // The switch moves at once; the runtime then tells how the WLAN
            // came up, or went off. How it was turned is kept between
            // starts.
            Action::Toggle(Switch::Wlan) => {
                let w = self
                    .state
                    .wlan
                    .as_mut()
                    .expect("the WLAN switch shows on a phone whose WLAN is brought up");
                let on = matches!(w.power, Power::Off | Power::Failed(_));
                *w = Wlan {
                    power: if on { Power::Starting } else { Power::Off },
                    ..Wlan::default()
                };
                self.state.wlan_on = on;
                self.state.asked_join = None;
                self.refresh();
                return vec![Effect::Wlan(on)];
            }
            // The zone the system's gave the clock stays as the one chosen,
            // where it is one the pages list.
            Action::Toggle(Switch::SystemTimeZone) => {
                if self.state.follow_system_zone
                    && let Some(at) = self.state.zone_listed()
                {
                    self.state.time_zone = at;
                }
                self.state.follow_system_zone.toggle();
                self.refresh();
            }
            // The name the desktop calls the recovery by follows the page's
            // title where it is asked to. The arrangement is written the
            // moment it changes, as every other change to it is, so the
            // choice outlives the run.
            Action::Toggle(Switch::TitleOnDesktop) => {
                self.state.home.title_on_desktop = !self.state.home.title_on_desktop;
                self.refresh();
                return vec![Effect::SaveHome];
            }
            Action::Toggle(switch) => {
                let on = match switch {
                    Switch::Vibrate => &mut self.state.vibrate,
                    Switch::FileTransfer => &mut self.state.file_transfer,
                    Switch::Adb => &mut self.state.adb,
                    Switch::Compress => &mut self.state.compress,
                    Switch::Verify => &mut self.state.verify,
                    Switch::Signature => &mut self.state.check_signature,
                    Switch::KeepRecovery => &mut self.state.keep_recovery,
                    Switch::ShowPassword => &mut self.state.show_password,
                    Switch::VolumeKeys => &mut self.state.volume_keys,
                    Switch::ClockTicking => &mut self.state.clock_ticking,
                    Switch::ClockTickingBackground => &mut self.state.clock_ticking_background,
                    Switch::Mute => &mut self.state.muted,
                    Switch::KeepBackups => &mut self.state.keep_backups,
                    Switch::KeepSystems => &mut self.state.keep_systems,
                    Switch::Wlan | Switch::SystemTimeZone | Switch::TitleOnDesktop => {
                        unreachable!("the switch is turned above")
                    }
                };
                *on = !*on;
                let now_on = *on;
                self.refresh();
                match switch {
                    Switch::FileTransfer => return vec![Effect::FileTransfer(now_on)],
                    Switch::Adb => return vec![Effect::Adb(now_on)],
                    _ => {}
                }
            }
            Action::MountToggle(i) => {
                if self.state.mount_failure.take().is_some() {
                    self.refresh();
                }
                let row = &self
                    .state
                    .mounts
                    .as_ref()
                    .expect("a partition toggled is one the page lists")[i];
                let base = row.base.clone();
                return vec![if row.mounted {
                    Effect::Unmount(base)
                } else {
                    Effect::Mount(base)
                }];
            }
            Action::MagiskOpen(i) => {
                self.state.magisk_selected = Some(i);
                self.open(Screen::MagiskModule);
            }
            Action::MagiskToggle(i) => {
                let modules = self
                    .state
                    .magisk_modules
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .expect("a module toggled is one the page lists");
                let module = &modules[i];
                return vec![Effect::MagiskSetEnabled {
                    id: module.id.clone(),
                    enabled: !module.enabled,
                }];
            }
            Action::MagiskRefresh => return vec![Effect::ReadMagiskModules],
            Action::VivoToggle(i) => {
                self.state.vivo_patches[i] = !self.state.vivo_patches[i];
                self.refresh();
            }
            Action::RebootTarget(i) => {
                self.state.reboot = i;
                // What emergency download does stands above its control,
                // which the page eases on to where the screen cannot hold
                // both under the choices. The choice is a place in the
                // targets this phone offers, EDL only where it knows it.
                let which = reboot_confirm(targets(self.state.edl)[i]);
                if which == Confirm::Edl {
                    self.bring = Some((Action::Confirm(which), Some(now)));
                }
                self.refresh();
            }
            // The arrangement's reset asks for a word in a card, as the
            // power menu's choices do: the card's key does the work, and
            // the one beside it leaves everything as it was.
            Action::AskResetHome => {
                let body = l.pick(texts::arrange::RESET_ASK).to_string();
                let rows = vec![vec![
                    (texts::common::CANCEL, Action::SheetCancel),
                    (texts::arrange::RESET, Action::Confirm(Confirm::ResetHome)),
                ]];
                self.show_sheet(texts::arrange::RESET, body, rows, now);
            }
            // The page's title, asked for in a card that takes the words
            // themselves. The line comes filled with the title the page goes
            // by, and empty where it goes by the one the code gives it: what
            // the hint says is the name it would have without one.
            Action::AskHomeTitle => {
                let field = dialog::SheetField {
                    text: self.state.home.title.clone().into(),
                    hint: crate::pages::HOME_TITLE,
                    enter: texts::common::OK,
                };
                let rows = vec![vec![
                    (texts::common::CANCEL, Action::SheetCancel),
                    (texts::common::OK, Action::SetHomeTitle),
                ]];
                self.sheet = Some(dialog::Sheet::asking(
                    texts::arrange::TITLE,
                    rows,
                    field,
                    now,
                ));
                self.dirty = true;
                self.stir(now);
            }
            // The words typed are the title, and the page is kept as it now
            // stands: empty is the one the code names, which is what the
            // page read before anyone typed in it.
            Action::SetHomeTitle => {
                let typed = self
                    .sheet
                    .as_ref()
                    .and_then(|s| s.field.as_ref())
                    .map_or_else(String::new, |f| f.text.trim().to_string());
                self.state.home.title = typed;
                self.close_sheet(now);
                self.refresh();
                return vec![Effect::SaveHome];
            }
            // Putting the settings back asks the same way: nothing changes
            // until the card's key is touched, and the one beside it leaves
            // the phone as it stands.
            Action::AskRestoreSettings => {
                let body = l.pick(texts::settings::RESTORE_ASK).to_string();
                let rows = vec![vec![
                    (texts::common::CANCEL, Action::SheetCancel),
                    (texts::settings::RESTORE, Action::RestoreSettings),
                ]];
                self.show_sheet(texts::settings::RESTORE, body, rows, now);
            }
            Action::RestoreSettings => return vec![Effect::RestoreSettings],
            Action::WipeItem(item) => {
                let k = WIPES
                    .iter()
                    .position(|&w| w == item)
                    .expect("the page offers only what it lists");
                self.state.wipe[k] = !self.state.wipe[k];
                self.refresh();
            }
            // What the reset chosen wipes and keeps shows under the
            // choices, to be read on the way down to its control.
            Action::ResetKeep(keep) => {
                self.state.reset_keep = Some(keep);
                self.refresh();
            }
            // A reset that cannot start yet says what it waits for.
            Action::Confirm(Confirm::FactoryReset) if self.reset_waits(now) => {}
            Action::Confirm(_) => self.say(l.pick(texts::toast::SLIDE_RIGHT), now),
            Action::Slider(_) | Action::Pattern => {}
            Action::Sideload => match self.state.install {
                Install::Idle | Install::Finished { .. } => {
                    self.begin_install(Install::Starting, Source::Computer, None);
                    if self.screen() == Screen::Installing {
                        self.refresh();
                    } else {
                        self.open(Screen::Installing);
                    }
                    return vec![Effect::Sideload];
                }
                _ => self.say(l.pick(INSTALL_UNFINISHED), now),
            },
            Action::FlashPartition(k) => {
                if let Install::Choosing(choice) = &mut self.state.install {
                    // An image larger than the partition it is tapped on
                    // is refused here, before it is chosen: the row stays
                    // on the partition the image fits, or the one the
                    // image is suggested for, and the owner is told why.
                    match choice.partitions.get(k) {
                        Some(candidate) if candidate.fits => {
                            choice.partition = Some(k);
                            self.refresh();
                        }
                        Some(_) => self.say(l.pick(texts::toast::IMAGE_TOO_LARGE), now),
                        None => {}
                    }
                }
            }
            // The partition table stands open on the installing page, so
            // there is no choosing-by-hand row left to open it; the action
            // stays for the pages that still name it.
            Action::FlashManual => {}
            Action::FlashSlots(pick) => {
                if let Install::Choosing(choice) = &mut self.state.install {
                    choice.pick = pick;
                    self.refresh();
                }
            }
            Action::SystemSize(k) => {
                if let Install::SystemChoosing(choice) = &mut self.state.install {
                    choice.size = k;
                    self.refresh();
                }
            }
            Action::PickSystem(who) => {
                if self.state.systems_work.is_none() {
                    self.state.system_pick = Some(who);
                    self.state.asking_delete = false;
                    self.state.confirm = 0.0;
                    self.refresh();
                }
            }
            // The 确定 of a power confirmation: the sheet falls back as the
            // phone leaves for the target. Off a sheet this is harmless.
            Action::RebootTo(target) => {
                self.close_sheet(now);
                return vec![Effect::Reboot(target)];
            }
            // The 确定 of the power menu's own confirmations: the sheet falls
            // and the page goes black first, and the phone is asked to leave
            // once the black is whole — a beat later, in `tick`.
            Action::PowerExit(target) => {
                self.close_sheet(now);
                self.power_exit = Some(power::PowerExit {
                    target,
                    since: now,
                    fired: false,
                });
                self.dirty = true;
                self.stir(now);
                return Vec::new();
            }
            Action::EnterRecovery => return vec![Effect::EnterRecovery],
            Action::Dismiss => {
                self.go_home();
                return vec![Effect::Dismiss];
            }
            Action::PickEntry(op) => {
                let path = self.entry_path();
                self.state.clip = Some(Clip {
                    op,
                    paths: vec![path],
                });
                return self.back(now);
            }
            Action::OpenFolderMenu => {
                self.state.folder_menu = true;
                self.refresh();
            }
            Action::TickEntries => {
                self.close_menu();
                self.set_ticking(true);
            }
            Action::NewFolder | Action::NewFile => {
                self.close_menu();
                self.state.new_name.clear();
                self.state.layer = Layer::Letters;
                self.open(if action == Action::NewFolder {
                    Screen::NewFolder
                } else {
                    Screen::NewFile
                });
            }
            Action::TickEntry(i) => {
                let name = self.state.files.entry(i).name.clone();
                let ticked = self
                    .state
                    .ticked
                    .as_mut()
                    .expect("an entry is ticked while the folder has its entries ticked");
                if !ticked.remove(&name) {
                    ticked.insert(name);
                }
                self.refresh();
            }
            Action::TickAll => {
                let entries = self
                    .state
                    .files
                    .entries
                    .as_ref()
                    .expect("entries are ticked in a folder that was read");
                let ticked = self
                    .state
                    .ticked
                    .as_mut()
                    .expect("all are ticked while the folder has its entries ticked");
                if ticked.len() == entries.len() {
                    ticked.clear();
                } else {
                    ticked.extend(entries.iter().map(|e| e.name.clone()));
                }
                self.refresh();
            }
            Action::PickTicked(op) => {
                let paths = self.ticked_paths();
                if paths.is_empty() {
                    self.say(l.pick(texts::toast::CHOOSE_ENTRIES), now);
                } else {
                    self.state.clip = Some(Clip { op, paths });
                    self.set_ticking(false);
                }
            }
            Action::DeleteTicked => {
                if self.ticked_paths().is_empty() {
                    self.say(l.pick(texts::toast::CHOOSE_ENTRIES), now);
                } else {
                    self.state.confirm = 0.0;
                    self.open(Screen::DeleteEntries);
                }
            }
            // A folder cannot go inside itself, and entries moved to the
            // folder they are in stay put: they stay picked for another
            // folder.
            Action::Paste => {
                let clip = self
                    .state
                    .clip
                    .clone()
                    .expect("only picked entries are pasted");
                let folder = std::path::Path::new(&self.state.files.path);
                let named = |path: &String| file_name(path).unwrap_or_else(|| path.clone());
                let staying = clip.op == FileOp::Move
                    && clip
                        .paths
                        .iter()
                        .all(|p| std::path::Path::new(p).parent() == Some(folder));
                if let Some(around) = clip.paths.iter().find(|p| folder.starts_with(p)) {
                    self.say(&texts::toast::inside_itself(l, named(around)), now);
                } else if let (true, [one]) = (staying, &clip.paths[..]) {
                    self.say(&texts::toast::already_there(l, named(one)), now);
                } else if staying {
                    self.say(l.pick(texts::toast::ALL_ALREADY_THERE), now);
                } else {
                    return vec![Effect::Paste {
                        op: clip.op,
                        paths: clip.paths,
                        into: self.state.files.path.clone(),
                        clash: None,
                    }];
                }
            }
            Action::Unpick => {
                self.state.clip = None;
                self.refresh();
            }
            Action::RenameEntry => {
                self.state.new_name = self
                    .state
                    .file
                    .as_ref()
                    .expect("the file page shows an entry")
                    .name
                    .as_str()
                    .into();
                self.state.layer = Layer::Letters;
                self.open(Screen::Rename);
            }
            Action::EditEntry => return vec![Effect::OpenText(self.entry_path())],
            Action::InstallEntry => {
                let size = self
                    .state
                    .file
                    .as_ref()
                    .expect("the file page shows an entry")
                    .size;
                return self.install_opened(self.entry_path(), size, now);
            }
            Action::SaveText | Action::LeaveEditor { save: true } => {
                self.leaving_saved = action != Action::SaveText;
                let ed = self
                    .state
                    .editor
                    .as_ref()
                    .expect("the editor page shows a file");
                return vec![Effect::SaveText {
                    path: ed.path.clone(),
                    bytes: ed.bytes(),
                }];
            }
            Action::LeaveEditor { save: false } => self.leave_editor(),
            Action::OpenPermissions => self.open(Screen::Permissions),
            Action::ModeBit(bit) => {
                let mode = self
                    .state
                    .file
                    .as_ref()
                    .expect("the permissions page shows an entry")
                    .mode;
                return vec![Effect::SetMode {
                    path: self.entry_path(),
                    mode: (mode ^ bit) & 0o7777,
                }];
            }
            Action::AskDelete => {
                self.state.asking_delete = true;
                self.state.confirm = 0.0;
                self.refresh();
            }
            Action::Resolve(choice) => {
                let Clash {
                    clip, into, taken, ..
                } = self.state.clash.take().expect("a choice answers a clash");
                self.leave(true);
                self.stack.pop();
                self.settle_page();
                self.refresh();
                // Skipping every entry picked leaves nothing to do.
                if choice == ClashChoice::Skip && taken.len() == clip.paths.len() {
                    self.state.clip = None;
                    return Vec::new();
                }
                return vec![Effect::Paste {
                    op: clip.op,
                    paths: clip.paths,
                    into,
                    clash: Some(choice),
                }];
            }
            Action::StopJob => {
                let job = self
                    .state
                    .job
                    .as_mut()
                    .expect("only work under way is stopped");
                if job.outcome.is_none() && !job.stopping {
                    job.stopping = true;
                    self.refresh();
                    return vec![Effect::StopJob];
                }
            }
            Action::StopRelabel => {
                let job = self
                    .state
                    .relabel
                    .as_mut()
                    .expect("only work under way is stopped");
                if job.outcome.is_none() && !job.stopping {
                    job.stopping = true;
                    self.refresh();
                    return vec![Effect::StopRelabel];
                }
            }
            Action::OpenFilesystem(k) => {
                self.state.fs_chosen = k;
                self.state.fs_action = FsAction::Repair;
                self.open(Screen::Filesystem);
            }
            Action::ChooseFs(choice) => {
                let row = self
                    .fs_row()
                    .expect("the page of a partition shows one that was read");
                let action = match choice {
                    FsChoice::Repair => FsAction::Repair,
                    FsChoice::Remake(k) => FsAction::Remake(row.others[k].clone()),
                };
                self.state.fs_action = action;
                self.refresh();
            }
            Action::ScreenOff(k) => {
                self.state.screen_off = k;
                self.refresh();
            }
            Action::TimeZone(k) => {
                self.state.time_zone = k;
                self.state.follow_system_zone = false;
                self.refresh();
            }
            Action::Language(l) => {
                self.state.lang = l;
                self.state.language_chosen = true;
                self.refresh();
            }
            Action::BackupPart(k) => {
                self.state.backup[k].toggle();
                self.refresh();
            }
            Action::BackupTo(place) => {
                self.state.backup_to = place;
                self.refresh();
            }
            // All a backup holds is ticked to restore at first.
            Action::OpenBackup(i) => {
                let entry = self.state.backups[i].clone();
                let parts = entry.held.as_ref().map_or([false; 5], |h| h.parts);
                self.state.restore = Some((entry, parts));
                self.state.asking_delete = false;
                self.open(Screen::RestoreBackup);
            }
            Action::RestorePart(k) => {
                let (_, parts) = self
                    .state
                    .restore
                    .as_mut()
                    .expect("the restore page shows a backup");
                parts[k].toggle();
                self.refresh();
            }
            Action::NameBackup(field) => self.name_backup(field),
            Action::TypeIntoBackup(field) => {
                let naming = self
                    .state
                    .naming
                    .as_mut()
                    .expect("the fields are on the page that names a backup");
                if naming.field != field {
                    naming.field = field;
                    self.refresh();
                }
            }
            Action::StopBackup => {
                let job = self
                    .state
                    .backup_job
                    .as_mut()
                    .expect("only work under way is stopped");
                if job.outcome.is_none() && !job.stopping {
                    job.stopping = true;
                    self.refresh();
                    return vec![Effect::StopBackup];
                }
            }
            Action::LogPart(k) => {
                self.state.logs[k].toggle();
                self.refresh();
            }
            Action::LogsTo(k) => {
                self.state.logs_to = k;
                self.refresh();
            }
            Action::ExportLogs => {
                let (logs, storage) = (self.state.logs_chosen(), self.state.logs_to == 1);
                if self.state.logs_exporting.is_some() {
                    // One export at a time: it runs on the runtime's own
                    // thread, and the page shows how far it has come.
                } else if logs.is_empty() {
                    self.say(l.pick(texts::toast::CHOOSE_LOGS), now);
                } else if storage && !self.state.data.storage_open() {
                    self.say(l.pick(DECRYPT_FIRST), now);
                } else {
                    // Said at once, before the work starts: the export
                    // itself is the runtime's, off the pages' thread, and
                    // its steps are the phone's details and each log.
                    self.state.logs_exporting = Some((0, logs.len() + 1));
                    self.refresh();
                    return vec![Effect::ExportLogs { logs, storage }];
                }
            }
            Action::PickSlot(slot) => {
                self.state.next_slot = Some(slot);
                self.refresh();
            }
            Action::PinyinCandidate(ch) => self.pinyin_candidate(ch),
            Action::PinyinPhrase => self.pinyin_phrase(),
            Action::PinyinWord(at) => self.pinyin_word(at),
            Action::PinyinToggle => self.pinyin_toggle(),
            Action::HideKeyboard => self.hide_keyboard(),
            Action::ShowKeyboard => {
                if self.state.keyboard_hidden {
                    self.state.keyboard_hidden = false;
                    self.refresh();
                }
            }
            Action::ShowSearchKeyboard => {
                if !self.state.search_keyboard || self.state.keyboard_hidden {
                    self.state.search_keyboard = true;
                    self.state.keyboard_hidden = false;
                    self.refresh();
                }
            }
            // A key let go once the screen lock takes nothing types nothing.
            Action::Type(_) if self.screen() == Screen::Decrypt && !self.lock_takes() => {}
            Action::Type(cap) if self.screen() == Screen::Terminal => return self.term_typed(cap),
            Action::Type(cap) if self.screen() == Screen::Editor => self.edit_typed(cap),
            Action::Type(cap) => return self.type_key(cap, now),
            Action::Edit(part) => self.edit_part(part, now),
            Action::TermKey(key) => {
                let Some(term) = self.term.as_mut() else {
                    return Vec::new();
                };
                let bytes = term.key(key);
                let running = term.running;
                self.refresh();
                if running && !bytes.is_empty() {
                    return vec![Effect::TermInput(bytes)];
                }
            }
            Action::ClearSearch => {
                self.state.search.clear();
                self.edits += 1;
                self.refresh();
            }
            Action::OpenEntry(i) => {
                let entry = self.state.files.entry(i).clone();
                match entry.kind {
                    FileKind::Folder { .. } | FileKind::Link { folder: true, .. } => {
                        let scroll = self.top().1;
                        self.state.files.leave(scroll);
                        return vec![Effect::ReadDir(self.state.files.inside(&entry.name))];
                    }
                    FileKind::File
                        if matches!(
                            files::file_type(&entry.name),
                            FileType::Text | FileType::Code
                        ) =>
                    {
                        return vec![Effect::OpenText(self.state.files.inside(&entry.name))];
                    }
                    _ if installs(&entry) => {
                        let path = self.state.files.inside(&entry.name);
                        return self.install_opened(path, entry.size, now);
                    }
                    FileKind::File | FileKind::Link { folder: false, .. } | FileKind::Special => {
                        self.state.file = Some(entry);
                        self.open(Screen::FileInfo);
                    }
                }
            }
            // A shell already running goes to the folder; otherwise one starts
            // there.
            Action::TerminalHere => {
                let folder = self.state.files.path.clone();
                let running = self.term.as_ref().is_some_and(|term| term.running);
                self.open(Screen::Terminal);
                self.state.layer = Layer::Letters;
                if running {
                    return vec![Effect::ShellTo(folder)];
                }
                self.shell_folder = folder.clone();
                return vec![Effect::StartShell(folder)];
            }
            Action::ChooseEntry(i) => {
                let screen = self.screen();
                let Screen::Choose(place) = screen else {
                    unreachable!("only a place's folder is chosen in")
                };
                let folder = self.state.folder(screen);
                let entry = folder.entry(i).clone();
                let path = folder.inside(&entry.name);
                match entry.kind {
                    FileKind::Folder { .. } | FileKind::Link { folder: true, .. } => {
                        let scroll = self.top().1;
                        self.state.folder_mut(screen).leave(scroll);
                        return vec![Effect::ReadPlace(place, path)];
                    }
                    FileKind::File | FileKind::Link { folder: false, .. } => {
                        // The chooser is picking a wallpaper of the owner's
                        // own: the file is the picture, not something to
                        // install. Only a PNG is taken — the runtime decodes
                        // nothing else — and anything else is refused where
                        // it stands, leaving the wallpaper as it was.
                        if let Some(desk) = self.state.choose_wallpaper {
                            self.state.choose_wallpaper = None;
                            if !entry.name.to_lowercase().ends_with(".png") {
                                self.say(self.state.lang.pick(PNG_ONLY), now);
                                return Vec::new();
                            }
                            return vec![Effect::WallpaperFile { desk, place, path }];
                        }
                        return self.install_file(place, path, entry.size, now);
                    }
                    FileKind::Special => unreachable!("a place lists no special files"),
                }
            }
            Action::OpenAncestor(depth) => {
                let screen = self.screen();
                if let Some(path) = self.state.folder(screen).ancestor(depth) {
                    return vec![match screen {
                        Screen::Choose(place) => Effect::ReadPlace(place, path),
                        _ => Effect::ReadDir(path),
                    }];
                }
            }
            Action::JoinNetwork(i) => {
                let w = self
                    .state
                    .wlan
                    .as_ref()
                    .expect("networks show on a phone whose WLAN is brought up");
                // A scan may have changed the list since the page was drawn.
                let Some(network) = w.networks.get(i).cloned() else {
                    return Vec::new();
                };
                if w.joined.as_ref().is_some_and(|j| j.ssid == network.ssid) {
                    return self.act(Action::OpenJoined, now);
                }
                // One joined before is joined with the password kept for
                // it, and no password is asked for.
                let kept = self.state.saved.of(&network).map(|n| n.password.clone());
                match (network.security, kept) {
                    (Security::Wep, _) => self.say(l.pick(texts::toast::WEP_UNSUPPORTED), now),
                    (Security::Enterprise, _) => {
                        self.say(l.pick(texts::toast::ENTERPRISE_UNSUPPORTED), now)
                    }
                    (_, Some(password)) => {
                        return vec![self.join_wlan(
                            network.ssid,
                            network.name,
                            network.security,
                            password,
                            true,
                        )];
                    }
                    (s, None) if s.password() => self.ask_password(network),
                    (_, None) => {
                        return vec![self.join_wlan(
                            network.ssid,
                            network.name,
                            network.security,
                            Secret::default(),
                            false,
                        )];
                    }
                }
            }
            Action::NetworkDetails(i) => {
                let w = self
                    .state
                    .wlan
                    .as_ref()
                    .expect("networks show on a phone whose WLAN is brought up");
                let Some(network) = w.networks.get(i).cloned() else {
                    return Vec::new();
                };
                self.state.details = Some(network);
                self.open(Screen::WlanNetwork);
            }
            // A network out of range is shown as it was joined.
            Action::SavedDetails(i) => {
                let Some(kept) = self.state.saved.all().get(i) else {
                    return Vec::new();
                };
                self.state.details = Some(Network {
                    ssid: kept.ssid.clone(),
                    name: kept.name(),
                    signal: 0,
                    frequency: 0,
                    bands: Default::default(),
                    security: kept.security,
                });
                self.open(Screen::WlanNetwork);
            }
            Action::OpenJoined | Action::JoinedDetails => {
                let w = self
                    .state
                    .wlan
                    .as_ref()
                    .expect("a network is chosen on a phone whose WLAN is brought up");
                let Some(j) = w.joined.clone() else {
                    return Vec::new();
                };
                // As found, where it still is; as it was chosen otherwise.
                let found = w.networks.iter().find(|n| n.ssid == j.ssid).cloned();
                let network = found.unwrap_or(Network {
                    ssid: j.ssid,
                    name: j.name,
                    signal: 0,
                    frequency: 0,
                    bands: Default::default(),
                    security: j.security,
                });
                if action == Action::OpenJoined && j.stage == Joining::WrongPassword {
                    self.ask_password(network);
                } else {
                    self.state.details = Some(network);
                    self.open(Screen::WlanNetwork);
                }
            }
            Action::LeaveNetwork => {
                let w = self
                    .state
                    .wlan
                    .as_ref()
                    .expect("a network is left on a phone whose WLAN is brought up");
                let Some(ssid) = w.joined.as_ref().map(|j| j.ssid.clone()) else {
                    return Vec::new();
                };
                if !self.state.left.contains(&ssid) {
                    self.state.left.push(ssid);
                }
                self.state.asked_join = None;
                let mut fx = self.back(now);
                fx.push(Effect::LeaveWlan);
                return fx;
            }
            Action::ForgetNetwork => {
                let ssid = self
                    .state
                    .details
                    .as_ref()
                    .expect("a network is forgotten on its details page")
                    .ssid
                    .clone();
                let w = self
                    .state
                    .wlan
                    .as_ref()
                    .expect("a network is forgotten on a phone whose WLAN is brought up");
                let joined = w.joined.as_ref().is_some_and(|j| j.ssid == ssid);
                self.state.saved.forget(&ssid);
                self.state.left.retain(|left| *left != ssid);
                let mut fx = self.back(now);
                if joined {
                    self.state.asked_join = None;
                    fx.push(Effect::LeaveWlan);
                }
                return fx;
            }
            Action::Rescan => return vec![Effect::ScanWlan],
            Action::AddNetwork => {
                self.state.adding = Some(Adding {
                    name: Line::default(),
                    security: Security::Open,
                    field: Field::Name,
                    choosing: false,
                });
                self.state.password.clear();
                self.state.show_password = false;
                self.state.layer = Layer::Letters;
                self.open(Screen::WlanAdd);
            }
            Action::TypeInto(field) => {
                // Tapping a field brings a hidden keyboard back.
                self.state.keyboard_hidden = false;
                let a = self
                    .state
                    .adding
                    .as_mut()
                    .expect("the fields are on the page that adds a network");
                if a.field != field {
                    a.field = field;
                    self.refresh();
                }
            }
            Action::ChooseSecurity => {
                self.state
                    .adding
                    .as_mut()
                    .expect("the protection is on the page that adds a network")
                    .choosing = true;
                // The page draws the row held down while its list is open.
                self.row_press = None;
                self.row_art = None;
                self.refresh();
            }
            Action::PickSecurity(security) => {
                let a = self
                    .state
                    .adding
                    .as_mut()
                    .expect("the protections open on the page that adds a network");
                a.security = security;
                a.choosing = false;
                // With no password to type, the keyboard types the name.
                if !security.password() {
                    a.field = Field::Name;
                }
                self.refresh();
            }
            // The keyboard types into the page's one field already; where
            // on it the finger is puts its cursor, as the touch is read.
            Action::Caret => {}
            Action::CloseChoices => {
                self.state
                    .adding
                    .as_mut()
                    .expect("the protections open on the page that adds a network")
                    .choosing = false;
                self.refresh();
            }
            // Asking takes a network, which the WLAN page joins.
            Action::CheckUpdate => {
                if !self.state.online() {
                    self.open(Screen::Wlan);
                    return self.arrive_at(Screen::Wlan);
                }
                if self.state.check != Check::Asking {
                    self.state.check = Check::Asking;
                    self.refresh();
                    return vec![Effect::CheckUpdate];
                }
            }
            // The package goes to internal storage, which the decrypt page
            // opens, over a network the WLAN page joins.
            Action::Download => {
                let release = self
                    .state
                    .newest()
                    .expect("the download is offered for the newest system")
                    .clone();
                if !self.state.data.storage_open() {
                    self.open(Screen::Decrypt);
                    return self.arrive_at(Screen::Decrypt);
                }
                if !self.state.online() {
                    self.open(Screen::Wlan);
                    return self.arrive_at(Screen::Wlan);
                }
                if !self.state.downloading() {
                    self.state.download = Some(DownloadJob {
                        progress: None,
                        rate: 0,
                        waiting: false,
                        outcome: None,
                        stopping: false,
                    });
                    self.refresh();
                    return vec![Effect::Download(release)];
                }
            }
            Action::StopDownload => {
                let job = self
                    .state
                    .download
                    .as_mut()
                    .expect("only a download under way is stopped");
                if job.outcome.is_none() && !job.stopping {
                    job.stopping = true;
                    self.refresh();
                    return vec![Effect::StopDownload];
                }
            }
            Action::InstallDownloaded => {
                let name = self
                    .state
                    .newest()
                    .expect("the package installed is the newest system's")
                    .name
                    .clone();
                let Have::Whole(size) = self.state.have else {
                    unreachable!("only a whole package is offered to install")
                };
                return self.install_file(Place::Storage, format!("{DOWNLOADS}/{name}"), size, now);
            }
            // Asking takes a network, which the WLAN page joins.
            Action::CheckSkyward => {
                if !self.state.online() {
                    self.open(Screen::Wlan);
                    return self.arrive_at(Screen::Wlan);
                }
                if self.state.skyward_check != SkywardCheck::Asking {
                    self.state.skyward_check = SkywardCheck::Asking;
                    self.refresh();
                    return vec![Effect::CheckSkyward];
                }
            }
            // The build goes into the recovery partitions an install may
            // write too, so one waits for the other.
            Action::UpdateSkyward => {
                let build = self
                    .state
                    .skyward_newest()
                    .and_then(|n| n.build.clone())
                    .expect("the update is offered for the newest release's build");
                if !self.state.online() {
                    self.open(Screen::Wlan);
                    return self.arrive_at(Screen::Wlan);
                }
                if !matches!(self.state.install, Install::Idle | Install::Finished { .. }) {
                    self.say(l.pick(INSTALL_UNFINISHED), now);
                    return Vec::new();
                }
                if !self.state.updating_skyward() {
                    self.state.skyward_job = Some(SkywardJob {
                        stage: None,
                        rate: 0,
                        waiting: false,
                        outcome: None,
                        stopping: false,
                    });
                    self.refresh();
                    return vec![Effect::UpdateSkyward(build)];
                }
            }
            // Only the download stops: writing, once begun, goes on to its
            // end.
            Action::StopSkywardUpdate => {
                let job = self
                    .state
                    .skyward_job
                    .as_mut()
                    .expect("only an update under way is stopped");
                if job.outcome.is_none()
                    && !job.stopping
                    && !matches!(job.stage, Some(SkywardStage::Write { .. }))
                {
                    job.stopping = true;
                    self.refresh();
                    return vec![Effect::StopSkywardUpdate];
                }
            }
            Action::Unavailable(text) => self.say(text, now),
            // Nothing to do, and nothing to say about it: the press has
            // already shown under the finger, which is all this control
            // promises until the page behind it exists.
            // A new group stands at the end of the page, empty, and the file
            // is written at once so a phone put down here keeps it.
            Action::NewHomeGroup => {
                self.state.home.new_group();
                self.refresh();
                return vec![Effect::SaveHome];
            }
            // An entry taken and let go without moving stays where it is;
            // only a long hold moves it.
            Action::GrabHome { .. } | Action::DropHome { .. } => {}
            // Out of sight, the entry keeps its place in the arrangement,
            // and the file is written at once as for a new group. 设置 stays
            // on the page — the recovery's own way in has to be there — so
            // the page gives it no remove to touch, and one asked for here
            // is turned away all the same.
            Action::RemoveHome { id } => {
                if id == "settings" {
                    return Vec::new();
                }
                self.state.home.hide(id);
                self.refresh();
                return vec![Effect::SaveHome];
            }
            Action::ShowHome { id } => {
                self.state.home.show(id);
                self.refresh();
                return vec![Effect::SaveHome];
            }
            // A group the page made can go once it stands empty; what it
            // held, if anything, is left where the code keeps the like.
            Action::DeleteGroup { at } => {
                if self.state.home.del_group(at) {
                    self.refresh();
                    return vec![Effect::SaveHome];
                }
            }
            Action::Idle => {}
        }
        Vec::new()
    }

    /// The field the keyboard types into on this page, where the page has
    /// fields: the lock's code is typed with no field to show it.
    pub(super) fn typing(&mut self) -> Option<&mut Line> {
        // A card that asks for words takes them first: it stands over the
        // page, and the page's own field is not the one being typed into.
        if self.sheet.as_ref().is_some_and(|s| s.field.is_some()) {
            return self
                .sheet
                .as_mut()
                .and_then(|s| s.field.as_mut())
                .map(|f| &mut f.text);
        }
        Some(match self.screen() {
            Screen::Search => &mut self.state.search,
            Screen::Music if self.state.music_filter == MusicFilter::Online => {
                &mut self.state.music_query
            }
            Screen::Store => &mut self.state.store_query,
            Screen::Editor => return self.state.editor.as_mut().and_then(Editor::bar_field),
            Screen::Rename | Screen::NewFolder | Screen::NewFile => &mut self.state.new_name,
            Screen::WlanPassword => &mut self.state.password,
            Screen::WlanAdd => {
                let a = self.state.adding.as_mut().expect("the page adds a network");
                match a.field {
                    Field::Name => &mut a.name,
                    Field::Password => &mut self.state.password,
                }
            }
            Screen::BackupName => {
                let naming = self.state.naming.as_mut().expect("the page names a backup");
                match naming.field {
                    BackupField::Name => &mut naming.name,
                    BackupField::Note => &mut naming.note,
                }
            }
            _ => return None,
        })
    }

    /// A character typed on this page's keyboard, or with none the key
    /// that takes one away: into the field where its cursor stands, or
    /// onto the end of the lock's code.
    fn typed(&mut self, ch: Option<char>) {
        if self.screen() == Screen::Decrypt {
            match ch {
                Some(ch) => self.state.code.push(ch),
                None => {
                    self.state.code.pop();
                }
            }
        } else {
            let field = self.typing().expect("the keyboard types into a field");
            match ch {
                Some(ch) => field.insert(ch),
                None => {
                    field.backspace();
                }
            }
        }
        self.edits += 1;
    }

    /// Put `text` in at the cursor of the page the keyboard types on:
    /// the editor's file, or the search, code, name or password field.
    fn pinyin_insert(&mut self, text: &str) {
        // The editor's own text, where no bar over it is being typed
        // into; a bar's field, and every other page's field, is the one
        // `typing` names. The lock's code is a string of its own.
        let editor_text = self.screen() == Screen::Editor
            && self.sheet.as_ref().is_none_or(|s| s.field.is_none())
            && self
                .state
                .editor
                .as_ref()
                .is_some_and(|ed| ed.bar.is_none());
        if editor_text {
            let ed = self
                .state
                .editor
                .as_mut()
                .expect("the editor page shows a file");
            for ch in text.chars() {
                ed.insert(ch);
            }
        } else if self.screen() == Screen::Decrypt {
            self.state.code.push_str(text);
        } else if let Some(field) = self.typing() {
            for ch in text.chars() {
                field.insert(ch);
            }
        }
        self.edits += 1;
    }

    /// Pick this pinyin candidate: the character goes in and its
    /// syllable leaves the buffer.
    fn pinyin_candidate(&mut self, ch: char) {
        let ch = self.state.pinyin.take_candidate(ch);
        self.pinyin_insert(&ch.to_string());
        self.refresh_rows(
            0,
            (self.theme().m.h as f32 - widgets::keyboard_height(&self.theme())).floor() as u32,
        );
    }

    /// Pick the phrase for the whole pinyin buffer: every syllable goes
    /// in at the cursor and the buffer empties, so `nihao` becomes 你好 in
    /// one tap rather than a character at a time.
    fn pinyin_phrase(&mut self) {
        let Some(phrase) = self.state.pinyin.take_phrase() else {
            return;
        };
        self.pinyin_insert(&phrase);
        self.refresh_rows(
            0,
            (self.theme().m.h as f32 - widgets::keyboard_height(&self.theme())).floor() as u32,
        );
    }

    /// Pick the word candidate at `at` in the bar's list: it goes
    /// in at the cursor and the buffer letters it stands for leave,
    /// any tail staying for the next syllable.
    fn pinyin_word(&mut self, at: usize) {
        let Some(word) = self.state.pinyin.take_candidate_at(at) else {
            return;
        };
        self.pinyin_insert(&word);
        self.refresh_rows(
            0,
            (self.theme().m.h as f32 - widgets::keyboard_height(&self.theme())).floor() as u32,
        );
    }

    /// Put the keyboard away with its hide key: the candidate bar
    /// goes with it and the page takes the whole screen. Search
    /// keeps its own flag (its results grow into the room, and
    /// tapping the field brings the keys back); other pages set
    /// `keyboard_hidden`, cleared by the pill at the foot, a tap on
    /// the field where it answers one, or opening another page.
    /// The pinyin buffer is kept, so typing resumes where it left.
    pub(super) fn hide_keyboard(&mut self) {
        self.pinyin_fling = None;
        if self.screen() == Screen::Search {
            self.state.search_keyboard = false;
        } else {
            self.state.keyboard_hidden = true;
        }
        self.refresh();
    }

    /// Turn the pinyin input method on or off. Turning it off commits
    /// what the buffer holds as its Latin letters first, so nothing
    /// typed is lost.
    pub(super) fn pinyin_toggle(&mut self) {
        if self.state.pinyin.enabled {
            let raw = self.state.pinyin.take_raw();
            self.state.pinyin.enabled = false;
            if !raw.is_empty() {
                self.pinyin_insert(&raw);
            }
        } else {
            self.state.pinyin.enabled = true;
        }
        self.refresh();
    }

    /// A key of the on-screen keyboard. A capital lasts one letter; return
    /// opens the first result of a search, and runs a terminal's command.
    fn type_key(&mut self, cap: Cap, now: u64) -> Vec<Effect> {
        let (l, layer) = (self.state.lang, self.state.layer);
        // While pinyin mode is on, letters go to the pinyin buffer and
        // Space takes the first candidate; the rest is handled below.
        if self.screen() == Screen::Decrypt {
            self.entering();
        }
        // The lock's keyboard offers no pinyin, and a buffer left on from
        // another page must not swallow the code.
        if self.state.pinyin.enabled && self.screen() != Screen::Decrypt {
            match pinyin::pinyin_key(&mut self.state.pinyin, cap, layer) {
                PinyinKey::Buffered => {
                    self.edits += 1;
                    let t = self.theme();
                    self.refresh_rows(
                        0,
                        (t.m.h as f32 - widgets::keyboard_height(&t)).floor() as u32,
                    );
                    return Vec::new();
                }
                PinyinKey::Insert(text) => {
                    // A candidate or the raw buffer goes in. A digit or
                    // symbol key that caused it still goes in after it,
                    // and a layer key still changes the layer; Space and
                    // Enter are spent by the commit itself.
                    self.pinyin_insert(&text);
                    match cap {
                        Cap::Char(ch) if !ch.is_ascii_alphabetic() => {}
                        Cap::Shift | Cap::Show(_) => {}
                        _ => {
                            let t = self.theme();
                            self.refresh_rows(
                                0,
                                (t.m.h as f32 - widgets::keyboard_height(&t)).floor() as u32,
                            );
                            return Vec::new();
                        }
                    }
                }
                PinyinKey::Pass => {}
            }
        }
        match cap {
            Cap::Char(ch) => {
                let shifted = self.state.layer == Layer::Shifted;
                self.typed(Some(if shifted { ch.to_ascii_uppercase() } else { ch }));
                if shifted {
                    self.state.layer = Layer::Letters;
                }
            }
            Cap::Space => self.typed(Some(' ')),
            Cap::Backspace => self.typed(None),
            Cap::Shift => {
                self.state.layer = if self.state.layer == Layer::Shifted {
                    Layer::Letters
                } else {
                    Layer::Shifted
                };
            }
            Cap::Lang => self.pinyin_toggle(),
            Cap::Hide => self.hide_keyboard(),
            Cap::Show(layer) => self.state.layer = layer,
            // A card that asks for words takes the return key as its own
            // key: the words are done, and the card does what it says.
            Cap::Enter if self.sheet.as_ref().is_some_and(|s| s.field.is_some()) => {
                return self.act(Action::SetHomeTitle, now);
            }
            Cap::Enter => match self.screen() {
                Screen::Music if self.state.music_filter == MusicFilter::Online => {
                    self.state.music_online_status =
                        "正在搜索 GD音乐台（非官方免费源）…".to_string();
                    self.refresh();
                    return vec![Effect::MusicSearch(self.state.music_query.to_string())];
                }
                Screen::Store => {
                    self.state.store_search = false;
                    self.refresh();
                }
                Screen::Search => {
                    if let Some(first) =
                        search::find_on(&self.state.search, l, |screen| self.state.offers(screen))
                            .first()
                    {
                        return self.act(Action::Open(first.screen), now);
                    }
                }
                Screen::Decrypt if self.state.code.is_empty() => {
                    self.say(l.pick(texts::toast::ENTER_LOCK), now)
                }
                Screen::Decrypt => {
                    let code = std::mem::take(&mut self.state.code);
                    return self.unlock(code);
                }
                // A name the folder cannot take is turned down here, in
                // the user's words; an unchanged one leaves the page.
                Screen::Rename => {
                    let name = self.state.new_name.to_string();
                    let current = &self
                        .state
                        .file
                        .as_ref()
                        .expect("the file page shows an entry")
                        .name;
                    let taken = self
                        .state
                        .files
                        .entries
                        .as_ref()
                        .is_ok_and(|entries| entries.iter().any(|e| e.name == name));
                    match name.as_str() {
                        "" => self.say(l.pick(texts::toast::ENTER_NAME), now),
                        "." | ".." => self.say(l.pick(texts::toast::NAME_DOTS), now),
                        _ if name.contains('/') => self.say(l.pick(texts::toast::NAME_SLASH), now),
                        _ if name == *current => return self.back(now),
                        _ if taken => self.say_taken(now),
                        _ => {
                            return vec![Effect::Rename {
                                path: self.entry_path(),
                                name,
                            }];
                        }
                    }
                }
                // So is the name of a folder or a file to make, which the
                // folder shown must not list already.
                screen @ (Screen::NewFolder | Screen::NewFile) => {
                    let name = self.state.new_name.to_string();
                    let taken = self
                        .state
                        .files
                        .entries
                        .as_ref()
                        .is_ok_and(|entries| entries.iter().any(|e| e.name == name));
                    let into = self.state.files.path.clone();
                    match name.as_str() {
                        "" => self.say(l.pick(texts::toast::ENTER_NAME), now),
                        "." | ".." => self.say(l.pick(texts::toast::NAME_DOTS), now),
                        _ if name.contains('/') => self.say(l.pick(texts::toast::NAME_SLASH), now),
                        _ if taken => self.say_taken(now),
                        _ if screen == Screen::NewFolder => {
                            return vec![Effect::MakeFolder { into, name }];
                        }
                        _ => return vec![Effect::MakeFile { into, name }],
                    }
                }
                Screen::BackupName => return self.backup_name_typed(now),
                // A password the network's protection cannot take is turned
                // down here; one it can goes, and the WLAN page shows how
                // joining goes.
                Screen::WlanPassword => {
                    let network = self
                        .state
                        .joining
                        .clone()
                        .expect("the password page is for a network");
                    match refused(l, network.security, &self.state.password) {
                        Some(why) => self.say(why, now),
                        None => {
                            let password = Secret(self.state.password.take());
                            let mut fx = self.back(now);
                            fx.push(self.join_wlan(
                                network.ssid,
                                network.name,
                                network.security,
                                password,
                                false,
                            ));
                            return fx;
                        }
                    }
                }
                // So is a name no network can have; the keyboard then types
                // into the field turned down.
                Screen::WlanAdd => {
                    let a = self.state.adding.as_mut().expect("the page adds a network");
                    let (field, why) = match a.name.len() {
                        0 => (
                            Field::Name,
                            Some(l.pick(texts::toast::ENTER_NETWORK_NAME).to_string()),
                        ),
                        n if n > SSID_MAX => (
                            Field::Name,
                            Some(texts::toast::network_name_long(l, SSID_MAX)),
                        ),
                        _ if a.security.password() => (
                            Field::Password,
                            refused(l, a.security, &self.state.password).map(str::to_string),
                        ),
                        _ => (Field::Name, None),
                    };
                    match why {
                        Some(why) => {
                            if a.field != field {
                                a.field = field;
                                self.refresh();
                            }
                            self.say(&why, now)
                        }
                        None => {
                            let (name, security) = (a.name.to_string(), a.security);
                            let password = match security.password() {
                                true => Secret(self.state.password.take()),
                                false => Secret::default(),
                            };
                            let mut fx = self.back(now);
                            fx.push(self.join_wlan(
                                name.clone().into_bytes(),
                                name,
                                security,
                                password,
                                false,
                            ));
                            return fx;
                        }
                    }
                }
                other => unreachable!("{other:?} shows no keyboard"),
            },
        }
        // What is typed shows above the keyboard, which stays as it was
        // while its keys do.
        if matches!(cap, Cap::Char(_) | Cap::Space | Cap::Backspace) && self.state.layer == layer {
            let t = self.theme();
            self.refresh_rows(
                0,
                (t.m.h as f32 - widgets::keyboard_height(&t)).floor() as u32,
            );
        } else {
            self.refresh();
        }
        Vec::new()
    }

    /// Ask what `action` asks, as a finger on the row that carries it does.
    /// A card that stands on a row below the fold is shown by the preview
    /// without dragging the page down to it first.
    pub fn ask(&mut self, action: Action, now: u64) -> Vec<Effect> {
        self.act(action, now)
    }

    /// What a swipe-to-confirm control slid to its end does.
    pub(super) fn confirmed(&mut self, which: Confirm, now: u64) -> Vec<Effect> {
        let (l, mut fx) = (self.state.lang, Vec::new());
        match which {
            // Each of the reboot page's two controls restarts only to what
            // the page showed with it: a knob slid while the choice moved
            // between emergency download and the rest restarts nothing. The
            // choice is a place in the targets this phone offers.
            Confirm::Reboot | Confirm::Edl => {
                let target = targets(self.state.edl)[self.state.reboot];
                if reboot_confirm(target) == which {
                    fx.push(Effect::Reboot(target));
                }
            }
            Confirm::Wipe => {
                let chosen: Vec<Wipe> = WIPES
                    .iter()
                    .zip(self.state.wipe)
                    .filter(|(_, on)| *on)
                    .map(|(&w, _)| w)
                    .collect();
                match chosen.is_empty() {
                    true => self.say(l.pick(texts::toast::CHOOSE_WIPE), now),
                    false => fx.push(Effect::Wipe(chosen)),
                }
            }
            Confirm::Install | Confirm::InstallWipe => {
                if let Install::Confirming { version, .. } = &self.state.install {
                    self.state.install = Install::Updating {
                        version: version.clone(),
                        stage: None,
                        overwriting: false,
                    };
                    fx.push(Effect::Install);
                    self.refresh();
                }
            }
            Confirm::RunScript => {
                if self.state.install == Install::ConfirmingScript {
                    self.state.install = Install::Scripting {
                        stage: None,
                        running: false,
                    };
                    fx.push(Effect::Install);
                    self.refresh();
                }
            }
            Confirm::Backup => {
                let s = &self.state;
                let refused = if !s.backup.contains(&true) {
                    Some(texts::toast::CHOOSE_BACKUP)
                } else if (s.backup[DATA_PART] || s.backup[MEDIA_PART]) && s.data != Data::Open {
                    Some(texts::toast::DECRYPT_TO_BACK_UP)
                } else if s.place_open(s.backup_to) {
                    None
                } else {
                    Some(match (s.backup_to, &s.usb_drive) {
                        (Place::Storage, _) if s.data == Data::Erased => DATA_ERASED,
                        (Place::Storage, _) => DECRYPT_FIRST,
                        (Place::UsbDrive, Some(UsbDrive::Unreadable(_))) => USB_DRIVE_UNREADABLE,
                        (Place::UsbDrive, _) => USB_DRIVE_WANTED,
                    })
                };
                let (name, note) = (s.backup_name.clone(), s.backup_note.clone());
                let backup = Effect::Backup {
                    parts: s.backup,
                    place: s.backup_to,
                    compress: s.compress,
                    verify: s.verify,
                    name,
                    note,
                };
                match refused {
                    Some(why) => self.say(l.pick(why), now),
                    None => fx.push(backup),
                }
            }
            Confirm::Restore => {
                let (entry, parts) = self
                    .state
                    .restore
                    .as_ref()
                    .expect("the restore page shows a backup");
                let restore = Effect::Restore {
                    place: entry.place,
                    name: entry.name.clone(),
                    parts: *parts,
                };
                // The files of the data partition and of internal storage go
                // back into a data partition that is open: one erased is
                // made again by the system, as it next starts.
                let files = parts[DATA_PART] || parts[MEDIA_PART];
                if !parts.contains(&true) {
                    self.say(l.pick(texts::toast::CHOOSE_RESTORE), now);
                } else if files && self.state.data == Data::Erased {
                    self.say(l.pick(texts::toast::RESTORE_ONCE_MADE), now);
                } else if files && self.state.data != Data::Open {
                    self.say(l.pick(texts::toast::DECRYPT_TO_RESTORE), now);
                } else {
                    fx.push(restore);
                }
            }
            Confirm::DeleteBackup => {
                let (entry, _) = self
                    .state
                    .restore
                    .as_ref()
                    .expect("the restore page shows a backup");
                fx.push(Effect::DeleteBackup {
                    place: entry.place,
                    name: entry.name.clone(),
                });
            }
            Confirm::Slot => match (&self.state.boot_slots, self.state.next_slot) {
                (Some(Ok(slots)), Some(pick)) if pick != slots.active => {
                    fx.push(Effect::SetSlot(pick))
                }
                (Some(Ok(slots)), _) => self.say(
                    &texts::toast::slot_already_next(l, slots.active.letter()),
                    now,
                ),
                _ => self.say(l.pick(texts::slot::UNREADABLE), now),
            },
            Confirm::FactoryReset => {
                if let (Some(keep), false) = (self.state.reset_keep, self.reset_waits(now)) {
                    fx.push(Effect::FactoryReset {
                        keep,
                        systems: self.state.keeps_systems(),
                    });
                }
            }
            // The Magisk module the module page shows is taken away, and
            // the list page is shown again with what is left.
            Confirm::MagiskRemove => {
                let modules = self
                    .state
                    .magisk_modules
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .expect("the module page shows a module");
                let module = &modules[self
                    .state
                    .magisk_selected
                    .expect("the module page shows a module")];
                fx.push(Effect::MagiskRemove {
                    id: module.id.clone(),
                });
                self.open(Screen::MagiskModules);
            }
            // The vivo anti-su patch is flashed with the patches switched
            // on: the stock boot image is backed up first, its kernel is
            // patched, and the patched image is written straight to the
            // boot partition.
            Confirm::VivoAutopatch => {
                let [su, mount, do_mount_check] = self.state.vivo_patches;
                fx.push(Effect::VivoAutopatch {
                    su,
                    mount,
                    do_mount_check,
                });
            }
            // The page starts over from what the code lists, and its file is
            // taken away so the next start finds the same page.
            Confirm::ResetHome => {
                self.state.home = crate::rechome::Rechome::of(&crate::rechome::HOME_ENTRIES);
                fx.push(Effect::RemoveHome);
                self.refresh();
            }
            Confirm::Merge => {
                if self.state.update == Standing::Waiting {
                    self.state.update = Standing::Merging(0.0);
                    self.refresh();
                    fx.push(Effect::Merge);
                }
            }
            Confirm::DeleteEntry => fx.push(Effect::Delete(vec![self.entry_path()])),
            Confirm::DeleteEntries => fx.push(Effect::Delete(self.ticked_paths())),
            // The partition has to be open; whether its users have unlocked
            // their own files makes no difference.
            Confirm::Relabel => match self.state.data {
                Data::Open | Data::Locked { .. } => fx.push(Effect::Relabel),
                Data::Opening => self.say(l.pick(DATA_OPENING), now),
                Data::Erased => self.say(l.pick(DATA_ERASED), now),
                Data::Closed | Data::Failed(_) => {
                    self.say(l.pick(texts::toast::OPEN_DATA_FIRST), now)
                }
            },
            // The data partition is reached through its own key whether or
            // not it is open, but not while it is being opened or erased.
            Confirm::Filesystem => {
                let row = self
                    .fs_row()
                    .expect("the page of a partition shows one that was read");
                let data = row.name == DATA_PARTITION;
                match (&self.state.fs_action, &self.state.data) {
                    (_, Data::Opening) if data => self.say(l.pick(DATA_OPENING), now),
                    (FsAction::Repair, Data::Erased) if data => self.say(l.pick(DATA_ERASED), now),
                    (action, _) => fx.push(Effect::Filesystem {
                        name: row.name.clone(),
                        action: action.clone(),
                    }),
                }
            }
            Confirm::Flash => {
                if let Install::Choosing(choice) = &self.state.install {
                    // An image larger than its partition is refused here,
                    // before anything is written: the installer checks it
                    // again, but the page should not offer the flash.
                    if choice.partition.is_some_and(|k| !choice.partitions[k].fits) {
                        self.say(l.pick(texts::toast::IMAGE_TOO_LARGE), now);
                        return fx;
                    }
                    if let Some(FlashTarget { name, place, .. }) = choice.chosen().cloned() {
                        fx.push(Effect::Flash {
                            partition: name.clone(),
                            place,
                            pick: choice.pick,
                        });
                        self.state.install = Install::Flashing {
                            partition: name,
                            stage: None,
                        };
                    }
                    self.refresh();
                }
            }
            Confirm::SwitchSystem => {
                if let (Some(Ok(systems)), Some(pick)) =
                    (&self.state.systems, self.state.system_pick)
                    && pick != starting(systems)
                {
                    fx.push(Effect::SwitchSystem(pick));
                    self.state.systems_work = Some(SystemsWork::Switching(pick));
                    self.state.system_pick = None;
                    self.refresh();
                }
            }
            Confirm::RemoveSystem => {
                fx.push(Effect::RemoveSystem);
                self.state.systems_work = Some(SystemsWork::Removing);
                self.state.asking_delete = false;
                self.state.system_pick = None;
                self.refresh();
            }
            Confirm::InstallSystem => {
                if let Install::SystemChoosing(choice) = &self.state.install {
                    fx.push(Effect::InstallSystem {
                        size: choice.sizes[choice.size],
                    });
                    self.state.install = Install::Systeming {
                        name: choice.name.clone(),
                        stage: None,
                    };
                    self.refresh();
                }
            }
        }
        fx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::*;

    /// The personalization page's wallpaper rows answer a touch: the key
    /// they name is kept in the state and sent to the runtime to draw,
    /// while the two sound rows still answer nothing.
    #[test]
    fn a_wallpaper_row_sets_the_picture_and_the_sound_rows_do_not() {
        use skyward_config::WallpaperName;
        let (f, i) = (fonts(), info());
        let mut app = App::new(
            Screen::Personal(crate::pages::PersonalPick::Desk),
            W,
            H,
            PPD,
        );
        app.state.wallpaper_names = skyward_config::WallpaperNames {
            desk: [(
                "sunset".to_string(),
                WallpaperName {
                    zh: "日落".into(),
                    en: "Sunset".into(),
                },
            )]
            .into_iter()
            .collect(),
            lock: [
                (
                    "aether".to_string(),
                    WallpaperName {
                        zh: "天穹".into(),
                        en: "Aether".into(),
                    },
                ),
                (
                    "night".to_string(),
                    WallpaperName {
                        zh: "夜色".into(),
                        en: "Night".into(),
                    },
                ),
            ]
            .into_iter()
            .collect(),
        };

        // The desk's page holds one choice besides the one in use; its row
        // carries the key so the state can be set from a place alone.
        let desk_hits: Vec<Action> = app
            .frame(&f, &i)
            .hits
            .iter()
            .map(|h| h.action)
            .filter(|a| matches!(a, Action::Wallpaper { .. }))
            .collect();
        assert_eq!(desk_hits.len(), 1, "the desk lists its one other picture");

        // The lock's page lists two in the names file's order: aether first,
        // then night, so the first is the default. Picking it sets "aether"
        // and the runtime is asked to draw it. With nothing chosen the
        // effective key is that first entry, not a built-in file.
        app.open(Screen::Personal(crate::pages::PersonalPick::Lock));
        assert_eq!(
            app.state.wallpaper_key(false),
            "aether",
            "the first name is the default"
        );
        let fx = tap(&mut app, &f, &i, Action::Wallpaper { desk: false, at: 0 });
        assert_eq!(app.state.lock_wallpaper, "aether", "the chosen key is kept");
        assert_eq!(app.state.desk_wallpaper, "", "the desk keeps no choice");
        assert!(
            fx.contains(&Effect::Wallpaper {
                desk: false,
                key: "aether".into()
            }),
            "the runtime is asked to read the picture"
        );

        // The two sound pages are still only lists to look at.
        for pick in [
            crate::pages::PersonalPick::Ring,
            crate::pages::PersonalPick::Notf,
        ] {
            app.open(Screen::Personal(pick));
            let has_wallpaper = app
                .frame(&f, &i)
                .hits
                .iter()
                .any(|h| matches!(h.action, Action::Wallpaper { .. }));
            assert!(!has_wallpaper, "a sound page has no wallpaper row");
        }
    }

    #[test]
    fn search_finds_by_pinyin_typed_on_its_own_keyboard() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Search, &f, &i);
        type_text(&mut app, &f, &i, "bf");
        assert_eq!(app.state.search, "bf");
        let opens: Vec<Action> = app
            .frame(&f, &i)
            .hits
            .iter()
            .map(|h| h.action)
            .filter(|a| matches!(a, Action::Open(_)))
            .collect();
        assert_eq!(opens, [Action::Open(Screen::Backup)]);
        tap(&mut app, &f, &i, Action::Type(Cap::Backspace));
        assert_eq!(app.state.search, "b");
        tap(&mut app, &f, &i, Action::ClearSearch);
        assert_eq!(app.state.search, "");
        type_text(&mut app, &f, &i, "xpsj");
        tap(&mut app, &f, &i, Action::Type(Cap::Enter));
        assert_eq!(
            app.screen(),
            Screen::ScreenOff,
            "return opens the first result"
        );
        app.key(Key::Back, 0);
        assert_eq!(app.screen(), Screen::Search);
    }

    #[test]
    fn the_pinyin_bar_swipes_to_the_twentieth_candidate() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Search, &f, &i);
        tap(&mut app, &f, &i, Action::PinyinToggle);
        type_text(&mut app, &f, &i, "zhe");
        let (bar_rect, bar_max) = {
            let fr = app.frame(&f, &i);
            let bar = fr
                .pinyin_bar
                .as_ref()
                .expect("the bar swipes when it overflows");
            assert!(
                bar.max_scroll > 0.0,
                "twenty candidates run past the edge: {}",
                bar.max_scroll
            );
            (bar.rect, bar.max_scroll)
        };
        let _ = bar_max;
        let has = |app: &mut App, a: Action| app.frame(&f, &i).hits.iter().any(|h| h.action == a);
        assert!(
            has(&mut app, Action::PinyinCandidate('这')),
            "the first candidate shows"
        );
        let twentieth = app.state.pinyin.candidate_list()[19].text.clone();
        assert_eq!(twentieth.chars().count(), 1, "the twentieth is a character");
        let twentieth = twentieth.chars().next().unwrap();
        assert!(
            !has(&mut app, Action::PinyinCandidate(twentieth)),
            "the twentieth starts off screen"
        );
        // Swipe left to the end.
        let (x, y) = bar_rect.centre();
        app.touch(Touch::Down(0, x, y), &f, 0);
        app.touch(Touch::Move(0, x - 6000.0, y), &f, 16);
        app.touch(Touch::Up(0), &f, 32);
        assert!(app.state.pinyin.scroll > 0, "the bar moved");
        assert!(
            has(&mut app, Action::PinyinCandidate(twentieth)),
            "the twentieth swipes into view"
        );
        assert!(
            !has(&mut app, Action::PinyinCandidate('这')),
            "the first swiped away"
        );
        // Swipe right back to the start.
        app.touch(Touch::Down(0, x, y), &f, 48);
        app.touch(Touch::Move(0, x + 6000.0, y), &f, 64);
        app.touch(Touch::Up(0), &f, 80);
        assert_eq!(app.state.pinyin.scroll, 0, "the bar comes back");
        assert!(
            has(&mut app, Action::PinyinCandidate('这')),
            "the first is back"
        );
        assert!(
            !has(&mut app, Action::PinyinCandidate('蛰')),
            "the twentieth is off again"
        );
    }

    #[test]
    fn the_phrase_chip_comes_first_and_commits_the_whole_buffer() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Search, &f, &i);
        tap(&mut app, &f, &i, Action::PinyinToggle);
        type_text(&mut app, &f, &i, "nihao");
        let fr = app.frame(&f, &i);
        let phrase = fr
            .hits
            .iter()
            .find(|h| h.action == Action::PinyinPhrase)
            .expect("the phrase chip shows")
            .rect;
        let first_single = fr
            .hits
            .iter()
            .filter(|h| matches!(h.action, Action::PinyinCandidate(_)))
            .map(|h| h.rect.x)
            .fold(f32::INFINITY, f32::min);
        assert!(
            phrase.x < first_single,
            "the phrase comes before the single characters"
        );
        tap(&mut app, &f, &i, Action::PinyinPhrase);
        assert_eq!(app.state.search, "你好");
        assert!(app.state.pinyin.buffer.is_empty(), "the buffer empties");
    }

    #[test]
    fn word_candidates_and_the_hide_key() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Search, &f, &i);
        tap(&mut app, &f, &i, Action::PinyinToggle);
        type_text(&mut app, &f, &i, "tamen");
        // Homophone words follow the phrase chip on the bar; picking
        // the second puts 她们 in and empties the buffer.
        assert!(
            app.frame(&f, &i)
                .hits
                .iter()
                .any(|h| h.action == Action::PinyinWord(1)),
            "the second word candidate shows"
        );
        tap(&mut app, &f, &i, Action::PinyinWord(1));
        assert_eq!(app.state.search, "她们");
        assert!(app.state.pinyin.buffer.is_empty());
        // The hide key puts keyboard and candidate bar away; the
        // search field brings them back.
        tap(&mut app, &f, &i, Action::HideKeyboard);
        assert!(!app.state.search_keyboard, "the hide key hides");
        assert!(
            !app.frame(&f, &i)
                .hits
                .iter()
                .any(|h| matches!(h.action, Action::Type(_) | Action::PinyinToggle)),
            "no keys stand while hidden"
        );
        tap(&mut app, &f, &i, Action::ShowSearchKeyboard);
        assert!(app.state.search_keyboard, "the field shows it again");
        assert!(
            app.frame(&f, &i)
                .hits
                .iter()
                .any(|h| h.action == Action::HideKeyboard),
            "the hide key is back with the keyboard"
        );
    }

    #[test]
    fn search_results_scroll_hides_the_keyboard_and_reaches_the_end() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Search, &f, &i);
        type_text(&mut app, &f, &i, "e");
        let all = crate::search::find_on("e", Lang::Hans, |screen| app.state.offers(screen));
        assert!(
            all.len() > 10,
            "enough results to overflow the strip: {}",
            all.len()
        );
        let (res_rect, res_max, before) = {
            let fr = app.frame(&f, &i);
            let res = fr
                .search_results
                .as_ref()
                .expect("results scroll when they overflow");
            assert!(
                res.max_scroll > 0.0,
                "the list runs past the keyboard: {}",
                res.max_scroll
            );
            let before: Vec<Action> = fr
                .hits
                .iter()
                .map(|h| h.action)
                .filter(|a| matches!(a, Action::Open(_)))
                .collect();
            assert!(!before.is_empty(), "some results show");
            (res.rect, res.max_scroll, before)
        };
        assert!(
            app.state.search_keyboard,
            "the keyboard shows when the page opens"
        );
        let last = Action::Open(all.last().expect("results").screen);
        assert!(!before.contains(&last), "the last result starts off screen");
        // The list is drawn whole once for this query and kept, so a
        // swipe lays from it instead of drawing it again.
        assert!(
            app.frame(&f, &i)
                .search_results
                .as_ref()
                .is_some_and(|res| res.cache.is_some()),
            "the list is kept for the swipe"
        );
        // The first swipe puts the keyboard away, so the results take
        // its room and run less far past the strip.
        let cx = res_rect.x + res_rect.w / 2.0;
        let from = res_rect.y + res_rect.h - 100.0;
        let to = res_rect.y + 100.0;
        app.touch(Touch::Down(0, cx, from), &f, 0);
        app.touch(Touch::Move(0, cx, to), &f, 16);
        app.touch(Touch::Up(0), &f, 32);
        assert!(
            !app.state.search_keyboard,
            "scrolling the results hides the keyboard"
        );
        let (res_rect, res_max) = {
            let fr = app.frame(&f, &i);
            let res = fr.search_results.as_ref().expect("results shown");
            assert!(
                (res.rect.y + res.rect.h - H as f32).abs() < 1.0,
                "the results run to the foot of the screen"
            );
            assert!(
                res.max_scroll < res_max,
                "the strip grew into the keyboard's room: {} < {}",
                res.max_scroll,
                res_max
            );
            (res.rect, res.max_scroll)
        };
        // Swipe the results up to the end, a screenful at a time.
        let from = res_rect.y + res_rect.h - 100.0;
        let to = res_rect.y + 100.0;
        for k in 0..8 {
            let now = (48 + k * 48) as u64;
            app.touch(Touch::Down(0, cx, from), &f, now);
            app.touch(Touch::Move(0, cx, to), &f, now + 16);
            app.touch(Touch::Up(0), &f, now + 32);
            if app.state.search_scroll >= res_max {
                break;
            }
        }
        assert!(app.state.search_scroll > 0.0, "the results moved");
        assert_eq!(
            app.state.search_scroll, res_max,
            "the results reach the end"
        );
        // The kept list survives the swipes: the same query, drawn once.
        assert!(
            app.frame(&f, &i)
                .search_results
                .as_ref()
                .is_some_and(|res| res.cache.as_ref().is_some_and(|cache| cache.query == "e")),
            "the list is still the one for this query"
        );
        let after: Vec<Action> = app
            .frame(&f, &i)
            .hits
            .iter()
            .map(|h| h.action)
            .filter(|a| matches!(a, Action::Open(_)))
            .collect();
        assert!(after.contains(&last), "the last result scrolls into view");
        assert!(
            !after.contains(&before[0]),
            "the first result scrolled away"
        );
        // Tapping the search field brings the keyboard back.
        tap(&mut app, &f, &i, Action::ShowSearchKeyboard);
        assert!(
            app.state.search_keyboard,
            "tapping the field shows the keyboard again"
        );
    }

    #[test]
    fn shift_makes_one_capital_and_the_layers_switch() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Search, &f, &i);
        tap(&mut app, &f, &i, Action::Type(Cap::Shift));
        type_text(&mut app, &f, &i, "ab");
        assert_eq!(app.state.search, "Ab");
        tap(&mut app, &f, &i, Action::Type(Cap::Show(Layer::Digits)));
        type_text(&mut app, &f, &i, "1");
        tap(&mut app, &f, &i, Action::Type(Cap::Show(Layer::Symbols)));
        type_text(&mut app, &f, &i, "|");
        tap(&mut app, &f, &i, Action::Type(Cap::Space));
        assert_eq!(app.state.search, "Ab1| ");
        tap(&mut app, &f, &i, Action::Type(Cap::Show(Layer::Letters)));
        assert_eq!(app.state.layer, Layer::Letters);
    }

    #[test]
    fn a_key_shows_held_down_while_touched() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Search, &f, &i);
        let (x, y) = spot(&mut app, &f, &i, Action::Type(Cap::Char('q')));
        app.touch(Touch::Down(0, x, y), &f, 0);
        assert_eq!(app.state.keys_held(), [Cap::Char('q')]);
        app.touch(Touch::Up(0), &f, 0);
        assert_eq!(app.state.held, []);
        assert_eq!(app.state.search, "q");
    }

    #[test]
    fn the_browser_icon_is_the_wpe_browser_and_opens_no_page() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Desktop, 1080, 2400, 3.0);
        let fx = tap(&mut app, &f, &i, Action::Browser);
        assert!(matches!(fx.as_slice(), [Effect::Browser]), "{fx:?}");
        assert_eq!(
            app.screen(),
            Screen::Desktop,
            "nothing is opened on the way"
        );
    }

    #[test]
    fn an_icon_with_nothing_behind_it_opens_its_empty_page() {
        let (f, i) = (fonts(), info());
        // The weather's page is still empty and opens: what is not built
        // yet is said on the page the tap asked for, and the system stays
        // up. A tap used to stop it with a code for an app that was not
        // built; nothing on the desktop does that any more.
        let mut app = App::new(Screen::Desktop, 1080, 2400, 3.0);
        let fx = tap(&mut app, &f, &i, Action::Open(Screen::Weather));
        assert!(fx.is_empty(), "opening a page asks for nothing: {fx:?}");
        assert_eq!(
            app.screen(),
            Screen::Weather,
            "the page the icon names is the one opened"
        );
    }

    fn page_actions(app: &mut App, f: &Fonts, i: &DeviceInfo) -> Vec<Action> {
        // A page may carry hits that are not links to another page: only
        // the opens and the browser say what this list holds.
        app.frame(f, i)
            .hits
            .iter()
            .map(|h| h.action)
            .filter(|a| matches!(a, Action::Open(_) | Action::Browser))
            .collect()
    }

    #[test]
    fn apps_lists_every_desktop_app_and_advanced_carries_only_its_tools() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Apps, W, H, PPD);
        assert_eq!(
            page_actions(&mut app, &f, &i),
            [
                Action::Open(Screen::Home),
                Action::Open(Screen::Files),
                Action::Open(Screen::Clock),
                Action::Open(Screen::Calculator),
                Action::Open(Screen::Music),
                Action::Browser,
                Action::Open(Screen::Tasks),
                Action::Open(Screen::Weather),
                Action::Open(Screen::Store),
                Action::Open(Screen::MagiskModules),
                Action::Open(Screen::VivoAutopatch),
            ],
            "all eleven desktop apps are here, including the recovery and the files"
        );

        let mut advanced = App::new(Screen::Advanced, W, H, PPD);
        assert_eq!(
            page_actions(&mut advanced, &f, &i),
            [
                Action::Open(Screen::Files),
                Action::Open(Screen::Terminal),
                Action::Open(Screen::Relabel),
                Action::Open(Screen::Filesystems),
                Action::Open(Screen::Logs),
                Action::Open(Screen::Update),
            ],
            "the advanced page no longer carries the desktop apps"
        );
    }

    #[test]
    fn home_puts_apps_and_plugins_above_advanced_in_that_order() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Home, W, H, PPD);
        let opens = page_actions(&mut app, &f, &i);
        let at = |want| {
            opens
                .iter()
                .position(|a| *a == want)
                .expect("a row on home")
        };
        let (apps, plugins, advanced) = (
            at(Action::Open(Screen::Apps)),
            at(Action::Open(Screen::Plugins)),
            at(Action::Open(Screen::Advanced)),
        );
        assert!(
            apps < plugins && plugins < advanced,
            "apps, then plugins, then advanced: {opens:?}"
        );
        tap(&mut app, &f, &i, Action::Open(Screen::Apps));
        assert_eq!(app.screen(), Screen::Apps);
    }

    #[test]
    fn the_plugins_page_opens_and_holds_nothing_to_touch() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Home, W, H, PPD);
        tap(&mut app, &f, &i, Action::Open(Screen::Plugins));
        assert_eq!(app.screen(), Screen::Plugins);
        assert!(
            page_actions(&mut app, &f, &i).is_empty(),
            "the page only says when plugins will come"
        );
    }

    #[test]
    fn an_app_in_apps_opens_the_page_its_desktop_icon_opens() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Apps, W, H, PPD);
        tap(&mut app, &f, &i, Action::Open(Screen::Clock));
        assert_eq!(app.screen(), Screen::Clock);
    }

    #[test]
    fn a_desktop_app_opens_from_apps_too() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Apps, W, H, PPD);
        let fx = tap(&mut app, &f, &i, Action::Open(Screen::Weather));
        assert!(fx.is_empty(), "opening a page asks for nothing: {fx:?}");
        assert_eq!(app.screen(), Screen::Weather);
        // And the browser's row in the list launches the WPE browser, as
        // its desktop icon does, rather than opening its empty page.
        let mut app = App::new(Screen::Apps, W, H, PPD);
        let fx = tap(&mut app, &f, &i, Action::Browser);
        assert!(matches!(fx.as_slice(), [Effect::Browser]), "{fx:?}");
        assert_eq!(app.screen(), Screen::Apps);
    }

    #[test]
    fn the_arrangement_opens_from_personalization_and_adds_a_group() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Personalization, W, H, PPD);
        tap(&mut app, &f, &i, Action::Open(Screen::HomeArrange));
        assert_eq!(app.screen(), Screen::HomeArrange);
        let fx = tap(&mut app, &f, &i, Action::NewHomeGroup);
        assert_eq!(
            fx,
            vec![Effect::SaveHome],
            "the new group is written at once"
        );
        assert_eq!(
            app.state.home.groups.last().map(|g| g.id.as_str()),
            Some("g1"),
            "one past the groups the stock page keeps"
        );
    }

    #[test]
    fn an_entry_held_and_pulled_goes_where_it_is_let_go() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        let (x, y) = spot(
            &mut app,
            &f,
            &i,
            Action::GrabHome {
                id: "install",
                group: 1,
                at: 0,
            },
        );
        assert_eq!(
            app.state.home_held, None,
            "nothing is in hand until one is held"
        );
        app.touch(Touch::Down(0, x, y), &f, 0);
        assert!(
            app.tick(LONG_PRESS_MS).contains(&Effect::Haptic),
            "held long enough, it is in hand"
        );
        assert_eq!(
            app.state.home_held.map(|held| held.to),
            Some((1, 0)),
            "the mark starts over the place it stands in"
        );
        let (_, to) = spot(
            &mut app,
            &f,
            &i,
            Action::GrabHome {
                id: "wipe",
                group: 2,
                at: 0,
            },
        );
        app.touch(Touch::Move(0, x, to), &f, LONG_PRESS_MS + 16);
        assert_eq!(
            app.state.home_held.map(|held| held.to),
            Some((2, 0)),
            "the mark follows the finger onto the other card"
        );
        assert_eq!(
            app.state.home.group_of("install"),
            Some(1),
            "it stays where it was until let go"
        );
        let fx = app.touch(Touch::Up(0), &f, LONG_PRESS_MS + 32);
        assert!(
            fx.contains(&Effect::SaveHome),
            "put down, the arrangement is written"
        );
        assert_eq!(
            app.state.home.group_of("install"),
            Some(2),
            "and stands where it was let go"
        );
        assert_eq!(app.state.home_held, None, "let go, there is no mark");
    }

    #[test]
    fn each_of_the_four_at_the_foot_of_the_arrangement_leads_somewhere() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        let foot: Vec<Action> = app
            .frame(&f, &i)
            .hits
            .iter()
            .map(|h| h.action)
            .filter(|a| {
                matches!(
                    a,
                    Action::NewHomeGroup
                        | Action::Open(Screen::HomeAdd)
                        | Action::Open(Screen::HomeApps)
                        | Action::AskResetHome
                )
            })
            .collect();
        assert_eq!(
            foot,
            [
                Action::NewHomeGroup,
                Action::Open(Screen::HomeApps),
                Action::Open(Screen::HomeAdd),
                Action::AskResetHome,
            ],
            "a group is made here, the two ways of adding have pages of their own, and the reset asks first"
        );
    }

    #[test]
    fn an_entry_taken_off_the_page_is_put_back_where_it_stood() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        let hidden = |app: &App, id: &'static str| {
            app.state
                .home
                .groups
                .iter()
                .flat_map(|g| &g.items)
                .any(|it| it.id == id && it.hidden)
        };
        let fx = tap(&mut app, &f, &i, Action::RemoveHome { id: "install" });
        assert_eq!(
            fx,
            vec![Effect::SaveHome],
            "out of sight is written at once"
        );
        assert!(hidden(&app, "install"), "the entry is left out of the page");
        assert_eq!(
            app.state.home.group_of("install"),
            Some(1),
            "and keeps the place it held"
        );
        tap(&mut app, &f, &i, Action::Open(Screen::HomeAdd));
        assert_eq!(
            app.screen(),
            Screen::HomeAdd,
            "the page lists what is left out"
        );
        let fx = tap(&mut app, &f, &i, Action::ShowHome { id: "install" });
        assert_eq!(
            fx,
            vec![Effect::SaveHome],
            "put back, it is written at once"
        );
        assert!(!hidden(&app, "install"));
        assert_eq!(
            app.state.home.group_of("install"),
            Some(1),
            "back in the group it stood in"
        );
    }

    #[test]
    fn a_group_made_on_the_page_is_taken_away_from_it() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        let at = app.state.home.groups.len();
        app.state.home.new_group();
        app.refresh();
        let fx = tap(&mut app, &f, &i, Action::DeleteGroup { at });
        assert_eq!(
            fx,
            vec![Effect::SaveHome],
            "gone, the arrangement is written at once"
        );
        assert_eq!(
            app.state.home.groups.len(),
            at,
            "the group made here is gone"
        );
        assert!(app.state.home.groups.iter().all(|g| g.id != "g1"));
    }

    #[test]
    fn the_switch_that_names_the_desktop_is_written_where_it_stands() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        assert!(
            app.state.home.title_on_desktop,
            "a phone named here is named on its desktop too"
        );
        let fx = tap(&mut app, &f, &i, Action::Toggle(Switch::TitleOnDesktop));
        assert_eq!(fx, vec![Effect::SaveHome], "the choice is written at once");
        assert!(!app.state.home.title_on_desktop);
        let fx = tap(&mut app, &f, &i, Action::Toggle(Switch::TitleOnDesktop));
        assert_eq!(fx, vec![Effect::SaveHome]);
        assert!(
            app.state.home.title_on_desktop,
            "and follows a second touch the same way"
        );
    }

    #[test]
    fn the_arrangement_is_put_back_once_the_card_is_answered() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        app.state.home.new_group();
        tap(&mut app, &f, &i, Action::AskResetHome);
        assert!(app.sheet.is_some(), "a card asks for a word over the page");
        let fx = app.confirmed(Confirm::ResetHome, 1_000);
        assert_eq!(fx, vec![Effect::RemoveHome], "the file is taken away");
        assert_eq!(
            app.state.home,
            crate::rechome::Rechome::of(&crate::rechome::HOME_ENTRIES)
        );
    }

    #[test]
    fn the_title_is_taken_in_a_card_that_asks_for_the_words() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        tap(&mut app, &f, &i, Action::AskHomeTitle);
        let sheet = app.sheet.as_ref().expect("a card asks for the title");
        let field = sheet.field.as_ref().expect("and takes the words in it");
        assert_eq!(
            field.text, "",
            "empty where the page goes by the name the code gives it"
        );
        let fx = app.act(Action::SetHomeTitle, 1_000);
        assert_eq!(
            fx,
            vec![Effect::SaveHome],
            "the page is kept as it now stands"
        );
        assert_eq!(
            app.state.home.title, "",
            "and an empty line is that name again"
        );
    }

    #[test]
    fn the_words_typed_into_the_card_are_the_title() {
        let mut app = App::new(Screen::HomeArrange, W, H, PPD);
        app.act(Action::AskHomeTitle, 0);
        for ch in "Toolbox".chars() {
            app.act(Action::Type(Cap::Char(ch)), 10);
        }
        // The card's own key and the return key do the same thing.
        let fx = app.act(Action::Type(Cap::Enter), 20);
        assert_eq!(fx, vec![Effect::SaveHome]);
        assert_eq!(app.state.home.title, "Toolbox");
        assert!(
            app.sheet.as_ref().is_some_and(|s| s.closing.is_some()),
            "and the card is on its way out"
        );
    }

    #[test]
    fn the_settings_are_put_back_once_the_card_is_answered() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Settings, W, H, PPD);
        let frame = app.frame(&f, &i);
        assert!(
            frame
                .hits
                .iter()
                .any(|h| h.action == Action::AskRestoreSettings),
            "the foot of the settings page offers it, under the about rows"
        );
        tap(&mut app, &f, &i, Action::AskRestoreSettings);
        assert!(app.sheet.is_some(), "a card asks for a word over the page");
        let fx = app.act(Action::RestoreSettings, 1_000);
        assert_eq!(
            fx,
            vec![Effect::RestoreSettings],
            "and the runtime puts them back"
        );
    }
}

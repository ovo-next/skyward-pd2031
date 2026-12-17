//! Fingers and keys: what a touch on the glass and a key going down or
//! coming up do.

use super::*;

impl App {
    /// A finger has gone over the slop level across a page whose top words
    /// are tabs. Draw both faces whole and hand them to the finger: the one
    /// shown and the one beside it in the direction it pulled. At either
    /// end there is no neighbour, so the second canvas is left empty and
    /// the ground of the page shows through as the finger drags past it.
    /// The face itself changes only when the finger settles on it.
    pub(super) fn start_face_swipe(&mut self, now: u64, onward: bool, x0: f32, x: f32) {
        let Some((from, count)) = self.face_slots() else { return };
        let at = if onward { (from + 1).min(count - 1) } else { from.saturating_sub(1) };
        let to = if at == from { from } else { at };
        // The strip runs sideways, so the speed measured from here on is
        // along x: the y samples the touch began with are of no use to it.
        // Rebase them rather than clear them, so the first sideways move is
        // still measured against the moment the finger went down. This very
        // move is still in `Drag::Press`, so add its x here: the `Drag::Face`
        // branch only sees the moves that come after it.
        self.tracker.rebase(x0);
        self.tracker.add(now, x);
        // The two faces are drawn where they are painted, where the fonts
        // and device are at hand; here only the finger's travel is known.
        let (w, h) = (self.w, self.h);
        self.face_swipe = Some(FaceSwipe { from, to, onward, shift: x - x0, spring: None, target: 0.0, drawn: false, left: Canvas::new(w, h), right: Canvas::new(w, h) });
        self.face_turn = None;
        self.face_page = None;
        self.dirty = true;
    }

    /// Carry a face strip along with the finger while it is down. The two
    /// faces were drawn when it began; only their shift changes, so no page
    /// needs drawing again on the way.
    pub(super) fn drag_face_swipe(&mut self, x0: f32, x: f32) {
        if let Some(swipe) = self.face_swipe.as_mut() {
            let w = self.w as f32;
            swipe.shift = (x - x0).clamp(-w, w);
            self.dirty = true;
        }
    }

    /// The finger has lifted off a face strip: send it to the face it pulled
    /// far enough towards, or back to the one it came from, with a spring
    /// that carries it there a frame at a time.
    pub(super) fn release_face_swipe(&mut self, now: u64, velocity: f32) {
        let w = self.w as f32;
        let flick = w * FACE_FLING;
        let Some(swipe) = self.face_swipe.as_mut() else { return };
        let (onward, to) = (swipe.onward, swipe.to);
        let settled = if to == swipe.from {
            // Past the last face there is nothing to settle on.
            swipe.from
        } else if swipe.shift.abs() > w * FACE_COMMIT || velocity.abs() > flick && (velocity < 0.0) == onward {
            to
        } else {
            swipe.from
        };
        let target = if settled == swipe.from { 0.0 } else if onward { -w } else { w };
        let spring = Spring::new(now, swipe.shift - target, velocity, FACE_PERIOD);
        swipe.spring = Some(spring);
        swipe.target = target;
        swipe.to = settled;
        self.dirty = true;
    }

    pub fn touch(&mut self, mut ev: Touch, f: &Fonts, now: u64) -> Vec<Effect> {
        self.now = now;
        // Seen off from the power menu, the panel takes nothing: the card is
        // already on its way back and the page under it is going black.
        if self.power_exit.is_some() {
            return Vec::new();
        }
        // A finger on the dark panel lights nothing, as on the phone's own
        // system, where the power key lights it.
        if !self.display_on {
            return Vec::new();
        }
        let finger = ev.finger();
        let down = matches!(ev, Touch::Down(..));
        // A sheet takes the finger while it stands: only its own keys
        // answer, and the page under it is left alone.
        if self.sheet.is_some() {
            return self.sheet_touch(ev, f, now);
        }
        // The power menu takes the finger while it shows, over everything
        // else on the panel.
        if self.power_menu.is_some() {
            return self.power_menu_touch(ev, f, now);
        }
        // The volume panel takes a finger landing on it: a track or the
        // switch answers, and a tap on the glass elsewhere puts it away.
        // What a finger drags along a track is its own from here on, as any
        // slider is.
        if let Touch::Down(_, x, y) = ev
            && self.volume_bar.is_some()
        {
            // The drag along a track is this finger's from here on.
            self.finger = Some(finger);
            return self.volume_panel_touch(x, y, now);
        }
        // A finger coming down under the number of one never seen to lift
        // takes its place.
        if down {
            if self.finger == Some(finger) {
                self.finger = None;
                self.drag = Drag::Idle;
            }
            self.key_holds.retain(|hold| hold.finger != finger);
        }
        // A finger on the charging screen sends it away for the page, and
        // does nothing else until it lifts. That screen stands over the lock,
        // so it is the one the finger reaches first.
        if self.charge_shown() {
            match ev {
                Touch::Down(..) => {
                    self.dismiss_charging(now);
                    self.drag = Drag::Waking;
                    self.finger = Some(finger);
                }
                Touch::Up(_) if self.finger == Some(finger) => self.finger = None,
                Touch::Move(..) | Touch::Up(_) => {}
            }
            return Vec::new();
        }
        // The lock takes the finger while it shows: it is swiped up away,
        // and nothing under it is touched.
        if self.locked() {
            return self.lock_touch(ev, now);
        }
        // A finger landing just after the panel lit only keeps it awake.
        if down && self.just_woke(now) {
            self.stir(now);
            if self.finger.is_none() {
                self.drag = Drag::Waking;
                self.finger = Some(finger);
            }
            return Vec::new();
        }
        // A finger on the glass puts the keys' light out, whatever a key
        // held down was doing comes to nothing, and a page sliding comes to
        // rest.
        if down {
            if self.keys {
                self.keys = false;
                self.adjusting = false;
                self.dirty = true;
            }
            self.drop_button();
            self.end_turn();
        }
        self.stir(now);
        self.keep_keys_of_page();
        // The page follows the first finger to come down off the keys; any
        // other finger only types.
        let leads = self.finger == Some(finger);
        let split = self.split_active();
        let sidebar_w = if split {
            let sp = self.split.as_mut().expect("split active");
            let sw = sp.sidebar_w as f32;
            match ev {
                // A swipe in from the edge is followed across both panes.
                _ if leads && matches!(self.drag, Drag::Edge { .. }) => {}
                Touch::Down(_, x, _) if x < sw => {
                    // The sidebar has no keys for a finger joining another.
                    if self.finger.is_some() {
                        return Vec::new();
                    }
                    self.finger = Some(finger);
                    sp.touch_sidebar = true;
                    sp.key_pane = Pane::Sidebar;
                    // A finger on the sidebar closes a list open over the
                    // page beside it.
                    self.close_menu();
                    return self.touch_sidebar(ev, now);
                }
                Touch::Down(_, x, y) => {
                    if self.finger.is_none() {
                        sp.touch_sidebar = false;
                    }
                    sp.key_pane = Pane::Detail;
                    ev = Touch::Down(finger, x - sw, y);
                }
                Touch::Move(..) if leads && sp.touch_sidebar => return self.touch_sidebar(ev, now),
                Touch::Move(_, x, y) => ev = Touch::Move(finger, x - sw, y),
                Touch::Up(_) if leads && sp.touch_sidebar => {
                    sp.touch_sidebar = false;
                    self.finger = None;
                    return self.touch_sidebar(ev, now);
                }
                Touch::Up(_) => {}
            }
            sw
        } else {
            0.0
        };
        let t = self.theme();
        let m = t.m;
        let (slop, edge) = (m.dp(8.0), m.dp(20.0));
        // The panel pulled down takes the finger while it stands: its keys,
        // its brightness and its notices answer, and a pull on it moves it
        // rather than the page under it.
        if self.shade_shows(now) {
            return self.shade_touch(ev, now);
        }
        // A finger landing on the status bar pulls the panel down from it.
        // The bar itself is the grab, whole, rather than a strip drawn for
        // the purpose: a finger that finds an icon has found it.
        if let Touch::Down(_, _, y) = ev
            && y < m.status_cy * 2.0
        {
            // The pull is this finger's from here on, as any drag is.
            self.finger = Some(finger);
            self.tracker.clear();
            self.tracker.add(now, y);
            self.stir(now);
            self.shade_down();
            self.drag = Drag::Shade { last: y, bar: true };
            return Vec::new();
        }
        let scroll = self.top().1;
        let mut fx = Vec::new();
        let pressing = self.pressing();
        if leads && matches!(ev, Touch::Up(_)) {
            self.finger = None;
        }
        match ev {
            Touch::Down(_, x, y) if self.finger.is_some() => {
                if let Some((key, rect)) = self.hit_at(&t, x, y, scroll).filter(|&(action, _)| typing::is_key(action)) {
                    fx.extend(self.key_touched(finger, key, self.on_glass(key, rect, scroll), x, y, None, now));
                }
            }
            Touch::Down(_, x, y) => {
                self.tracker.clear();
                self.tracker.add(now, y);
                self.field = None;
                // A landing finger catches a gliding candidate bar.
                self.pinyin_fling = None;
                // Under a list open from a round button nothing answers: a
                // finger on a choice of it presses that, and one anywhere
                // else closes the list and does nothing more.
                if let Some(menu) = self.frame.as_ref().and_then(|fr| fr.menu.as_ref()) {
                    let choice = menu.hits.iter().find(|h| h.rect.contains(x, y)).map(|h| h.action);
                    self.finger = Some(finger);
                    self.drag = match choice {
                        Some(action) => Drag::Press { x, y, action: Some(action), edge: None, at: now },
                        None => {
                            self.close_menu();
                            Drag::Held
                        }
                    };
                    self.show_held();
                    return fx;
                }
                let side = if !split && x < edge {
                    Some(true)
                } else if x > m.w as f32 - edge {
                    Some(false)
                } else {
                    None
                };
                // The first page has nothing to go back to: its edges are
                // like the rest of it.
                let at_edge = side.filter(|_| self.can_edge_back());
                // A swipe in from an edge goes back over whatever the page is
                // doing: a finger landing there leaves a gliding or springing
                // page alone until it drags the page, and presses nothing.
                if at_edge.is_some() && self.in_motion(now) {
                    self.finger = Some(finger);
                    self.drag = Drag::Press { x, y, action: None, edge: at_edge, at: now };
                    return fx;
                }
                // A terminal's screen or the editor's text gliding stops
                // under a finger landing on it, which holds it to scroll on.
                let glided = self.glide.take().filter(|(glide, ..)| !glide.at(now).1);
                let history = self.frame.as_ref().and_then(|fr| fr.scrollback).filter(|(r, _)| r.contains(x, y + scroll));
                if let (Some(_), Some((_, pitch))) = (glided, history) {
                    self.finger = Some(finger);
                    self.drag = Drag::History { last: y, carry: 0.0, pitch };
                    return fx;
                }
                // Anywhere else it stops such a page and holds it; the
                // control under the finger is not pressed.
                if self.catch(now) {
                    self.finger = Some(finger);
                    self.drag = Drag::Scroll { last: y };
                    return fx;
                }
                let hit = self.hit_at(&t, x, y, scroll);
                // A finger on a key holds that key, and leaves the page to
                // the next finger.
                if let Some((key, rect)) = hit.filter(|&(action, _)| typing::is_key(action)) {
                    fx.extend(self.key_touched(finger, key, self.on_glass(key, rect, scroll), x, y, at_edge, now));
                    self.show_held();
                    return fx;
                }
                self.finger = Some(finger);
                // The timer's ruler takes the finger before the clock's
                // sideways face swipe does: pulling it sets a length, not
                // a face. It is only offered when a count is not running.
                let ruler = self
                    .frame
                    .as_ref()
                    .and_then(|fr| fr.clock_ruler)
                    .filter(|r| r.contains(x, y + scroll));
                if ruler.is_some() {
                    // The ruler is dragged sideways, so its speed is
                    // measured along x: the press's own y sample goes. A
                    // ruler still rolling is caught where it has got to.
                    self.tracker.clear();
                    self.tracker.add(now, x);
                    self.ruler_fling = None;
                    self.drag = Drag::Ruler { last_x: x, direction: 0 };
                    return fx;
                }
                let action = hit.map(|h| h.0);
                // A finger on a field puts the field's cursor as it lifts
                // or slides along the text.
                self.field = action.and_then(|action| self.field_of(action));
                // A row of the page darkens behind its words a moment after
                // the finger lands on it, if the finger stays.
                let row = hit
                    .filter(|&(a, r)| self.frame.as_ref().is_some_and(|fr| fr.hits.contains(&Hit { rect: r, action: a })))
                    .filter(|&(a, r)| {
                        let plain = !matches!(
                            a,
                            Action::Open(Screen::Search) | Action::Confirm(_) | Action::TypeInto(_) | Action::TypeIntoBackup(_) | Action::Caret | Action::Edit(_)
                        );
                        row_wide(&t, r) && plain
                    })
                    .map(|(_, r)| r);
                // A desktop icon darkens in its own square the same way,
                // whether it opens a page or has nothing behind it yet.
                let icon = hit.and_then(|(a, _)| self.frame.as_ref().and_then(|fr| fr.tiles.iter().find(|(t, _)| *t == a).map(|(_, r)| *r)));
                self.drag = match hit {
                    // A handle of the editor's selection is held at once.
                    Some((Action::Edit(EditPart::Handle(end)), _)) => self.grab_handle(end, x, y + scroll, now),
                    Some((Action::Slider(which), track)) => {
                        self.set_slider(&t, which, track, x);
                        Drag::Slider(which, track)
                    }
                    Some((Action::Confirm(which), track)) if self.on_knob(track, x) => {
                        let knob_x = track.x + (track.w - track.h) * self.state.confirm;
                        Drag::Confirm { which, track, grab: x - knob_x }
                    }
                    Some((Action::Pattern, _)) => {
                        self.state.pattern.clear();
                        self.trace(&t, x, y + scroll);
                        Drag::Pattern
                    }
                    _ => {
                        if let Some(rect) = icon {
                            self.icon_press = Some(Darken { rect, rise: now + ROW_PRESS_DELAY_MS, fall: None });
                        }
                        if let Some(rect) = row {
                            self.row_press = Some(Darken { rect, rise: now + ROW_PRESS_DELAY_MS, fall: None });
                            self.row_art = None;
                        }
                        Drag::Press { x, y, action, edge: at_edge, at: now }
                    }
                };
            }
            Touch::Move(_, x, y) if !leads => {
                let Some(k) = self.key_holds.iter().position(|hold| hold.finger == finger) else { return fx };
                let hold = self.key_holds[k];
                let (dx, dy) = (x - hold.x, y - hold.y);
                let rect = hold.rect;
                // A finger wavering on its key keeps it; one gone further
                // has left it.
                let on_key = x >= rect.x - slop && x < rect.x + rect.w + slop && y >= rect.y - slop && y < rect.y + rect.h + slop;
                match hold.edge {
                    // A key at the edge gives way to a swipe in from there,
                    // which the page then follows.
                    Some(from_left) if self.finger.is_none() && dx.abs() > slop && dx.abs() > dy.abs() => {
                        fx.extend(self.key_left(k, now));
                        self.key_holds.remove(k);
                        self.finger = Some(finger);
                        self.drag =
                            Drag::Edge { start: hold.x + sidebar_w, from_left, armed: false, x: x + sidebar_w, cy: hold.y - m.dp(CUE_LIFT_DP) };
                        self.dirty = true;
                    }
                    _ if !on_key => fx.extend(self.key_left(k, now)),
                    _ => {}
                }
            }
            Touch::Move(_, x, y) => match std::mem::replace(&mut self.drag, Drag::Idle) {
                Drag::Press { x: x0, y: y0, action, edge: at_edge, at } => {
                    self.tracker.add(now, y);
                    let (dx, dy) = (x - x0, y - y0);
                    // A finger that came down on the bar at the foot is
                    // working the bar: pulled sideways it does not turn the
                    // faces, which the bar itself is for.
                    let theme = self.theme();
                    let on_foot = self.frame.as_ref().and_then(|fr| fr.foot.as_ref()).is_some_and(|ft| {
                        widgets::foot_geom(&theme, ft.faces.len(), ft.shown as f32).bar.contains(x0, y0)
                    });
                    // A finger that came down on the pinyin candidate bar,
                    // or on the search page's results, works that strip
                    // rather than the page under it.
                    let on_bar = self.pinyin_bar_geom(scroll).is_some_and(|(r, _)| r.contains(x0, y0));
                    let on_results = self.search_results_geom(scroll).is_some_and(|(r, _)| r.contains(x0, y0));
                    self.drag = match at_edge {
                        Some(from_left) if dx.abs() > slop && dx.abs() > dy.abs() => {
                            self.dirty = true;
                            Drag::Edge { start: x0 + sidebar_w, from_left, armed: false, x: x + sidebar_w, cy: y0 - m.dp(CUE_LIFT_DP) }
                        }
                        // A finger sliding along a field takes the field's
                        // cursor with it, the keyboard typing into that
                        // field from then on.
                        _ if dx.abs() > slop && dx.abs() > dy.abs() && self.field.is_some() => {
                            let field = self.field.take().expect("the finger came down on a field");
                            fx.extend(self.act(action.expect("a field answers the finger on it"), now));
                            self.drag_caret(field, x, now + CARET_CREEP_MS)
                        }
                        // A finger sliding off a choice of a list open
                        // over the page lets the choice go, and the page
                        // under the list stays where it is.
                        _ if dy.abs() > slop && self.menu_open() => Drag::Held,
                        // A finger pulled sideways across the pinyin
                        // candidate bar swipes its candidates along, rather
                        // than turning the page's faces.
                        _ if on_bar && !self.menu_open() && dx.abs() > slop && dx.abs() > dy.abs() => {
                            // Speed is wanted along x from here, for
                            // the glide when the finger lifts.
                            self.tracker.rebase(x0);
                            self.tracker.add(now, x);
                            let max = self.pinyin_bar_geom(scroll).map(|(_, max)| max).unwrap_or(0.0);
                            self.state.pinyin.scroll = (self.state.pinyin.scroll as f32 + (x0 - x)).clamp(0.0, max) as i32;
                            self.refresh_pinyin_bar();
                            Drag::PinyinBar { last_x: x }
                        }
                        // A finger pulled up or down over the search page's
                        // results swipes them along, rather than scrolling
                        // the page. The first swipe puts the keyboard away,
                        // so the results take its room.
                        _ if on_results && !self.menu_open() && dy.abs() > slop && dy.abs() > dx.abs() => {
                            let max = self.search_results_geom(scroll).map(|(_, max)| max).unwrap_or(0.0);
                            self.state.search_scroll = (self.state.search_scroll + (y0 - y)).clamp(0.0, max);
                            if !self.hide_search_keyboard() {
                                self.refresh_search_results();
                            }
                            Drag::Results { last_y: y }
                        }
                        // The mark that shows where the editor's view
                        // stands is dragged from where the finger took it.
                        _ if dy.abs() > slop && action == Some(Action::Edit(EditPart::Thumb)) => {
                            let grab = self.thumb_grab(y0);
                            self.drag_thumb(grab, y);
                            Drag::Thumb { grab }
                        }
                        // A finger pulled up from the foot of the screen
                        // brings the tasks up over whatever is shown, and,
                        // thrown on past them, takes the page off for the
                        // desktop. The desktop is the home of every page, so
                        // this asks nothing of what lies under the one shown.
                        // A page at work is not pulled off, as the back key
                        // will not leave it: the finger scrolls it instead.
                        // A finger dragged level across the desktop pulls
                        // its icons aside, and where it lets go turns to
                        // the page beside the one showing. A page's worth
                        // of icons is what a screen holds, so the desktop
                        // turns sideways rather than running on downwards.
                        _ if self.screen() == Screen::Desktop && crate::pages::desk_pages() > 1 && dx.abs() > slop && dx.abs() > dy.abs() => {
                            // The pull starts where the finger already is,
                            // not at nought, so the icons do not jump the
                            // slop's width on the first move.
                            self.state.desk_drag = dx;
                            self.dirty = true;
                            Drag::Page { start: x0 }
                        }
                        _ if !on_foot && self.face_slots().is_some() && dx.abs() > slop && dx.abs() > dy.abs() => {
                            // Dragged level across a page whose top words are
                            // tabs, its faces come along with the finger —
                            // the way the words name them, a pull to the left
                            // showing the one to the right. Every such page
                            // answers this one way; a new one only has to
                            // name its faces in `face_slots`.
                            self.start_face_swipe(now, dx < 0.0, x0, x);
                            Drag::Face { from: x0 }
                        }
                        _ if dy < -slop
                            && dy.abs() > dx.abs()
                            && y0 > m.h as f32 - m.dp(FOOT_DP)
                            && self.screen() != Screen::Desktop
                            && !self.working() =>
                        {
                            // Whatever the page was doing under the finger
                            // stops with it.
                            self.glide = None;
                            self.fling = None;
                            self.bounce = None;
                            self.pull = 0.0;
                            let top = self.lift_top();
                            // The page gives less and less as it is pulled,
                            // as one dragged past its top does, over the same
                            // measure so the two feel of a kind.
                            self.foot = Some(Foot { pull: motion::rubber(-dy, self.h as f32).min(top), to: 0.0, spring: None });
                            self.dirty = true;
                            Drag::Foot { from: y0 }
                        }
                        // The desktop is one screen with nothing past either
                        // end: a finger going down it has nothing to scroll.
                        // Pulled up it takes its icons with it, off the
                        // wallpaper, which stays where it is and darkens
                        // under them.
                        _ if dy < -slop && dy.abs() > dx.abs() && self.screen() == Screen::Desktop => {
                            // Whatever the desktop was doing under the
                            // finger stops with it.
                            self.glide = None;
                            self.fling = None;
                            self.bounce = None;
                            self.pull = 0.0;
                            // Whatever the panel was saying is not what this
                            // pull is about, and it would stand in the band
                            // the icons have left.
                            self.toast = None;
                            self.state.desk_lift =
                                (-dy / self.h.max(1) as f32).clamp(0.0, crate::pages::DESK_LIFT);
                            self.refresh();
                            Drag::Desk { x0, from: y0, at: now, last: y }
                        }
                        _ if dy.abs() > slop && self.screen() == Screen::Desktop => Drag::Held,
                        _ if dy.abs() > slop => {
                            let history = self.frame.as_ref().and_then(|fr| fr.scrollback).filter(|(r, _)| r.contains(x0, y0 + scroll));
                            if let Some((_, pitch)) = history {
                                self.scroll_history(y0, y, 0.0, pitch)
                            } else {
                                // A page still gliding or springing back is
                                // caught where it has got to; one at rest
                                // follows the finger from where it came down.
                                if !self.catch(now) {
                                    self.drag_by(y0 - y);
                                }
                                Drag::Scroll { last: y }
                            }
                        }
                        _ => Drag::Press { x: x0, y: y0, action, edge: at_edge, at },
                    };
                    if !matches!(self.drag, Drag::Press { .. }) {
                        self.let_row_go(now);
                    }
                }
                Drag::Scroll { last } => {
                    self.tracker.add(now, y);
                    self.drag_by(last - y);
                    self.drag = Drag::Scroll { last: y };
                }
                Drag::PinyinBar { last_x } => {
                    self.tracker.add(now, x);
                    if let Some((_, max)) = self.pinyin_bar_geom(scroll) {
                        self.state.pinyin.scroll = (self.state.pinyin.scroll as f32 + (last_x - x)).clamp(0.0, max) as i32;
                        self.refresh_pinyin_bar();
                    }
                    self.drag = Drag::PinyinBar { last_x: x };
                }
                Drag::Results { last_y } => {
                    self.tracker.add(now, y);
                    if let Some((_, max)) = self.search_results_geom(scroll) {
                        self.state.search_scroll = (self.state.search_scroll + (last_y - y)).clamp(0.0, max);
                        if !self.hide_search_keyboard() {
                            self.refresh_search_results();
                        }
                    }
                    self.drag = Drag::Results { last_y: y };
                }
                // The icons come along with the finger, as far as it has
                // pulled them. Letting go does the turning, in `Up`. The
                // page is drawn again whole: its tiles are not rows of a
                // list, so there is no band of them to draw on its own.
                Drag::Page { start } => {
                    let w = m.w as f32;
                    self.state.desk_drag = (x - start).clamp(-w, w);
                    self.refresh();
                    self.drag = Drag::Page { start };
                }
                // The icons follow the finger as far as it has pulled them,
                // and the wallpaper darkens under them by how far they have
                // come. Pulled across past the slop instead, the desktop
                // turns to the page beside it: the two are not one gesture,
                // so the icons come home as it turns.
                Drag::Desk { x0, from, at, last } => {
                    let (dx, up) = (x - x0, from - y);
                    if crate::pages::desk_pages() > 1 && dx.abs() > slop && dx.abs() > up.abs() {
                        self.state.desk_drag = dx;
                        self.desk_back(now);
                        self.drag = Drag::Page { start: x0 };
                    } else {
                        let h = self.h.max(1) as f32;
                        self.state.desk_lift = (up / h).clamp(0.0, crate::pages::DESK_LIFT);
                        // Only a move of a whole pixel or more starts the
                        // wait for a hold again, so a finger creeping along
                        // never reads as still.
                        let at = if (y - last).abs() > 1.0 { now } else { at };
                        self.drag = Drag::Desk { x0, from, at, last: y };
                    }
                    // The tiles are not rows of a list, so there is no band
                    // of them to draw on its own: the page is drawn again.
                    self.refresh();
                }
                Drag::Ruler { last_x, direction } => {
                    // Pulling left rolls the scale towards more time, so a
                    // minute passes each time the finger travels one
                    // minute's width. Each mark passed taps the motor.
                    self.tracker.add(now, x);
                    let delta = (-(x - last_x) / m.dp(RULER_MINUTE_DP) * RULER_UNITS as f32).round() as i32;
                    let crossed = self.state.clock.drag_ruler(delta);
                    if crossed > 0 && self.state.vibrate {
                        for _ in 0..crossed {
                            fx.push(Effect::Haptic);
                        }
                    }
                    let direction = match delta.cmp(&0) {
                        std::cmp::Ordering::Greater => 1,
                        std::cmp::Ordering::Less => -1,
                        std::cmp::Ordering::Equal => direction,
                    };
                    self.drag = Drag::Ruler { last_x: x, direction };
                    // The scale is the only thing that changes under the
                    // finger, so its rows are the ones drawn again; the dial
                    // and the reading above them cost as much as the page.
                    match self.frame.as_ref().and_then(|fr| fr.clock_ruler) {
                        Some(r) => {
                            let pad = 2.0 * self.px_per_dp;
                            self.refresh_rows((r.y - pad).max(0.0) as u32, (r.y + r.h + pad) as u32);
                        }
                        None => self.refresh(),
                    }
                }
                Drag::Edge { start, from_left, armed, cy, .. } => {
                    let travel = if from_left { x - start } else { start - x };
                    let ready = travel > m.dp(BACK_SWIPE_DP);
                    // A tap of the motor as the `<` appears, as the system
                    // gives.
                    if ready && !armed && self.state.vibrate {
                        fx.push(Effect::Haptic);
                    }
                    self.drag = Drag::Edge { start, from_left, armed: ready, x, cy };
                    self.dirty = true;
                }
                Drag::Foot { from } => {
                    self.tracker.add(now, y);
                    let top = self.lift_top();
                    if let Some(foot) = self.foot.as_mut() {
                        // Past the top the page holds still: the finger has
                        // left it behind, so the pull stops where it stops.
                        // Short of it the page gives less and less, as a
                        // page scrolled past its end does, so a pull reads
                        // as the page's own weight rather than as a card
                        // slid along the glass.
                        foot.pull = motion::rubber(from - y, self.h as f32).clamp(0.0, top);
                    }
                    self.drag = Drag::Foot { from };
                    self.dirty = true;
                }
                Drag::Slider(which, track) => {
                    self.set_slider(&t, which, track, x);
                    self.drag = Drag::Slider(which, track);
                }
                // A track of the volume panel: the card stays where it is,
                // so the track kept with the finger is the one it goes on
                // standing on, and every move holds the panel up a while
                // longer.
                Drag::Panel(which, track) => {
                    self.set_slider(&t, which, track, x);
                    self.volume_bar = Some(now + VOLUME_BAR_MS);
                    self.drag = Drag::Panel(which, track);
                }
                Drag::Confirm { which, track, grab } => {
                    let travel = (track.w - track.h).max(1.0);
                    self.state.confirm = ((x - grab - track.x) / travel).clamp(0.0, 1.0);
                    self.repaint_confirm(&t, f, which, track);
                    self.drag = Drag::Confirm { which, track, grab };
                }
                Drag::Pattern => {
                    self.trace(&t, x, y + scroll);
                    self.drag = Drag::Pattern;
                }
                Drag::History { last, carry, pitch } => {
                    self.tracker.add(now, y);
                    self.drag = self.scroll_history(last, y, carry, pitch);
                }
                Drag::Handle { off, next, .. } => {
                    self.move_handle(off, (x, y));
                    self.drag = Drag::Handle { off, at: (x, y), next };
                }
                Drag::Thumb { grab } => {
                    self.drag_thumb(grab, y);
                    self.drag = Drag::Thumb { grab };
                }
                Drag::Caret { field, next, .. } => self.drag = self.drag_caret(field, x, next),
                Drag::Waking => self.drag = Drag::Waking,
                Drag::Held => self.drag = Drag::Held,
                // A home-page entry held and moving: the place under the
                // finger takes it if it is let go there. The page does not
                // scroll while an entry is in hand.
                Drag::Reorder { id, to, .. } => {
                    let found = self.home_drop(x, y + scroll);
                    let to = found.or(to);
                    self.state.home_held = to.map(|to| HomeHeld { id, to });
                    self.drag = Drag::Reorder { id, to, y };
                    self.dirty = true;
                }
                Drag::Face { from } => {
                    self.tracker.add(now, x);
                    self.drag_face_swipe(from, x);
                    self.drag = Drag::Face { from };
                }
                // A finger on the lock, which is swiped by its own path in
                // `lock_touch` and never reaches here.
                Drag::Lock { .. } => {}
                // A finger on the panel, which is moved by its own path in
                // `shade_touch`; here only for a pull that began on the bar
                // and has not yet shown the panel at all.
                Drag::Shade { last, .. } => {
                    let open = self.shade_open(now) + (y - last) / self.shade_geom().panel_h().max(1.0);
                    self.shade_pull(open);
                    self.tracker.add(now, y);
                    self.drag = Drag::Shade { last: y, bar: true };
                }
                Drag::Idle => {}
            },
            Touch::Up(_) if !leads => {
                if let Some(k) = self.key_holds.iter().position(|hold| hold.finger == finger) {
                    fx.extend(self.key_lifted(k, now));
                }
            }
            Touch::Up(_) => match std::mem::replace(&mut self.drag, Drag::Idle) {
                // A pull on the panel let go: it stays out or goes back, by
                // how far it came and how quickly.
                Drag::Shade { .. } => {
                    let speed = self.tracker.velocity(now);
                    self.shade_release(now, speed);
                }
                // A tap on the editor's text, the mark that scrolls it
                // included, puts the cursor there.
                Drag::Press { x, y, action: None | Some(Action::Edit(EditPart::Thumb)), .. } if self.screen() == Screen::Editor => {
                    self.text_tapped(x, y + scroll, now)
                }
                Drag::Press { x, action: Some(a), .. } => {
                    if let Some(p) = &mut self.row_press {
                        p.lift(now);
                    }
                    // An icon let go is clean at once: the page grows out of
                    // its square, and a darkening still fading would be drawn
                    // into the desktop painted behind that page, where it
                    // could never fade.
                    self.icon_press = None;
                    let field = self.field.take();
                    fx.extend(self.act(a, now));
                    // A tap on a field also puts its cursor where the
                    // finger was.
                    if let Some(field) = field {
                        self.put_caret(&field, x);
                    }
                }
                Drag::Handle { .. } => self.drop_handle(),
                // An entry put down takes the place it was let go over, and
                // the arrangement is written at once.
                Drag::Reorder { id, to, .. } => {
                    if let Some((group, at)) = to {
                        self.state.home.move_to(id, group, Some(at));
                        self.refresh();
                        fx.push(Effect::SaveHome);
                    }
                    self.state.home_held = None;
                    self.dirty = true;
                }
                Drag::Face { .. } => {
                    // The faces settle on the one the finger pulled towards,
                    // or spring back to the one it came from. A last quick
                    // flick decides it even when the travel was short.
                    let speed = self.tracker.velocity(now);
                    self.release_face_swipe(now, speed);
                }
                Drag::History { pitch, .. } => {
                    // A finger lifted while still moving sends the rows
                    // gliding on.
                    let speed = self.tracker.velocity(now);
                    if speed.abs() >= m.dp(MIN_FLING_DP) {
                        let speed = speed.clamp(-m.dp(MAX_FLING_DP), m.dp(MAX_FLING_DP));
                        self.glide = Some((Fling::new(now, 0.0, speed, self.px_per_dp * 160.0), pitch, 0));
                    }
                }
                Drag::Scroll { .. } if self.pull != 0.0 => {
                    // A page let go past its end springs back.
                    self.bounce = Some(Spring::new(now, motion::rubber(self.pull, self.h as f32), 0.0, 0.4));
                    self.pull = 0.0;
                    self.dirty = true;
                }
                Drag::Scroll { .. } => {
                    // A finger lifted while still moving sends the page
                    // gliding on. One lifted slower leaves it where it is,
                    // but for a search bar part folded, which settles
                    // folded or unfolded; so does one lifted in the fold
                    // whose glide would end in it too.
                    let speed = -self.tracker.velocity(now);
                    let folding = |s: f32| self.frame.as_ref().is_some_and(|fr| fr.settle(s) != s);
                    let glide = (speed.abs() >= m.dp(MIN_FLING_DP)).then(|| {
                        let speed = speed.clamp(-m.dp(MAX_FLING_DP), m.dp(MAX_FLING_DP));
                        Fling::new(now, scroll, speed, self.px_per_dp * 160.0)
                    });
                    match glide {
                        Some(glide) if !(folding(scroll) && folding(glide.at(u64::MAX).0)) => self.fling = Some(glide),
                        _ => self.settle_fold(now),
                    }
                }
                // The desktop turns: dragged a quarter of a screen or more
                // it goes to the page beside the one it was on, short of
                // that the icons come back where they were.
                Drag::Ruler { direction, .. } => {
                    // A finger lifted while still moving carries the scale
                    // on rolling, and it then comes onto a minute the way a
                    // dragged one does, further along. A finger let go at
                    // rest settles here, on the minute it was headed for.
                    // An unset or finished timer starts once the scale has
                    // landed; a paused one waits.
                    let speed = (-self.tracker.velocity(now)).clamp(-m.dp(MAX_RULER_FLING_DP), m.dp(MAX_RULER_FLING_DP));
                    if speed.abs() >= m.dp(MIN_FLING_DP) {
                        // The scale is counted in thousandths of a minute,
                        // so the glide's own pixels-per-inch is brought to
                        // the same measure: a minute is `RULER_MINUTE_DP`.
                        let units = speed / m.dp(RULER_MINUTE_DP) * RULER_UNITS as f32;
                        let ppi = self.px_per_dp * 160.0 * RULER_UNITS as f32 / m.dp(RULER_MINUTE_DP);
                        let from = self.state.clock.ruler as f32;
                        let direction = if speed > 0.0 { 1 } else { -1 };
                        self.ruler_fling = Some((Fling::new(now, from, units, ppi), direction));
                    } else {
                        self.state.clock.settle_ruler(direction, now);
                    }
                    self.refresh();
                }
                Drag::Page { .. } => {
                    let pull = self.state.desk_drag;
                    let w = m.w as f32;
                    let pages = crate::pages::desk_pages();
                    // Dragged left (negative) is the page after this one.
                    let turn = if pull.abs() > w * 0.25 { -pull.signum() as i32 } else { 0 };
                    let page = self.state.desk_page as i32 + turn;
                    self.state.desk_page = page.clamp(0, pages as i32 - 1) as usize;
                    self.state.desk_drag = 0.0;
                    self.refresh();
                }
                // The icons come back down: a finger that let go short of a
                // hold never asked for anything, and one that held was
                // answered before it lifted.
                Drag::Desk { .. } => self.desk_back(now),
                Drag::Edge { armed: true, .. } => fx.extend(self.back(now)),
                Drag::Foot { .. } => {
                    // A pull let go: past the mark it takes the page off for
                    // the desktop, and so does a throw short of it; short of
                    // both the page sinks back. A page going carries on up
                    // with the throw, no further than the lift allows, and
                    // then the fold picks it up — so it stops here rather
                    // than running off the screen.
                    let speed = -self.tracker.velocity(now);
                    let h = self.h as f32;
                    let top = self.lift_top();
                    let fling = h * FOOT_FLING;
                    if let Some(foot) = self.foot.as_mut() {
                        let going = foot.pull >= top - 0.5 || foot.pull > h * FOOT_MARK || speed > fling;
                        let to = if going {
                            // The throw adds as much again as it is over the
                            // mark, up to the whole lift left to it: a hard
                            // one reaches the top, a finger that rested adds
                            // nothing and the page folds from where it
                            // stands. Held at the top there is nowhere to go,
                            // so a throw there adds nothing either.
                            let over = ((speed - fling) / fling).clamp(0.0, 1.0);
                            (foot.pull + (top - foot.pull) * over).min(top)
                        } else {
                            0.0
                        };
                        foot.to = to;
                        // Carrying the page up takes the lock's own time,
                        // less when there is less to carry; coming back
                        // takes its quicker one.
                        let period =
                            if to <= 0.5 { FOOT_BACK } else { FOOT_AWAY * (0.5 + 0.5 * (to / top).min(1.0)) };
                        foot.spring = Some(Spring::new(now, foot.pull - to, speed, period));
                        self.dirty = true;
                    }
                }
                Drag::Edge { start, from_left, x, cy, .. } => {
                    // Short of going back, the cue sinks back into the edge.
                    let travel = if from_left { x - start } else { start - x };
                    let depth = widgets::back_cue_depth(&t, travel);
                    self.cue = Some((from_left, cy, Spring::new(now, depth, 0.0, 0.15)));
                    self.dirty = true;
                }
                Drag::Confirm { which, track, .. } => {
                    let done = self.state.confirm > SLID;
                    self.state.confirm = 0.0;
                    self.repaint_confirm(&t, f, which, track);
                    if done {
                        fx.extend(self.confirmed(which, now));
                    }
                }
                Drag::PinyinBar { .. } => {
                    // A finger lifted while still moving sends the
                    // candidates gliding on, as a page does; the
                    // tick stops them at either end.
                    let speed = -self.tracker.velocity(now);
                    if speed.abs() >= m.dp(MIN_FLING_DP) {
                        let speed = speed.clamp(-m.dp(MAX_FLING_DP), m.dp(MAX_FLING_DP));
                        self.pinyin_fling = Some(Fling::new(now, self.state.pinyin.scroll as f32, speed, self.px_per_dp * 160.0));
                    }
                }
                Drag::Pattern => fx.extend(self.drawn(now)),
                // Let go, the strength slider taps the motor as strongly as
                // it was left at.
                Drag::Slider(Slider::Vibration, _) if self.state.vibrate => fx.push(Effect::Haptic),
                Drag::Slider(Slider::MusicSeek, _) => {
                    fx.push(Effect::MusicSeek(self.state.music_pos_sec))
                }
                _ => {}
            },
        }
        if self.pressing() != pressing {
            self.dirty = true;
        }
        self.show_held();
        fx
    }

    /// The control a finger at `x`, `y` lands on, and where it answers: on
    /// the page for one of the page's, on the glass for one held in place
    /// over it.
    fn hit_at(&self, t: &Theme, x: f32, y: f32, scroll: f32) -> Option<(Action, Rect)> {
        // The `<` stays put while the page scrolls; under the bar only it
        // answers. A pinned strip answers where it shows, over the rows
        // beneath it, and so does a docked one.
        let fr = self.frame.as_ref()?;
        let back = widgets::back_rect(t);
        let strip = fr.pinned.as_ref().map(|p| (p, pinned_top(t, p, scroll)));
        let on_strip = strip.filter(|&(p, top)| y >= top && y < top + p.canvas.h as f32);
        let dock = fr.dock.as_ref().map(|d| (d, self.h as f32 - d.canvas.h as f32));
        let on_dock = dock.filter(|&(_, top)| y >= top);
        let button = fr.buttons().map(|(place, _, a)| (a, widgets::button_rect(t, place))).find(|(_, r)| r.contains(x, y));
        // The bar at the foot floats over the page: it answers before
        // anything under it does, and by its own cells.
        let on_foot = fr.foot.as_ref().and_then(|ft| {
            let g = widgets::foot_geom(t, ft.faces.len(), ft.shown as f32);
            g.bar.contains(x, y).then(|| g.cells.iter().position(|c| c.contains(x, y)).map(|k| (ft.faces[k].action, g.cells[k])))
        }).flatten();
        if fr.back && back.contains(x, y) {
            Some((Action::Back, back))
        } else if let Some(button) = button {
            Some(button)
        } else if let Some(foot) = on_foot {
            Some(foot)
        } else if let Some((d, top)) = on_dock {
            d.hits.iter().find(|h| h.rect.contains(x, y - top)).map(|h| (h.action, Rect { y: h.rect.y + top, ..h.rect }))
        } else if let Some((p, top)) = on_strip {
            p.hits.iter().find(|h| h.rect.contains(x, y - top)).map(|h| (h.action, Rect { y: h.rect.y + top, ..h.rect }))
        } else if self.bar.on && y < widgets::bar_bottom(t) {
            None
        } else {
            // A search bar folding away answers only on what is left of it.
            fr.hit(x, y + scroll).filter(|h| fr.shown(h.rect, scroll).is_some_and(|r| r.contains(x, y))).map(|h| (h.action, h.rect))
        }
    }

    /// Where on the glass the control hit at `rect` answers: one of the
    /// page's is `scroll` above its place on the page.
    fn on_glass(&self, action: Action, rect: Rect, scroll: f32) -> Rect {
        let on_page = self.frame.as_ref().is_some_and(|fr| fr.hits.contains(&Hit { rect, action }));
        Rect { y: if on_page { rect.y - scroll } else { rect.y }, ..rect }
    }

    /// The button a finger holds down, which shows held at once: `<`, the
    /// search page's round button, or the home page's search bar.
    pub(super) fn pressing(&self) -> Option<Action> {
        let button = |a: Action| self.frame.iter().flat_map(|fr| fr.buttons()).any(|(_, _, of)| of == a);
        match self.drag {
            Drag::Press { action: Some(a @ (Action::Back | Action::CloseSearch | Action::Open(Screen::Search))), .. } => Some(a),
            Drag::Press { action: Some(a), .. } if button(a) => Some(a),
            _ => None,
        }
    }

    /// The finger left the control it held, scrolling the page or swiping:
    /// a row or an icon not darkening yet never does, and one darkening
    /// fades back. An icon goes at once instead, because the desktop may be
    /// turning under the finger: the tiles come along with it, and a
    /// darkening square left fading would soon stand off its tile.
    fn let_row_go(&mut self, now: u64) {
        // Nothing is in hand any more, so the arrangement page has no mark
        // to draw where an entry would land.
        self.state.home_held = None;
        if scroll::let_row_go(&mut self.row_press, &mut self.row_art, now) {
            self.dirty = true;
        }
        if self.icon_press.take().is_some() {
            self.dirty = true;
        }
    }

    /// No touchscreen answers: the keys work the pages, their light shown
    /// from now on.
    pub fn touchscreen_missing(&mut self) {
        self.keys = true;
        self.dirty = true;
    }

    /// A button went down. With the keys working the page, the volume keys
    /// move the light from control to control and the power key works the
    /// one lit as it comes back up; otherwise the first volume press lights
    /// a control, and the power key turns the panel off. The power key and
    /// volume down together take a screenshot instead: whichever of the two
    /// goes down first waits [`CHORD_MS`] for the other, or until it is let
    /// go, and then does what it does alone, as pressed when it went down.
    pub fn key(&mut self, key: Key, now: u64) -> Vec<Effect> {
        self.now = now;
        // Seen off from the power menu, the keys take nothing either: the
        // phone is on its way out.
        if self.power_exit.is_some() {
            return Vec::new();
        }
        // Any button stops a gliding page, and brings a sliding one to rest.
        self.fling = None;
        if let Some(sp) = &mut self.split {
            sp.fling = None;
        }
        self.end_turn();
        // A sheet takes back and power while it stands; its first key
        // answers for them, as the timer's 确定 does.
        if self.sheet.is_some() {
            return self.sheet_key(key, now);
        }
        // The power menu takes every key while it shows: the volume keys
        // move the light, the power key takes what is lit, back puts it away.
        if self.power_menu.is_some() {
            return self.power_menu_key(key, now);
        }
        // The lock takes every key but the power key, which goes on lighting
        // and darkening the panel here as it does anywhere. A charging screen
        // over the lock is what the keys work while it shows. A volume key
        // still waits a moment for the power key to go down with it, so the
        // two together bring the power menu up from the lock as they do from
        // a page; alone, it does nothing there.
        if self.locked() && !self.charge_shown() && key != Key::Power {
            // The power key's partner goes on down to the pair below.
            let partner = matches!(self.chord, Some((Key::Power, at)) if now < at + CHORD_MS)
                && matches!(key, Key::VolumeUp | Key::VolumeDown);
            if !partner {
                if matches!(key, Key::VolumeUp | Key::VolumeDown) && self.chord.is_none() {
                    self.chord = Some((key, now));
                }
                return Vec::new();
            }
        }
        if let Some(first) = self.chord_partner(key, now) {
            // The two together do what neither does alone, whichever went
            // down first.
            match (first, key) {
                (Key::Power, Key::VolumeDown) | (Key::VolumeDown, Key::Power) => return self.screenshot(key, now),
                (Key::Power, Key::VolumeUp) | (Key::VolumeUp, Key::Power) => {
                    // The key held from before comes to nothing now the menu
                    // has the screen: a power key must not work the control
                    // it went down on, and a volume key must not go on moving
                    // the light under the menu.
                    self.button = Some((key, Press::Spent));
                    return self.show_power_menu(now);
                }
                _ => {}
            }
        }
        let mut fx = self.let_chord_go();
        if !self.display_on {
            // The power key lights the dark panel, and does only that when
            // it is let go, as on the phone's own system; the other keys
            // leave it dark. Coming back to the phone, it comes back to the
            // lock. Held on, it goes further, as the key does over a lit
            // page: the power menu, timed from the press that lit it.
            if key == Key::Power {
                self.wake(now);
                self.lock_now();
                self.button = Some((key, Press::PowerWake { at: now }));
                return fx;
            }
            self.button = Some((key, Press::Spent));
            return fx;
        }
        // A key other than power sends the charging screen away for the
        // page, and does nothing else.
        if key != Key::Power && self.charge_shown() {
            self.dismiss_charging(now);
            self.button = Some((key, Press::Spent));
            return fx;
        }
        // A button pressed just after the panel lit only keeps it awake, so
        // a power press meant to wake it does not turn it back off.
        if self.just_woke(now) {
            self.stir(now);
            self.button = Some((key, Press::Spent));
            return fx;
        }
        self.stir(now);
        if matches!(key, Key::Power | Key::VolumeDown | Key::VolumeUp) {
            self.chord = Some((key, now));
            return fx;
        }
        fx.extend(self.key_down(key, now));
        fx
    }

    /// The key waiting to make a two-key chord with `key`: the one that went
    /// down inside [`CHORD_MS`], or one still held down while the light is
    /// moved with it. With the volume keys steering the page the first key
    /// is often kept down while reaching for power, well past the little
    /// window, and that must still take the picture or bring the menu up.
    fn chord_partner(&self, key: Key, now: u64) -> Option<Key> {
        if let Some((first, at)) = self.chord
            && now < at + CHORD_MS
        {
            return Some(first);
        }
        match (key, self.button?) {
            (Key::Power, (Key::VolumeDown, Press::Volume { .. })) => Some(Key::VolumeDown),
            (Key::Power, (Key::VolumeUp, Press::Volume { .. })) => Some(Key::VolumeUp),
            (Key::VolumeDown | Key::VolumeUp, (Key::Power, Press::Power { .. } | Press::PowerIdle { .. } | Press::PowerWake { .. })) => Some(Key::Power),
            _ => None,
        }
    }

    /// The power key and volume down went down together: what the panel
    /// shows is saved as a picture, with a tap of the motor, and neither key
    /// does anything more until let go.
    fn screenshot(&mut self, key: Key, now: u64) -> Vec<Effect> {
        self.chord = None;
        self.stir(now);
        self.button = Some((key, Press::Spent));
        let mut fx = Vec::new();
        if self.state.vibrate {
            fx.push(Effect::Haptic);
        }
        fx.push(Effect::Screenshot { storage: self.state.place_open(Place::Storage) });
        fx
    }

    /// The key waiting for its partner in a screenshot does what it does
    /// alone, as pressed when it went down.
    pub(super) fn let_chord_go(&mut self) -> Vec<Effect> {
        match self.chord.take() {
            Some((key, at)) => self.key_down(key, at),
            None => Vec::new(),
        }
    }

    /// What a button that went down `at` does on its own: a key held is
    /// timed from when it went down, and the panel goes off when it is let
    /// go, so a press meant to turn it off still does, at once.
    fn key_down(&mut self, key: Key, at: u64) -> Vec<Effect> {
        match key {
            Key::Back => {
                self.button = Some((key, Press::Spent));
                // The panel stands over the page rather than on it: back puts
                // it away first, as it puts away a sheet and the power menu.
                if self.shade_shows(at) {
                    self.shade_away(at);
                    return Vec::new();
                }
                self.act(Action::Back, at)
            }
            Key::VolumeUp | Key::VolumeDown => {
                let down = key == Key::VolumeDown;
                self.button = Some((key, Press::Volume { down, next: at + REPEAT_DELAY_MS }));
                self.volume(down, at)
            }
            // A press before the page it lands on is drawn is lost, rather
            // than taken for one on nothing.
            Key::Power if self.keys && self.pane_frame(self.focus_pane()).is_none() => {
                self.button = Some((key, Press::Spent));
                Vec::new()
            }
            Key::Power => {
                self.dirty = true;
                let pane = self.focus_pane();
                match self.keys.then(|| self.lit_on(pane)).flatten() {
                    // Held on a swipe-to-confirm control, the key slides
                    // its knob along as a finger would.
                    Some(Spot { stop: Stop::Hit(Action::Confirm(which)), rect, .. }) => {
                        self.button = Some((key, Press::Slide { which, track: rect, at }))
                    }
                    Some(spot) => self.button = Some((key, Press::Power { pane, spot, at })),
                    // Nothing lit: the key waits to see whether it is held,
                    // so what comes of it — the panel going off, or the
                    // power menu — comes as it is let go or held long enough.
                    None => self.button = Some((key, Press::PowerIdle { at })),
                }
                Vec::new()
            }
        }
    }

    /// A button came back up: the power key works the control it went down
    /// on, or confirms with the knob it slid far enough. Let go before its
    /// partner in a screenshot came, the key waiting for it first does what
    /// it does alone.
    pub fn key_up(&mut self, key: Key, now: u64) -> Vec<Effect> {
        // A key let go of while the phone is on its way out does nothing.
        if self.power_exit.is_some() {
            return Vec::new();
        }
        let mut fx = match self.chord {
            Some((first, _)) if first == key => self.let_chord_go(),
            _ => Vec::new(),
        };
        let Some((down, press)) = self.button else { return fx };
        if down != key {
            return fx;
        }
        self.button = None;
        self.dirty = true;
        match press {
            Press::Power { pane, spot, .. } => fx.extend(self.work(pane, spot, now)),
            Press::Slide { which, track, .. } => {
                let done = self.state.confirm > SLID;
                self.let_knob_go(which, track);
                if done {
                    fx.extend(self.confirmed(which, now));
                } else {
                    self.say(self.state.lang.pick(texts::toast::HOLD_POWER), now);
                }
            }
            // Let go before it was held long enough: the panel goes off,
            // which is what a press of the key has always done, with the
            // motor's two ticks. Held long enough it is already spent, and
            // the power menu has taken its place.
            Press::PowerIdle { .. } => {
                self.sleep(now);
                fx.push(Effect::Ticks);
            }
            // The press that lit a dark panel only lights it: let go, it
            // does nothing more. Held on, the power menu has taken its place.
            Press::PowerWake { .. } => {}
            Press::Volume { .. } | Press::Spent => {}
        }
        fx
    }

    /// Whatever the button held down was doing comes to nothing until it is
    /// let go: a knob it slid goes back.
    pub(super) fn drop_button(&mut self) {
        let Some((key, press)) = self.button else { return };
        if let Press::Slide { which, track, .. } = press {
            self.let_knob_go(which, track);
        }
        self.button = Some((key, Press::Spent));
    }

    /// Let go of a swipe-to-confirm control's knob, which goes back to the
    /// start of its track.
    fn let_knob_go(&mut self, which: Confirm, track: Rect) {
        self.state.confirm = 0.0;
        self.knob = Some((which, track));
        self.dirty = true;
    }

    fn on_knob(&self, track: Rect, x: f32) -> bool {
        let knob_x = track.x + (track.w - track.h) * self.state.confirm;
        x >= knob_x && x <= knob_x + track.h
    }

    /// Where the pinyin candidate bar shows on screen, and how far its
    /// candidates run past what fits, for a finger starting on it.
    fn pinyin_bar_geom(&self, scroll: f32) -> Option<(Rect, f32)> {
        let fr = self.frame.as_ref()?;
        let bar = fr.pinyin_bar.as_ref()?;
        Some((fr.shown(bar.rect, scroll)?, bar.max_scroll))
    }

    /// Where the search page's results stand on screen, and how far they
    /// run past what fits above the keyboard, for a finger starting on
    /// them.
    fn search_results_geom(&self, scroll: f32) -> Option<(Rect, f32)> {
        let fr = self.frame.as_ref()?;
        let res = fr.search_results.as_ref()?;
        Some((fr.shown(res.rect, scroll)?, res.max_scroll))
    }

    /// The rows the pinyin candidate bar stands on, drawn again now its
    /// candidates have moved; the whole page, where the bar has gone.
    fn refresh_pinyin_bar(&mut self) {
        if let Some(bar) = self.frame.as_ref().and_then(|fr| fr.pinyin_bar.as_ref()) {
            self.refresh_rows(bar.rect.y.max(0.0) as u32, (bar.rect.y + bar.rect.h) as u32);
        } else {
            self.refresh();
        }
    }

    /// The rows the search page's results stand on, drawn again now they
    /// have moved; the whole page, where the results have gone.
    fn refresh_search_results(&mut self) {
        if let Some(res) = self.frame.as_ref().and_then(|fr| fr.search_results.as_ref()) {
            self.refresh_rows(res.rect.y.max(0.0) as u32, (res.rect.y + res.rect.h) as u32);
        } else {
            self.refresh();
        }
    }

    /// The search page's keyboard goes away on a scroll of the results:
    /// the results grow into its place, so the rows from the results'
    /// top to the foot of the screen are drawn again. True where it hid
    /// the keyboard; false where it was already away, and the caller
    /// draws the results again the usual way.
    fn hide_search_keyboard(&mut self) -> bool {
        if !self.state.search_keyboard {
            return false;
        }
        self.state.search_keyboard = false;
        if let Some(res) = self.frame.as_ref().and_then(|fr| fr.search_results.as_ref()) {
            self.refresh_rows(res.rect.y.max(0.0) as u32, self.h);
        } else {
            self.refresh();
        }
        true
    }

    fn repaint_confirm(&mut self, t: &Theme, f: &Fonts, which: Confirm, track: Rect) {
        self.paint_knob(t, f, which, track);
        self.dirty = true;
    }

    /// Draw the swipe-to-confirm control at `track` on the page again, its
    /// knob where it has come to.
    pub(super) fn paint_knob(&mut self, t: &Theme, f: &Fonts, which: Confirm, track: Rect) {
        let (label, danger) = pages::confirm_label(which, &self.state);
        if let Some(fr) = self.frame.as_mut() {
            fr.canvas.fill_rect(track.x, track.y, track.w, track.h, t.pal.bg);
            widgets::confirm(&mut fr.canvas, t, f, track.y, label, danger, self.state.confirm);
        }
        self.layer = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::*;
    use crate::color::over;

    /// The red of the pixel at (`x`, `y`) of the page as it stands: what a
    /// picture laid under it shows.
    fn luma_at(app: &mut App, f: &Fonts, i: &DeviceInfo, x: usize, y: usize) -> u8 {
        let c = &app.frame(f, i).canvas;
        c.data[(y * c.w as usize + x) * 4]
    }

    #[test]
    fn a_row_held_darkens_behind_its_words_a_moment_after_the_finger_lands() {
        let (f, i) = (fonts(), info());
        let t = Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Home, W, H, PPD);
        let mut c = Canvas::new(W, H);
        let row = app.frame(&f, &i).hits.iter().find(|h| h.action == Action::Open(Screen::Backup)).expect("on the home page").rect;
        // The card between the row's words and its arrow.
        let (x, y) = (W as f32 * 0.6, row.y + row.h / 2.0);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 0);
        let ink = darkest(&c, row);
        assert_eq!(grey_at(&c, x, y), t.pal.card.r);

        app.touch(Touch::Down(0, x, y), &f, 1000);
        let rise = 1000 + ROW_PRESS_DELAY_MS;
        assert_eq!(app.deadline(1000), Some(rise), "nothing moves until the row starts darkening");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 1000);
        assert!(app.row_art.is_none(), "a finger that may yet scroll does not wait for the row drawn held down");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", rise);
        assert_eq!(grey_at(&c, x, y), t.pal.card.r, "it has not started yet");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", rise + 30);
        let partway = grey_at(&c, x, y);
        assert!(partway < 255 && partway > 225, "darkening after 30 ms: {partway}");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 2000);
        assert_eq!(grey_at(&c, x, y), 225, "as dark as the stock settings' row held down");
        assert_eq!(darkest(&c, row), ink, "its words keep their ink");
        assert_ne!(app.deadline(2000), Some(0), "held still, nothing moves");

        // The finger moves on to scroll: the row fades back.
        app.touch(Touch::Move(0, x, y + t.m.dp(30.0)), &f, 2100);
        assert_eq!(app.deadline(2100), Some(0));
        app.touch(Touch::Up(0), &f, 2200);
        app.tick(3000);
        assert!(app.row_press.is_none() && app.row_art.is_none(), "faded, it is let go");
        assert_eq!(app.screen(), Screen::Home, "a scroll opens nothing");
    }

    #[test]
    fn a_row_scrolled_away_from_before_it_darkens_never_shows_held() {
        let (f, i) = (fonts(), info());
        let t = Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Home, W, H, PPD);
        let row = app.frame(&f, &i).hits.iter().find(|h| h.action == Action::Open(Screen::Backup)).expect("on the home page").rect;
        let (x, y) = (W as f32 * 0.6, row.y + row.h / 2.0);
        app.touch(Touch::Down(0, x, y), &f, 1000);
        app.touch(Touch::Move(0, x, y + t.m.dp(30.0)), &f, 1050);
        assert!(app.row_press.is_none());
    }

    #[test]
    fn a_row_tapped_quickly_shows_held_from_the_lift_and_fades_back() {
        let (f, i) = (fonts(), info());
        let t = Theme::light(W, H, PPD);
        let mut app = App::new(Screen::Settings, W, H, PPD);
        let mut c = Canvas::new(W, H);
        let row = app.frame(&f, &i).hits.iter().find(|h| h.action == Action::Toggle(Switch::Vibrate)).expect("on the settings page").rect;
        let (x, y) = (W as f32 * 0.6, row.y + row.h / 2.0);
        tap_at(&mut app, &f, &i, Action::Toggle(Switch::Vibrate), 1000);
        assert!(!app.state.vibrate, "the tap worked the switch");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 1040);
        let held = grey_at(&c, x, y);
        assert!(held < t.pal.card.r, "held from the lift: {held}");
        app.tick(1040 + QUICK_TAP_MS + 1000);
        assert!(app.row_press.is_none(), "and let go once faded");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 2200);
        assert_eq!(grey_at(&c, x, y), t.pal.card.r);
    }

    #[test]
    fn the_back_control_and_the_search_buttons_darken_at_once_under_a_finger() {
        let (f, i) = (fonts(), info());
        let t = Theme::light(W, H, PPD);
        let mut c = Canvas::new(W, H);

        // `<`: a disc behind it, the `<` lighter on it.
        let mut app = opened(Screen::Mount, &f, &i);
        let (cx, cy, r) = widgets::back_disc(&t);
        let (bx, by) = widgets::back_rect(&t).centre();
        let around = Rect::new(cx - r, cy - r, r * 2.0, r * 2.0);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 5000);
        assert_eq!(grey_at(&c, cx + r * 0.6, cy), t.pal.bg.r);
        assert_eq!(darkest(&c, around), 0);
        app.touch(Touch::Down(0, bx, by), &f, 6000);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 6000);
        let disc = over(t.pal.button_press, t.pal.bg).r;
        assert_eq!(grey_at(&c, cx + r * 0.6, cy), disc, "darker at once");
        let arrow = darkest(&c, around);
        assert!(arrow.abs_diff(85) <= 2, "the stock `<` held down is 85, not {arrow}");
        // A finger moving off lets it go.
        app.touch(Touch::Move(0, bx, by + t.m.dp(40.0)), &f, 6050);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 6050);
        assert_eq!(grey_at(&c, cx + r * 0.6, cy), t.pal.bg.r);
        app.touch(Touch::Up(0), &f, 6100);
        assert_eq!(app.screen(), Screen::Mount);

        // The search page's round button.
        let mut app = App::new(Screen::Search, W, H, PPD);
        app.frame(&f, &i);
        let (_, button) = widgets::search_layout(&t);
        let (x, y) = button.centre();
        app.touch(Touch::Down(0, x, y), &f, 1000);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 1000);
        assert_eq!(grey_at(&c, x, y + button.h * 0.35), over(t.pal.button_press, t.pal.search).r);
        let cross = darkest(&c, button);
        assert!(cross.abs_diff(70) <= 2, "the stock cross held down is 70, not {cross}");

        // The home page's search bar, clear of its words.
        let mut app = App::new(Screen::Home, W, H, PPD);
        let bar = app.frame(&f, &i).hits.iter().find(|h| h.action == Action::Open(Screen::Search)).expect("on the home page").rect;
        let (x, y) = (bar.x + bar.w * 0.8, bar.y + bar.h / 2.0);
        app.touch(Touch::Down(0, x, y), &f, 1000);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 1000);
        assert_eq!(grey_at(&c, x, y), over(t.pal.button_press, t.pal.search).r);
    }

    #[test]
    fn dragging_level_across_the_clock_turns_it_to_the_other_face() {
        let f = fonts();
        let mut app = App::new(Screen::Clock, W, H, PPD);
        assert_eq!(app.state.clock.face, ClockFace::Stopwatch, "it opens on the watch");
        // A pull to the left shows the face to its right once the strip has
        // settled — it follows the finger until then, not changing at the
        // moment it passes the slop.
        app.touch(Touch::Down(0, 900.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 100.0, 1605.0), &f, 10);
        assert!(app.face_swipe.is_some(), "the two faces are held under the finger");
        app.touch(Touch::Up(0), &f, 20);
        app.tick(10_000);
        assert_eq!(app.state.clock.face, ClockFace::Timer);
        // And a pull to the right brings the watch back.
        app.touch(Touch::Down(0, 100.0, 1600.0), &f, 10_000);
        app.touch(Touch::Move(0, 900.0, 1605.0), &f, 10_010);
        app.touch(Touch::Up(0), &f, 10_020);
        app.tick(20_000);
        assert_eq!(app.state.clock.face, ClockFace::Stopwatch);
    }

    /// A quick flick throws the strip to the next face even when it never
    /// travels far; the same travel with a pause before lifting does not.
    #[test]
    fn a_flick_commits_a_face_even_when_it_travels_little() {
        let f = fonts();
        let mut app = App::new(Screen::Clock, W, H, PPD);
        // 40 px is past the 28 px slop at 3.5 px/dp but nowhere near the
        // 32%-of-1440 commit mark; only the speed can carry it over.
        app.touch(Touch::Down(0, 900.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 860.0, 1600.0), &f, 10);
        app.touch(Touch::Up(0), &f, 10);
        app.tick(10_000);
        assert_eq!(app.state.clock.face, ClockFace::Timer, "the flick throws it onward");

        app.touch(Touch::Down(0, 900.0, 1600.0), &f, 20_000);
        app.touch(Touch::Move(0, 860.0, 1600.0), &f, 20_010);
        app.touch(Touch::Up(0), &f, 20_060);
        app.tick(30_000);
        assert_eq!(app.state.clock.face, ClockFace::Timer, "a rest before lifting springs back to where it was");
    }

    /// A short pull short of the mark springs back and leaves the face as it
    /// was, and a pull past the end shows the ground and comes back too.
    #[test]
    fn a_faces_strip_springs_back_when_it_does_not_commit() {
        let f = fonts();
        let mut app = App::new(Screen::Clock, W, H, PPD);
        // Past the slop, and the finger rests before it lifts: not far
        // enough, and no flick to carry it over either.
        app.touch(Touch::Down(0, 900.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 860.0, 1601.0), &f, 10);
        app.touch(Touch::Up(0), &f, 60);
        app.tick(10_000);
        assert_eq!(app.state.clock.face, ClockFace::Stopwatch, "a short pull springs back");
        // At the first face, a pull to the right has no neighbour: it shows
        // the ground and springs back rather than wrapping to the last.
        app.touch(Touch::Down(0, 100.0, 1600.0), &f, 10_000);
        app.touch(Touch::Move(0, 900.0, 1601.0), &f, 10_010);
        assert!(app.face_swipe.as_ref().is_some_and(|s| s.to == s.from), "there is no neighbour past the first face");
        app.touch(Touch::Up(0), &f, 10_020);
        app.tick(20_000);
        assert_eq!(app.state.clock.face, ClockFace::Stopwatch, "and it comes back to the one face");
    }

    #[test]
    fn a_drag_down_the_clock_leaves_the_face_shown() {
        let f = fonts();
        let mut app = App::new(Screen::Clock, W, H, PPD);
        // Nothing to scroll on a watch that has taken no entry, so the
        // page stays as it is, whichever way the finger goes.
        app.touch(Touch::Down(0, 720.0, 1000.0), &f, 0);
        app.touch(Touch::Move(0, 720.0, 1400.0), &f, 0);
        app.touch(Touch::Up(0), &f, 0);
        assert_eq!(app.state.clock.face, ClockFace::Stopwatch);
    }


    #[test]
    fn swipe_from_the_left_edge_goes_back() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Reboot, &f, &i);
        app.touch(Touch::Down(0, 10.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 90.0, 1605.0), &f, 0);
        app.touch(Touch::Move(0, 320.0, 1610.0), &f, 0);
        app.touch(Touch::Up(0), &f, 0);
        assert_eq!(app.screen(), Screen::Home);
    }

    #[test]
    fn a_short_edge_swipe_does_not_go_back() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Reboot, &f, &i);
        app.touch(Touch::Down(0, 10.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 80.0, 1600.0), &f, 0);
        app.touch(Touch::Up(0), &f, 0);
        assert_eq!(app.screen(), Screen::Reboot);
    }

    #[test]
    fn the_first_page_has_no_edge_swipe_back() {
        let f = fonts();
        let mut app = App::new(Screen::Home, W, H, PPD);
        app.touch(Touch::Down(0, 10.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 80.0, 1600.0), &f, 8);
        assert!(app.touch(Touch::Move(0, 400.0, 1600.0), &f, 16).is_empty(), "no tap of the motor");
        assert!(!matches!(app.drag, Drag::Edge { .. }), "no cue");
        app.touch(Touch::Up(0), &f, 24);
        assert_eq!(app.screen(), Screen::Home);
        assert_eq!(app.deadline(24), app.idle_due(), "nothing left on screen to settle");
    }

    #[test]
    fn the_back_cue_taps_once_as_it_arms_and_sinks_when_let_go() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Reboot, &f, &i);
        let ready = app.theme().m.dp(BACK_SWIPE_DP);
        app.touch(Touch::Down(0, 10.0, 1600.0), &f, 0);
        assert!(app.touch(Touch::Move(0, 80.0, 1600.0), &f, 8).is_empty());
        assert_eq!(app.touch(Touch::Move(0, 20.0 + ready, 1600.0), &f, 16), vec![Effect::Haptic]);
        assert!(app.touch(Touch::Move(0, 60.0 + ready, 1600.0), &f, 24).is_empty(), "one tap while armed");
        app.touch(Touch::Move(0, 40.0, 1600.0), &f, 32);
        app.touch(Touch::Up(0), &f, 40);
        assert_eq!(app.screen(), Screen::Reboot, "pulled back in, it does not go back");
        assert_eq!(app.deadline(40), Some(0), "the cue is sinking back");
        app.tick(1000);
        assert_eq!(app.deadline(1000), app.idle_due());
    }

    #[test]
    fn the_back_cue_stays_quiet_with_touch_vibration_off() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Reboot, &f, &i);
        app.state.vibrate = false;
        app.touch(Touch::Down(0, 10.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 80.0, 1600.0), &f, 8);
        assert!(app.touch(Touch::Move(0, 400.0, 1600.0), &f, 16).is_empty());
    }

    #[test]
    fn the_back_cue_keeps_to_the_height_the_swipe_began_at() {
        let (f, i) = (fonts(), info());
        let mut app = opened(Screen::Reboot, &f, &i);
        let at = 1600.0 - app.theme().m.dp(CUE_LIFT_DP);
        app.touch(Touch::Down(0, 10.0, 1600.0), &f, 0);
        app.touch(Touch::Move(0, 80.0, 1610.0), &f, 8);
        app.touch(Touch::Move(0, 200.0, 1300.0), &f, 16);
        app.touch(Touch::Move(0, 150.0, 1900.0), &f, 24);
        let Drag::Edge { cy, .. } = app.drag else { panic!("still swiping in from the edge") };
        assert_eq!(cy, at, "the finger wandered up and down");
        app.touch(Touch::Move(0, 40.0, 2100.0), &f, 32);
        app.touch(Touch::Up(0), &f, 40);
        assert_eq!(app.cue.as_ref().map(|c| c.1), Some(at), "it sinks back where it was");
    }

    /// A desktop icon darkens in the square it is drawn on, a moment after
    /// the finger lands, and is gone the moment the finger moves on: the
    /// tiles come along with a turning desktop, and a square left fading
    /// would soon stand off its tile.
    #[test]
    fn a_desktop_icon_darkens_in_its_own_square_while_held() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        let mut c = Canvas::new(W, H);
        let tile = app.frame(&f, &i).tiles.iter().find(|(a, _)| *a == Action::Open(Screen::Clock)).expect("the clock's tile").1;
        let (x, y) = tile.centre();
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 0);
        let plain = grey_at(&c, x, y);

        app.touch(Touch::Down(0, x, y), &f, 1000);
        assert!(app.icon_press.is_some(), "the square is kept from the moment the finger lands");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 1000 + ROW_PRESS_DELAY_MS);
        assert_eq!(grey_at(&c, x, y), plain, "nothing of it darkens yet");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 2000);
        let held = grey_at(&c, x, y);
        assert!(held < plain, "held down: {held} of {plain}");
        assert_ne!(app.deadline(2000), Some(0), "held still, nothing moves");

        app.touch(Touch::Move(0, x, y - 120.0), &f, 2100);
        assert!(app.icon_press.is_none(), "gone as the finger moves, not fading in place");
        assert_eq!(app.screen(), Screen::Desktop, "a scroll opens nothing");
    }

    /// A tile answers the finger wherever it leads: it darkens under it, and
    /// is clean the moment it is let go.
    #[test]
    fn a_tile_darkens_under_the_finger() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        let tile = app.frame(&f, &i).tiles.iter().find(|(a, _)| *a == Action::Open(Screen::Weather)).expect("the weather's tile").1;
        let (x, y) = tile.centre();
        app.touch(Touch::Down(0, x, y), &f, 1000);
        assert!(app.icon_press.is_some(), "a tile answers the finger");
        app.touch(Touch::Up(0), &f, 1100);
        assert!(app.icon_press.is_none(), "and is clean the moment it is let go");
    }

    /// A page opened from the desktop with no icon to come from grows out of
    /// a square at the middle of the screen, the way one out of an icon
    /// grows out of that icon, and covers the screen in the end.
    #[test]
    fn a_page_opened_without_an_icon_grows_out_of_the_middle() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        let mut c = Canvas::new(W, H);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 0);
        // No icon on the desktop opens this page.
        app.open(Screen::Logs);
        // The first frame sets the spring going, the page still a nothing at
        // the middle; a moment later it has grown out of it.
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 0);
        assert_eq!(grey_at(&c, 4.0, 4.0), 0, "nothing of it at the corner yet");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 150);
        assert_ne!(grey_at(&c, W as f32 / 2.0, H as f32 / 2.0), 0, "the page shows at the middle");
        assert_eq!(grey_at(&c, 4.0, 4.0), 0, "and has not reached the corner");

        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 3000);
        assert_ne!(grey_at(&c, 4.0, 4.0), 0, "grown whole, it covers the screen");
    }

    /// Going back to the desktop with no icon to fold into shrinks to the
    /// middle of the screen, the desktop showing round it.
    #[test]
    fn a_page_going_back_without_an_icon_folds_to_the_middle() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        let mut c = Canvas::new(W, H);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 0);
        app.open(Screen::Logs);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 3000);

        let _ = app.back(3000);
        // The frame the spring is set going on stands whole; a moment later
        // the page has folded in towards the middle.
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 3000);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 3150);
        assert_eq!(grey_at(&c, 4.0, 4.0), 0, "the desktop shows at the corner");
        assert_ne!(grey_at(&c, W as f32 / 2.0, H as f32 / 2.0), 0, "the page still stands at the middle");
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 6000);
        assert!(app.turn.is_none(), "come to rest, the desktop is left alone");
    }

    /// A pull goes no higher than a quarter of the screen, however far the
    /// finger travels: past that the page holds still and the finger leaves
    /// it behind. Let go there and there is nothing left to throw it to, so
    /// it folds at once — and it does leave, since a page dragged a quarter
    /// of the way up has been asked to go.
    #[test]
    fn a_pull_held_at_the_top_leaves_for_the_desktop() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        // Drawn once, as it stands on the phone: the fold takes the page as
        // it last showed.
        let mut c = Canvas::new(W, H);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 0);
        let x = W as f32 / 2.0;
        let from = H as f32 - 10.0;
        app.touch(Touch::Down(0, x, from), &f, 0);
        // Dragged well past the top, slowly: 40 px a frame at 20 ms.
        for k in 1..=50 {
            app.touch(Touch::Move(0, x, from - k as f32 * 40.0), &f, k as u64 * 20);
        }
        assert_eq!(app.foot.as_ref().map(|foot| foot.pull), Some(H as f32 / 4.0), "the page stops a quarter of the way up");
        app.touch(Touch::Up(0), &f, 1020);
        assert_eq!(app.foot.as_ref().map(|foot| foot.to), Some(H as f32 / 4.0), "nowhere left to throw to");
        app.tick(20_000);
        assert_eq!(app.screen(), Screen::Desktop, "let go past the mark, it leaves");
    }

    /// A short, slow pull is not a pull at all: the page sinks back and the
    /// one showing is still the one showing.
    #[test]
    fn a_short_slow_pull_sinks_back() {
        let f = fonts();
        let mut app = App::new(Screen::Clock, W, H, PPD);
        let x = W as f32 / 2.0;
        let from = H as f32 - 10.0;
        app.touch(Touch::Down(0, x, from), &f, 0);
        // A tenth of a screen, slowly: short of the mark and no throw.
        for k in 1..=8 {
            app.touch(Touch::Move(0, x, from - k as f32 * 40.0), &f, k as u64 * 20);
        }
        app.touch(Touch::Up(0), &f, 180);
        assert_eq!(app.foot.as_ref().map(|foot| foot.to), Some(0.0), "back down, short of the mark");
        app.tick(20_000);
        assert!(app.foot.is_none());
        assert!(app.turn.is_none(), "the page never folded away");
        assert_eq!(app.screen(), Screen::Clock, "the page was never taken off");
    }

    /// The desktop is not a page to leave, and has no tasks to raise: a pull
    /// at its foot does nothing at all.
    #[test]
    fn a_pull_at_the_desktop_foot_does_nothing() {
        let f = fonts();
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        let x = W as f32 / 2.0;
        let from = H as f32 - 10.0;
        app.touch(Touch::Down(0, x, from), &f, 0);
        app.touch(Touch::Move(0, x, from - 600.0), &f, 20);
        app.touch(Touch::Up(0), &f, 40);
        assert!(app.foot.is_none(), "nothing stands up from the foot");
        assert_eq!(app.screen(), Screen::Desktop);
    }

    /// The desktop is one screen with nothing past either end: a finger
    /// going up it lifts the icons off the picture rather than dragging the
    /// whole page away over the black behind it, and going down finds
    /// nothing to do at all.
    #[test]
    fn a_vertical_drag_at_the_desktop_never_moves_the_page_itself() {
        let f = fonts();
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        let x = W as f32 / 2.0;
        app.touch(Touch::Down(0, x, 1200.0), &f, 0);
        app.touch(Touch::Move(0, x, 900.0), &f, 20);
        assert_eq!(app.pull, 0.0, "nothing is pulled off the glass");
        assert_eq!(app.top().1, 0.0, "and nothing scrolls");
        assert!(app.state.desk_lift > 0.0, "the icons rise instead");
        app.touch(Touch::Move(0, x, 1500.0), &f, 40);
        assert_eq!(app.pull, 0.0, "nor the other way");
        assert_eq!(app.state.desk_lift, 0.0, "and coming back down puts them back");
        app.touch(Touch::Up(0), &f, 60);
        assert_eq!(app.screen(), Screen::Desktop, "the desktop is still the desktop");
    }

    /// A pull up the desktop takes the icons off the picture: they rise
    /// towards the top, and the wallpaper stays where it is and darkens
    /// under them, leaving the band at the foot for a background.
    #[test]
    fn a_pull_up_the_desktop_lifts_the_icons_over_a_darkening_picture() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        app.set_wallpaper(Canvas::filled(W, H, Rgba::rgb(255, 255, 255)));
        let paper = luma_at(&mut app, &f, &i, 200, 2800);
        assert_eq!(paper, 255, "a white picture, at rest");

        app.touch(Touch::Down(0, 700.0, 2600.0), &f, 0);
        app.touch(Touch::Move(0, 700.0, 1800.0), &f, 20);
        assert!(app.state.desk_lift > 0.0, "the icons have risen");
        assert!(
            luma_at(&mut app, &f, &i, 200, 2800) < paper,
            "and the picture under them has darkened: lift {}",
            app.state.desk_lift
        );

        app.touch(Touch::Move(0, 700.0, 1000.0), &f, 40);
        assert_eq!(app.state.desk_lift, crate::pages::DESK_LIFT, "no further than the pull goes");
        let dark = luma_at(&mut app, &f, &i, 200, 2800);
        assert!((130..150).contains(&dark), "a little over half its light is kept: {dark}");
    }

    /// Held up where the cards of a background would stand, the phone says
    /// there is none yet, taps the motor once, and lets the icons come home.
    #[test]
    fn a_desktop_held_up_says_the_background_is_not_ready() {
        let f = fonts();
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        app.set_wallpaper(Canvas::filled(W, H, Rgba::rgb(255, 255, 255)));
        app.touch(Touch::Down(0, 700.0, 2600.0), &f, 0);
        app.touch(Touch::Move(0, 700.0, 1000.0), &f, 20);
        assert!(matches!(app.drag, Drag::Desk { .. }), "still under the finger");

        let fx = app.tick(20 + DESK_HOLD_MS);
        assert!(fx.contains(&Effect::Haptic), "the motor says it is there: {fx:?}");
        assert_eq!(
            app.toast.as_ref().map(|t| t.0.as_str()),
            Some("后台系统还没做好，请使用任务管理器管理进程。")
        );
        assert!(matches!(app.drag, Drag::Idle), "the move is spent by the hold");

        app.tick(20 + DESK_HOLD_MS + 900);
        assert_eq!(app.state.desk_lift, 0.0, "the icons are home");
    }

    /// A finger resting short of the mark asks for nothing: the icons come
    /// back down without a word, and without tapping the motor.
    #[test]
    fn a_short_pull_up_the_desktop_comes_home_without_a_word() {
        let f = fonts();
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        app.touch(Touch::Down(0, 700.0, 2600.0), &f, 0);
        app.touch(Touch::Move(0, 700.0, 2500.0), &f, 20);
        assert!(app.state.desk_lift > 0.0);
        app.tick(20 + DESK_HOLD_MS * 2);
        assert!(matches!(app.drag, Drag::Desk { .. }), "a rest short of the mark is only a pause");
        assert!(app.toast.is_none(), "the panel says nothing");

        app.touch(Touch::Up(0), &f, 500);
        let fx = app.tick(500 + 900);
        assert!(!fx.contains(&Effect::Haptic), "and the motor stays quiet");
        assert_eq!(app.state.desk_lift, 0.0, "the icons are home");
    }

    /// Pulled level across, the desktop does not lift: the icons stay on the
    /// glass until the finger goes up.
    #[test]
    fn a_pull_across_the_desktop_does_not_raise_the_icons() {
        let f = fonts();
        let mut app = App::new(Screen::Desktop, W, H, PPD);
        app.touch(Touch::Down(0, 700.0, 2600.0), &f, 0);
        app.touch(Touch::Move(0, 900.0, 2500.0), &f, 20);
        assert!(matches!(app.drag, Drag::Held), "across is not up");
        assert_eq!(app.state.desk_lift, 0.0);
    }

    /// A flick takes the page off for the desktop too, and it goes up no
    /// further than the lift allows before folding into its icon.
    #[test]
    fn a_flick_at_the_foot_still_leaves_for_the_desktop() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        let mut c = Canvas::new(W, H);
        app.compose(&mut c, &f, &i, "12:00", "11月16日 周一", 0);
        let x = W as f32 / 2.0;
        let from = H as f32 - 10.0;
        app.touch(Touch::Down(0, x, from), &f, 0);
        app.touch(Touch::Move(0, x, from - 500.0), &f, 10);
        app.touch(Touch::Move(0, x, from - 1500.0), &f, 20);
        app.touch(Touch::Move(0, x, from - 2500.0), &f, 30);
        app.touch(Touch::Up(0), &f, 40);
        assert_eq!(app.foot.as_ref().map(|foot| foot.to), Some(H as f32 / 4.0), "up as far as the lift allows");
        // The frame after, the page is folding into its icon rather than
        // being cut away.
        app.tick(45);
        assert!(app.turn.is_some(), "the page folds rather than being cut away");
        assert_eq!(app.screen(), Screen::Desktop);
    }
}

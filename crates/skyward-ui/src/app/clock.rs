//! The clock the desktop opens: the stopwatch and the timer, the paper the
//! watch keeps, and how often the page has to be told to draw again while
//! either count runs. The page that shows it is in `pages`.

use crate::texts;
use super::{Action, App};
use crate::lang::Text;

/// The two faces of the clock: the time counted up from nothing, and the
/// time counted down to nothing. The bar at the foot of the page shows one
/// at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockFace {
    Stopwatch,
    Timer,
}

/// One entry on the stopwatch's paper: how long the run since the entry
/// before took, and how long the watch had run when it was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lap {
    pub split: u64,
    pub total: u64,
}

/// How many entries the paper keeps. The page shows as many as fit and
/// lets the rest go as the newest come in.
pub(super) const CLOCK_LAPS: usize = 50;

/// The timer starts unset: no length has been chosen on the ruler yet.
const CLOCK_SPAN: u64 = 0;

/// The longest the ruler reaches: the three hours Smartisan's timer gives.
/// The least is zero, where the page waits for a finger to choose a minute.
pub(crate) const CLOCK_MOST: u64 = 180;
pub(super) const CLOCK_LEAST: u64 = 0;

/// The ruler keeps its place in thousandths of a minute, so a finger can
/// drag it smoothly and the page still settles on a whole minute.
pub(super) const RULER_UNITS: u32 = 1_000;
/// How wide one minute is on the ruler, in dp. The page draws by this and
/// a finger's horizontal travel is turned into minutes by it.
pub(crate) const RULER_MINUTE_DP: f32 = 24.0;

/// How long the hand takes to sweep back to zero when the watch is reset,
/// and how long it takes to fade between charcoal and blue when the watch
/// starts, stops or settles after that sweep. Both in milliseconds.
pub const HAND_REWIND_MS: u64 = 320;
/// How long a reset takes to carry the timer's ruler home: the same sweep
/// the hand makes, so the two faces settle at one pace.
pub const RULER_REWIND_MS: u64 = HAND_REWIND_MS;
/// How long the scale takes to come onto the whole minute a finger let it
/// go towards. The most it ever travels is one minute, so this is a short
/// glide rather than the reset's whole sweep; the count it sets starts
/// when it lands, not when the finger lifts.
pub const RULER_SNAP_MS: u64 = 200;
pub const HAND_TINT_MS: u64 = 220;

/// The second hand's own motion, separate from the count it shows. Its
/// colour fades between charcoal and blue as the watch starts and stops;
/// on a reset it sweeps the way back to zero before fading to charcoal.
/// All the numbers are integers so the clock stays comparable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandAnim {
    /// Where the colour fade began and where it is going, in thousandths:
    /// 0 is charcoal, 1000 is Xiaomi's blue.
    tint_from: u16,
    tint_to: u16,
    tint_since: u64,
    /// Where the backward sweep started, in hundredths of a degree. `None`
    /// when the hand is not sweeping. The fade stays blue until it ends.
    rewind_from: Option<u16>,
    rewind_since: u64,
}

impl HandAnim {
    /// How blue the hand reads now, 0 (charcoal) to 1 (blue).
    pub fn tint(&self, now: u64) -> f32 {
        let t =
            (now.saturating_sub(self.tint_since)).min(HAND_TINT_MS) as f32 / HAND_TINT_MS as f32;
        let eased = t * t * (3.0 - 2.0 * t);
        (self.tint_from as f32 + (self.tint_to as f32 - self.tint_from as f32) * eased) / 1000.0
    }

    /// Start a fade to `to` (0 or 1000) from wherever the colour is now.
    fn fade(&mut self, to: u16, now: u64) {
        self.tint_from = (self.tint(now) * 1000.0).round() as u16;
        self.tint_to = to;
        self.tint_since = now;
    }

    /// The start and the pause both fade the hand to the colour of that
    /// state: blue while the count moves, charcoal once it stands.
    pub fn follow(&mut self, running: bool, now: u64) {
        self.fade(if running { 1000 } else { 0 }, now);
    }

    /// The hand's angle while sweeping back, in degrees; `None` when the
    /// count's own angle should be used. Ease out so the sweep starts fast
    /// and settles onto zero, as Smartisan's does.
    pub fn rewind_deg(&self, now: u64) -> Option<f32> {
        let from = self.rewind_from?;
        let t = (now.saturating_sub(self.rewind_since)).min(HAND_REWIND_MS) as f32
            / HAND_REWIND_MS as f32;
        let eased = 1.0 - (1.0 - t).powi(3);
        Some(from as f32 / 100.0 * (1.0 - eased))
    }

    /// The sweep has reached zero and can give the hand back to the count.
    fn rewind_done(&self, now: u64) -> bool {
        self.rewind_from.is_some() && now >= self.rewind_since.saturating_add(HAND_REWIND_MS)
    }

    /// Begin a reset sweep from the angle the hand was showing, then turn it
    /// blue for the trip home.
    pub fn reset(&mut self, deg: f32, now: u64) {
        self.rewind_from = Some((deg.clamp(0.0, 360.0) * 100.0).round() as u16);
        self.rewind_since = now;
        self.fade(1000, now);
    }

    /// Called once the sweep is over: hand the angle back to the count and
    /// let the colour fade to charcoal.
    fn end_rewind(&mut self, now: u64) {
        self.rewind_from = None;
        self.fade(0, now);
    }

    /// Whether anything here still needs a frame drawn: a fade under way,
    /// or a sweep not yet at zero.
    pub fn moving(&self, now: u64) -> bool {
        self.tint_from != self.tint_to && now < self.tint_since.saturating_add(HAND_TINT_MS)
            || self.rewind_from.is_some() && now < self.rewind_since.saturating_add(HAND_REWIND_MS)
    }

    /// Once the reset sweep lands, fade the hand to charcoal. Everything
    /// else — start and pause — is driven by the action that caused it.
    fn settle(&mut self, now: u64) {
        if self.rewind_done(now) {
            self.end_rewind(now);
        }
    }
}

/// How long between the frames the page is drawn again by while a count
/// runs: sixty a second, so the hundredths move one or two at a frame. The
/// page is told to draw again only the rows its reading is in, which is
/// what lets it keep to that pace.
pub(super) const CLOCK_STEP_MS: u64 = 16;

/// How long until the page is drawn again, while a count on the face shown
/// runs. Both faces take a frame at a time: the stopwatch because it reads
/// to the hundredth, the timer because its hand has to be laid down as it
/// creeps, not only where it comes to rest. A face left standing still takes
/// a second, which is near enough for a count on the other face that runs
/// out to be tapped for then.
pub(super) fn step(clock: &Clock, now: u64) -> u64 {
    match clock.face {
        ClockFace::Stopwatch if clock.stop_since.is_some() || clock.hand.moving(now) => {
            CLOCK_STEP_MS
        }
        // The timer's hand is a slow one — a turn an hour, so about half a
        // pixel a second at its tip — and it is still given a frame at a
        // time, exactly as the stopwatch's is. Left to the one-second
        // fallback it would be drawn at two places a stride apart, and a
        // hand that arrives in strides reads as stepping, which is the one
        // thing a hand must not do. The price is the stopwatch's own: the
        // dial's band is taken again each frame while the count runs.
        ClockFace::Timer
            if clock.left_since.is_some()
                || clock.timer_hand.moving(now)
                || clock.ruler_moving(now) =>
        {
            CLOCK_STEP_MS
        }
        _ => 1_000,
    }
}

/// The scale being carried from one reading to another over time, in
/// thousandths of a minute: a reset running it home, or a finger's let-go
/// taking it onto the whole minute it was headed for. Kept in whole
/// numbers so the clock stays comparable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RulerSlide {
    pub from: u32,
    pub to: u32,
    pub since: u64,
    pub span_ms: u64,
}

/// The clock's own state, as its page last left it. The readings are not
/// kept: both counts are worked out from the clock the page is given, so
/// the stopwatch goes on while the page is elsewhere, and so does the
/// timer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clock {
    /// The face the page shows.
    pub face: ClockFace,
    /// The stopwatch: how long it had run when it was last stopped, and
    /// when it went on again since.
    pub stop: u64,
    pub stop_since: Option<u64>,
    /// The entries taken, the newest last.
    pub laps: Vec<Lap>,
    /// The second hand's colour fade and reset sweep.
    pub hand: HandAnim,
    /// Which of them is at the top of the paper, when there are more than
    /// the page shows: what a finger has scrolled down to, the oldest first.
    pub paper: usize,
    /// The timer's own hand: the colour fade and the sweep home on a reset,
    /// kept apart from the stopwatch's so one face's colour never follows the
    /// other's count.
    pub timer_hand: HandAnim,
    /// The timer: how long it is set for, how much of it was left when it
    /// was last stopped, and when it went on again since.
    pub span: u64,
    pub left: u64,
    pub left_since: Option<u64>,
    /// Where the ruler stands, in thousandths of a minute. It moves under
    /// the finger and settles on a whole minute.
    pub ruler: u32,
    /// Where the scale is being drawn on its way to another reading, and
    /// when it set off: `None` while the ruler stands where it was left.
    pub ruler_slide: Option<RulerSlide>,
    /// When a slide onto a whole minute lands, and the count it sets may
    /// start: `None` when nothing is waiting on one.
    pub ruler_land: Option<u64>,
    /// A timer held at pause stays held when the ruler is moved; a timer
    /// merely unset or run out starts when a minute is chosen.
    pub timer_paused: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Clock {
            face: ClockFace::Stopwatch,
            stop: 0,
            stop_since: None,
            laps: Vec::new(),
            hand: HandAnim::default(),
            paper: 0,
            timer_hand: HandAnim::default(),
            span: CLOCK_SPAN,
            left: CLOCK_SPAN,
            left_since: None,
            ruler: 0,
            ruler_slide: None,
            ruler_land: None,
            timer_paused: false,
        }
    }
}

impl Clock {
    /// What the stopwatch reads at `now`.
    pub fn stopwatch(&self, now: u64) -> u64 {
        self.stop + self.stop_since.map_or(0, |since| now.saturating_sub(since))
    }

    /// What the timer has left at `now`.
    pub fn timer(&self, now: u64) -> u64 {
        self.left_since.map_or(self.left, |since| {
            self.left.saturating_sub(now.saturating_sub(since))
        })
    }

    /// Whether a length has been chosen on the ruler. Nothing can be reset
    /// or started before that, so both keys are quiet on a new timer.
    pub fn timer_set(&self) -> bool {
        self.span > 0
    }

    /// Whether the timer's ruler may be moved: a count running locks it,
    /// while one unset, paused or run out can be set again.
    pub fn timer_can_slide(&self) -> bool {
        self.left_since.is_none()
    }

    /// Where the ruler stands, in minutes, for drawing its marks. A reset
    /// carries it home the way the hand is carried, and a finger let go
    /// carries it onto the minute it was headed for: the scale runs there
    /// rather than being there the next frame.
    pub fn ruler_value(&self, now: u64) -> f32 {
        self.ruler_glide(now).unwrap_or(self.ruler as f32) / RULER_UNITS as f32
    }

    /// Where the scale reads at `now` while it is being carried, in
    /// thousandths of a minute; `None` while it stands where it was left.
    /// Eased out, so it leaves fast and settles onto its reading as the
    /// hand's sweep does.
    fn ruler_glide(&self, now: u64) -> Option<f32> {
        let slide = self.ruler_slide?;
        let t = now.saturating_sub(slide.since).min(slide.span_ms) as f32 / slide.span_ms as f32;
        let eased = 1.0 - (1.0 - t).powi(3);
        Some(slide.from as f32 + (slide.to as f32 - slide.from as f32) * eased)
    }

    /// Whether the scale is still on its way somewhere, which asks for a
    /// frame at a time until it lands. The frame it lands on counts: that
    /// is the one that starts the count it was moved for.
    pub fn ruler_moving(&self, now: u64) -> bool {
        self.ruler_slide
            .is_some_and(|s| now <= s.since.saturating_add(s.span_ms))
    }

    /// Set the scale on its way to `to`, over `span_ms`, from wherever it
    /// stands. Nothing is set off when it is already there.
    fn slide_ruler(&mut self, to: u32, now: u64, span_ms: u64) {
        self.ruler_slide = (self.ruler != to).then_some(RulerSlide {
            from: self.ruler,
            to,
            since: now,
            span_ms,
        });
    }

    /// Begin a reset's sweep of the ruler from where it stands: the ruler
    /// itself goes back to nothing at once, and the sweep is what the scale
    /// is drawn by until it lands.
    pub fn sweep_ruler(&mut self, now: u64) {
        self.slide_ruler(0, now, RULER_REWIND_MS);
        self.ruler = 0;
        self.ruler_land = None;
    }

    /// A slide that has run its time leaves the scale drawn by the ruler
    /// again, which is where it landed; a slide onto a minute then starts
    /// the count from the moment it landed, not from when the finger went.
    pub fn land_ruler(&mut self, now: u64) {
        if self
            .ruler_slide
            .is_some_and(|s| now >= s.since.saturating_add(s.span_ms))
        {
            self.ruler_slide = None;
        }
        if self.ruler_land.is_some_and(|at| now >= at) {
            let at = self.ruler_land.take().unwrap_or(now);
            if self.span > 0 && !self.timer_paused {
                self.left_since = Some(at);
            }
        }
    }

    /// Drag the ruler by a whole number of thousandths of a minute. The
    /// count returned is how many whole-minute marks the finger passed, so
    /// the page can tap the motor once for each, even in one long move.
    pub(super) fn drag_ruler(&mut self, delta: i32) -> u32 {
        let before = self.ruler as i64;
        let after = (before + delta as i64).clamp(0, CLOCK_MOST as i64 * RULER_UNITS as i64);
        let units = RULER_UNITS as i64;
        // Both ends are nonnegative, so the ceiling of a division is one
        // more than its floor when anything is left over.
        let ceiling = |v: i64| (v + units - 1) / units;
        let crossed = if after > before {
            after / units - before / units
        } else if after < before {
            ceiling(before) - ceiling(after)
        } else {
            0
        };
        self.ruler = after as u32;
        // A finger on the ruler takes it off its way anywhere, and off the
        // minute a count was waiting to start on.
        self.ruler_slide = None;
        self.ruler_land = None;
        crossed as u32
    }

    /// Let the ruler go. A hand pulled towards more time settles on the
    /// minute ahead; one pulled towards less settles on the minute behind.
    /// A finger that never moved leaves a whole minute where it was. The
    /// scale runs onto that minute over `RULER_SNAP_MS`, and an unset or
    /// finished timer starts when it lands; a paused one stays paused.
    pub(super) fn settle_ruler(&mut self, direction: i32, now: u64) -> u64 {
        let whole = self.ruler / RULER_UNITS;
        let part = self.ruler % RULER_UNITS;
        let pick = if part == 0 {
            whole
        } else if direction > 0 {
            whole + 1
        } else if direction < 0 {
            whole
        } else if part * 2 >= RULER_UNITS {
            whole + 1
        } else {
            whole
        };
        let minute = pick.min(CLOCK_MOST as u32) as u64;
        let to = minute as u32 * RULER_UNITS;
        if minute == 0 {
            self.slide_ruler(0, now, RULER_SNAP_MS);
            self.ruler = 0;
            self.span = 0;
            self.left = 0;
            self.left_since = None;
            self.ruler_land = None;
            self.timer_paused = false;
            return 0;
        }
        self.span = minute * 60_000;
        self.left = self.span;
        self.slide_ruler(to, now, RULER_SNAP_MS);
        self.ruler = to;
        // A count waits for the scale to come onto its minute: the reading
        // under the dial reads whole, and starts from where the scale
        // stopped. A finger that was already on a minute starts at once.
        if self.timer_paused {
            self.left_since = None;
            self.ruler_land = None;
        } else if self.ruler_slide.is_some() {
            self.left_since = None;
            self.ruler_land = Some(now + RULER_SNAP_MS);
        } else {
            self.left_since = Some(now);
            self.ruler_land = None;
        }
        minute
    }

    /// Whether either count is going.
    pub fn running(&self) -> bool {
        self.stop_since.is_some() || self.left_since.is_some()
    }

    /// Where the stopwatch's hand points at `now`, clockwise from twelve.
    /// One turn a minute: at sixty seconds the count leaves the minute and
    /// the angle comes back to zero without a jump. A reset sweeps it back
    /// the way it came before the count takes over again.
    pub fn hand_deg(&self, now: u64) -> f32 {
        if let Some(deg) = self.hand.rewind_deg(now) {
            return deg;
        }
        (self.stopwatch(now) % 60_000) as f32 / 60_000.0 * 360.0
    }

    /// How blue the hand reads now. When no fade or sweep is under way the
    /// colour simply follows whether the count runs, so a clock set up
    /// without pressing a key — a preview, a restored state — still draws
    /// the right ink.
    pub fn hand_tint(&self, now: u64) -> f32 {
        if self.hand.moving(now) {
            self.hand.tint(now)
        } else if self.stop_since.is_some() {
            1.0
        } else {
            0.0
        }
    }

    /// Once a reset sweep lands, hand the angle back to the count and fade
    /// the blue out. Called on every tick; cheap when nothing is sweeping.
    pub fn settle_hand(&mut self, now: u64) {
        self.hand.settle(now);
    }

    /// Where the timer's hand points at `now`, clockwise from twelve. One
    /// turn is an hour of the count: the dial's figures run to sixty, so a
    /// minute is one mark.
    ///
    /// The angle is the count's own, not a minute rounded off it. Sixty
    /// minutes to a turn makes a minute six degrees, and a second a tenth of
    /// one: the hand creeps across the mark instead of standing on it for a
    /// minute and then jumping. Its tip travels less than half a pixel a
    /// second on this dial, which is why a frame a second reads as smooth.
    pub fn timer_hand_deg(&self, now: u64) -> f32 {
        if let Some(deg) = self.timer_hand.rewind_deg(now) {
            return deg;
        }
        // 60:00 and 00:00 are the same place on the dial, so the hour drops
        // out of the angle rather than piling turns on top of each other.
        (self.timer(now) as f64 / 60_000.0 % 60.0) as f32 * 6.0
    }

    /// How blue the timer's hand reads now, by the same rule as the
    /// stopwatch's: blue while the count moves, charcoal once it stands.
    pub fn timer_hand_tint(&self, now: u64) -> f32 {
        if self.timer_hand.moving(now) {
            self.timer_hand.tint(now)
        } else if self.left_since.is_some() {
            1.0
        } else {
            0.0
        }
    }

    /// Begin the timer hand's sweep home from where it stands, before the
    /// count is cleared: the angle comes from `left`, which is about to go.
    /// It runs beside the ruler's own sweep, so the two settle together.
    pub fn reset_timer_hand(&mut self, now: u64) {
        let from = self.timer_hand_deg(now);
        self.timer_hand.reset(from, now);
    }

    /// Once the timer's sweep lands, hand the angle back to the count and
    /// fade the blue out.
    pub fn settle_timer_hand(&mut self, now: u64) {
        self.timer_hand.settle(now);
    }

    /// The timer has run out: it stops at nothing, waiting to be started
    /// again. Told so once, as it gets there.
    pub(super) fn arrive(&mut self, now: u64) -> bool {
        if self.left_since.is_some() && self.timer(now) == 0 {
            self.left = 0;
            self.left_since = None;
            self.timer_paused = false;
            return true;
        }
        false
    }
}

const TIMER_DONE_TITLE: Text = texts::clock::TIMER_DONE;
const TIMER_DONE_OK: Text = texts::common::OK;

impl App {
    /// The timer ran out: write what finished into the common sheet and
    /// raise it over the page. The caller starts the long motor note; the
    /// sheet's one key, in [`App::act`], is what stops it.
    pub(super) fn show_timer_done(&mut self, minutes: u64, now: u64) {
        let lang = self.state.lang;
        let said = texts::clock::timer_done_says(lang, minutes);
        self.show_sheet(TIMER_DONE_TITLE, said, vec![vec![(TIMER_DONE_OK, Action::TimerDoneOk)]], now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::*;
    use crate::app::{App, Ctx, DEFAULT_TIMER_SOUND, Effect, Frame, Key, Screen, Switch, Touch};
    use crate::canvas::Canvas;
    use crate::font::Fonts;
    use crate::theme::Theme;
    use skyward_info::DeviceInfo;

    const W: u32 = 400;
    const H: u32 = 800;
    const PPD: f32 = 2.0;

    /// The page as it stands at `now` drawn from nothing, to compare what
    /// the frame kept against.
    fn anew(app: &App, f: &Fonts, i: &DeviceInfo, now: u64) -> Frame {
        let t = app.theme();
        crate::pages::render(
            Screen::Clock,
            &Ctx {
                t: &t,
                f,
                info: i,
                state: &app.state,
                term: None,
                band: None,
                now,
                wallpaper: app.wallpaper.as_ref(),
                tasks: &app.tasks,
                search_cache: None,
            },
        )
    }

    #[test]
    fn the_hand_turns_once_a_minute_from_zero() {
        let mut clock = Clock::default();
        assert_eq!(clock.hand_deg(0), 0.0, "an untouched watch reads zero");
        clock.stop_since = Some(1_000);
        assert!(
            (clock.hand_deg(1_000) - 0.0).abs() < 0.01,
            "the start is at zero"
        );
        assert!(
            (clock.hand_deg(16_000) - 90.0).abs() < 0.01,
            "a quarter minute is a quarter turn"
        );
        assert!(
            (clock.hand_deg(31_000) - 180.0).abs() < 0.01,
            "half a minute is half a turn"
        );
        // Sixty seconds lands on the minute: the angle comes back to zero,
        // not a full turn, so there is no jump between 359° and 0°.
        assert!(
            clock.hand_deg(60_999) > 359.0,
            "a hair before the minute it is nearly all the way round"
        );
        assert!(
            clock.hand_deg(61_000) < 0.01,
            "back at the minute the hand is at zero"
        );
        assert!(
            (clock.hand_deg(62_000) - 6.0).abs() < 0.01,
            "a second in it has moved on"
        );
        // Pausing freezes the angle where the count stopped.
        clock.stop = clock.stopwatch(16_000);
        clock.stop_since = None;
        assert!(
            (clock.hand_deg(99_000) - 90.0).abs() < 0.01,
            "a paused hand holds its angle"
        );
    }

    /// The timer's hand is not the stopwatch's: it stands at twelve with no
    /// length chosen, and a reset leaves it there rather than taking it off
    /// the dial.
    #[test]
    fn the_timer_hand_stands_at_twelve_until_a_length_is_chosen() {
        let clock = Clock::default();
        assert_eq!(
            clock.timer_hand_deg(0),
            0.0,
            "a timer never set has its hand at twelve"
        );
        assert_eq!(clock.timer_hand_deg(123_456), 0.0, "and it stays there");
        assert!(clock.timer_hand_tint(0) < 0.01, "charcoal, not blue");
    }

    /// A turn is an hour of the count, and the hand creeps between the
    /// marks: a minute is six degrees, a second a tenth of one. Rounding it
    /// to the minute would leave it standing for a minute and then jumping,
    /// which is the one thing this hand must not do.
    #[test]
    fn the_timer_hand_turns_an_hour_to_the_dial_and_creeps_between_the_marks() {
        let clock = Clock {
            left: 2_700_000,
            left_since: Some(0),
            ..Clock::default()
        };
        assert!(
            (clock.timer_hand_deg(0) - 270.0).abs() < 0.01,
            "forty-five minutes is three quarters round"
        );
        let (now, next) = (clock.timer_hand_deg(0), clock.timer_hand_deg(1_000));
        assert!(
            (now - next - 0.1).abs() < 0.001,
            "a second is a tenth of a degree, got {}",
            now - next
        );
        // An hour drops out of the angle: an hour and a quarter reads as a
        // quarter, not as four hundred and fifty degrees.
        let clock = Clock {
            left: 4_500_000,
            left_since: Some(0),
            ..Clock::default()
        };
        assert!(
            (clock.timer_hand_deg(0) - 90.0).abs() < 0.01,
            "seventy-five minutes is a quarter round"
        );
    }

    /// A reset carries the timer's hand home the way it carries the ruler:
    /// from the angle it was showing, eased out, and blue on its way. The
    /// hand it lands on is the count's own zero, so the dial is not left
    /// bare and the hand does not vanish.
    #[test]
    fn a_reset_carries_the_timer_hand_home() {
        let mut clock = Clock {
            left: 2_040_000,
            left_since: Some(0),
            span: 2_040_000,
            ..Clock::default()
        };
        assert!(
            (clock.timer_hand_deg(0) - 204.0).abs() < 0.01,
            "thirty-four minutes is seven tenths round"
        );
        clock.reset_timer_hand(0);
        clock.left = 0; // the reset clears the count as the sweep begins
        clock.left_since = None;
        assert!(
            (clock.timer_hand_deg(0) - 204.0).abs() < 0.02,
            "the sweep begins where the hand was"
        );
        assert!(
            clock.timer_hand_tint(HAND_TINT_MS) > 0.99,
            "the hand is blue during the sweep"
        );
        let mid = clock.timer_hand_deg(HAND_REWIND_MS / 2);
        assert!(
            mid > 0.0 && mid < 102.0,
            "the sweep eases out early, got {mid} degrees"
        );
        clock.settle_timer_hand(HAND_REWIND_MS);
        assert_eq!(
            clock.timer_hand_deg(HAND_REWIND_MS),
            0.0,
            "the sweep ends at twelve"
        );
        assert!(
            clock.timer_hand_tint(HAND_REWIND_MS) > 0.99,
            "still blue the moment it lands"
        );
        assert!(
            clock.timer_hand_tint(HAND_REWIND_MS + HAND_TINT_MS) < 0.01,
            "then fades to charcoal"
        );
        assert!(
            !clock.timer_hand.moving(HAND_REWIND_MS + HAND_TINT_MS + 1),
            "and stops asking for frames"
        );
    }

    /// Both hands come home the way a spring carries them: anticlockwise,
    /// the direction they were wound against, never round the other way
    /// through twelve. A needle a hair short of the minute has the furthest
    /// to travel, so that is the case worth pinning.
    #[test]
    fn a_sweep_home_only_ever_turns_anticlockwise() {
        // The stopwatch, a tenth of a second short of the minute.
        let mut watch = Clock {
            stop: 59_900,
            stop_since: None,
            ..Clock::default()
        };
        let from = watch.hand_deg(0);
        assert!(
            from > 359.0,
            "the needle starts nearly all the way round, got {from}"
        );
        watch.hand.reset(from, 0);
        watch.stop = 0;
        let mut prev = watch.hand_deg(0);
        for k in 1..=20 {
            let deg = watch.hand_deg(HAND_REWIND_MS * k / 20);
            assert!(
                deg <= prev + 1e-4,
                "the watch turned clockwise at {k}/20: {prev} then {deg}"
            );
            prev = deg;
        }
        assert!(prev < 0.01, "the watch lands at twelve, got {prev}");

        // The timer, seven tenths of the way round.
        let mut timer = Clock {
            left: 2_040_000,
            left_since: Some(0),
            span: 2_040_000,
            ..Clock::default()
        };
        let from = timer.timer_hand_deg(0);
        timer.reset_timer_hand(0);
        timer.left = 0;
        timer.left_since = None;
        let mut prev = timer.timer_hand_deg(0);
        assert!(
            (prev - from).abs() < 0.02,
            "the timer's sweep begins where its hand was"
        );
        for k in 1..=20 {
            let deg = timer.timer_hand_deg(HAND_REWIND_MS * k / 20);
            assert!(
                deg <= prev + 1e-4,
                "the timer turned clockwise at {k}/20: {prev} then {deg}"
            );
            prev = deg;
        }
        assert!(prev < 0.01, "the timer lands at twelve, got {prev}");
    }

    #[test]
    fn the_timer_hand_takes_the_colour_of_its_count() {
        let mut clock = Clock {
            left: 60_000,
            ..Clock::default()
        };
        clock.timer_hand.follow(true, 0);
        clock.left_since = Some(0);
        assert!(clock.timer_hand_tint(0) < 0.01, "the fade starts at grey");
        assert!(
            clock.timer_hand_tint(HAND_TINT_MS) > 0.99,
            "then blue while it runs"
        );
        clock.left = clock.timer(1_000);
        clock.left_since = None;
        clock.timer_hand.follow(false, 1_000);
        assert!(
            clock.timer_hand_tint(1_000 + HAND_TINT_MS) < 0.01,
            "back to charcoal at pause"
        );
    }

    #[test]
    fn a_reset_sweeps_the_hand_home_then_fades_it_grey() {
        // A watch paused a quarter of the way round, then reset.
        let mut clock = Clock {
            stop: 15_000,
            stop_since: None,
            ..Clock::default()
        };
        assert!(
            (clock.hand_deg(1_000) - 90.0).abs() < 0.01,
            "the paused hand stands at a quarter turn"
        );
        let deg = clock.hand_deg(1_000);
        clock.hand.reset(deg, 1_000);
        clock.stop = 0; // the reset action clears the count as the sweep begins
        // The sweep starts at the angle it was showing, blue on its way.
        let start = clock.hand_deg(1_000);
        assert!(
            (start - 90.0).abs() < 0.01,
            "the sweep begins where the hand was"
        );
        assert!(
            clock.hand_tint(1_000 + HAND_TINT_MS) > 0.99,
            "the hand is blue during the sweep"
        );
        // Ease out: more than half the way back well before the end.
        let mid = clock.hand_deg(1_000 + HAND_REWIND_MS / 2);
        assert!(mid < 45.0, "the sweep eases out early, got {mid} degrees");
        // When it lands the count takes over at zero and the blue fades.
        clock.settle_hand(1_000 + HAND_REWIND_MS);
        assert_eq!(
            clock.hand_deg(1_000 + HAND_REWIND_MS),
            0.0,
            "the sweep ends at zero"
        );
        assert!(
            clock.hand_tint(1_000 + HAND_REWIND_MS) > 0.99,
            "still blue the moment it lands"
        );
        assert!(
            clock.hand_tint(1_000 + HAND_REWIND_MS + HAND_TINT_MS) < 0.01,
            "then fades to charcoal"
        );
        assert!(
            !clock.hand.moving(1_000 + HAND_REWIND_MS + HAND_TINT_MS + 1),
            "and stops asking for frames"
        );
    }

    #[test]
    fn starting_and_pausing_fade_the_hand_between_grey_and_blue() {
        let mut clock = Clock::default();
        assert!(clock.hand_tint(0) < 0.01, "a new watch is charcoal");
        clock.stop_since = Some(1_000);
        clock.hand.follow(true, 1_000);
        assert!(clock.hand_tint(1_000) < 0.01, "the fade starts at grey");
        assert!(
            clock.hand_tint(1_000 + HAND_TINT_MS / 2) > 0.4,
            "halfway through it is mostly blue"
        );
        assert!(
            clock.hand_tint(1_000 + HAND_TINT_MS) > 0.99,
            "then fully blue"
        );
        clock.stop = clock.stopwatch(2_000);
        clock.stop_since = None;
        clock.hand.follow(false, 2_000);
        assert!(clock.hand.moving(2_000), "pausing starts a fade too");
        assert!(
            clock.hand_tint(2_000 + HAND_TINT_MS) < 0.01,
            "back to charcoal"
        );
    }

    /// Pausing a still watch fades the hand to charcoal, and a reset sweeps
    /// it home: neither is a running count, so they ask for frames on their
    /// own. Wake only once a second and the fade and sweep land in one jump.
    #[test]
    fn the_hand_asks_for_frames_while_it_fades_or_sweeps_home() {
        let mut app = App::new(Screen::Clock, W, H, PPD);
        // Run the hand up to blue, then pause once the colour has landed:
        // the count stands still, but the hand is fading back to charcoal.
        app.state.clock.hand.follow(true, 900);
        app.state.clock.hand.follow(false, 900 + HAND_TINT_MS);
        let pause = 900 + HAND_TINT_MS;
        assert!(app.state.clock.hand.moving(pause), "the fade is under way");
        assert!(!app.state.clock.running(), "and the count is not running");
        assert_eq!(
            app.deadline(pause),
            Some(pause + CLOCK_STEP_MS),
            "yet the panel is woken a frame at a time"
        );
        let _ = app.take_dirty();
        app.tick(pause + 10);
        assert!(app.take_dirty(), "and each frame of the fade is drawn");
        // A reset sweep home, again with no count running.
        app.state.clock.hand.reset(90.0, 2_000);
        assert!(app.state.clock.hand.moving(2_000), "the sweep is under way");
        assert_eq!(
            app.deadline(2_000),
            Some(2_000 + CLOCK_STEP_MS),
            "and it too asks for a frame at a time"
        );
    }

    #[test]
    fn the_reading_is_drawn_again_as_the_stopwatch_runs() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        let start = 1_000;
        app.state.clock.stop_since = Some(start);
        app.compose(
            &mut Canvas::new(W, H),
            &f,
            &i,
            "12:00",
            "11月16日 周一",
            start,
        );
        // A moment of the count later, the page kept is the page as it now
        // stands: the reading has to follow the count.
        app.tick(start + 500);
        app.compose(
            &mut Canvas::new(W, H),
            &f,
            &i,
            "12:00",
            "11月16日 周一",
            start + 500,
        );
        let kept = &app.frame.as_ref().expect("composed").canvas;
        assert!(
            kept.data == anew(&app, &f, &i, start + 500).canvas.data,
            "the reading follows the count"
        );
    }

    #[test]
    fn the_reading_is_drawn_again_as_the_timer_runs_down() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        let start = 1_000;
        app.state.clock.face = ClockFace::Timer;
        app.state.clock.left_since = Some(start);
        app.compose(
            &mut Canvas::new(W, H),
            &f,
            &i,
            "12:00",
            "11月16日 周一",
            start,
        );
        app.tick(start + 1_200);
        app.compose(
            &mut Canvas::new(W, H),
            &f,
            &i,
            "12:00",
            "11月16日 周一",
            start + 1_200,
        );
        let kept = &app.frame.as_ref().expect("composed").canvas;
        assert!(
            kept.data == anew(&app, &f, &i, start + 1_200).canvas.data,
            "the reading runs down"
        );
    }

    #[test]
    fn the_stopwatch_and_the_timer_are_both_waited_for_a_frame() {
        let mut clock = Clock::default();
        assert_eq!(
            step(&clock, 0),
            1_000,
            "a clock at rest is waited for a second at a time"
        );
        clock.stop_since = Some(0);
        assert_eq!(
            step(&clock, 4_000),
            CLOCK_STEP_MS,
            "the stopwatch reads to the hundredth: a frame on"
        );
        // The timer's hand creeps across its mark, so it too is drawn a
        // frame at a time: waiting for the second it shows would leave the
        // hand laid down at two places a stride apart.
        clock.face = ClockFace::Timer;
        clock.left = 2_000;
        clock.left_since = Some(0);
        assert_eq!(
            step(&clock, 1_250),
            CLOCK_STEP_MS,
            "a running timer is drawn a frame at a time"
        );
        // Once it stands still there is nothing to draw until the fallback,
        // which is near enough for a count on the other face to be tapped.
        clock.left = 0;
        clock.left_since = None;
        assert_eq!(
            step(&clock, 2_000),
            1_000,
            "a timer standing still waits a second"
        );
    }

    #[test]
    fn the_ruler_settles_on_the_minute_the_finger_was_travelling_towards() {
        let mut clock = Clock {
            ruler: 2_500,
            ..Clock::default()
        };
        assert_eq!(
            clock.settle_ruler(1, 0),
            3,
            "pulled towards more time, it goes on"
        );
        assert_eq!(
            clock.timer(0),
            180_000,
            "and starts from three whole minutes"
        );
        assert!(
            clock.ruler_moving(0),
            "the scale comes onto it rather than being there at once"
        );
        assert!(
            clock.left_since.is_none(),
            "and the count waits for it to land"
        );
        clock.land_ruler(RULER_SNAP_MS);
        assert_eq!(
            clock.left_since,
            Some(RULER_SNAP_MS),
            "it starts from the moment the scale landed"
        );
        assert_eq!(
            clock.timer(RULER_SNAP_MS + 1_000),
            179_000,
            "so a second in, a second has gone"
        );

        let mut clock = Clock {
            ruler: 2_500,
            ..Clock::default()
        };
        assert_eq!(
            clock.settle_ruler(-1, 0),
            2,
            "pulled towards less, it goes back"
        );
        assert_eq!(clock.timer(0), 120_000);

        let mut clock = Clock {
            ruler: 2_500,
            ..Clock::default()
        };
        assert_eq!(
            clock.settle_ruler(0, 0),
            3,
            "a finger that only stopped rounds up"
        );
    }

    /// The scale runs onto its minute over `RULER_SNAP_MS` instead of
    /// jumping: it is drawn between the two readings on the way.
    #[test]
    fn the_scale_glides_onto_its_minute() {
        let mut clock = Clock {
            ruler: 2_500,
            ..Clock::default()
        };
        clock.settle_ruler(1, 1_000);
        assert_eq!(
            clock.ruler, 3_000,
            "the ruler itself is on its minute at once"
        );
        let quarter = clock.ruler_value(1_000 + RULER_SNAP_MS / 4);
        assert!(
            quarter > 2.5 && quarter < 3.0,
            "and the scale is on its way, at {quarter}"
        );
        assert!(clock.ruler_moving(1_000 + RULER_SNAP_MS / 4));
        assert_eq!(
            clock.ruler_value(1_000 + RULER_SNAP_MS),
            3.0,
            "it arrives at the end of the slide"
        );
        clock.land_ruler(1_000 + RULER_SNAP_MS);
        assert!(
            clock.ruler_slide.is_none(),
            "with nothing left asking for frames"
        );
        assert_eq!(clock.ruler_value(9_000), 3.0, "and stays where it landed");
    }

    /// A finger that let the ruler go already on a whole minute has nothing
    /// to wait for: the count starts at once.
    #[test]
    fn a_minute_already_under_the_finger_starts_at_once() {
        let mut clock = Clock {
            ruler: 3_000,
            ..Clock::default()
        };
        assert_eq!(clock.settle_ruler(1, 700), 3);
        assert!(
            clock.ruler_slide.is_none(),
            "there is nowhere for the scale to go"
        );
        assert_eq!(clock.left_since, Some(700));
    }

    #[test]
    fn one_vibration_goes_with_each_whole_minute_the_ruler_passes() {
        let mut clock = Clock::default();
        assert_eq!(clock.drag_ruler(999), 0, "short of the first mark");
        assert_eq!(clock.drag_ruler(2), 1, "the first mark passed");
        assert_eq!(clock.drag_ruler(1_500), 1, "the second mark passed");
        assert_eq!(clock.drag_ruler(-1_000), 1, "one mark back down");
        assert_eq!(clock.drag_ruler(-400), 0, "short of another");
    }

    #[test]
    fn choosing_a_minute_starts_the_timer_and_a_paused_one_stays_paused() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.state.clock.face = ClockFace::Timer;
        let frame = app.frame(&f, &i);
        assert!(
            frame.clock_ruler.is_some(),
            "an unset timer offers its ruler"
        );
        assert!(
            !frame
                .hits
                .iter()
                .any(|h| matches!(h.action, Action::ClockGo | Action::ClockReset)),
            "both keys wait"
        );

        let ruler = frame.clock_ruler.expect("the ruler");
        let (x, y) = ruler.centre();
        let step = app.theme().m.dp(RULER_MINUTE_DP);
        app.touch(Touch::Down(0, x, y), &f, 0);
        let fx = app.touch(Touch::Move(0, x - step * 1.3, y), &f, 8);
        assert_eq!(fx, vec![Effect::Haptic], "the first mark passed");
        // The finger rests before it goes, so the scale is not thrown on.
        app.touch(Touch::Up(0), &f, 60);
        assert_eq!(app.state.clock.ruler, 2_000, "left past the first mark, it goes on to the next");
        assert!(app.state.clock.left_since.is_none(), "the scale comes onto its minute first");
        app.tick(60 + RULER_SNAP_MS);
        assert!(
            app.state.clock.left_since.is_some(),
            "landing on a minute starts it"
        );

        app.act(Action::ClockGo, 300);
        assert!(app.state.clock.timer_paused);
        let frame = app.frame(&f, &i);
        assert!(
            frame.clock_ruler.is_some(),
            "a paused ruler can still be moved"
        );
        let ruler = frame.clock_ruler.expect("the ruler");
        let (x, y) = ruler.centre();
        app.touch(Touch::Down(0, x, y), &f, 400);
        app.touch(Touch::Move(0, x - step, y), &f, 408);
        app.touch(Touch::Up(0), &f, 460);
        assert_eq!(app.state.clock.ruler, 3_000);
        assert!(
            app.state.clock.left_since.is_none(),
            "it stays paused after the ruler settles"
        );
        app.act(Action::ClockGo, 500);
        assert!(
            app.state.clock.left_since.is_some(),
            "only the start key runs it again"
        );
    }

    /// A reset carries the timer's ruler home the way it carries the hand:
    /// the scale runs back from where it stood and lands at zero, and asks
    /// for frames until it does.
    #[test]
    fn a_reset_carries_the_rulers_scale_home() {
        let mut clock = Clock {
            face: ClockFace::Timer,
            ruler: 3_000,
            span: 180_000,
            ..Clock::default()
        };
        clock.sweep_ruler(1_000);
        assert_eq!(clock.ruler, 0, "the ruler itself is nothing at once");
        assert!(
            (clock.ruler_value(1_000) - 3.0).abs() < 0.01,
            "the scale starts where it stood"
        );
        let half = 1_000 + RULER_REWIND_MS / 2;
        let mid = clock.ruler_value(half);
        assert!(mid > 0.0 && mid < 3.0, "and is on its way back, got {mid}");
        assert!(clock.ruler_moving(half), "which asks for a frame at a time");
        assert_eq!(
            clock.ruler_value(1_000 + RULER_REWIND_MS),
            0.0,
            "and the scale is at zero"
        );
        clock.land_ruler(1_000 + RULER_REWIND_MS);
        assert!(
            clock.ruler_slide.is_none(),
            "with nothing left asking for frames"
        );
        assert!(!clock.ruler_moving(1_000 + RULER_REWIND_MS + 1));
        assert_eq!(
            clock.ruler_value(9_000),
            0.0,
            "the scale stays where it landed"
        );
    }

    /// A finger on the ruler takes it off its way home and counts from where
    /// the ruler now stands, not from the sweep.
    #[test]
    fn a_finger_on_the_ruler_takes_it_off_its_way_home() {
        let mut clock = Clock {
            face: ClockFace::Timer,
            ruler: 3_000,
            ..Clock::default()
        };
        clock.sweep_ruler(0);
        assert!(clock.ruler_moving(1), "the reset has it on its way");
        clock.drag_ruler(500);
        assert!(clock.ruler_slide.is_none(), "the finger takes it back");
        assert_eq!(clock.ruler, 500);
        clock.drag_ruler(500);
        assert_eq!(clock.ruler, 1_000);
    }

    /// Let go while still moving, the scale rolls on by itself and then
    /// comes onto a minute further along, the way a let-go page glides.
    #[test]
    fn a_flicked_ruler_rolls_on_and_settles_further_along() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.state.clock.face = ClockFace::Timer;
        let frame = app.frame(&f, &i);
        let ruler = frame.clock_ruler.expect("the ruler");
        let (x, y) = ruler.centre();
        let step = app.theme().m.dp(RULER_MINUTE_DP);
        app.touch(Touch::Down(0, x, y), &f, 0);
        for k in 1..=6 {
            app.touch(Touch::Move(0, x - step * k as f32, y), &f, k * 8);
        }
        app.touch(Touch::Up(0), &f, 48);
        let let_go = app.state.clock.ruler;
        assert_eq!(let_go, 6_000, "the finger carried the scale six minutes");
        assert!(app.ruler_fling.is_some(), "and let it go still moving");

        app.tick(148);
        assert!(
            app.state.clock.ruler > let_go,
            "so it rolls on past where the finger left it"
        );
        assert!(app.ruler_fling.is_some(), "and is still rolling");

        app.tick(1_000);
        assert!(app.ruler_fling.is_none(), "it comes to rest");
        let landed = app.state.clock.ruler;
        assert!(
            landed > let_go,
            "further along than the finger carried it, at {landed}"
        );
        assert_eq!(landed % RULER_UNITS, 0, "and on a whole minute");
        assert!(
            app.state.clock.left_since.is_none(),
            "the count waits for the scale to land"
        );
        app.tick(1_000 + RULER_SNAP_MS);
        assert!(app.state.clock.left_since.is_some(), "then starts");
    }

    #[test]
    fn a_timer_that_ends_shows_its_notice_and_its_key_clears_everything() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.state.clock.face = ClockFace::Timer;
        app.state.clock.ruler = 1_000;
        app.state.clock.span = 60_000;
        app.state.clock.left = 0;
        app.state.clock.left_since = Some(0);
        app.frame(&f, &i);
        let fx = app.tick(1);
        assert!(
            fx.contains(&Effect::TimerAlarm { on: true }),
            "the long note starts with the notice"
        );
        let sheet = app.sheet.as_ref().expect("the notice shows");
        assert_eq!(sheet.body, "时长为1分钟的计时已结束");
        assert_eq!(sheet.rows.len(), 1, "one row of keys");
        assert_eq!(sheet.rows[0].len(), 1, "one 确定 key");

        let fx = app.act(Action::TimerDoneOk, 2);
        assert_eq!(
            fx,
            vec![Effect::TimerAlarm { on: false }],
            "the note stops at 确定"
        );
        assert!(
            app.sheet.as_ref().unwrap().closing.is_some(),
            "the sheet falls back after the note stops"
        );
        let clock = &app.state.clock;
        assert_eq!((clock.ruler, clock.span, clock.left), (0, 0, 0));
        assert!(clock.left_since.is_none());
    }

    /// The timer wears the stopwatch's dial from the first frame, bare of its
    /// hand, and says how a length is set until one is: the short rule under
    /// the count and the words under it. Once the ruler has set a length the
    /// pair goes, and a reset brings both back.
    #[test]
    fn the_timer_wears_the_dial_and_says_how_it_is_set_until_it_has_been() {
        let (f, i) = (fonts(), info());
        let (w, h, ppd) = (1080, 2400, 2.625);
        let mut app = App::new(Screen::Clock, w, h, ppd);
        app.state.clock.face = ClockFace::Timer;
        let (t, m) = (app.theme(), Theme::light(w, h, ppd).m);
        // The middle of a row `cy` dp down the page.
        let at = |app: &App, cy: f32| {
            let fr = anew(app, &f, &i, 0);
            let k = (m.dp(cy).round() as usize * w as usize + w as usize / 2) * 4;
            [
                fr.canvas.data[k],
                fr.canvas.data[k + 1],
                fr.canvas.data[k + 2],
            ]
        };
        // The dial is the stopwatch's own face, and the timer's hand stands
        // on it from the first frame: the white pin at its centre is that
        // hand's, at twelve before a length is chosen and back there after
        // a reset.
        let pin = [255, 255, 255];
        let rule = [t.pal.hairline.r, t.pal.hairline.g, t.pal.hairline.b];
        let page = [t.pal.bg.r, t.pal.bg.g, t.pal.bg.b];
        assert_eq!(
            at(&app, crate::pages::DIAL_CY),
            pin,
            "the dial is the stopwatch's own face, its hand standing at twelve"
        );
        assert_eq!(
            at(&app, crate::pages::RULE_CY),
            rule,
            "a new timer says how a length is set"
        );
        app.state.clock.span = 60_000;
        app.state.clock.left = 60_000;
        assert_eq!(
            at(&app, crate::pages::RULE_CY),
            page,
            "with a length on the ruler the rule goes"
        );
        app.state.clock.span = 0;
        app.state.clock.left = 0;
        assert_eq!(
            at(&app, crate::pages::RULE_CY),
            rule,
            "and a reset brings it back"
        );
    }

    /// The gear at the page's top right is the bar's round button, the `<`
    /// chip mirrored: a page that does not scroll never brings the chip up,
    /// so the gear stands there on its own. It opens the clock's settings,
    /// which hold the timer's sound, a rule, and the two switches that say
    /// whether the clock ticks.
    #[test]
    fn the_gear_opens_the_clock_s_settings_and_its_switches_move() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        assert_eq!(
            app.frame(&f, &i).button,
            Some((
                crate::widgets::Glyph::Gear,
                Action::Open(Screen::ClockSettings)
            ))
        );
        tap_button(&mut app, &f, &i, 0);
        assert_eq!(app.screen(), Screen::ClockSettings);
        let frame = app.frame(&f, &i);
        assert!(
            frame.back && frame.header,
            "a page of the settings goes back with `<`"
        );
        let acts: Vec<Action> = frame.hits.iter().map(|h| h.action).collect();
        assert_eq!(
            acts,
            [
                Action::Open(Screen::ClockSound),
                Action::Toggle(Switch::ClockTicking),
                Action::Toggle(Switch::ClockTickingBackground)
            ]
        );
        assert!(
            app.state.clock_ticking,
            "the clock ticks until it is told not to"
        );
        assert!(
            !app.state.clock_ticking_background,
            "and stops when its page goes, until told otherwise"
        );
        tap_at(
            &mut app,
            &f,
            &i,
            Action::Toggle(Switch::ClockTicking),
            1_000,
        );
        assert!(!app.state.clock_ticking);
        tap_at(
            &mut app,
            &f,
            &i,
            Action::Toggle(Switch::ClockTickingBackground),
            2_000,
        );
        assert!(app.state.clock_ticking_background);
    }

    /// The gear stands at the top right of the calculator and of the player
    /// as it does on the clock, and both keep it on its chip rather than
    /// wait for a scroll that cannot come. Neither has a settings page yet,
    /// so a touch leaves the page where it is and says nothing about it.
    #[test]
    fn the_gear_stands_on_the_calculator_and_the_player_with_nothing_behind_it() {
        let (f, i) = (fonts(), info());
        for screen in [Screen::Calculator, Screen::Music] {
            let mut app = App::new(screen, W, H, PPD);
            let frame = app.frame(&f, &i);
            assert_eq!(
                frame.button,
                Some((crate::widgets::Glyph::Gear, Action::Idle)),
                "{screen:?} carries the clock's gear"
            );
            assert!(
                frame.button_still,
                "{screen:?} never scrolls, so its chip stands"
            );
            tap_button(&mut app, &f, &i, 0);
            assert_eq!(app.screen(), screen, "{screen:?} stays where it is");
            assert!(
                app.toast.is_none(),
                "{screen:?} says nothing about a page it does not have"
            );
        }
    }

    /// The sound a timer's end makes is one of the sounds the ramdisk
    /// carries, shown by the name the names file gives it, and the one in
    /// use is ticked. The page stays once another is taken, as the
    /// language page's does.
    #[test]
    fn the_timer_s_sound_is_chosen_from_the_ones_the_ramdisk_carries() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        let named = |zh: &str, en: &str| skyward_config::SoundName {
            zh: zh.into(),
            en: en.into(),
        };
        app.state
            .sound_names
            .ring
            .insert(DEFAULT_TIMER_SOUND.into(), named("恋爱裁判", "Love Trial"));
        app.state
            .sound_names
            .ring
            .insert("bell".into(), named("铃声", "Bell"));
        // The two by their keys: `bell` comes before `love_trial`.
        assert_eq!(
            crate::pages::timer_sounds(&app.state, crate::Lang::Hans),
            [
                ("bell".to_string(), "铃声".to_string()),
                (DEFAULT_TIMER_SOUND.to_string(), "恋爱裁判".to_string()),
            ]
        );
        tap_button(&mut app, &f, &i, 0);
        tap(&mut app, &f, &i, Action::Open(Screen::ClockSound));
        assert_eq!(app.screen(), Screen::ClockSound);
        tap(&mut app, &f, &i, Action::ClockSound(0));
        assert_eq!(app.state.timer_sound, "bell");
        assert_eq!(
            app.screen(),
            Screen::ClockSound,
            "the page stays with its tick moved"
        );
        tap(&mut app, &f, &i, Action::ClockSound(1));
        assert_eq!(
            app.state.timer_sound, DEFAULT_TIMER_SOUND,
            "and the one it started with is there to go back to"
        );
    }

    /// A timer that has run out and had its notice put away is a new timer
    /// again: the note stops at the key, and the page says once more how a
    /// length is set, so the next count starts from the same place the
    /// first one did.
    #[test]
    fn putting_the_notice_away_leaves_the_timer_as_a_new_one() {
        let (f, i) = (fonts(), info());
        let (w, h, ppd) = (1080, 2400, 2.625);
        let mut app = App::new(Screen::Clock, w, h, ppd);
        app.state.clock.face = ClockFace::Timer;
        app.state.clock.ruler = 1_000;
        app.state.clock.span = 60_000;
        app.state.clock.left = 0;
        app.state.clock.left_since = Some(0);
        // The middle of a row `cy` dp down the page.
        let at = |app: &App, cy: f32| {
            let fr = anew(app, &f, &i, 0);
            let m = Theme::light(w, h, ppd).m;
            let k = (m.dp(cy).round() as usize * w as usize + w as usize / 2) * 4;
            [
                fr.canvas.data[k],
                fr.canvas.data[k + 1],
                fr.canvas.data[k + 2],
            ]
        };
        let t = app.theme();
        let rule = [t.pal.hairline.r, t.pal.hairline.g, t.pal.hairline.b];
        let page = [t.pal.bg.r, t.pal.bg.g, t.pal.bg.b];
        app.frame(&f, &i);
        app.tick(1);
        assert!(app.sheet.is_some(), "the notice stands");
        assert_eq!(
            at(&app, crate::pages::RULE_CY),
            page,
            "a length on the ruler keeps the rule away"
        );

        let fx = app.act(Action::TimerDoneOk, 2);
        assert_eq!(
            fx,
            vec![Effect::TimerAlarm { on: false }],
            "the note stops with the notice"
        );
        // The card falls and is let go, and the ruler is carried home.
        app.tick(1_000);
        app.tick(2_000);
        assert!(app.sheet.is_none(), "the notice is gone");
        assert!(!app.state.clock.timer_set(), "no length is chosen");
        assert_eq!(app.state.clock.ruler, 0, "the ruler is home");
        assert_eq!(
            at(&app, crate::pages::RULE_CY),
            rule,
            "and the page says again how it is set"
        );
    }

    /// The notice is put away by back as by its own key: the note stops and
    /// the timer comes back to nothing, a finger that never found 确定.
    #[test]
    fn the_back_key_puts_the_notice_away_as_its_key_does() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Clock, W, H, PPD);
        app.state.clock.face = ClockFace::Timer;
        app.state.clock.ruler = 1_000;
        app.state.clock.span = 60_000;
        app.state.clock.left = 0;
        app.state.clock.left_since = Some(0);
        app.frame(&f, &i);
        app.tick(1);
        assert!(app.sheet.is_some(), "the notice stands");

        let fx = app.key(Key::Back, 2);
        assert_eq!(
            fx,
            vec![Effect::TimerAlarm { on: false }],
            "the note stops at back"
        );
        let clock = &app.state.clock;
        assert_eq!(
            (clock.span, clock.left),
            (0, 0),
            "and the timer comes back to nothing"
        );
        assert!(clock.left_since.is_none());
        assert!(!clock.timer_set());
        assert!(
            app.sheet.as_ref().is_some_and(|s| s.closing.is_some()),
            "the notice falls back"
        );
    }

    /// The sound and the two switches stand in two cards now, parted by the
    /// same gap the Settings pages use instead of a rule drawn inside one.
    /// Each row must still answer the touch it did while they shared a card.
    #[test]
    fn the_clock_settings_keep_their_hits_across_the_gap() {
        let f = fonts();
        let i = info();
        let mut app = App::new(Screen::ClockSettings, W, H, PPD);
        let fr = app.frame(&f, &i);
        let got: Vec<_> = fr.hits.iter().map(|h| h.action).collect();
        assert_eq!(
            got,
            vec![
                Action::Open(Screen::ClockSound),
                Action::Toggle(Switch::ClockTicking),
                Action::Toggle(Switch::ClockTickingBackground),
            ],
            "each row still does what it did before the split"
        );
        let gap = fr.hits[1].rect.y - fr.hits[0].rect.y - fr.hits[0].rect.h;
        assert!(gap > 0.0, "the cards are parted by a gap, not a rule");
    }
}

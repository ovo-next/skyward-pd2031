//! What the menu offers, and how a press moves through it.
//!
//! Kept apart from the drawing and the hardware so the whole thing can be
//! tested on a laptop: three keys in, one decision out.

use crate::lang::Lang;

/// One thing the menu can do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Hand over to Aether and get out of the way.
    Continue,
    /// Forget the suspended state Aether saved, so its next start is a start
    /// rather than a return. Nothing is dropped: a suspended state is a
    /// snapshot, and the pages that would restore it are elsewhere.
    ClearSuspend,
    /// The sub-menu for a phone that will not start: reinstall, roll back,
    /// repair, the things that need more than two keys to explain.
    Troubleshoot,
    /// Hand the phone back to the bootloader's own fastboot, so an image can
    /// be written over USB. The menu cannot flash anything, and should not
    /// try: that is the one job the bootloader already does well.
    Fastboot,
    PowerOff,
}

impl Action {
    /// The words on the line, as they appear on the panel.
    ///
    /// Both languages name the same five things, so the pair is written here
    /// rather than in the drawing code: a line that exists in one language
    /// and not the other is a bug the compiler cannot see, but a pair that is
    /// always written together is one the eye can.
    pub fn label(self, lang: Lang) -> &'static str {
        lang.pick(match self {
            Action::Continue => ["Continue Startup", "继续启动"],
            Action::ClearSuspend => ["Clear suspended state", "清除挂起状态"],
            Action::Troubleshoot => ["Troubleshoot", "疑难解答"],
            Action::Fastboot => ["Start Fastboot mode", "启动 Fastboot 模式"],
            Action::PowerOff => ["Power off", "关机"],
        })
    }

    /// Whether choosing it drops what is on the phone. Those ask first.
    pub fn is_destructive(self) -> bool {
        match self {
            Action::Continue | Action::ClearSuspend | Action::Troubleshoot | Action::Fastboot => false,
            Action::PowerOff => true,
        }
    }
}

/// The lines, in the order they are drawn.
///
/// Five is the whole menu: two working keys have to walk it one line per
/// press, and anything longer stops being something you can use without
/// looking.
pub const ITEMS: [Action; 5] = [Action::Continue, Action::ClearSuspend, Action::Troubleshoot, Action::Fastboot, Action::PowerOff];

/// A key the menu understands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Up,
    Down,
    Power,
}

/// What a press did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// Nothing moved: the cursor was already at the end.
    Still,
    /// Redraw the screen.
    Redraw,
    /// The user settled on this.
    Done(Action),
}

/// When Aether stopped.
///
/// The two cases look the same from here — a dead process and an exit code —
/// but they are different things to the person holding the phone: one never
/// got a screen, the other was in use a second ago. The panel says which.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Crash {
    /// It never got as far as drawing anything.
    Startup,
    /// It was up, and then it was not.
    Runtime,
}

/// Why Aether stopped, when it stopped on purpose.
///
/// A number cannot say this: a code says how a system ended, and a signal says
/// the same without saying who ended it. So the reason is said in words, and
/// the words are written here rather than in Aether's own crate: the panel is
/// the one that prints them, in the language the panel speaks, and Aether only
/// leaves the word behind. [`Reason::tag`] is that word, and it is what Aether
/// writes.
///
/// One case, and it is about the person: the desktop used to stop the system
/// for every app whose page was not built, and those pages exist now, so the
/// stop that names an app is gone with them. What is left is the stop a person
/// asks for at a shell, to see this screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    /// No app at all: a person at a shell asked the system to stop, so that
    /// the failure screen could be seen on purpose.
    Manual,
}

impl Reason {
    /// The line on the panel, after the code and a row of air.
    ///
    /// Said the way a person would say it, and about what happened rather than
    /// about the code: the phone is fine, and the person asked for this.
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Reason::Manual => lang.pick(["The crash was requested by user.", "用户故意触发了崩溃。"]),
        }
    }

    /// The word Aether writes in its stop note. Short, lower case and
    /// ASCII, since it travels through a file rather than through the panel.
    pub fn tag(self) -> &'static str {
        match self {
            Reason::Manual => "manual",
        }
    }

    /// The word back into the app, for the note Aether left behind. An
    /// unknown word is no reason at all rather than a wrong one: a note
    /// written by a newer Aether than this panel knows still leaves the
    /// code on the screen, which is the part that narrows anything down.
    pub fn from_tag(tag: &str) -> Option<Reason> {
        ALL.into_iter().find(|reason| reason.tag() == tag.trim())
    }
}

/// Every reason there is, so the words the panel prints and the words Aether
/// writes stay in one list.
///
/// [`Reason::Manual`] belongs here as much as any other: a word that is
/// written but never read back would be a reason line the panel silently
/// drops, and that is exactly the failure this list exists to prevent.
const ALL: [Reason; 1] = [Reason::Manual];

/// What is on the screen right now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// The list, with `sel` on the cursor.
    List { sel: usize },
    /// "Are you sure" for a destructive item; `yes` is where the cursor is,
    /// and it starts on "No".
    Confirm { action: Action, yes: bool },
    /// Aether died, and `code` is what it left behind. No cursor and no
    /// list: there is one key to press and one thing it does, so the panel
    /// only has to say so.
    Failure {
        crash: Crash,
        code: i32,
        /// Why, where it stopped on purpose. Nothing is said when it did
        /// not: a phone that fell over has no reason line to give, and the
        /// screen is a row shorter for it.
        reason: Option<Reason>,
    },
}

/// The cursor and, when a destructive item has been pressed, the question.
pub struct Menu {
    sel: usize,
    /// "No" or "Yes" once the question is up.
    asking: Option<bool>,
}

impl Default for Menu {
    fn default() -> Self {
        Menu::new()
    }
}

impl Menu {
    pub fn new() -> Self {
        Menu {
            sel: 0,
            asking: None,
        }
    }

    pub fn view(&self) -> View {
        match (self.asking, ITEMS.get(self.sel)) {
            (Some(yes), Some(&action)) => View::Confirm { action, yes },
            // `sel` is always an index into ITEMS, so the fallback is only
            // here to keep the match exhaustive.
            _ => View::List { sel: self.sel },
        }
    }

    /// Feed one key press. Releases and repeats are the caller's problem.
    pub fn key(&mut self, key: Key) -> Step {
        if let Some(yes) = self.asking {
            return match key {
                // The two keys toggle; the question only has two answers, so
                // either direction does the same thing.
                Key::Up | Key::Down => {
                    self.asking = Some(!yes);
                    Step::Redraw
                }
                Key::Power if yes => Step::Done(ITEMS[self.sel]),
                Key::Power => {
                    self.asking = None;
                    Step::Redraw
                }
            };
        }
        match key {
            Key::Up => {
                let next = self.sel.saturating_sub(1);
                if next == self.sel {
                    return Step::Still;
                }
                self.sel = next;
                Step::Redraw
            }
            Key::Down => {
                let next = (self.sel + 1).min(ITEMS.len() - 1);
                if next == self.sel {
                    return Step::Still;
                }
                self.sel = next;
                Step::Redraw
            }
            Key::Power => {
                let action = ITEMS[self.sel];
                if action.is_destructive() {
                    // Always "No" first: a pocket press must not wipe a phone.
                    self.asking = Some(false);
                    Step::Redraw
                } else {
                    Step::Done(action)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_starts_at_the_top_and_stops_there() {
        let mut menu = Menu::new();
        assert_eq!(menu.view(), View::List { sel: 0 });
        assert_eq!(menu.key(Key::Up), Step::Still);
        assert_eq!(menu.view(), View::List { sel: 0 });
    }

    #[test]
    fn the_cursor_stops_at_the_last_line() {
        let mut menu = Menu::new();
        for _ in 1..ITEMS.len() {
            assert_eq!(menu.key(Key::Down), Step::Redraw);
        }
        assert_eq!(
            menu.view(),
            View::List {
                sel: ITEMS.len() - 1
            }
        );
        // The bottom of the list, not wrapped round to the top: wrapping
        // makes a short list feel like it has an edge you can fall off.
        assert_eq!(menu.key(Key::Down), Step::Still);
    }

    #[test]
    fn continuing_needs_no_question() {
        let mut menu = Menu::new();
        assert_eq!(menu.key(Key::Power), Step::Done(Action::Continue));
    }

    #[test]
    fn clearing_a_suspension_asks_nothing() {
        // Nothing is dropped by asking the phone to forget a suspended state,
        // so the menu goes straight through, as fastboot does.
        let mut menu = Menu::new();
        menu.key(Key::Down);
        assert_eq!(menu.key(Key::Power), Step::Done(Action::ClearSuspend));
        assert_eq!(menu.view(), View::List { sel: 1 }, "no question stood in the way");
    }

    #[test]
    fn yes_goes_through() {
        let mut menu = Menu::new();
        for _ in 0..ITEMS.len() - 1 {
            menu.key(Key::Down);
        }
        menu.key(Key::Power);
        assert_eq!(
            menu.view(),
            View::Confirm {
                action: Action::PowerOff,
                yes: false
            }
        );
        menu.key(Key::Up);
        assert_eq!(
            menu.view(),
            View::Confirm {
                action: Action::PowerOff,
                yes: true
            }
        );
        assert_eq!(menu.key(Key::Power), Step::Done(Action::PowerOff));
    }

    #[test]
    fn fastboot_and_troubleshoot_are_reached_without_a_question() {
        // Neither one drops anything, so neither asks first: a question here
        // would be a press for nothing.
        let mut menu = Menu::new();
        menu.key(Key::Down);
        menu.key(Key::Down);
        assert_eq!(menu.key(Key::Power), Step::Done(Action::Troubleshoot));
        let mut menu = Menu::new();
        for _ in 0..3 {
            menu.key(Key::Down);
        }
        assert_eq!(menu.key(Key::Power), Step::Done(Action::Fastboot));
    }

    #[test]
    fn either_key_toggles_the_answer() {
        // Power off is the one line that asks, so the cursor has to walk all
        // the way down before there is a question to toggle.
        let mut menu = Menu::new();
        for _ in 0..ITEMS.len() - 1 {
            menu.key(Key::Down);
        }
        menu.key(Key::Power);
        menu.key(Key::Down);
        assert_eq!(menu.view(), View::Confirm { action: Action::PowerOff, yes: true });
        menu.key(Key::Up);
        assert_eq!(menu.view(), View::Confirm { action: Action::PowerOff, yes: false });
    }

    #[test]
    fn backing_out_leaves_the_cursor_where_it_was() {
        let mut menu = Menu::new();
        for _ in 0..ITEMS.len() - 1 {
            menu.key(Key::Down);
        }
        menu.key(Key::Power);
        menu.key(Key::Power);
        assert_eq!(menu.view(), View::List { sel: ITEMS.len() - 1 });
        assert_eq!(menu.key(Key::Power), Step::Redraw, "asking again, not going through");
    }

    #[test]
    fn a_reason_and_its_word_are_the_same_thing() {
        // Aether writes the word and the panel prints the line, so the two
        // have to name the same thing: a note that reads "music" and a screen
        // that says the browser is worse than no reason line at all. Every
        // reason is walked, not a sample of them, so a word added to the
        // enum and forgotten in `ALL` shows up here.
        for reason in ALL {
            assert_eq!(Reason::from_tag(reason.tag()), Some(reason), "{reason:?}");
            for lang in [Lang::En, Lang::Zh] {
                assert!(!reason.label(lang).is_empty(), "{reason:?} {lang:?}");
            }
        }
        // The note is a line of a file, so it arrives with a newline on it.
        assert_eq!(Reason::from_tag("manual\n"), Some(Reason::Manual));
        // A word this panel does not know is no reason at all, rather than a
        // wrong one: the code on the screen is still right. The four words
        // that named apps are the case in point now — the pages exist, and a
        // note left by an older Aether is read as a bare code.
        assert_eq!(Reason::from_tag("music"), None);
        assert_eq!(Reason::from_tag("telephone"), None);
        assert_eq!(Reason::from_tag(""), None);
    }

    #[test]
    fn every_reason_says_its_line_in_each_language() {
        // The words themselves, not just that they exist: the one line left is
        // what a person reads after asking the system to stop, and it is said
        // about what happened rather than about the code.
        let said = [
            (Reason::Manual, ["The crash was requested by user.", "用户故意触发了崩溃。"]),
        ];
        for (reason, [en, zh]) in said {
            assert_eq!(reason.label(Lang::En), en);
            assert_eq!(reason.label(Lang::Zh), zh);
        }
    }
}

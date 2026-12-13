//! The home page's arrangement: which of its entries are shown, in what
//! order and under which headings, kept in
//! `/metadata/skyward/rechome.json`.
//!
//! Only the places are kept: which entry, in which group, in what order.
//! How an entry is drawn and what a touch on it does stay in the code, so a
//! change of look needs no change of file. Groups carry no names: one the
//! page makes is known by its number alone, and draws under no heading.
//! The page's own title is kept here as well, so the name a phone is given
//! reads in the same file as the order of what it shows — and with it
//! whether the desktop's icon answers to that name too.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The shape this version writes; one it does not know is read as the page
/// started with.
pub const VERSION: u32 = 1;

/// The group the entries put on the page on their own are kept under, drawn
/// without a card around them.
pub const SOLO: &str = "solo";
/// The group an entry the file does not place is kept under: one a later
/// version added, or one whose group was taken away.
pub const OTHER: &str = "other";

/// What the file holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rechome {
    pub version: u32,
    /// The page's title; empty stands for the one the recovery starts with.
    pub title: String,
    /// Whether the title is the name the desktop calls the recovery's icon
    /// by too. On from the start: a phone named here is named everywhere,
    /// and the switch is there for the phone that wants the two apart.
    pub title_on_desktop: bool,
    pub groups: Vec<Group>,
}

/// One group of entries, drawn as one card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    /// [`SOLO`] and [`OTHER`] for the groups the code keeps; `g1`, `g2` and
    /// so on for one the page made. A group is known by this alone: the page
    /// gives none of them a heading.
    pub id: String,
    pub items: Vec<Item>,
}

/// One entry's place: the name the code knows it by, and whether it is left
/// out of the page without being taken from its place.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub hidden: bool,
}

/// The name `id` is kept under, where the code still knows it.
pub fn known_id(id: &str) -> Option<&'static str> {
    HOME_ENTRIES
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.id)
}

/// Whether the code keeps the group `id` itself: one of the two it holds,
/// or one the entries stand in until the page is arranged otherwise. Any
/// other id was made on the arranging page, and carries a number of its own.
pub fn is_fixed(id: &str) -> bool {
    id == SOLO || id == OTHER || HOME_ENTRIES.iter().any(|entry| entry.group == id)
}

/// One entry the code knows: the name its place is kept under, and the
/// group it stands in until the page is arranged otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: &'static str,
    pub group: &'static str,
}

/// The entries the home page carries, by the name each is kept under, and
/// the group it stands in until the page is arranged otherwise. A new entry
/// the code adds goes here and in [`Rechome::merged`]'s reach at once.
pub const HOME_ENTRIES: [Entry; 13] = [
    Entry {
        id: "wlan",
        group: "link",
    },
    Entry {
        id: "systems",
        group: "link",
    },
    Entry {
        id: "install",
        group: "tools",
    },
    Entry {
        id: "backup",
        group: "tools",
    },
    Entry {
        id: "restore",
        group: "tools",
    },
    Entry {
        id: "mount",
        group: "tools",
    },
    Entry {
        id: "decrypt",
        group: "tools",
    },
    Entry {
        id: "wipe",
        group: "system",
    },
    Entry {
        id: "apps",
        group: "system",
    },
    Entry {
        id: "plugins",
        group: "system",
    },
    Entry {
        id: "advanced",
        group: "system",
    },
    Entry {
        id: "settings",
        group: "system",
    },
    Entry {
        id: "reboot",
        group: "system",
    },
];

impl Default for Rechome {
    fn default() -> Self {
        Rechome { version: VERSION, title: String::new(), title_on_desktop: true, groups: Vec::new() }
    }
}

impl Rechome {
    /// Read an arrangement as [`Rechome::text`] writes it.
    pub fn read(text: &str) -> Result<Rechome> {
        serde_json::from_str(text).context("read the home page's arrangement")
    }

    /// The arrangement as its file holds it.
    pub fn text(&self) -> String {
        serde_json::to_string_pretty(self).expect("an arrangement always makes JSON") + "\n"
    }

    /// Whether the file was written in a shape this version knows.
    pub fn known(&self) -> bool {
        self.version == VERSION
    }

    /// The page as it starts: every entry the code knows, in the groups it
    /// gives them, and the two groups the page keeps.
    pub fn of(entries: &[Entry]) -> Rechome {
        let mut out = Rechome::default();
        for entry in entries {
            out.place(entry.id, entry.group);
        }
        out.ensure_fixed();
        out
    }

    /// Put `id` at the end of the group `group`, making that group where it
    /// is not there yet.
    pub fn place(&mut self, id: &str, group: &str) {
        let at = match self.groups.iter().position(|g| g.id == group) {
            Some(at) => at,
            None => {
                self.groups.push(Group {
                    id: group.to_string(),
                    ..Group::default()
                });
                self.groups.len() - 1
            }
        };
        self.groups[at].items.push(Item {
            id: id.to_string(),
            hidden: false,
        });
    }

    /// Keep the two groups the code owns, at the end where they are not
    /// there.
    pub fn ensure_fixed(&mut self) {
        for id in [SOLO, OTHER] {
            if !self.groups.iter().any(|g| g.id == id) {
                self.groups.push(Group {
                    id: id.to_string(),
                    ..Group::default()
                });
            }
        }
    }

    /// Take in the entries the code knows now: one the file does not place
    /// goes to [`OTHER`], so a page arranged before an entry was added
    /// still shows it. Entries the file names but the code does not are
    /// left where they are, to be drawn again if a later version brings
    /// them back.
    pub fn merged(&mut self, entries: &[Entry]) {
        self.ensure_fixed();
        for entry in entries {
            let placed = self
                .groups
                .iter()
                .any(|g| g.items.iter().any(|i| i.id == entry.id));
            if !placed {
                self.place(entry.id, OTHER);
            }
        }
    }

    /// The id the group made next is given, one past the highest `gN` there
    /// is. It is the whole of a made group's identity.
    pub fn next_group(&self) -> String {
        let highest = self
            .groups
            .iter()
            .filter_map(|g| g.id.strip_prefix('g').and_then(|n| n.parse::<u32>().ok()))
            .max()
            .unwrap_or(0);
        format!("g{}", highest + 1)
    }

    /// Add an empty group for the page to fill.
    pub fn new_group(&mut self) -> String {
        let id = self.next_group();
        self.groups.push(Group {
            id: id.clone(),
            ..Group::default()
        });
        id
    }

    /// The group `id` stands in.
    pub fn group_of(&self, id: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.items.iter().any(|i| i.id == id))
    }

    /// Leave `id` out of the page without taking it from its place, so the
    /// page's add list can put it back and a later version still finds it.
    pub fn hide(&mut self, id: &str) -> bool {
        for group in &mut self.groups {
            if let Some(item) = group.items.iter_mut().find(|i| i.id == id) {
                item.hidden = true;
                return true;
            }
        }
        false
    }

    /// Show `id` again where it stands.
    pub fn show(&mut self, id: &str) -> bool {
        for group in &mut self.groups {
            if let Some(item) = group.items.iter_mut().find(|i| i.id == id) {
                item.hidden = false;
                return true;
            }
        }
        false
    }

    /// Move `id` into the group at `to`, before the entry at `before` or at
    /// the group's end where that is none.
    pub fn move_to(&mut self, id: &str, to: usize, before: Option<usize>) {
        let Some(from) = self.group_of(id) else {
            return;
        };
        let Some(at) = self.groups[from].items.iter().position(|i| i.id == id) else {
            return;
        };
        if from == to {
            let item = self.groups[from].items.remove(at);
            // The place asked for is counted in the list the entry still
            // stood in, so a move down within the group is one short by the
            // time it has left it.
            let before = before.map(|b| if b > at { b - 1 } else { b });
            let at = before
                .unwrap_or(self.groups[to].items.len())
                .min(self.groups[to].items.len());
            self.groups[to].items.insert(at, item);
            return;
        }
        let item = self.groups[from].items.remove(at);
        let at = before
            .unwrap_or(self.groups[to].items.len())
            .min(self.groups[to].items.len());
        self.groups[to].items.insert(at, item);
    }

    /// Whether the group at `at` may be taken away. The two groups the code
    /// writes for itself stay — the page does not show them as groups of
    /// their own — and so does the last group the page has left, since the
    /// page needs one to stand its entries in. Everything else goes once it
    /// stands empty, whether the page made it or the code did: 设置 cannot
    /// be taken off the page, so the group it stands in never empties and
    /// never comes to this.
    pub fn can_del_group(&self, at: usize) -> bool {
        let Some(group) = self.groups.get(at) else {
            return false;
        };
        if group.id == SOLO || group.id == OTHER {
            return false;
        }
        let others = self
            .groups
            .iter()
            .enumerate()
            .filter(|(k, g)| *k != at && g.id != SOLO && g.id != OTHER);
        others.count() > 0
    }

    /// Take the group at `at` away: what it held goes to the group the page
    /// keeps, which is where an entry without a group of its own stands. A
    /// group [`Rechome::can_del_group`] says no to stays.
    pub fn del_group(&mut self, at: usize) -> bool {
        if !self.can_del_group(at) {
            return false;
        }
        let gone = self.groups.remove(at);
        let to = match self.groups.iter().position(|g| g.id == OTHER) {
            Some(to) => to,
            None => {
                self.groups.push(Group {
                    id: OTHER.to_string(),
                    ..Group::default()
                });
                self.groups.len() - 1
            }
        };
        self.groups[to].items.extend(gone.items);
        true
    }

    /// Whether `id` is anywhere in the arrangement.
    pub fn holds(&self, id: &str) -> bool {
        self.groups
            .iter()
            .any(|g| g.items.iter().any(|i| i.id == id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRIES: [Entry; 6] = [
        Entry {
            id: "wlan",
            group: "link",
        },
        Entry {
            id: "install",
            group: "tools",
        },
        Entry {
            id: "backup",
            group: "tools",
        },
        Entry {
            id: "restore",
            group: "tools",
        },
        Entry {
            id: "wipe",
            group: "system",
        },
        Entry {
            id: "settings",
            group: "system",
        },
    ];

    #[test]
    fn a_page_starts_with_every_entry_the_code_knows() {
        let page = Rechome::of(&ENTRIES);
        assert_eq!(page.groups.len(), 5, "three groups and the two kept ones");
        assert_eq!(page.groups[0].id, "link");
        assert_eq!(page.groups[1].id, "tools");
        assert_eq!(page.groups[2].id, "system");
        assert_eq!(page.groups[3].id, SOLO);
        assert_eq!(page.groups[4].id, OTHER);
        assert_eq!(page.groups[2].items.len(), 2);
        assert!(page.holds("settings"));
    }

    #[test]
    fn an_entry_added_later_goes_to_the_group_the_page_keeps() {
        let mut page = Rechome::of(&ENTRIES);
        page.hide("wipe");
        let mut entries = ENTRIES.to_vec();
        entries.push(Entry {
            id: "plugins",
            group: "system",
        });
        page.merged(&entries);
        assert!(page.holds("plugins"));
        let other = page.groups.iter().find(|g| g.id == OTHER).unwrap();
        assert!(
            other.items.iter().any(|i| i.id == "plugins"),
            "an entry the file does not place"
        );
        assert!(
            page.groups
                .iter()
                .flat_map(|g| &g.items)
                .any(|i| i.id == "wipe" && i.hidden),
            "a hidden entry keeps its place"
        );
    }

    #[test]
    fn an_entry_the_code_no_longer_knows_is_left_in_the_file() {
        let text = r#"{"version":1,"title":"","groups":[{"id":"g1","items":[{"id":"gone"},{"id":"install"}]},{"id":"solo","items":[]},{"id":"other","items":[]}]}"#;
        let mut page = Rechome::read(text).unwrap();
        page.merged(&ENTRIES);
        assert!(page.holds("gone"), "a later version may bring it back");
        assert_eq!(page.group_of("gone"), Some(0));
    }

    #[test]
    fn a_file_from_before_groups_had_names_reads_without_them() {
        // A group once carried a heading of its own; the field is gone now,
        // and a file that still holds one is read as if it never had.
        let text = r#"{"version":1,"title":"","groups":[{"name":"Tools","id":"g1","items":[{"id":"install"}]},{"id":"solo","items":[]},{"id":"other","items":[]}]}"#;
        let page = Rechome::read(text).unwrap();
        assert!(page.holds("install"));
        assert_eq!(page.group_of("install"), Some(0));
    }

    #[test]
    fn a_hidden_entry_keeps_its_place_and_can_be_shown_again() {
        let mut page = Rechome::of(&ENTRIES);
        page.hide("backup");
        assert!(
            page.groups
                .iter()
                .flat_map(|g| &g.items)
                .any(|i| i.id == "backup" && i.hidden)
        );
        assert!(
            page.holds("backup"),
            "out of sight, still in the arrangement"
        );
        page.show("backup");
        assert!(
            page.groups
                .iter()
                .flat_map(|g| &g.items)
                .any(|i| i.id == "backup" && !i.hidden)
        );
    }

    #[test]
    fn an_entry_moves_between_and_inside_groups() {
        let mut page = Rechome::of(&ENTRIES);
        // tools: install, backup, restore — move restore before install.
        page.move_to("restore", 1, Some(0));
        let tools = page.groups.iter().find(|g| g.id == "tools").unwrap();
        assert_eq!(
            tools
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["restore", "install", "backup"]
        );
        // and across groups, to the front of system.
        page.move_to("backup", 2, Some(0));
        let system = page.groups.iter().find(|g| g.id == "system").unwrap();
        assert_eq!(system.items[0].id, "backup");
    }

    #[test]
    fn an_entry_moved_down_its_own_group_lands_where_it_was_pointed() {
        let mut page = Rechome::of(&ENTRIES);
        // tools: install, backup, restore — install is pointed at restore's
        // place, and lands just before it rather than after it.
        page.move_to("install", 1, Some(2));
        let tools = page.groups.iter().find(|g| g.id == "tools").unwrap();
        assert_eq!(
            tools
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["backup", "install", "restore"]
        );
    }

    #[test]
    fn a_made_group_is_numbered_one_past_the_highest() {
        let mut page = Rechome::of(&ENTRIES);
        assert_eq!(page.new_group(), "g1");
        assert_eq!(page.new_group(), "g2");
        assert_eq!(
            page.groups.iter().filter(|g| g.id.starts_with('g')).count(),
            2
        );
    }

    #[test]
    fn a_group_made_here_is_taken_away_and_keeps_what_it_held() {
        let mut page = Rechome::of(&ENTRIES);
        let made = page.new_group();
        let at = page.groups.iter().position(|g| g.id == made).unwrap();
        page.move_to("install", at, None);
        assert_eq!(
            page.group_of("install"),
            Some(at),
            "the entry stands in the new group"
        );
        assert!(page.del_group(at));
        assert!(!page.groups.iter().any(|g| g.id == made));
        assert!(
            page.holds("install"),
            "what it held stays in the arrangement"
        );
        assert_eq!(
            page.group_of("install"),
            page.groups.iter().position(|g| g.id == OTHER)
        );
    }

    #[test]
    fn a_group_the_code_gave_its_entries_goes_once_it_stands_empty() {
        let mut page = Rechome::of(&ENTRIES);
        let tools = page.groups.iter().position(|g| g.id == "tools").unwrap();
        assert!(
            page.can_del_group(tools),
            "whether the code gave it its entries or the page made it, an empty group can go"
        );
        for id in ["install", "backup", "restore"] {
            page.move_to(
                id,
                page.groups.iter().position(|g| g.id == "system").unwrap(),
                None,
            );
        }
        assert!(page.del_group(tools));
        assert!(
            !page.groups.iter().any(|g| g.id == "tools"),
            "the group is gone from the page"
        );
        assert!(
            page.holds("install"),
            "the entries it held are still on the page, where they were put"
        );
    }

    #[test]
    fn the_last_group_the_page_has_stays() {
        let mut page = Rechome::of(&ENTRIES);
        page.groups.retain(|g| g.id != "link" && g.id != "tools");
        assert_eq!(
            page.groups
                .iter()
                .filter(|g| g.id != SOLO && g.id != OTHER)
                .count(),
            1
        );
        assert!(
            !page.can_del_group(0),
            "the page needs one group to stand its entries in"
        );
        assert!(!page.del_group(0));
        assert!(page.groups.iter().any(|g| g.id == "system"));
    }

    #[test]
    fn the_two_the_page_writes_for_itself_stay() {
        let page = Rechome::of(&ENTRIES);
        let (solo, other) = (
            page.groups.iter().position(|g| g.id == SOLO).unwrap(),
            page.groups.iter().position(|g| g.id == OTHER).unwrap(),
        );
        assert!(
            !page.can_del_group(solo),
            "the page keeps this one without drawing it"
        );
        assert!(!page.can_del_group(other));
    }

    #[test]
    fn the_groups_the_code_keeps_are_known_at_once() {
        for id in [SOLO, OTHER, "link", "tools", "system"] {
            assert!(is_fixed(id), "{id} is a group the code keeps");
        }
        assert!(
            !is_fixed("g1"),
            "a group made on the page is not the code's"
        );
    }

    #[test]
    fn the_arrangement_goes_round_through_its_file() {
        let mut page = Rechome::of(&ENTRIES);
        page.title = "首页".into();
        page.new_group();
        let back = Rechome::read(&page.text()).unwrap();
        assert_eq!(back, page);
        assert!(back.known());
    }

    #[test]
    fn a_file_from_before_the_desktop_carried_the_title_reads_as_carrying_it() {
        // The switch is younger than the file: a phone that never chose
        // keeps its title and its desktop's name together.
        let text = r#"{"version":1,"title":"","groups":[]}"#;
        let page = Rechome::read(text).unwrap();
        assert!(page.title_on_desktop);
    }

    #[test]
    fn the_desktop_may_keep_a_name_of_its_own() {
        let mut page = Rechome::of(&ENTRIES);
        page.title = "我的工具箱".into();
        page.title_on_desktop = false;
        let back = Rechome::read(&page.text()).unwrap();
        assert_eq!(back, page, "the switch goes round the file with the title");
        assert_eq!(back.title, "我的工具箱");
        assert!(!back.title_on_desktop);
    }

    #[test]
    fn a_shape_this_version_does_not_know_is_not_known() {
        let page = Rechome::read(r#"{"version":99}"#).unwrap();
        assert!(!page.known());
        assert!(page.groups.is_empty());
    }
}

//! The player the desktop opens: which of its two faces the page shows,
//! which shelf the list is looking at, and the songs the runtime found.
//! Playback itself is the runtime's: it spawns `audio-probe play` (mmap
//! PCM, never writei) and this page only names what to play.

/// The two faces of the player: the songs as a list, and the one being
/// played with the controls that play it. The words across the top show one
/// at a time, and a finger dragged level across the page turns to the other,
/// as the clock's and the calculator's do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicFace {
    /// The songs, as a list.
    List,
    /// The song being played: its cover, its name and the controls.
    Play,
}

/// Which of the player's shelves the list looks at: every song at once, or
/// the three ways songs are kept — by the album they came from, by the
/// artist who made them, by the folder they were taken from.
///
/// The three shelves are named now and are not filled: the list says of each
/// that there is nothing on it yet, so the way into them is settled before
/// there is anything to put on them. A touch takes the page to the shelf it
/// names and leaves it there, as the two faces above do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicFilter {
    /// All the songs, in one list.
    All,
    /// The albums the songs came from.
    Album,
    /// The artists who made them.
    Artist,
    /// The folders they were taken from.
    Folder,
    /// Online music: search NetEase free songs and stream.
    Online,
}

/// One song the runtime found on the phone: the name the list shows
/// and the path the player opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MusicSong {
    pub name: String,
    /// A file path, or an https stream address for online songs.
    pub path: String,
    /// Length in seconds, 0 where unknown (local files).
    pub dur_sec: u32,
}

impl super::App {
    /// The runtime scanned the phone's music folders: keep the songs
    /// and show them. The playing song is kept by path where it is
    /// still in the list.
    pub fn set_music_songs(&mut self, songs: Vec<MusicSong>) {
        let playing_path = self
            .state
            .music_current
            .and_then(|i| self.state.music_songs.get(i))
            .map(|song| song.path.clone());
        self.state.music_songs = songs;
        self.state.music_scanned = true;
        self.state.music_current = playing_path.and_then(|path| {
            self.state
                .music_songs
                .iter()
                .position(|song| song.path == path)
        });
        if self.state.music_current.is_none() {
            self.state.music_playing = false;
        }
        self.refresh();
    }

    pub fn music_online_songs(&self) -> Vec<MusicSong> {
        self.state.music_online.clone()
    }

    pub fn music_songs(&self) -> Vec<MusicSong> {
        self.state.music_songs.clone()
    }

    /// The length the list knows for `path`, 0 where it does not
    /// (local files are not probed at scan time).
    pub fn music_song_dur(&self, path: &str) -> u32 {
        self.state
            .music_online
            .iter()
            .chain(self.state.music_songs.iter())
            .find(|song| song.path == path)
            .map(|song| song.dur_sec)
            .unwrap_or(0)
    }

    /// The runtime rotated to a different online song than the
    /// one tapped (the tapped one's stream failed): the playing
    /// face must name the song actually playing, with its real
    /// length.
    pub fn music_now_playing(&mut self, song: MusicSong) {
        let at = match self
            .state
            .music_queue
            .iter()
            .position(|s| s.path == song.path)
        {
            Some(at) => {
                self.state.music_queue[at] = song;
                at
            }
            None => {
                self.state.music_queue.push(song);
                self.state.music_queue.len() - 1
            }
        };
        self.state.music_current = Some(at);
        self.state.music_playing = true;
        self.state.music_pos_sec = 0;
        self.state.music_dur_sec = self.state.music_queue[at].dur_sec;
        self.refresh();
    }

    /// Online search results landed (or failed, with the reason
    /// as the status line).
    pub fn set_music_online(&mut self, songs: Vec<MusicSong>, status: String) {
        self.state.music_online = songs;
        self.state.music_online_page = 0;
        self.state.music_online_status = status;
        self.refresh();
    }

    /// The player process reports where the song stands.
    pub fn set_music_progress(&mut self, pos_sec: u32, dur_sec: u32) {
        if self.state.music_pos_sec != pos_sec
            || (dur_sec > 0 && self.state.music_dur_sec != dur_sec)
        {
            self.state.music_pos_sec = pos_sec;
            if dur_sec > 0 {
                self.state.music_dur_sec = dur_sec;
            }
            if self.state.music_face == MusicFace::Play {
                self.refresh();
            }
        }
    }

    /// The player process ended on its own (song finished or failed):
    /// the controls say so. The runtime calls this when it reaps it.
    pub fn music_ended(&mut self) {
        if self.state.music_playing {
            self.state.music_playing = false;
            self.refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::*;
    use crate::app::{Action, App, Screen, Slider};

    const W: u32 = 400;
    const H: u32 = 800;
    const PPD: f32 = 2.0;

    /// Under the player's two faces stand four shelves, in the order the
    /// stock recorder names the kinds of recording it keeps. Each takes the
    /// list and leaves it there — the page and its face where they were —
    /// and the list says of each that there is nothing on it yet, since
    /// none of the three filled ones is read off the phone.
    ///
    /// The three that are not filled are named now rather than later, so
    /// that the way into them is settled before there is anything to put on
    /// them, and the shelf that is shown is the one that is filled.
    #[test]
    fn the_five_shelves_under_the_list_each_take_the_page() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Music, W, H, PPD);
        let acts = |app: &mut App| -> Vec<Action> {
            app.frame(&f, &i)
                .hits
                .iter()
                .map(|h| h.action)
                .filter(|a| matches!(a, Action::MusicFilter(_)))
                .collect()
        };
        assert_eq!(
            acts(&mut app),
            [
                Action::MusicFilter(MusicFilter::All),
                Action::MusicFilter(MusicFilter::Album),
                Action::MusicFilter(MusicFilter::Artist),
                Action::MusicFilter(MusicFilter::Folder),
                Action::MusicFilter(MusicFilter::Online),
            ]
        );
        assert_eq!(
            app.state.music_filter,
            MusicFilter::All,
            "the list starts on every song"
        );

        let every = app.frame(&f, &i).canvas.data.clone();
        for filter in [MusicFilter::Album, MusicFilter::Artist, MusicFilter::Folder] {
            tap_at(&mut app, &f, &i, Action::MusicFilter(filter), 1_000);
            assert_eq!(app.state.music_filter, filter);
            assert_eq!(app.screen(), Screen::Music, "the page stays where it is");
            assert_eq!(
                app.state.music_face,
                MusicFace::List,
                "and keeps the face it showed"
            );
            assert_ne!(
                app.frame(&f, &i).canvas.data,
                every,
                "{filter:?} says of itself that it is empty"
            );
        }
        tap_at(
            &mut app,
            &f,
            &i,
            Action::MusicFilter(MusicFilter::All),
            2_000,
        );
        assert_eq!(
            app.frame(&f, &i).canvas.data,
            every,
            "and the list of every song says what it said"
        );
    }

    /// The shelves name what the list holds and nothing else, so the face
    /// that plays a song carries none of them.
    #[test]
    fn the_shelves_stand_only_under_the_list() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Music, W, H, PPD);
        tap_at(&mut app, &f, &i, Action::MusicFace(MusicFace::Play), 1_000);
        let acts: Vec<Action> = app.frame(&f, &i).hits.iter().map(|h| h.action).collect();
        assert!(
            !acts.iter().any(|a| matches!(a, Action::MusicFilter(_))),
            "the playing face carries no shelves"
        );
    }

    /// media49: the playing face carries the media volume slider
    /// (the level the settings keep and the player gains from),
    /// and the list face does not.
    #[test]
    fn the_playing_face_carries_the_media_volume_slider() {
        let (f, i) = (fonts(), info());
        let mut app = App::new(Screen::Music, W, H, PPD);
        let has_volume = |app: &mut App| {
            app.frame(&f, &i)
                .hits
                .iter()
                .any(|h| h.action == Action::Slider(Slider::MediaVolume))
        };
        assert!(!has_volume(&mut app), "the list face has no volume slider");
        tap_at(&mut app, &f, &i, Action::MusicFace(MusicFace::Play), 1_000);
        assert!(has_volume(&mut app), "the playing face has the volume slider");
    }
}

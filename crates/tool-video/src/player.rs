//! Plays the sound of a video. The pictures come from `VideoReader`, which
//! follows the time given here.

use std::path::Path;

use fares_core::Result;
use windows::core::HSTRING;
use windows::Foundation::TimeSpan;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackState, MediaPlayer};
use windows::Storage::StorageFile;

use crate::reader::{failed, start_media_foundation};

pub struct Player(MediaPlayer);

impl Player {
    pub fn open(path: &Path) -> Result<Self> {
        start_media_foundation()?;
        let path = std::path::absolute(path)?;
        let open = || -> windows::core::Result<MediaPlayer> {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_path()))?.get()?;
            let player = MediaPlayer::new()?;
            // Keep it out of Windows' volume pop-up and the media keys.
            player.CommandManager()?.SetIsEnabled(false)?;
            player.SetAutoPlay(false)?;
            player.SetSource(&MediaSource::CreateFromStorageFile(&file)?)?;
            Ok(player)
        };
        open().map(Self).map_err(failed("Cannot play the sound"))
    }

    pub fn play(&self, from: f64) {
        let start = || -> windows::core::Result<()> {
            let position = TimeSpan { Duration: (from * 1e7) as i64 };
            self.0.PlaybackSession()?.SetPosition(position)?;
            self.0.Play()
        };
        let _ = start();
    }

    pub fn pause(&self) {
        let _ = self.0.Pause();
    }

    /// Seconds from the start, while sound is really playing.
    pub fn position(&self) -> Option<f64> {
        let session = self.0.PlaybackSession().ok()?;
        let playing = session.PlaybackState().ok()? == MediaPlaybackState::Playing;
        playing.then(|| session.Position().map(|p| p.Duration as f64 / 1e7).ok())?
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

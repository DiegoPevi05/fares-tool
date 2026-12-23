//! Plays the sound of a video. The pictures come from `VideoReader`, which
//! follows the time given here.

use std::path::{Path, PathBuf};

use fares_core::Result;
use windows::core::HSTRING;
use windows::Foundation::TimeSpan;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackState, MediaPlayer};
use windows::Storage::StorageFile;

use crate::ffmpeg;
use crate::reader::{failed, start_media_foundation};

pub struct Player {
    player: MediaPlayer,
    /// Sound extracted by FFmpeg, deleted at the end
    temp: Option<PathBuf>,
}

impl Player {
    /// `with_ffmpeg` as told by `VideoReader::uses_ffmpeg`. That takes a
    /// moment for long videos.
    pub fn open(path: &Path, with_ffmpeg: bool) -> Result<Self> {
        start_media_foundation()?;
        let path = std::path::absolute(path)?;
        let temp = if with_ffmpeg { Some(ffmpeg::sound(&path)?) } else { None };
        let path = temp.clone().unwrap_or(path);
        let open = || -> windows::core::Result<MediaPlayer> {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_path()))?.get()?;
            let player = MediaPlayer::new()?;
            // Keep it out of Windows' volume pop-up and the media keys.
            player.CommandManager()?.SetIsEnabled(false)?;
            player.SetAutoPlay(false)?;
            player.SetSource(&MediaSource::CreateFromStorageFile(&file)?)?;
            Ok(player)
        };
        let player = open().map_err(failed("Cannot play the sound"))?;
        Ok(Self { player, temp })
    }

    pub fn play(&self, from: f64) {
        let start = || -> windows::core::Result<()> {
            let position = TimeSpan { Duration: (from * 1e7) as i64 };
            self.player.PlaybackSession()?.SetPosition(position)?;
            self.player.Play()
        };
        let _ = start();
    }

    pub fn pause(&self) {
        let _ = self.player.Pause();
    }

    /// Seconds from the start, while sound is really playing.
    pub fn position(&self) -> Option<f64> {
        let session = self.player.PlaybackSession().ok()?;
        let playing = session.PlaybackState().ok()? == MediaPlaybackState::Playing;
        playing.then(|| session.Position().map(|p| p.Duration as f64 / 1e7).ok())?
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.player.Close();
        if let Some(file) = &self.temp {
            // Windows may need a moment to let go of it.
            for _ in 0..20 {
                if std::fs::remove_file(file).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

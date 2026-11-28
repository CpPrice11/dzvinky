//! In-process playback on the scheduler thread.

use std::path::Path;

#[cfg(windows)]
mod native {
    use super::Path;
    use std::sync::mpsc::{self, Receiver, TryRecvError};
    use std::time::{Duration, Instant};
    use windows::{
        core::{IInspectable, Result, HSTRING},
        Foundation::TypedEventHandler,
        Media::{
            Core::MediaSource,
            Playback::{MediaPlayer, MediaPlayerFailedEventArgs},
        },
        Storage::StorageFile,
        Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };

    enum Event {
        Opened,
        Ended,
        Failed(String),
    }

    struct Playback {
        player: MediaPlayer,
        events: Receiver<Event>,
        description: String,
        started: Instant,
        opened: bool,
    }

    impl Drop for Playback {
        fn drop(&mut self) {
            let _ = self.player.Close();
        }
    }

    pub struct Player {
        apartment: Result<()>,
        playing: Vec<Playback>,
    }

    impl Player {
        pub fn new() -> Self {
            Self {
                apartment: unsafe { RoInitialize(RO_INIT_MULTITHREADED) },
                playing: Vec::new(),
            }
        }

        pub fn play(
            &mut self,
            path: &Path,
            volume: u8,
            description: String,
        ) -> std::result::Result<(), String> {
            self.apartment.as_ref().map_err(ToString::to_string)?;
            let path = std::path::absolute(path).map_err(|e| e.to_string())?;
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
                .and_then(|request| request.get())
                .map_err(|e| e.to_string())?;
            let source = MediaSource::CreateFromStorageFile(&file).map_err(|e| e.to_string())?;
            let player = MediaPlayer::new().map_err(|e| e.to_string())?;
            let (send, events) = mpsc::channel();
            let playback = Playback {
                player,
                events,
                description,
                started: Instant::now(),
                opened: false,
            };
            let open = send.clone();
            let end = send.clone();
            let setup = || -> Result<()> {
                playback.player.MediaOpened(
                    &TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
                        let _ = open.send(Event::Opened);
                        Ok(())
                    }),
                )?;
                playback.player.MediaEnded(
                    &TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
                        let _ = end.send(Event::Ended);
                        Ok(())
                    }),
                )?;
                playback.player.MediaFailed(&TypedEventHandler::<
                    MediaPlayer,
                    MediaPlayerFailedEventArgs,
                >::new(move |_, args| {
                    let message = args
                        .as_ref()
                        .and_then(|err| err.ErrorMessage().ok())
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "помилка відтворення".into());
                    let _ = send.send(Event::Failed(message));
                    Ok(())
                }))?;
                playback
                    .player
                    .SetVolume(f64::from(volume.min(100)) / 100.0)?;
                playback.player.SetSource(&source)?;
                playback.player.Play()
            };
            setup().map_err(|e| e.to_string())?;
            self.playing.push(playback);
            Ok(())
        }

        pub fn tick(&mut self, report: impl Fn(String, bool)) {
            self.playing.retain_mut(|playback| {
                loop {
                    match playback.events.try_recv() {
                        Ok(Event::Opened) => playback.opened = true,
                        Ok(Event::Ended) => {
                            report(format!("Відтворено: {}", playback.description), true);
                            return false;
                        }
                        Ok(Event::Failed(error)) => {
                            report(format!("{}: {error}", playback.description), false);
                            return false;
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            report(
                                format!("{}: програвач закрито", playback.description),
                                false,
                            );
                            return false;
                        }
                    }
                }
                let limit = if playback.opened { 900 } else { 15 };
                if playback.started.elapsed() >= Duration::from_secs(limit) {
                    report(
                        format!("{}: перевищено час очікування аудіо", playback.description),
                        false,
                    );
                    false
                } else {
                    true
                }
            });
        }

        pub fn stop_all(&mut self) -> usize {
            let count = self.playing.len();
            self.playing.clear();
            count
        }

        pub fn active(&self) -> usize {
            self.playing.len()
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            self.stop_all();
            if self.apartment.is_ok() {
                unsafe { RoUninitialize() };
            }
        }
    }

    #[test]
    #[ignore = "requires a Windows audio endpoint"]
    fn native_playback_finishes_a_wav_with_a_unicode_name() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Шкільний дзвінок.wav");
        std::fs::write(&path, include_bytes!("../assets/dzvinok.wav")).unwrap();
        let mut player = Player::new();
        player.play(&path, 0, "WAV".into()).unwrap();
        let result = std::cell::RefCell::new(None);
        let deadline = Instant::now() + Duration::from_secs(20);
        while result.borrow().is_none() && Instant::now() < deadline {
            player.tick(|message, ok| {
                *result.borrow_mut() = Some((message, ok));
            });
            std::thread::sleep(Duration::from_millis(100));
        }
        let (message, ok) = result.into_inner().expect("native playback timed out");
        assert!(ok, "{message}");
    }
}

#[cfg(windows)]
pub use native::Player;

#[cfg(not(windows))]
pub struct Player;

#[cfg(not(windows))]
impl Player {
    pub fn new() -> Self {
        Self
    }
    pub fn play(&mut self, _: &Path, _: u8, _: String) -> Result<(), String> {
        Err("Відтворення реалізовано для Windows".into())
    }
    pub fn tick(&mut self, _: impl Fn(String, bool)) {}
    pub fn stop_all(&mut self) -> usize {
        0
    }
    pub fn active(&self) -> usize {
        0
    }
}

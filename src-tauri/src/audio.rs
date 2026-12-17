//! Ses çalma. rodio'nun çıkış akışı thread'ler arası taşınamadığı için
//! (OutputStream: !Send) tüm ses işleri tek bir arka plan thread'inde yapılır;
//! uygulamanın geri kalanı ona kanal üzerinden komut gönderir.

use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink};

enum Cmd {
    Play { path: PathBuf, volume: f32 },
    Stop,
    Volume(f32),
}

#[derive(Clone)]
pub struct Audio {
    tx: Sender<Cmd>,
    playing: Arc<AtomicBool>,
}

impl Audio {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let playing = Arc::new(AtomicBool::new(false));
        let flag = playing.clone();

        thread::Builder::new()
            .name("announce-audio".into())
            .spawn(move || {
                // Ses aygıtı yoksa (ör. hoparlör takılı değil) çökmeyiz;
                // bir sonraki çalma isteğinde yeniden deneriz.
                let mut output: Option<(OutputStream, OutputStreamHandle)> = None;
                let mut sink: Option<Sink> = None;

                loop {
                    match rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(Cmd::Play { path, volume }) => {
                            if let Some(s) = sink.take() {
                                s.stop();
                            }
                            if output.is_none() {
                                match OutputStream::try_default() {
                                    Ok(o) => output = Some(o),
                                    Err(e) => {
                                        eprintln!("[announce] ses aygıtı açılamadı: {e}");
                                        continue;
                                    }
                                }
                            }
                            let handle = &output.as_ref().unwrap().1;
                            match play_file(handle, &path, volume) {
                                Ok(s) => sink = Some(s),
                                Err(e) => {
                                    eprintln!("[announce] {} çalınamadı: {e}", path.display());
                                    // Aygıt değişmiş olabilir; sonraki denemede yeniden aç.
                                    output = None;
                                }
                            }
                        }
                        Ok(Cmd::Stop) => {
                            if let Some(s) = sink.take() {
                                s.stop();
                            }
                        }
                        Ok(Cmd::Volume(v)) => {
                            if let Some(s) = &sink {
                                s.set_volume(v);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    let busy = sink.as_ref().is_some_and(|s| !s.empty());
                    if !busy {
                        sink = None;
                    }
                    flag.store(busy, Ordering::Relaxed);
                }
            })
            .expect("ses thread'i başlatılamadı");

        Self { tx, playing }
    }

    pub fn play(&self, path: PathBuf, volume: f32) {
        let _ = self.tx.send(Cmd::Play { path, volume });
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.tx.send(Cmd::Volume(volume));
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }
}

fn play_file(
    handle: &OutputStreamHandle,
    path: &PathBuf,
    volume: f32,
) -> Result<Sink, Box<dyn std::error::Error>> {
    let file = BufReader::new(File::open(path)?);
    let source = Decoder::new(file)?;
    let sink = Sink::try_new(handle)?;
    sink.set_volume(volume);
    sink.append(source);
    Ok(sink)
}

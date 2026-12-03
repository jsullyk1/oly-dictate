//! Stdio bridge for Pi. No microphone is opened until a start command arrives.
use oly_dictation::{audio, speech};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Read, Write},
    sync::mpsc::{self, RecvTimeoutError, TryRecvError},
    thread,
    time::{Duration, Instant},
};

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Language {
    #[default]
    Auto,
    Norwegian,
    English,
}

impl From<Language> for speech::Language {
    fn from(language: Language) -> Self {
        match language {
            Language::Auto => Self::Auto,
            Language::Norwegian => Self::Norwegian,
            Language::English => Self::English,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Command {
    Start {
        id: u64,
        #[serde(default)]
        language: Language,
    },
    Stop {
        id: u64,
    },
    Cancel {
        id: u64,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event {
    Recording {
        id: u64,
    },
    Transcribing {
        id: u64,
    },
    Transcript {
        id: u64,
        text: String,
        language: String,
    },
    Cancelled {
        id: u64,
    },
    Error {
        id: u64,
        message: String,
    },
}

struct Capture {
    audio: audio::Audio,
    language: speech::Language,
    started: Instant,
}

enum Phase {
    Capture(Capture),
    Decode(speech::Request),
}

struct Session {
    id: u64,
    phase: Phase,
}

fn emit(out: &mut impl Write, event: Event) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &event)?;
    writeln!(out)?;
    out.flush()
}

fn start(language: Language) -> Result<Phase, String> {
    speech::check_assets()?;
    let audio = audio::Audio::new(|| {});
    audio.send(audio::Command::Record(None))?;
    Ok(Phase::Capture(Capture {
        audio,
        language: language.into(),
        started: Instant::now(),
    }))
}

fn handle(command: Command, active: &mut Option<Session>, out: &mut impl Write) -> io::Result<()> {
    match command {
        Command::Start { id, language } => {
            if active.is_some() {
                return emit(
                    out,
                    Event::Error {
                        id,
                        message: "Dictation is already active.".into(),
                    },
                );
            }
            match start(language) {
                Ok(phase) => *active = Some(Session { id, phase }),
                Err(message) => emit(out, Event::Error { id, message })?,
            }
        }
        Command::Stop { id } => {
            if let Some(Session {
                phase: Phase::Capture(capture),
                ..
            }) = active.as_ref().filter(|s| s.id == id)
                && let Err(message) = capture.audio.send(audio::Command::Stop)
            {
                *active = None;
                emit(out, Event::Error { id, message })?;
            }
        }
        Command::Cancel { id } => {
            if active.as_ref().is_some_and(|session| session.id == id) {
                // Dropping this capture closes its worker; dropping a decode suppresses its result.
                *active = None;
                emit(out, Event::Cancelled { id })?;
            }
        }
    }
    Ok(())
}

fn poll_active(active: &mut Option<Session>, out: &mut impl Write) -> io::Result<()> {
    let Some(session) = active else { return Ok(()) };
    let id = session.id;
    let event = match &session.phase {
        Phase::Capture(capture) => loop {
            match capture.audio.events.try_recv() {
                Ok(audio::Event::State(audio::State::Recording)) => {
                    emit(out, Event::Recording { id })?
                }
                Ok(audio::Event::Clip { clip, .. }) => {
                    // The audio worker has already closed the stream before emitting the clip.
                    session.phase = Phase::Decode(speech::start(clip, capture.language, || {}));
                    return emit(out, Event::Transcribing { id });
                }
                Ok(audio::Event::State(audio::State::Idle)) => {
                    break Event::Error {
                        id,
                        message: "No audio captured. Speak after the recording indicator appears."
                            .into(),
                    };
                }
                Ok(audio::Event::Error(message)) => break Event::Error { id, message },
                Ok(_) => {}
                Err(TryRecvError::Disconnected) => {
                    break Event::Error {
                        id,
                        message: "Audio worker stopped.".into(),
                    };
                }
                Err(TryRecvError::Empty) => {
                    // Normally the frame cap stops capture; also bound time with a stalled device.
                    if capture.started.elapsed()
                        >= Duration::from_secs(audio::MAX_SECONDS as u64 + 5)
                    {
                        break Event::Error {
                            id,
                            message: "Microphone capture timed out.".into(),
                        };
                    }
                    return Ok(());
                }
            }
        },
        Phase::Decode(job) => match job.events.try_recv() {
            Ok(Ok(result)) => Event::Transcript {
                id,
                text: result.text,
                language: result.language,
            },
            Ok(Err(message)) => Event::Error { id, message },
            Err(TryRecvError::Disconnected) => Event::Error {
                id,
                message: "Speech worker stopped.".into(),
            },
            Err(TryRecvError::Empty) => return Ok(()),
        },
    };
    *active = None;
    emit(out, event)
}

fn read_commands(sender: mpsc::SyncSender<Result<Command, String>>) {
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        // Only the local extension speaks this protocol. Still bound the size of input lines.
        match (&mut input).take(1024).read_until(b'\n', &mut line) {
            Ok(0) => return,
            Ok(_) if line.ends_with(b"\n") => {
                if sender
                    .send(serde_json::from_slice(&line).map_err(|e| e.to_string()))
                    .is_err()
                {
                    return;
                }
            }
            Ok(_) | Err(_) => return,
        }
    }
}

fn main() -> io::Result<()> {
    let (sender, commands) = mpsc::sync_channel(8);
    thread::spawn(move || read_commands(sender));
    let mut active = None;
    let mut out = io::stdout().lock();
    loop {
        let incoming = if active.is_some() {
            commands.recv_timeout(Duration::from_millis(20))
        } else {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match incoming {
            Ok(Ok(command)) => handle(command, &mut active, &mut out)?,
            Ok(Err(message)) => emit(&mut out, Event::Error { id: 0, message })?,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        poll_active(&mut active, &mut out)?;
    }
}

use crate::{logind::Desktop, store::SourceChoice, video::Feed};
use source::{Codec, Command, Event, Frame, FromSource, View, read_from_source, write_command};
use std::{
    io,
    process::{Child, Stdio},
    sync::{Arc, mpsc as threads},
    thread,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
const PATIENCE: Duration = Duration::from_secs(6);
#[derive(Clone)]
pub struct Sources;
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum Kind {
    Desktop(Desktop),
    Console,
    LockPage(Desktop),
}
impl Sources {
    pub fn choose(&self, _: SourceChoice) -> Result<Kind, &'static str> {
        Ok(Kind::Desktop(Desktop))
    }
    pub fn lock_page(&self, _: Desktop) -> Result<Kind, &'static str> {
        Err("Local login required")
    }
}
impl Kind {
    pub fn remember_lock(&self, _: bool, _: &mut Option<Desktop>) {}
    pub fn name(&self) -> &'static str {
        "desktop"
    }
}
/// A frame and which source of the session it came from.
#[derive(Debug)]
pub struct Shown {
    /// Counts the session's sources.
    pub source: u32,
    pub codec: Codec,
    pub frame: Frame,
}

/// A running source.
pub struct Screen {
    commands: Arc<threads::Sender<Command>>,
    gone: oneshot::Receiver<()>,
}

impl Screen {
    /// Events and frames go to the two channels until the source ends. `source` numbers the
    /// session's sources, and a desktop starts with `view`. Dropping this ends the source as well.
    pub fn start(
        sources: &Sources,
        kind: &Kind,
        view: &View,
        source: u32,
        events: mpsc::Sender<Option<Event>>,
        frames: Feed,
    ) -> io::Result<Self> {
        let _ = (sources, kind, view);
        // Resolve the bundled sibling independently of the working directory chosen by Finder.
        let app = std::env::current_exe()?.with_file_name("Northstar");
        let mut child = std::process::Command::new(app)
            .arg("--display")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let socket = child.stdout.take().unwrap();
        let mut writer = child.stdin.take().unwrap();
        // Separate the blocking command and video pipes so a slow frame cannot stall the sender.
        let (commands, to_write) = threads::channel();
        let commands = Arc::new(commands);
        frames.select(source, Arc::downgrade(&commands));

        thread::spawn(move || {
            for command in to_write {
                if write_command(&mut writer, &command).is_err() {
                    break;
                }
            }
        });
        let (gone_now, gone) = oneshot::channel();
        thread::spawn(move || {
            forward(socket, source, &events, &frames);
            if let Err(error) = reap(child) {
                log::warn!("the desktop helper: {error}");
            }
            let _ = gone_now.send(());
        });
        Ok(Self { commands, gone })
    }

    pub fn send(&self, command: Command) {
        // A source that has ended says so as an event.
        let _ = self.commands.send(command);
    }

    /// Has the source release everything and waits until it is gone.
    pub async fn stop(self) {
        self.send(Command::Stop);
        let Self { commands, gone } = self;
        // Closes our side once everything is written.
        drop(commands);
        let left = tokio::time::timeout(PATIENCE, gone).await;
        if left.is_err() {
            log::warn!("the screen source did not stop in time");
        }
    }
}

fn forward(
    mut socket: impl io::Read,
    source: u32,
    events: &mpsc::Sender<Option<Event>>,
    frames: &Feed,
) {
    let mut codec = Codec::default();
    loop {
        // A session that is over drops its ends. Read on, so that the source can finish.
        match read_from_source(&mut socket) {
            Ok(Some(FromSource::Event(event))) => {
                if let Event::Ready { codec: used, .. } = event {
                    codec = used;
                }
                let _ = events.blocking_send(Some(event));
            }
            Ok(Some(FromSource::Frame(frame))) => {
                frames.push(Shown {
                    source,
                    codec,
                    frame,
                });
            }
            Ok(None) => break,
            // A helper that ends without having read everything it was sent.
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => break,
            Err(error) => {
                log::warn!("reading from the screen source: {error}");
                break;
            }
        }
    }
    let _ = events.blocking_send(None);
}

fn reap(mut child: Child) -> io::Result<()> {
    let end = Instant::now() + Duration::from_secs(2);
    while child.try_wait()?.is_none() {
        if Instant::now() > end {
            child.kill()?;
            child.wait()?;
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

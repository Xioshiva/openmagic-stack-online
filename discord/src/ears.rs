//! A table that somebody listens for: takes sound in, and keeps the game server informed.

use crate::listening::Listening;
use crate::matching::User;
use crate::server::{Connection, Gone, Place, Voice};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{timeout, Instant};

/// The first pause before connecting again. Each one is twice as long as the one before.
const PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// After a connection that held for this long, pauses are short again.
const STEADY: Duration = Duration::from_secs(60);
/// Nobody should be listened to for hours for a server that is not there.
const PATIENCE: Duration = Duration::from_secs(30 * 60);
/// Levels are only worth something right now, so few of them wait.
const WAITING: usize = 32;

/// The connection ends when this is dropped.
pub struct Ears {
    state: Arc<Mutex<State>>,
    voices: mpsc::Sender<Voice>,
}

#[derive(Default)]
struct State {
    listening: Listening,
    /// The connection is lost, and we are trying to get it back.
    away: bool,
}

impl Ears {
    /// Attaches to a room. The second value tells why it is over, if the server ends it for
    /// good; until then, a lost connection comes back by itself.
    pub async fn attach(place: Place) -> Result<(Ears, oneshot::Receiver<String>), String> {
        let connection = Connection::open(&place).await.map_err(Gone::why)?;
        let state = Arc::new(Mutex::new(State::default()));
        let (voices, waiting) = mpsc::channel(WAITING);
        let (tell, over) = oneshot::channel();
        let run = Run {
            place,
            state: state.clone(),
            voices: waiting,
        };
        tokio::spawn(async move {
            if let Some(why) = run.go(connection).await {
                let _ = tell.send(why);
            }
        });
        Ok((Ears { state, voices }, over))
    }

    /// Takes what came from each speaker in the last 20 milliseconds. Call it 50 times a second,
    /// also when nobody speaks.
    pub fn hear(&self, sounds: &[(User, Vec<i16>)]) {
        let told = self.with(|l| l.hear(std::time::Instant::now(), sounds));
        for voice in told {
            // Without a connection nobody needs it.
            let _ = self.voices.try_send(voice);
        }
    }

    /// Who is who.
    pub fn with<T>(&self, f: impl FnOnce(&mut Listening) -> T) -> T {
        f(&mut lock(&self.state).listening)
    }

    pub fn is_away(&self) -> bool {
        lock(&self.state).away
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

struct Run {
    place: Place,
    state: Arc<Mutex<State>>,
    voices: mpsc::Receiver<Voice>,
}

impl Run {
    /// Returns why the server does not want us any more, or nothing if nobody needs us.
    async fn go(mut self, mut connection: Connection) -> Option<String> {
        let mut pause = PAUSE;
        loop {
            let since = Instant::now();
            match self.carry(&mut connection).await {
                None => {
                    connection.close().await;
                    return None;
                }
                Some(Gone::Over(why)) => return Some(why),
                Some(Gone::Lost(_)) => {}
            }
            if since.elapsed() >= STEADY {
                pause = PAUSE;
            }
            lock(&self.state).away = true;
            connection = match self.come_back(&mut pause).await? {
                Ok(connection) => connection,
                Err(why) => return Some(why),
            };
            lock(&self.state).away = false;
        }
    }

    /// Passes everything on in both directions, until one side ends it.
    async fn carry(&mut self, connection: &mut Connection) -> Option<Gone> {
        loop {
            tokio::select! {
                voice = self.voices.recv() => {
                    if let Err(gone) = connection.tell(voice?).await {
                        return Some(gone);
                    }
                }
                players = connection.next() => match players {
                    Ok(players) => lock(&self.state).listening.set_players(players),
                    Err(gone) => return Some(gone),
                },
            }
        }
    }

    /// Connects again and again. Nothing if nobody needs us meanwhile.
    async fn come_back(&mut self, pause: &mut Duration) -> Option<Result<Connection, String>> {
        let end = Instant::now() + PATIENCE;
        loop {
            // What is heard meanwhile is dropped.
            let dropped = async { while self.voices.recv().await.is_some() {} };
            if timeout(*pause, dropped).await.is_ok() {
                return None;
            }
            *pause = (*pause * 2).min(LONGEST_PAUSE);
            match Connection::open(&self.place).await {
                Ok(connection) => {
                    while self.voices.try_recv().is_ok() {}
                    return Some(Ok(connection));
                }
                Err(Gone::Over(why)) => return Some(Err(why)),
                Err(Gone::Lost(why)) if Instant::now() >= end => return Some(Err(why)),
                Err(Gone::Lost(_)) => {}
            }
        }
    }
}

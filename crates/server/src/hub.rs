//! All rooms, and the way from a connection to its room.

use crate::config::Config;
use crate::store::Store;
use crate::worker::{self, Open, Worker};
use online_protocol::{ErrorCode, Failure, Goodbye, Id, Options, CODE_LENGTH, CODE_LETTERS};
use online_room::{Cards, Conn, Entry, Input, Output};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::time::{interval, timeout, Instant, MissedTickBehavior};

/// How often a room has to show that it still works, and how long it may take.
const BEAT: Duration = Duration::from_secs(5);
const STUCK: Duration = Duration::from_secs(90);
/// What may wait for one connection, apart from the newest state of the game.
const MAX_QUEUE: usize = 4 * 1024 * 1024;

/// What a connection has to send.
pub enum Out {
    Text(String),
    /// Tell the room when everything before this has left.
    Flush(Way),
    Close(Goodbye, String),
}

/// The way to one client.
#[derive(Clone)]
pub struct Outbox {
    pub tx: mpsc::UnboundedSender<Out>,
    /// Bytes that wait.
    pub waiting: Arc<AtomicUsize>,
}

impl Outbox {
    /// Returns false if the client does not keep up. The newest state of the game
    /// is large, but there is never more than one of it.
    fn send(&self, text: String) -> bool {
        let before = self.waiting.fetch_add(text.len(), Ordering::Relaxed);
        before < MAX_QUEUE && self.tx.send(Out::Text(text)).is_ok()
    }
}

/// The way to one room.
pub type Way = mpsc::Sender<ToRoom>;

pub enum ToRoom {
    Enter {
        conn: Conn,
        id: Option<Id>,
        entry: Entry,
        outbox: Outbox,
        /// Whether there is a seat.
        answer: oneshot::Sender<bool>,
    },
    Input(Input),
}

pub struct Hub {
    pub config: Config,
    pub cards: Cards,
    store: Option<Store>,
    rooms: Mutex<HashMap<String, Way>>,
    next_conn: AtomicU64,
}

/// Who wants to come in, and how to reach them.
pub struct Guest {
    pub conn: Conn,
    pub id: Option<Id>,
    pub outbox: Outbox,
}

impl Hub {
    pub fn new(config: Config) -> Result<Arc<Hub>, String> {
        let store = config.data.as_deref().map(Store::in_folder).transpose()?;
        Ok(Arc::new(Hub {
            cards: config.cards.load(),
            config,
            store,
            rooms: Mutex::default(),
            next_conn: AtomicU64::new(1),
        }))
    }

    pub fn store(&self) -> Option<&Store> {
        self.store.as_ref()
    }

    pub fn new_conn(&self) -> Conn {
        self.next_conn.fetch_add(1, Ordering::Relaxed)
    }

    /// Makes a room with this guest in it. `Ok(None)` if the room has told
    /// them itself why not.
    pub async fn create(
        self: &Arc<Self>,
        guest: Guest,
        name: String,
        options: Options,
    ) -> Result<Option<Way>, Failure> {
        let mut rooms = self.rooms.lock().await;
        self.must_have_space(&rooms)?;
        let code = loop {
            let code = new_code();
            let kept = match &self.store {
                Some(s) => s.has(&code).await,
                None => false,
            };
            if !kept && !rooms.contains_key(&code) {
                break code;
            }
        };
        let open = Open::Create {
            code: code.clone(),
            conn: guest.conn,
            id: guest.id,
            name,
            options,
        };
        let (answer, seated) = oneshot::channel();
        let way = self.open(&code, open, Some((guest.conn, guest.outbox, answer)))?;
        rooms.insert(code, way.clone());
        drop(rooms);
        Ok(seated.await.unwrap_or(false).then_some(way))
    }

    pub async fn enter(self: &Arc<Self>, guest: Guest, code: &str, entry: Entry) -> Result<Option<Way>, Failure> {
        let code = online_protocol::read_code(code).ok_or_else(no_room)?;
        let way = self.find(&code, matches!(entry, Entry::Resume { .. })).await?;
        let (answer, seated) = oneshot::channel();
        let input = ToRoom::Enter {
            conn: guest.conn,
            id: guest.id,
            entry,
            outbox: guest.outbox,
            answer,
        };
        way.send(input).await.map_err(|_| no_room())?;
        match seated.await {
            Ok(seated) => Ok(seated.then_some(way)),
            Err(_) => Err(no_room()),
        }
    }

    /// An open room, or one from the disk for somebody who comes back.
    async fn find(self: &Arc<Self>, code: &str, comes_back: bool) -> Result<Way, Failure> {
        let mut rooms = self.rooms.lock().await;
        if let Some(way) = rooms.get(code).filter(|w| !w.is_closed()) {
            return Ok(way.clone());
        }
        let Some(store) = self.store.as_ref().filter(|_| comes_back) else {
            return Err(no_room());
        };
        let text = store.load(code).await.map_err(|e| {
            eprintln!("a saved room could not be read: {e}");
            no_room()
        })?;
        let text = text.ok_or_else(no_room)?;
        self.must_have_space(&rooms)?;
        let way = self.open(code, Open::Load { text }, None)?;
        rooms.insert(code.into(), way.clone());
        Ok(way)
    }

    fn must_have_space(&self, rooms: &HashMap<String, Way>) -> Result<(), Failure> {
        match rooms.len() < self.config.max_rooms {
            true => Ok(()),
            false => Err(Failure::new(
                ErrorCode::Full,
                "the server has no room for another game; try again later",
            )),
        }
    }

    fn open(self: &Arc<Self>, code: &str, open: Open, first: Option<Waiting>) -> Result<Way, Failure> {
        let worker = worker::start(&self.config.rooms, self.config.cards, &self.cards, open).map_err(|e| {
            eprintln!("a room did not start: {e}");
            Failure::new(ErrorCode::Full, "the server could not open a room")
        })?;
        let (way, inputs) = mpsc::channel(256);
        let mut room = RoomTask {
            hub: self.clone(),
            way: way.clone(),
            code: code.into(),
            guests: HashMap::new(),
            waiting: HashMap::new(),
            next: VecDeque::new(),
        };
        if let Some((conn, outbox, answer)) = first {
            room.guests.insert(conn, outbox);
            room.waiting.insert(conn, answer);
        }
        tokio::spawn(room.run(worker, inputs));
        Ok(way)
    }

    /// Lets every room save and say goodbye.
    pub async fn stop(&self) {
        let ways: Vec<Way> = self.rooms.lock().await.values().cloned().collect();
        for way in &ways {
            let _ = timeout(Duration::from_secs(1), way.send(ToRoom::Input(Input::Stop))).await;
        }
        let all_gone = async {
            for way in ways {
                way.closed().await;
            }
        };
        if timeout(Duration::from_secs(15), all_gone).await.is_err() {
            eprintln!("some rooms did not stop in time");
        }
    }
}

type Waiting = (Conn, Outbox, oneshot::Sender<bool>);

/// Carries messages between the connections and the worker of one room.
struct RoomTask {
    hub: Arc<Hub>,
    /// Into this room.
    way: Way,
    code: String,
    guests: HashMap<Conn, Outbox>,
    waiting: HashMap<Conn, oneshot::Sender<bool>>,
    /// What the worker did not get yet.
    next: VecDeque<Input>,
}

impl RoomTask {
    async fn run(mut self, mut worker: Worker, mut inputs: mpsc::Receiver<ToRoom>) {
        let ended = self.carry(&mut worker, &mut inputs).await;
        // From here on, nobody finds the way in any more.
        self.hub.rooms.lock().await.remove(&self.code);
        inputs.close();
        if !ended {
            eprintln!("a room stopped working and was closed");
            let message = "this room stopped working; try to come back to your seat";
            for (_, outbox) in self.guests.drain() {
                let _ = outbox.tx.send(Out::Close(Goodbye::Broken, message.into()));
            }
        }
    }

    /// Returns whether the room ended as it should.
    async fn carry(&mut self, worker: &mut Worker, inputs: &mut mpsc::Receiver<ToRoom>) -> bool {
        let mut beat = interval(BEAT);
        beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut heard = Instant::now();
        let mut number = 0;
        loop {
            tokio::select! {
                output = worker.output.recv() => match output {
                    Some(Output::Beat { .. }) => heard = Instant::now(),
                    Some(Output::End { forget }) => {
                        if let Some(store) = self.hub.store().filter(|_| forget) {
                            if let Err(e) = store.forget(&self.code).await {
                                eprintln!("a room could not be deleted: {e}");
                            }
                        }
                        return true;
                    }
                    Some(output) => self.deliver(output).await,
                    None => return false,
                },
                permit = worker.input.reserve(), if !self.next.is_empty() => {
                    let input = self.next.pop_front().expect("checked");
                    // If the worker is gone, its output ends, too.
                    if let Ok(permit) = permit {
                        permit.send(input);
                    }
                }
                // While something does not fit into the worker, nothing new is read.
                Some(input) = inputs.recv(), if self.next.is_empty() => match input {
                    ToRoom::Enter { conn, id, entry, outbox, answer } => {
                        self.guests.insert(conn, outbox);
                        self.waiting.insert(conn, answer);
                        self.next.push_back(Input::Enter { conn, id, entry });
                    }
                    ToRoom::Input(input) => {
                        if let Input::Gone { conn } = input {
                            self.guests.remove(&conn);
                        }
                        self.next.push_back(input);
                    }
                },
                _ = beat.tick() => {
                    if heard.elapsed() > STUCK {
                        return false;
                    }
                    // Somebody can disappear while they come in.
                    let gone: Vec<Conn> = self.guests.iter().filter(|(_, g)| g.tx.is_closed()).map(|(c, _)| *c).collect();
                    for conn in gone {
                        self.guests.remove(&conn);
                        self.next.push_back(Input::Gone { conn });
                    }
                    number += 1;
                    let _ = worker.input.try_send(Input::Beat { number });
                }
            }
        }
    }

    async fn deliver(&mut self, output: Output) {
        match output {
            Output::Entered { conn } => {
                if let Some(answer) = self.waiting.remove(&conn) {
                    let _ = answer.send(true);
                }
            }
            Output::Refused { conn } => {
                self.guests.remove(&conn);
                if let Some(answer) = self.waiting.remove(&conn) {
                    let _ = answer.send(false);
                }
            }
            Output::Send { conn, text } => {
                let keeps_up = self.guests.get(&conn).is_none_or(|g| g.send(text));
                if !keeps_up {
                    let message = "you read too slowly".to_string();
                    if let Some(g) = self.guests.remove(&conn) {
                        let _ = g.tx.send(Out::Close(Goodbye::TooSlow, message));
                    }
                    self.next.push_back(Input::Gone { conn });
                }
            }
            Output::Flush { conn } => {
                if let Some(g) = self.guests.get(&conn) {
                    let _ = g.tx.send(Out::Flush(self.way.clone()));
                }
            }
            Output::Close { conn, code, message } => {
                if let Some(g) = self.guests.remove(&conn) {
                    let _ = g.tx.send(Out::Close(code, message));
                }
            }
            Output::Save { text } => {
                if let Some(store) = self.hub.store() {
                    if let Err(e) = store.save(&self.code, text).await {
                        eprintln!("a room could not be saved: {e}");
                    }
                }
            }
            Output::Beat { .. } | Output::End { .. } => {}
        }
    }
}

fn no_room() -> Failure {
    Failure::new(ErrorCode::NoRoom, "there is no such room")
}

fn new_code() -> String {
    let mut random = crate::random();
    let mut code = String::new();
    while code.len() < CODE_LENGTH {
        let mut byte = [0];
        random(&mut byte);
        // 31 letters: the last eight values of a byte would favour some of them.
        if byte[0] < 248 {
            code.push(CODE_LETTERS[byte[0] as usize % CODE_LETTERS.len()] as char);
        }
    }
    code
}

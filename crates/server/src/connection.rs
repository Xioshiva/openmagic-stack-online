//! One client, from its first message to its last.

use crate::hub::{Guest, Hub, Out, Outbox, ToRoom, Way};
use crate::limits::{Bucket, Ticket};
use axum::extract::ws::{CloseFrame, Message as Frame, WebSocket};
use flate2::{write::GzEncoder, Compression};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use online_protocol::*;
use online_room::{Conn, Entry, Input, Who};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};
use tokio::time::{interval, timeout, Instant};

/// Time for the first message, and for taking a seat.
const GREETING: Duration = Duration::from_secs(10);
const SEATING: Duration = Duration::from_secs(600);
/// How often the server asks whether the client is still there, and how long it may be silent.
const PING: Duration = Duration::from_secs(15);
const SILENT: Duration = Duration::from_secs(45);
/// How long sending one message may take.
const SENDING: Duration = Duration::from_secs(30);

/// What the reading and the writing half share.
#[derive(Default)]
struct Shared {
    gzip: AtomicBool,
    room: Mutex<Option<Way>>,
    /// The writing half is done, so reading makes no sense any more.
    over: Notify,
}

pub async fn run(socket: WebSocket, hub: Arc<Hub>, ticket: Ticket) {
    let conn = hub.new_conn();
    let (sink, stream) = socket.split();
    let (tx, rx) = mpsc::unbounded_channel();
    let outbox = Outbox {
        tx,
        waiting: Arc::new(AtomicUsize::new(0)),
    };
    let shared = Arc::new(Shared::default());
    let writer = tokio::spawn(write(sink, rx, outbox.waiting.clone(), shared.clone(), conn));
    let a_second = hub.config.requests;
    let mut reader = Reader {
        conn,
        hub,
        ticket,
        outbox,
        shared: shared.clone(),
        requests: Bucket::new(a_second.saturating_mul(3), a_second.into()),
        may_create: false,
    };
    let why = tokio::select! {
        why = reader.read(stream) => why,
        () = shared.over.notified() => None,
    };
    // A room that still counts on this connection has to know.
    let way = shared.room.lock().unwrap().take();
    if let Some(way) = way {
        let _ = way.send(ToRoom::Input(Input::Gone { conn })).await;
    }
    if let Some((code, message)) = why {
        let _ = reader.outbox.tx.send(Out::Close(code, message.into()));
    }
    drop(reader);
    let _ = timeout(SENDING, writer).await;
}

struct Reader {
    conn: Conn,
    hub: Arc<Hub>,
    ticket: Ticket,
    outbox: Outbox,
    shared: Arc<Shared>,
    requests: Bucket,
    /// Whether they may make rooms.
    may_create: bool,
}

type End = Option<(Goodbye, &'static str)>;

impl Reader {
    /// Returns what to tell the client, if it is not gone already.
    async fn read(&mut self, mut stream: SplitStream<WebSocket>) -> End {
        let started = Instant::now();
        let mut greeted = false;
        loop {
            let seated = self.shared.room.lock().unwrap().is_some();
            let limit = match (greeted, seated) {
                (false, _) => GREETING.saturating_sub(started.elapsed()),
                (true, false) => SEATING.saturating_sub(started.elapsed()).min(SILENT),
                (true, true) => SILENT,
            };
            let text = match timeout(limit, stream.next()).await {
                Err(_) => return Some((Goodbye::TooSlow, "you said nothing for too long")),
                Ok(None | Some(Err(_)) | Some(Ok(Frame::Close(_)))) => return None,
                Ok(Some(Ok(Frame::Text(text)))) => text,
                // Pings and answers to ours cost a little, so that nobody floods us with them.
                Ok(Some(Ok(Frame::Ping(_) | Frame::Pong(_)))) => {
                    if !self.requests.take(1) {
                        return Some((Goodbye::TooMany, "too many messages"));
                    }
                    continue;
                }
                Ok(Some(Ok(Frame::Binary(_)))) => {
                    return Some((Goodbye::TooMany, "only text messages, please"));
                }
            };
            // Whoever goes on and on after that is not worth an answer each time.
            if !self.requests.take(0) {
                return Some((Goodbye::TooMany, "too many messages"));
            }
            let Numbered { id, request } = match Numbered::read(&text) {
                Ok(r) => r,
                Err(e) => {
                    self.requests.take(5);
                    self.fail(e);
                    if !greeted {
                        return Some((Goodbye::TooMany, "say hello first"));
                    }
                    continue;
                }
            };
            if !self.requests.take(request.cost()) {
                self.fail(Failure::new(ErrorCode::TooFast, "you send too much; slow down").with_id(id));
                // Reading nothing for a moment slows the client down, too.
                tokio::time::sleep(Duration::from_millis(250)).await;
                continue;
            }
            match request {
                Request::Hello {
                    protocol, gzip, key, ..
                } if !greeted => {
                    if let Err(e) = self.greet(protocol, gzip, key) {
                        self.fail(e.with_id(id));
                        return Some((Goodbye::TooMany, "see the error before this"));
                    }
                    greeted = true;
                    self.done(id);
                }
                _ if !greeted => {
                    self.fail(Failure::new(ErrorCode::BadRequest, "say hello first").with_id(id));
                    return Some((Goodbye::TooMany, "say hello first"));
                }
                request => self.pass_on(id, request).await,
            }
        }
    }

    fn greet(&mut self, protocol: u32, gzip: bool, key: Option<String>) -> Result<(), Failure> {
        if protocol != PROTOCOL {
            let message = format!("this server speaks protocol {PROTOCOL}, you speak {protocol}");
            return Err(Failure::new(ErrorCode::Protocol, message));
        }
        self.shared.gzip.store(gzip, Ordering::Relaxed);
        self.may_create = self.key_fits(key)?;
        self.send(&Message::Welcome(Welcome {
            protocol: PROTOCOL,
            server: env!("CARGO_PKG_VERSION").into(),
            formats: self.hub.cards.formats.to_vec(),
            bots: rules_bots::NAMES.iter().map(|n| n.to_string()).collect(),
            cards: self.hub.cards.db.len(),
            card_set: self.hub.config.cards.name().into(),
            key_needed: self.hub.config.key.is_some(),
            can: CAN.map(String::from).to_vec(),
        }));
        Ok(())
    }
    /// A wrong key is an error, so that nobody wonders later. None is fine for joining.
    fn key_fits(&self, key: Option<String>) -> Result<bool, Failure> {
        let (Some(wanted), Some(given)) = (&self.hub.config.key, &key) else {
            return Ok(self.hub.config.key.is_none());
        };
        if !self.ticket.may_try() {
            return Err(too_many_tries());
        }
        // Comparing hashes takes equally long for every wrong key.
        match Sha256::digest(given.as_bytes()) == Sha256::digest(wanted.as_bytes()) {
            true => Ok(true),
            false => Err(Failure::new(ErrorCode::Key, "this is not the key of this server")),
        }
    }

    async fn pass_on(&mut self, id: Option<Id>, request: Request) {
        let way = self.shared.room.lock().unwrap().clone();
        let done = match (way, request) {
            (_, Request::Hello { .. }) => Err(Failure::new(ErrorCode::BadRequest, "you said hello already")),
            (Some(way), request) => {
                let input = Input::Request {
                    conn: self.conn,
                    id,
                    request,
                };
                // If the room is gone, the goodbye is on its way.
                let _ = way.send(ToRoom::Input(input)).await;
                return;
            }
            (None, Request::Ping {}) => {
                self.done(id);
                return;
            }
            (None, Request::Create { name, figure, options }) => self.create(id, Who { name, figure }, options).await,
            (None, Request::Join { room, name, figure }) => {
                self.enter(id, &room, Entry::Join(Who { name, figure })).await
            }
            (None, Request::Attach { room, key }) => self.enter(id, &room, Entry::Attach { key }).await,
            (
                None,
                Request::Resume {
                    room,
                    token,
                    seen,
                    game,
                },
            ) => self.enter(id, &room, Entry::Resume { token, seen, game }).await,
            (None, _) => Err(Failure::new(ErrorCode::BadRequest, "you are in no room")),
        };
        match done {
            Ok(way) => *self.shared.room.lock().unwrap() = way,
            Err(e) => self.fail(e.with_id(id)),
        }
    }

    async fn create(&mut self, id: Option<Id>, who: Who, options: Options) -> Result<Option<Way>, Failure> {
        if !self.may_create {
            return Err(Failure::new(
                ErrorCode::Key,
                "making a room on this server needs its key",
            ));
        }
        if !self.ticket.may_try() {
            return Err(too_many_tries());
        }
        self.hub.create(self.guest(id), who, options).await
    }

    async fn enter(&mut self, id: Option<Id>, room: &str, entry: Entry) -> Result<Option<Way>, Failure> {
        if !self.ticket.may_try() {
            return Err(too_many_tries());
        }
        let way = self.hub.enter(self.guest(id), room, entry).await?;
        if way.is_some() {
            self.ticket.was_right();
        }
        Ok(way)
    }

    fn guest(&self, id: Option<Id>) -> Guest {
        Guest {
            conn: self.conn,
            id,
            outbox: self.outbox.clone(),
        }
    }

    fn send(&self, message: &Message) {
        let text = message.to_json();
        self.outbox.waiting.fetch_add(text.len(), Ordering::Relaxed);
        let _ = self.outbox.tx.send(Out::Text(text));
    }
    fn done(&self, id: Option<Id>) {
        if let Some(id) = id {
            self.send(&Message::Done { id, notes: vec![] });
        }
    }
    fn fail(&self, failure: Failure) {
        self.send(&Message::Error(failure));
    }
}

fn too_many_tries() -> Failure {
    Failure::new(ErrorCode::TooFast, "too many tries from your address; wait a minute")
}

async fn write(
    mut sink: SplitSink<WebSocket, Frame>,
    mut out: mpsc::UnboundedReceiver<Out>,
    waiting: Arc<AtomicUsize>,
    shared: Arc<Shared>,
    conn: Conn,
) {
    let mut ping = interval(PING);
    ping.tick().await;
    loop {
        let next = tokio::select! {
            out = out.recv() => out,
            _ = ping.tick() => {
                if !sent(sink.send(Frame::Ping(Default::default()))).await {
                    break;
                }
                continue;
            }
        };
        let done = match next {
            Some(Out::Text(text)) => {
                let size = text.len();
                let frame = match shared.gzip.load(Ordering::Relaxed) && size >= GZIP_FROM {
                    true => Frame::Binary(compress(text.as_bytes()).into()),
                    false => Frame::Text(text.into()),
                };
                let done = sent(sink.send(frame)).await;
                waiting.fetch_sub(size, Ordering::Relaxed);
                done
            }
            Some(Out::Flush(way)) => way.send(ToRoom::Input(Input::Sent { conn })).await.is_ok(),
            Some(Out::Close(code, message)) => {
                let text = Message::Bye { code, message }.to_json();
                let _ = sent(sink.send(Frame::Text(text.into()))).await;
                // Some libraries drop the last message when they read this.
                let reason = code.name().into();
                let frame = CloseFrame { code: 1000, reason };
                let _ = sent(sink.send(Frame::Close(Some(frame)))).await;
                break;
            }
            None => break,
        };
        if !done {
            break;
        }
    }
    shared.over.notify_one();
}

async fn sent(sending: impl std::future::Future<Output = Result<(), axum::Error>>) -> bool {
    matches!(timeout(SENDING, sending).await, Ok(Ok(())))
}

fn compress(text: &[u8]) -> Vec<u8> {
    let mut out = GzEncoder::new(Vec::with_capacity(text.len() / 6), Compression::new(3));
    out.write_all(text)
        .and_then(|_| out.finish())
        .expect("writing to memory works")
}

//! Everything behind Discord, against a real game server. `ONLINE_SERVER` is the path of its
//! program; without it, these tests do nothing.

use futures_util::{SinkExt, StreamExt};
use online_discord::ears::Ears;
use online_discord::matching::{Person, User};
use online_discord::server::{address, Place};
use serde_json::{json, Value};
use std::net::{TcpListener, TcpStream as Probe};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::{interval, sleep, timeout, Instant};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

const SOON: Duration = Duration::from_secs(10);

/// A server that stops with the test.
struct Server {
    process: Child,
    port: u16,
}

impl Server {
    fn start() -> Option<Server> {
        Server::start_at(free_port())
    }

    fn start_at(port: u16) -> Option<Server> {
        let Ok(program) = std::env::var("ONLINE_SERVER") else {
            eprintln!("skipped: set ONLINE_SERVER to the path of the program online-server");
            return None;
        };
        let process = Command::new(program)
            .args(["--listen", &format!("127.0.0.1:{port}"), "--no-data"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the server starts");
        let server = Server { process, port };
        for _ in 0..200 {
            if Probe::connect(("127.0.0.1", port)).is_ok() {
                return Some(server);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the server does not listen");
    }

    fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(7700);
    loop {
        let port = NEXT.fetch_add(1, Ordering::Relaxed);
        assert!(port < 7800, "no free port");
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

struct Player {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl Player {
    async fn connect(server: &Server) -> Player {
        let (socket, _) = connect_async(address(&server.address())).await.unwrap();
        let mut player = Player { socket };
        player
            .send(json!({"type": "hello", "protocol": 1, "client": "test"}))
            .await;
        player
    }

    async fn send(&mut self, message: Value) {
        self.socket.send(Frame::text(message.to_string())).await.unwrap();
    }

    async fn next(&mut self) -> Value {
        loop {
            if let Frame::Text(text) = self.socket.next().await.unwrap().unwrap() {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    async fn wait_for(&mut self, kind: &str) -> Value {
        let found = async {
            loop {
                let message = self.next().await;
                assert_ne!(message["type"], "error", "{message}");
                if message["type"] == kind {
                    return message;
                }
            }
        };
        timeout(SOON, found).await.expect(kind)
    }

    async fn new_key(&mut self) -> String {
        self.send(json!({"type": "voice_key"})).await;
        text(&self.wait_for("voice_key").await["key"])
    }

    /// The next message about a voice, if one comes in this time.
    async fn voice(&mut self, time: Duration) -> Option<(usize, f64)> {
        let message = timeout(time, self.wait_for("voice")).await.ok()?;
        Some((message["seat"].as_u64()? as usize, message["level"].as_f64()?))
    }

    /// Everything about voices until nothing comes for two seconds.
    async fn voices(mut self) -> Vec<(usize, f64)> {
        let mut all = vec![];
        while let Some(voice) = self.voice(Duration::from_secs(2)).await {
            all.push(voice);
        }
        all
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_string()
}

/// Ann, who is the host, and Ben, with the code of their room.
async fn two_players(server: &Server) -> (Player, Player, String) {
    let mut ann = Player::connect(server).await;
    ann.send(json!({"type": "create", "name": "Ann"})).await;
    let room = text(&ann.wait_for("seated").await["room"]);
    let mut ben = Player::connect(server).await;
    ben.send(json!({"type": "join", "room": room, "name": "Ben"})).await;
    ben.wait_for("seated").await;
    (ann, ben, room)
}

fn place(at: &str, room: &str, key: &str) -> Place {
    let (url, room, key) = (address(at), room.into(), key.into());
    Place { url, room, key }
}

fn person(user: User, names: &[&str]) -> Person {
    let names = names.iter().map(|n| n.to_string()).collect();
    Person { user, names }
}

/// Something like speech: a voice that swells and fades four times a second, in stereo.
fn speech(piece: usize, loudness: f32) -> Vec<i16> {
    let sample = |i: usize| {
        let t = (piece * 960 + i) as f32 / 48_000.0;
        let syllable = 0.6 + 0.4 * (t * 4.0 * std::f32::consts::TAU).sin();
        let voice = (t * 180.0 * std::f32::consts::TAU).sin() + 0.5 * (t * 900.0 * std::f32::consts::TAU).sin();
        (voice / 1.5 * syllable * loudness * 32767.0) as i16
    };
    (0..960).flat_map(|i| [sample(i); 2]).collect()
}

/// Plays voices as Discord would hand them over: every 20 milliseconds whatever there is from
/// each speaker. `who` tells who speaks how loud in which piece.
async fn play(ears: &Ears, pieces: usize, who: impl Fn(usize) -> Vec<(User, f32)>) {
    let mut clock = interval(Duration::from_millis(20));
    for piece in 0..pieces {
        clock.tick().await;
        let sounds: Vec<(User, Vec<i16>)> = who(piece).into_iter().map(|(u, l)| (u, speech(piece, l))).collect();
        ears.hear(&sounds);
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + SOON;
    while !done() {
        assert!(Instant::now() < end, "{what}");
        sleep(Duration::from_millis(20)).await;
    }
}

fn knows_players(ears: &Ears, count: usize) -> bool {
    ears.with(|l| l.table().len() == count)
}

#[tokio::test(flavor = "multi_thread")]
async fn both_players_see_who_speaks() {
    let Some(server) = Server::start() else { return };
    let (mut ann, ben, room) = two_players(&server).await;
    let key = ann.new_key().await;
    // People type codes as they like.
    let (ears, _over) = Ears::attach(place(&server.address(), &room.to_lowercase(), &key))
        .await
        .unwrap();
    ears.with(|l| {
        l.set_people(vec![
            person(11, &["~ANN~", "ann.the.great"]),
            person(12, &["xX_dragon_Xx"]),
            person(13, &["Listener"]),
        ]);
    });
    until("the seats arrive", || knows_players(&ears, 2)).await;
    assert_eq!(ears.with(|l| l.claim(12, 2)), Ok(Some("Ben".into())));
    let (ann, ben) = (tokio::spawn(ann.voices()), tokio::spawn(ben.voices()));
    // Ann speaks for two seconds, and Ben for two, half of that at the same time. Ann is
    // louder. Somebody without a seat speaks all the time.
    let began = Instant::now();
    play(&ears, 200, |piece| {
        let mut who = vec![(13, 0.5)];
        who.extend((0..100).contains(&piece).then_some((11, 0.4)));
        who.extend((50..150).contains(&piece).then_some((12, 0.02)));
        who
    })
    .await;
    // One message when a mouth opens, and then at most eight a second: for the two seconds, the
    // fifth of a second that it stays open after them, and until the next message may go out.
    // How many it really is depends on the timer of the system. A slow computer takes longer.
    let late = began.elapsed().saturating_sub(Duration::from_secs(4));
    let open = Duration::from_millis(2000 + 200 + 125 + 20) + late;
    let most = 1 + (open.as_secs_f64() * 8.0) as usize;
    for told in [ann.await.unwrap(), ben.await.unwrap()] {
        let of = |seat| -> Vec<f64> { told.iter().filter(|(s, _)| *s == seat).map(|(_, l)| *l).collect() };
        let (ann, ben) = (of(0), of(1));
        assert_eq!(told.len(), ann.len() + ben.len(), "only these two: {told:?}");
        for voice in [&ann, &ben] {
            assert!(
                (5..=most).contains(&voice.len()),
                "{} messages, not 5 to {most}",
                voice.len()
            );
            assert_eq!(voice.iter().position(|l| *l == 0.0), Some(voice.len() - 1), "{voice:?}");
        }
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        assert!(mean(&ann) > mean(&ben) + 0.2, "{ann:?} {ben:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_key_ends_it_for_good() {
    let Some(server) = Server::start() else { return };
    let (mut ann, mut ben, room) = two_players(&server).await;
    let key = ann.new_key().await;
    let (ears, over) = Ears::attach(place(&server.address(), &room, &key)).await.unwrap();
    ears.with(|l| l.set_people(vec![person(1, &["Ben"])]));
    until("the seats arrive", || knows_players(&ears, 2)).await;
    play(&ears, 5, |_| vec![(1, 0.5)]).await;
    assert!(ben
        .voice(SOON)
        .await
        .is_some_and(|(seat, level)| seat == 1 && level > 0.0));

    ann.new_key().await;
    let why = timeout(SOON, over).await.expect("it ends").unwrap();
    assert!(why.contains("new key"), "{why}");
    // Until the server notices the silence.
    while ben.voice(Duration::from_millis(1500)).await.is_some() {}
    play(&ears, 150, |_| vec![(1, 0.5)]).await;
    assert_eq!(ben.voice(Duration::from_millis(500)).await, None);

    let again = Ears::attach(place(&server.address(), &room, &key)).await;
    let why = again.err().expect("the old key is worth nothing");
    assert!(why.contains("key"), "{why}");
    assert!(!why.contains(&key));
}

/// Passes connections on to the server, until it is told to cut them.
async fn bad_network(server: &Server) -> (String, watch::Sender<bool>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let here = listener.local_addr().unwrap().to_string();
    let (cut, state) = watch::channel(false);
    let there = server.address();
    tokio::spawn(async move {
        while let Ok((mut near, _)) = listener.accept().await {
            let (there, mut state) = (there.clone(), state.clone());
            tokio::spawn(async move {
                if *state.borrow() {
                    return;
                }
                let mut far = TcpStream::connect(there).await.unwrap();
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                    _ = state.wait_for(|cut| *cut) => {}
                }
            });
        }
    });
    (here, cut)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_comes_back() {
    let Some(server) = Server::start() else { return };
    let (mut ann, mut ben, room) = two_players(&server).await;
    let key = ann.new_key().await;
    let (network, cut) = bad_network(&server).await;
    let (ears, mut over) = Ears::attach(place(&network, &room, &key)).await.unwrap();
    ears.with(|l| l.set_people(vec![person(1, &["Ann"]), person(2, &["Cat"])]));
    until("the seats arrive", || knows_players(&ears, 2)).await;

    cut.send(true).unwrap();
    until("the loss is noticed", || ears.is_away()).await;
    // Meanwhile somebody else takes a seat.
    ben.send(json!({"type": "leave"})).await;
    let mut cat = Player::connect(&server).await;
    cat.send(json!({"type": "join", "room": room, "name": "Cat"})).await;
    cat.wait_for("seated").await;
    play(&ears, 60, |_| vec![(1, 0.5)]).await;
    cut.send(false).unwrap();
    until("the connection is back", || !ears.is_away()).await;
    until("the new player is known", || {
        ears.with(|l| l.table().iter().any(|(_, name, who)| *name == "Cat" && who.is_some()))
    })
    .await;
    play(&ears, 10, |_| vec![(2, 0.5)]).await;
    let (_, level) = ann.voice(SOON).await.expect("a voice after the loss");
    assert!(level > 0.0);

    // The server starts again and knows nothing of the room.
    assert!(over.try_recv().is_err());
    let port = server.port;
    drop(server);
    until("the loss is noticed", || ears.is_away()).await;
    let _server = Server::start_at(port);
    let why = timeout(SOON, over).await.expect("it gives up").unwrap();
    assert!(why.contains("no such room"), "{why}");
}

#[tokio::test]
async fn nobody_there() {
    // Nothing listens on this port.
    let port = free_port();
    let server = format!("127.0.0.1:{port}");
    let why = Ears::attach(place(&server, "KXP7QD", "a-secret")).await.err().unwrap();
    assert!(why.contains("cannot be reached"), "{why}");
    assert!(!why.contains("a-secret") && !why.contains(&server), "{why}");
    // With a certificate it does not work here either, but it fails in good order.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("wss://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut socket, _) = listener.accept().unwrap();
        socket.write_all(b"this is not TLS").unwrap();
        // Stays until the other side goes. Closed with something unread in it, a socket on Windows
        // throws away what was sent.
        while socket.read(&mut [0; 1000]).is_ok_and(|n| n > 0) {}
    });
    let why = Ears::attach(place(&server, "KXP7QD", "a-secret")).await.err().unwrap();
    assert!(why.contains("certificate"), "{why}");
}

//! Runs a room and nothing else, in a thread or in a process of its own. Then
//! a game that needs endless time or memory only takes its own room with it.

use crate::config::{CardSet, Rooms};
use online_protocol::{Failure, Id, Options};
use online_room::{Cards, Conn, Input, Output, Random, Room, Saved, Who};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::process::Stdio;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

/// How a room begins.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Open {
    Create {
        code: String,
        conn: Conn,
        id: Option<Id>,
        who: Who,
        options: Options,
    },
    /// The text from [`Output::Save`].
    Load { text: String },
}

/// The ways in and out of a running room. The room is gone when `output` ends.
pub struct Worker {
    pub input: mpsc::Sender<Input>,
    pub output: mpsc::Receiver<Output>,
    /// Drop it to end the room at once.
    _life: Option<tokio::process::Child>,
}

const WAITING: usize = 256;
/// The engine is recursive, and some games nest deeply.
const STACK: usize = 256 * 1024 * 1024;

/// What a room with a problem at its very start says.
fn refuse(open: &Open, failure: Failure) -> Vec<Output> {
    let Open::Create { conn, id, .. } = open else {
        return vec![Output::End { forget: false }];
    };
    let text = online_protocol::Message::Error(failure.with_id(*id)).to_json();
    vec![
        Output::Send { conn: *conn, text },
        Output::Refused { conn: *conn },
        Output::End { forget: true },
    ]
}

/// Runs a room until it ends, or until nobody can send it anything.
fn work(cards: Cards, random: Random, open: Open, input: Receiver<Input>, mut output: impl FnMut(Output) -> bool) {
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let room = match open.clone() {
        Open::Create {
            code,
            conn,
            id,
            who,
            options,
        } => Room::create(cards, random, now(), code, conn, id, who, options),
        Open::Load { text } => {
            let broken = |e: String| {
                crate::note!("a saved room cannot go on: {e}");
                Failure::new(online_protocol::ErrorCode::Broken, e)
            };
            Saved::read(&text)
                .and_then(|s| Room::load(cards, random, now(), s))
                .map_err(broken)
        }
    };
    let mut room = match room {
        Ok(room) => room,
        Err(failure) => {
            refuse(&open, failure).into_iter().all(output);
            return;
        }
    };
    room.tick(now());
    loop {
        if !room.take_output().into_iter().all(&mut output) || room.ended() {
            return;
        }
        let wait = room.next().map_or(Duration::from_secs(3600), |t| {
            Duration::from_millis(t.saturating_sub(now()))
        });
        match input.recv_timeout(wait) {
            Ok(i) => room.handle(now(), i),
            Err(RecvTimeoutError::Timeout) => room.tick(now()),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

pub fn start(rooms: &Rooms, set: CardSet, cards: &Cards, open: Open) -> Result<Worker, String> {
    match rooms {
        Rooms::Threads => in_thread(cards.clone(), open),
        Rooms::Processes { program, memory_mb } => in_process(program, *memory_mb, set, open),
    }
}

fn in_thread(cards: Cards, open: Open) -> Result<Worker, String> {
    let (input, mut from_hub) = mpsc::channel::<Input>(WAITING);
    let (to_room, from_bridge) = sync_channel::<Input>(WAITING);
    let (to_hub, output) = mpsc::channel(WAITING);
    // The standard channel can wait with a time limit, and the other one is for async code.
    std::thread::spawn(move || while from_hub.blocking_recv().is_some_and(|i| to_room.send(i).is_ok()) {});
    let room = std::thread::Builder::new().stack_size(STACK);
    let run = move || {
        work(cards, crate::random(), open, from_bridge, |o| {
            to_hub.blocking_send(o).is_ok()
        })
    };
    room.spawn(run).map_err(|e| e.to_string())?;
    Ok(Worker {
        input,
        output,
        _life: None,
    })
}

fn in_process(program: &std::path::Path, memory_mb: u64, set: CardSet, open: Open) -> Result<Worker, String> {
    let mut command = tokio::process::Command::new(program);
    command.args(["room", set.name(), &memory_mb.to_string()]);
    command.env_clear().kill_on_drop(true);
    // Windows programs need this one to find their libraries and random numbers.
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    // Ctrl+C and the closing of the window reach every program in it. The server then lets the rooms save their games first, so
    // they must not hear of it themselves. When the server is gone, their input ends, and so do they.
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    let mut child = command.spawn().map_err(|e| format!("{}: {e}", program.display()))?;
    let mut stdin = child.stdin.take().expect("it is piped");
    let mut lines = BufReader::new(child.stdout.take().expect("it is piped")).lines();
    let (input, mut from_hub) = mpsc::channel::<Input>(WAITING);
    let (to_hub, output) = mpsc::channel(WAITING);
    tokio::spawn(async move {
        let mut line = serde_json::to_string(&open).expect("plain data");
        loop {
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() {
                return;
            }
            match from_hub.recv().await {
                Some(i) => line = serde_json::to_string(&i).expect("plain data"),
                None => return,
            }
        }
    });
    tokio::spawn(async move {
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(o) = serde_json::from_str(&line) else {
                crate::note!("a room said something odd");
                return;
            };
            if to_hub.send(o).await.is_err() {
                return;
            }
        }
    });
    Ok(Worker {
        input,
        output,
        _life: Some(child),
    })
}

/// The other end of a process: reads from the standard input, writes to the standard output.
pub fn run_room(set: CardSet) -> Result<(), String> {
    let mut lines = std::io::stdin().lock().lines();
    let first = lines.next().ok_or("nothing to do")?.map_err(|e| e.to_string())?;
    drop(lines);
    let open: Open = serde_json::from_str(&first).map_err(|e| e.to_string())?;
    let (to_room, input) = sync_channel(WAITING);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let input = serde_json::from_str(&line);
            if input.map_or(true, |i| to_room.send(i).is_err()) {
                return;
            }
        }
    });
    let mut out = std::io::stdout().lock();
    let run = std::thread::Builder::new().stack_size(STACK);
    let (to_out, outputs) = sync_channel::<Output>(WAITING);
    let room = move || work(set.load(), crate::random(), open, input, |o| to_out.send(o).is_ok());
    run.spawn(room).map_err(|e| e.to_string())?;
    for o in outputs {
        let line = serde_json::to_string(&o).expect("plain data");
        let written = writeln!(out, "{line}").and_then(|_| out.flush());
        if written.is_err() {
            break;
        }
    }
    Ok(())
}

/// Lets this process use only so much memory. What goes beyond ends it.
#[cfg(unix)]
pub fn limit_memory(megabytes: u64) -> Result<(), String> {
    // The stack of the room only counts where it is used, but its address space counts at once.
    let bytes = (megabytes << 20) + STACK as u64;
    rlimit::setrlimit(rlimit::Resource::AS, bytes, bytes).map_err(|e| e.to_string())
}

#[cfg(windows)]
pub fn limit_memory(megabytes: u64) -> Result<(), String> {
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let failed = || Err(std::io::Error::last_os_error().to_string());
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.ProcessMemoryLimit = (megabytes as usize) << 20;
    let size = std::mem::size_of_val(&limits) as u32;
    // Safety: plain calls with valid pointers. The handle stays open, because the limit ends with it.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return failed();
        }
        let info = (&raw const limits).cast();
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, info, size) == 0
            || AssignProcessToJobObject(job, GetCurrentProcess()) == 0
        {
            return failed();
        }
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
pub fn limit_memory(_: u64) -> Result<(), String> {
    Err("not possible on this system".into())
}

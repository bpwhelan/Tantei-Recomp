use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener as StdListener},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

use crate::{
    dialogue::{Alphabet, default_font},
    library::Game,
    tools::Log,
};
use anyhow::Result;
use anyhow::{Context, ensure};
use futures_util::{SinkExt, StreamExt};
use std::{
    ffi::c_void,
    io::{self, BufRead, BufReader},
    os::windows::ffi::OsStrExt,
    path::Path,
    process::{Command, ExitStatus, Stdio},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{broadcast, watch},
    task::JoinSet,
    time::timeout,
};
use tokio_tungstenite::{accept_async, tungstenite::Message};

pub const PORT: u16 = 6677;
pub const URL: &str = "ws://127.0.0.1:6677/";

// Inspect the local game module's export table without running its entry point.
fn supports_text(dll: &Path) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const i8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }
    let path: Vec<_> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let module = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), 1);
        if module.is_null() {
            return false;
        }
        let supported = !GetProcAddress(module, c"tantei_text_version".as_ptr()).is_null();
        FreeLibrary(module);
        supported
    }
}

pub fn play(cmd: &mut Command, game: Game, dir: &Path, log: Log) -> Result<ExitStatus> {
    ensure!(
        supports_text(&dir.join(format!("{}_code.dll", game.stem()))),
        "This game build has no dialogue hook. Rebuild a supported base game or install the updated game DLL."
    );
    let hook = TextHook::start(PORT)
        .with_context(|| format!("Could not start the text server at {URL}"))?;
    let romfs = dir.join(game.data()).join("romfs");
    let mut font = default_font(game, &dir.join(format!("{}.ini", game.stem())));
    let mut alphabet = Alphabet::load(&romfs, font)?;
    let (reader, writer) = io::pipe()?;
    cmd.env("TANTEI_TEXT_STREAM", "1")
        .stdout(Stdio::from(writer.try_clone()?))
        .stderr(Stdio::from(writer));
    let mut child = cmd.spawn()?;
    // Close the parent's copies so the reader sees EOF when the game exits.
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    log(&format!("Streaming dialogue at ws://{}/", hook.address));
    let mut previous = String::new();
    let mut bytes = Vec::new();
    let mut reader = BufReader::new(reader);
    let result = (|| -> io::Result<()> {
        loop {
            bytes.clear();
            if reader.read_until(b'\n', &mut bytes)? == 0 {
                break;
            }
            let line = String::from_utf8_lossy(&bytes);
            let line = line.trim_end();
            if let Some(record) = line.strip_prefix("TANTEI-TEXT/1 ") {
                if let Some(text) = alphabet.decode(record)
                    && previous != text
                {
                    hook.publish(&text);
                    previous = text;
                }
            } else {
                if let Some((path, _)) = line
                    .strip_prefix("romfs: /")
                    .and_then(|s| s.split_once(" ("))
                {
                    let observed = ["font.txt", "font_gl.txt", "font_ch.txt", "font_ftv1_2.txt"]
                        .into_iter()
                        .find(|&name| name == path);
                    if let Some(name) = observed
                        && name != font
                        && let Ok(loaded) = Alphabet::load(&romfs, name)
                    {
                        alphabet = loaded;
                        font = name;
                    }
                }
                eprintln!("{line}");
            }
        }
        Ok(())
    })();
    drop(reader);
    let status = child.wait()?;
    result?;
    Ok(status)
}

struct Feed {
    latest: Option<Arc<str>>,
    results: broadcast::Sender<Arc<str>>,
}

pub struct TextHook {
    pub address: SocketAddr,
    feed: Arc<Mutex<Feed>>,
    stop: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl TextHook {
    pub fn start(port: u16) -> Result<Self> {
        let listener = StdListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let listener = {
            let _guard = runtime.enter();
            TcpListener::from_std(listener)?
        };
        let (results, _) = broadcast::channel(64);
        let feed = Arc::new(Mutex::new(Feed {
            latest: None,
            results,
        }));
        let (stop, shutdown) = watch::channel(false);
        let shared_feed = feed.clone();
        let thread = thread::Builder::new()
            .name("text-hook".into())
            .spawn(move || {
                runtime.block_on(serve(listener, shared_feed, shutdown));
            })?;
        Ok(Self {
            address,
            feed,
            stop,
            thread: Some(thread),
        })
    }

    pub fn publish(&self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let mut feed = self.feed.lock().unwrap();
        let text: Arc<str> = Arc::from(text);
        feed.latest = Some(text.clone());
        let _ = feed.results.send(text);
    }
}

impl Drop for TextHook {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn serve(listener: TcpListener, feed: Arc<Mutex<Feed>>, mut stop: watch::Receiver<bool>) {
    let mut clients = JoinSet::new();
    loop {
        tokio::select! {
            _ = stop.changed() => break,
            _ = clients.join_next(), if !clients.is_empty() => {}
            result = listener.accept() => {
                let Ok((tcp, _)) = result else { break };
                if clients.len() < 32 {
                    let feed = feed.clone();
                    let stop = stop.clone();
                    clients.spawn(async move {
                        let _ = client(tcp, feed, stop).await;
                    });
                }
            }
        }
    }
    if timeout(Duration::from_millis(200), async {
        while clients.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        clients.shutdown().await;
    }
}

async fn client(
    tcp: TcpStream,
    feed: Arc<Mutex<Feed>>,
    mut stop: watch::Receiver<bool>,
) -> Result<()> {
    let mut stream = timeout(Duration::from_secs(2), accept_async(tcp)).await??;
    let (latest, mut messages) = {
        let feed = feed.lock().unwrap();
        (feed.latest.clone(), feed.results.subscribe())
    };
    if let Some(latest) = latest {
        stream.send(Message::Text(latest.as_ref().into())).await?;
    }
    loop {
        tokio::select! {
            _ = stop.changed() => {
                let _ = stream.close(None).await;
                break;
            }
            next = messages.recv() => match next {
                Ok(text) => stream.send(Message::Text(text.as_ref().into())).await?,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = stream.next() => match incoming {
                Some(Ok(Message::Close(_))) => {
                    let _ = stream.flush().await;
                    break;
                }
                Some(Ok(Message::Ping(_))) => stream.flush().await?,
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error.into()),
                None => break,
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::connect_async;

    #[tokio::test]
    async fn replays_and_streams_utf8_then_completes_client_close() {
        let hook = TextHook::start(0).unwrap();
        hook.publish("おはよう");
        let exercise = async {
            let (mut client, _) = connect_async(format!("ws://{}/", hook.address))
                .await
                .unwrap();
            let frame = client.next().await.unwrap().unwrap();
            assert_eq!(frame.into_text().unwrap(), "おはよう");
            hook.publish("次のメッセージ\n続き");
            let frame = client.next().await.unwrap().unwrap();
            assert_eq!(frame.into_text().unwrap(), "次のメッセージ\n続き");
            client.close(None).await.unwrap();
            assert!(matches!(client.next().await, Some(Ok(Message::Close(_)))));
        };
        timeout(Duration::from_secs(4), exercise).await.unwrap();
    }
}

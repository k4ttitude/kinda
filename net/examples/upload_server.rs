//! File transfer on this computer, to try its page in a browser:
//!
//! ```sh
//! cargo run -p kinda-net --example upload_server -- /tmp/received
//! ```

use std::{
    fs,
    future::Future,
    io::{Error, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    pin::pin,
    task::{Context, Poll, Waker},
};

use kinda_net::upload::{Door, Refusal, Served, Shelf, head, serve};

struct Socket(TcpStream);

impl embedded_io_async::ErrorType for Socket {
    type Error = Error;
}

impl embedded_io_async::Read for Socket {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        self.0.read(buf)
    }
}

impl embedded_io_async::Write for Socket {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        self.0.write(buf)
    }

    async fn flush(&mut self) -> Result<(), Error> {
        self.0.flush()
    }
}

/// A folder. Only for a browser on this computer: it takes any name as it is,
/// but for the folders in it.
struct Folder {
    dir: PathBuf,
    open: Option<fs::File>,
}

impl Shelf for Folder {
    async fn begin(&mut self, name: &str, size: u64) -> Result<(), Refusal> {
        let name = name.rsplit(['/', '\\']).next().filter(|n| n.contains('.') && !n.starts_with('.')).ok_or(Refusal::Kind)?;
        println!("{name}: {size} bytes");
        self.open = Some(fs::File::create(self.dir.join(name)).map_err(|_| Refusal::Card)?);
        Ok(())
    }

    async fn piece(&mut self, piece: Vec<u8>) -> Result<Vec<u8>, Refusal> {
        self.open.as_mut().ok_or(Refusal::Card)?.write_all(&piece).map_err(|_| Refusal::Card)?;
        Ok(piece)
    }

    async fn end(&mut self) -> Result<(), Refusal> {
        self.open = None;
        Ok(())
    }

    async fn abort(&mut self) {
        self.open = None;
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            return out;
        }
    }
}

fn main() -> Result<(), Error> {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "received".into()));
    fs::create_dir_all(&dir)?;
    let listener = TcpListener::bind("127.0.0.1:8017")?;
    println!("http://127.0.0.1:8017/4821, into {}", dir.display());
    let door = Door::new("4821".into());
    for stream in listener.incoming() {
        let mut shelf = Folder { dir: dir.clone(), open: None };
        let mut socket = Socket(stream?);
        // As on Kinda, a connection nobody uses doesn't hold it up for long.
        socket.0.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
        let served = block_on(async {
            match head(&mut socket).await {
                Some(head) => serve(&mut socket, head, &door, &mut shelf).await,
                None => Served::Nothing,
            }
        });
        println!("{served:?}");
    }
    Ok(())
}

//! Bound simultaneous clients and idle sockets, including the time before
//! the first HTTP request. Successful writes keep long event streams alive.
use axum::{
    extract::connect_info::Connected,
    serve::{IncomingStream, Listener},
};
use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Instant, Sleep, sleep},
};

pub struct Limited(TcpListener, Arc<Semaphore>);
impl Limited {
    pub fn new(inner: TcpListener) -> Self {
        Self(inner, Arc::new(Semaphore::new(512)))
    }
}
#[derive(Clone, Copy)]
pub struct Peer(pub SocketAddr);
impl Connected<IncomingStream<'_, Limited>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Limited>) -> Self {
        Self(*stream.remote_addr())
    }
}
impl Listener for Limited {
    type Addr = SocketAddr;
    type Io = Socket;
    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }
    async fn accept(&mut self) -> (Socket, SocketAddr) {
        let permit = self
            .1
            .clone()
            .acquire_owned()
            .await
            .expect("listener semaphore stays open");
        let (stream, addr) = Listener::accept(&mut self.0).await;
        (
            Socket {
                stream,
                _permit: permit,
                idle: Box::pin(sleep(Duration::from_secs(15))),
            },
            addr,
        )
    }
}
pub struct Socket {
    stream: TcpStream,
    _permit: OwnedSemaphorePermit,
    idle: Pin<Box<Sleep>>,
}
impl Socket {
    fn progress(&mut self) {
        self.idle
            .as_mut()
            .reset(Instant::now() + Duration::from_secs(90));
    }
    fn pending<T>(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<T>> {
        if self.idle.as_mut().poll(cx).is_ready() {
            Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
        } else {
            Poll::Pending
        }
    }
}
impl AsyncRead for Socket {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let n = buf.filled().len();
        match Pin::new(&mut self.stream).poll_read(cx, buf) {
            Poll::Pending => self.pending(cx),
            result => {
                if buf.filled().len() > n {
                    self.progress()
                }
                result
            }
        }
    }
}
impl AsyncWrite for Socket {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.stream).poll_write(cx, buf) {
            Poll::Pending => self.pending(cx),
            Poll::Ready(Ok(n)) if n > 0 => {
                self.progress();
                Poll::Ready(Ok(n))
            }
            result => result,
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;
    #[tokio::test]
    async fn idle_connections_expire_and_release_slots() {
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut listener = Limited::new(tcp);
        let _client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut socket, _) = listener.accept().await;
        assert_eq!(listener.1.available_permits(), 511);
        socket.idle.as_mut().reset(Instant::now());
        assert_eq!(
            socket.read_u8().await.unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        drop(socket);
        assert_eq!(listener.1.available_permits(), 512);
    }
}

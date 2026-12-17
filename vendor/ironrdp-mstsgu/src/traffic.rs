//! Observe the encrypted bytes on this session's TCP sockets only. Capture the
//! observer when opening a connection so spawned HTTP workers inherit it.
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

pub type Observer = Arc<dyn Fn(&TcpStream, usize, usize) + Send + Sync>;
tokio::task_local! {
    pub static OBSERVER: Observer;
}

pub struct ObservedTcp {
    socket: TcpStream,
    observer: Option<Observer>,
}

impl ObservedTcp {
    pub fn new(socket: TcpStream) -> Self {
        Self { socket, observer: OBSERVER.try_with(Arc::clone).ok() }
    }
}

impl AsyncRead for ObservedTcp {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.socket).poll_read(cx, buf);
        if let Some(observe) = &self.observer {
            let bytes = buf.filled().len() - before;
            if bytes > 0 { observe(&self.socket, bytes, 0); }
        }
        result
    }
}

impl AsyncWrite for ObservedTcp {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.socket).poll_write(cx, data);
        if let (Poll::Ready(Ok(bytes)), Some(observe)) = (&result, &self.observer) {
            observe(&self.socket, 0, *bytes);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

//! HTTP/1 header deadlines and idle I/O limits; active large transfers have no total deadline.
use axum::{Extension, Router, extract::ConnectInfo};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use std::future::Future;
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::{Instant, Sleep},
};
const IDLE: Duration = Duration::from_secs(60);
struct IdleIo {
    stream: TcpStream,
    read: Pin<Box<Sleep>>,
    write: Pin<Box<Sleep>>,
    reading: bool,
    writing: bool,
}
impl IdleIo {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            read: Box::pin(tokio::time::sleep(IDLE)),
            write: Box::pin(tokio::time::sleep(IDLE)),
            reading: false,
            writing: false,
        }
    }
}
fn expired(timer: &mut Pin<Box<Sleep>>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    if timer.as_mut().poll(cx).is_ready() {
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "connection idle timeout",
        )))
    } else {
        Poll::Pending
    }
}
impl AsyncRead for IdleIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match Pin::new(&mut self.stream).poll_read(cx, buf) {
            Poll::Ready(v) => {
                self.reading = false;
                Poll::Ready(v)
            }
            Poll::Pending => {
                if !self.reading {
                    self.read.as_mut().reset(Instant::now() + IDLE);
                    self.reading = true;
                }
                expired(&mut self.read, cx)
            }
        }
    }
}
impl AsyncWrite for IdleIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match Pin::new(&mut self.stream).poll_write(cx, buf) {
            Poll::Ready(v) => {
                self.writing = false;
                Poll::Ready(v)
            }
            Poll::Pending => {
                if !self.writing {
                    self.write.as_mut().reset(Instant::now() + IDLE);
                    self.writing = true;
                }
                expired(&mut self.write, cx).map_ok(|_| 0)
            }
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match Pin::new(&mut self.stream).poll_flush(cx) {
            Poll::Ready(v) => {
                self.writing = false;
                Poll::Ready(v)
            }
            Poll::Pending => {
                if !self.writing {
                    self.write.as_mut().reset(Instant::now() + IDLE);
                    self.writing = true;
                }
                expired(&mut self.write, cx)
            }
        }
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
pub(super) async fn serve(
    listener: TcpListener,
    routes: Router,
    stop: tokio_util::sync::CancellationToken,
) {
    let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(512));
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            _=stop.cancelled()=>break,
            Some(_)=tasks.join_next(),if !tasks.is_empty()=>{},
            accepted=listener.accept()=>{
                let Ok((stream,peer))=accepted else{break;};
                let Ok(permit)=slots.clone().try_acquire_owned() else{drop(stream);continue;};
                let service=TowerToHyperService::new(routes.clone().layer(Extension(ConnectInfo(peer))));
                let signal=stop.clone();
                tasks.spawn(async move{
                    let _permit=permit;
                    let mut builder=hyper::server::conn::http1::Builder::new();
                    builder.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(15)).max_headers(100).max_buf_size(64*1024);
                    let connection=builder.serve_connection(TokioIo::new(IdleIo::new(stream)),service);
                    tokio::pin!(connection);
                    tokio::select!{_= &mut connection=>{},_=signal.cancelled()=>{connection.as_mut().graceful_shutdown();let _=tokio::time::timeout(Duration::from_secs(10),connection).await;}}
                });
            }
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(12), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    tasks.abort_all();
}

use super::message::SocketReadChannel;
use bytes::Bytes;
use smoltcp::iface::SocketHandle;
use std::collections::VecDeque;
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

/// Which smoltcp socket a handle refers to; `SocketSet::get_mut` panics on the wrong type.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Tcp,
    Udp,
    Icmp,
}

/// Engine-side state for one socket.
pub struct Connection {
    pub read: mpsc::Sender<SocketReadChannel>,
    /// TCP data waiting for room in the smoltcp send buffer.
    pub pending: VecDeque<Bytes>,
    /// Set while `read` is full; the task wakes the engine once the reader makes room.
    pub blocked: Option<AbortHandle>,
    /// Wakes the engine when the reader drops its end, so the socket gets closed.
    closed_watch: AbortHandle,
    pub eof_sent: bool,
    /// Local port to free when the socket is removed.
    pub reserved_port: Option<u16>,
    /// TCP: the Connect reply, held until the handshake succeeds or fails.
    pub connecting: Option<oneshot::Sender<Option<SocketHandle>>>,
    pub kind: Kind,
}

impl Connection {
    pub fn new(
        read: mpsc::Sender<SocketReadChannel>,
        handle: SocketHandle,
        wake: &mpsc::UnboundedSender<SocketHandle>,
        reserved_port: Option<u16>,
        kind: Kind,
    ) -> Self {
        let (watch_read, wake) = (read.clone(), wake.clone());
        let closed_watch = tokio::spawn(async move {
            watch_read.closed().await;
            let _ = wake.send(handle);
        })
        .abort_handle();
        Self {
            read,
            pending: VecDeque::new(),
            blocked: None,
            closed_watch,
            eof_sent: false,
            reserved_port,
            connecting: None,
            kind,
        }
    }

    pub fn block(&mut self, handle: SocketHandle, wake: &mpsc::UnboundedSender<SocketHandle>) {
        let (read, wake) = (self.read.clone(), wake.clone());
        self.blocked = Some(
            tokio::spawn(async move {
                let _ = read.reserve().await; // permit dropped at once: only waiting for room
                let _ = wake.send(handle);
            })
            .abort_handle(),
        );
    }
}

impl Drop for Connection {
    // The watcher tasks hold Sender clones; abort them so readers see the channel end.
    fn drop(&mut self) {
        self.closed_watch.abort();
        if let Some(task) = &self.blocked {
            task.abort();
        }
    }
}

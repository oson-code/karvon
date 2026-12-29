//! A session over UDP.
//!
//! One task receives packets and another one sends them. Both share a [`PacketSession`] with the
//! two directions of the user's traffic.

use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::pin::pin;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures_util::future::{Either, select};
use karvon_plugin_kit::bindings::oxi_proxy::plugin::{
    host::Dialer,
    types::{Address, Packet},
};
use karvon_plugin_kit::bindings::wit_stream;
use karvon_plugin_kit::warn;
use wit_bindgen::{StreamReader, StreamWriter, yield_async};

use super::session::{Download, End, Gone, READ_SIZE, Received, Upload, report};
use super::shared::Shared;
use super::timer::Alarm;
use super::{unix_minute, unix_time};
use crate::cipher::Cipher;
use crate::options::Config;
use crate::random::{self, RandomError};
use crate::reliable::{Outcome, PacketSession};
use crate::segment::{Sealer, Transport};

/// How many packets to hand to the engine at once.
const MAX_BATCH: usize = 32;

/// How many packets may wait for being opened.
const MAX_BACKLOG: usize = 4096;

/// Opens a socket and a session that starts with `request`.
pub(super) async fn open(
    dialer: &Dialer,
    config: &Config,
    server: Address,
    request: &[u8],
) -> Result<(UdpUpload, UdpDownload), String> {
    let session = session(config, request).map_err(|e| e.to_string())?;
    let server = resolve(dialer, server).await;
    let (to_server, outgoing) = wit_stream::new::<Packet>();
    let from_server = dialer.bind_udp(server.clone(), outgoing).await?;

    let connection = Rc::new(Connection {
        session: Shared::new(session),
        started: Instant::now(),
    });
    wit_bindgen::spawn_local(receive_packets(Rc::clone(&connection), from_server));
    wit_bindgen::spawn_local(send_packets(Rc::clone(&connection), to_server, server));
    let upload = UdpUpload {
        connection: Rc::clone(&connection),
    };
    let download = UdpDownload { connection };
    Ok((upload, download))
}

fn session(config: &Config, request: &[u8]) -> Result<PacketSession, RandomError> {
    let cipher = Cipher::new(&config.account.key_at(unix_time()));
    let sealer = Sealer::new(
        Transport::Udp,
        cipher.clone(),
        config.account.username(),
        &config.pattern,
    )?;
    Ok(PacketSession::new(
        random::session_id()?,
        sealer,
        cipher,
        request,
    ))
}

/// Looks up the server once. Every packet names its target, and a name with several addresses
/// could send the packets of one session to different servers.
async fn resolve(dialer: &Dialer, server: Address) -> Address {
    // Another proxy that carries the packets has to do this itself.
    let Ok(ips) = dialer.resolve(server.host.clone()).await else {
        return server;
    };
    let is_v4 = |ip: &&String| ip.parse::<Ipv4Addr>().is_ok();
    match ips.iter().find(is_v4).or(ips.first()) {
        Some(ip) => Address {
            host: ip.clone(),
            port: server.port,
        },
        None => server,
    }
}

struct Connection {
    session: Shared<PacketSession>,
    started: Instant,
}

impl Connection {
    /// The time as the session counts it.
    fn now(&self) -> Duration {
        self.started.elapsed()
    }
}

/// Takes packets from the engine and opens them.
///
/// The system keeps only about a hundred packets for the engine and drops the rest of a burst.
/// So everything that is there is taken first and opened afterwards.
async fn receive_packets(connection: Rc<Connection>, mut from_server: StreamReader<Packet>) {
    let mut backlog = VecDeque::new();
    while let Some(packet) = next_packet(&connection, &mut from_server, &mut backlog).await {
        backlog.push_back(packet);
        if backlog.len() > MAX_BACKLOG {
            open_oldest(&connection, &mut backlog);
        }
    }
    while !backlog.is_empty() {
        open_oldest(&connection, &mut backlog);
    }
    // The socket is closed because the session ended, or because the user's program is gone.
    connection.session.update(PacketSession::abandon);
}

/// Waits for a packet, and opens older ones as long as there is none.
async fn next_packet(
    connection: &Connection,
    from_server: &mut StreamReader<Packet>,
    backlog: &mut VecDeque<Packet>,
) -> Option<Packet> {
    let mut next = pin!(from_server.next());
    while !backlog.is_empty() {
        // The engine can only deliver a packet while this plugin does nothing.
        match select(&mut next, pin!(yield_async())).await {
            Either::Left((packet, _)) => return packet,
            Either::Right(_) => open_oldest(connection, backlog),
        }
    }
    next.await
}

fn open_oldest(connection: &Connection, backlog: &mut VecDeque<Packet>) {
    let Some(mut packet) = backlog.pop_front() else {
        return;
    };
    let now = connection.now();
    // The sender does not matter: only the server knows the key.
    connection
        .session
        .update(|session| session.receive(&mut packet.data, now));
}

async fn send_packets(
    connection: Rc<Connection>,
    mut to_server: StreamWriter<Packet>,
    server: Address,
) {
    let mut alarm = Alarm::default();
    loop {
        let changed = connection.session.changed();
        let batch = match next_batch(&connection, &server) {
            Ok(batch) => batch,
            Err(error) => {
                warn(&error.to_string());
                break;
            }
        };
        if !batch.is_empty() {
            if !to_server.write_all(batch).await.is_empty() {
                break;
            }
            // The upload may be waiting for room in the queue.
            connection.session.update(|_| ());
            continue;
        }
        let (is_over, deadline) = connection
            .session
            .look(|session| (session.outcome().is_some(), session.deadline()));
        if is_over {
            break;
        }
        alarm.set(deadline.map(|deadline| deadline.saturating_sub(connection.now())));
        alarm.or(changed).await;
    }
    connection.session.update(PacketSession::abandon);
}

fn next_batch(connection: &Connection, server: &Address) -> Result<Vec<Packet>, RandomError> {
    let (now, minute) = (connection.now(), unix_minute());
    let mut batch = Vec::new();
    connection.session.change_quietly(|session| {
        while batch.len() < MAX_BATCH
            && let Some(data) = session.next_packet(now, minute)?
        {
            batch.push(Packet {
                data,
                addr: server.clone(),
            });
        }
        Ok(batch)
    })
}

pub(super) struct UdpUpload {
    connection: Rc<Connection>,
}

impl Upload for UdpUpload {
    async fn send(&mut self, data: &[u8]) -> Result<(), Gone> {
        let session = &self.connection.session;
        session
            .until(|session| {
                (session.is_writable() || session.outcome().is_some())
                    .then(|| session.outcome().is_none())
            })
            .await
            .then(|| session.update(|session| session.write(data)))
            .ok_or(Gone)
    }

    fn end_data(&mut self) {
        let now = self.connection.now();
        self.connection
            .session
            .update(|session| session.end_data(now));
    }

    async fn finish(self, _: End) {
        let now = self.connection.now();
        self.connection.session.update(|session| session.close(now));
    }
}

pub(super) struct UdpDownload {
    connection: Rc<Connection>,
}

/// What a session has for the user's program.
enum Next {
    Data(Vec<u8>),
    End(Outcome),
}

impl Download for UdpDownload {
    async fn receive(&mut self) -> Result<Received, String> {
        let session = &self.connection.session;
        let next = session.until(next).await;
        if session.look(PacketSession::has_urgent_news) {
            // Lets the sending task tell the server.
            session.update(|_| ());
        }
        match next {
            Next::Data(data) => Ok(Received::Data(data)),
            Next::End(Outcome::Closed) => Ok(Received::End(End::Interrupted)),
            Next::End(Outcome::ClosedByServer(reason)) => {
                report(reason);
                Ok(Received::End(End::ClosedByServer))
            }
            Next::End(Outcome::Failed(failure)) => Err(failure.to_string()),
        }
    }
}

/// Returns everything that has arrived, up to a limit, and the end only after all data.
fn next(session: &mut PacketSession) -> Option<Next> {
    let Some(mut data) = session.read() else {
        return session.outcome().map(Next::End);
    };
    while data.len() < READ_SIZE
        && let Some(more) = session.read()
    {
        data.extend(more);
    }
    Some(Next::Data(data))
}

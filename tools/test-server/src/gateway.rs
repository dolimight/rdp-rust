//! A small RD Gateway (MS-TSGU over WebSocket) that forwards every connection to the test server.

use std::net::SocketAddr;

use anyhow::{Context as _, bail, ensure};
use base64::Engine as _;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Message, Role};

const HANDSHAKE: u16 = 1;
const TUNNEL: u16 = 4;
const TUNNEL_AUTH: u16 = 6;
const CHANNEL: u16 = 8;
const DATA: u16 = 10;
const CLOSE: u16 = 16;

/// With a certificate, logins have to be bound to it.
pub async fn run(port: u16, acceptor: TlsAcceptor, server: SocketAddr, certificate: Option<Vec<u8>>) -> anyhow::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    println!("gateway on 127.0.0.1:{port}");
    loop {
        let (stream, _) = listener.accept().await?;
        let (acceptor, certificate) = (acceptor.clone(), certificate.clone());
        tokio::spawn(async move {
            match serve(stream, acceptor, server, certificate).await {
                Ok(()) => println!("gateway: closed"),
                Err(error) => println!("gateway: {error:#}"),
            }
        });
    }
}

async fn serve(stream: TcpStream, acceptor: TlsAcceptor, server: SocketAddr, certificate: Option<Vec<u8>>) -> anyhow::Result<()> {
    let mut stream = acceptor.accept(stream).await.context("TLS")?;
    let login = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode("user:pass"));
    let mut challenged = false;
    let key = loop {
        let request = read_head(&mut stream).await?;
        let header = |name: &str| {
            request.lines().filter_map(|line| line.split_once(':')).find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim())
        };
        ensure!(request.starts_with("RDG_OUT_DATA /remoteDesktopGateway/ "), "unexpected request {request:?}");
        let mut offer = "Basic realm=\"test\"".to_owned();
        let mut accepted = header("authorization") == Some(&login);
        if let Some(certificate) = &certificate {
            offer = "Negotiate".to_owned();
            accepted = challenged;
            if let Some(message) = header("authorization") {
                if challenged {
                    ensure!(crate::ntlm::is_bound(message, certificate)?, "the login is not bound to this connection");
                    println!("gateway: the login is bound to this connection");
                }
                offer = crate::ntlm::challenge();
                challenged = true;
            }
        }
        if accepted {
            break header("sec-websocket-key").context("no WebSocket key")?.to_owned();
        }
        println!("gateway: asking for a login, got {}", if header("authorization").is_some() { "a wrong one" } else { "none" });
        let answer = format!("HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: {offer}\r\nContent-Length: 0\r\n\r\n");
        stream.write_all(answer.as_bytes()).await?;
        stream.flush().await?;
    };
    let accept = derive_accept_key(key.as_bytes());
    let response = format!("HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;

    let mut socket = WebSocketStream::from_raw_socket(stream, Role::Server, None).await;
    loop {
        let Some((kind, body)) = read_packet(&mut socket).await? else { return Ok(()) };
        let (kind, body) = match kind {
            // Error 0, version 1.0, server version 0, no further authentication.
            HANDSHAKE => (kind + 1, vec![0, 0, 0, 0, 1, 0, 0, 0, 0, 0]),
            // Server version 0, error 0, with a tunnel number and capabilities.
            TUNNEL => (kind + 1, [&[0; 6][..], &[3, 0, 0, 0], &[1, 0, 0, 0], &[0; 4]].concat()),
            TUNNEL_AUTH => {
                // Like a second factor that is waiting for the user.
                let wait = std::env::var("APPROVAL_SECONDS").ok().and_then(|text| text.parse().ok()).unwrap_or(0);
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                (kind + 1, vec![0; 8])
            }
            CHANNEL => {
                let port = u16::from_le_bytes([body[2], body[3]]);
                let name: Vec<u16> = body[8..].chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
                println!("gateway: channel to {}:{port}", String::from_utf16_lossy(&name).trim_end_matches('\0'));
                socket.send(packet(kind + 1, &[0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0])).await?;
                break;
            }
            _ => bail!("unexpected packet {kind}"),
        };
        socket.send(packet(kind, &body)).await?;
    }

    let mut remote = TcpStream::connect(server).await?;
    let mut buffer = vec![0; 16 * 1024];
    loop {
        tokio::select! {
            count = remote.read(&mut buffer) => {
                let count = count?;
                if count == 0 {
                    socket.send(packet(CLOSE, &[0; 4])).await?;
                    return Ok(());
                }
                let data = [&(count as u16).to_le_bytes()[..], &buffer[..count]].concat();
                socket.send(packet(DATA, &data)).await?;
            }
            received = read_packet(&mut socket) => match received? {
                Some((DATA, body)) => remote.write_all(&body[2..]).await?,
                Some((CLOSE, _)) | None => return Ok(()),
                Some(_) => {}
            },
        }
    }
}

async fn read_head(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> anyhow::Result<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        ensure!(head.len() < 64 * 1024, "the request is too long");
        head.push(stream.read_u8().await.context("the client left before signing in")?);
    }
    Ok(String::from_utf8(head)?)
}

async fn read_packet<S>(socket: &mut WebSocketStream<S>) -> anyhow::Result<Option<(u16, Vec<u8>)>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    while let Some(message) = socket.next().await {
        match message {
            Ok(Message::Binary(bytes)) => {
                ensure!(bytes.len() >= 8, "a short packet");
                return Ok(Some((u16::from_le_bytes([bytes[0], bytes[1]]), bytes[8..].to_vec())));
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    Ok(None)
}

fn packet(kind: u16, body: &[u8]) -> Message {
    let length = (body.len() as u32 + 8).to_le_bytes();
    Message::Binary([&kind.to_le_bytes()[..], &[0, 0], &length, body].concat().into())
}

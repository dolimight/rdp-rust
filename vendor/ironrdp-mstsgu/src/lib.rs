#![cfg_attr(doc, doc = include_str!("../README.md"))]
#![doc(html_logo_url = "https://cdnweb.devolutions.net/images/projects/devolutions/logos/devolutions-icon-shadow.svg")]

#[cfg(test)]
use tokio_native_tls as _;

mod channel_binding;
#[macro_use]
mod macros;

#[doc(hidden)]
pub mod http_auth;
#[cfg(test)]
mod mock_rpch;
mod packet_io;
pub mod traffic;
mod proto;
#[doc(hidden)]
pub mod rpc;
mod rpc_transport;
mod rpch;
mod rpch_client;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
mod udp;

use core::fmt;
use core::fmt::Display;
use core::pin::Pin;
use core::task::Poll;
use core::time::Duration;
use std::io;

use futures_util::FutureExt as _;
use hyper::body::Bytes;
use ironrdp_core::{Decode as _, Encode, ReadCursor, WriteCursor};
use ironrdp_tls::{CertificateValidation, CertificateValidationCallback};
use log::warn;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::PollSender;

use self::packet_io::{GatewayTransport, PacketIo, open_gateway_transport};
#[doc(hidden)]
pub use self::proto::{ChannelClosePkt, ReauthMessagePkt, ServiceMessagePkt, gateway_code_label};
use self::proto::{
    ChannelPkt, ChannelResp, DataPkt as HttpDataPkt, ExtendedAuthPkt, HandshakeReqPkt, HandshakeRespPkt, HttpCapsTy,
    HttpExtendedAuth, KeepalivePkt, PktHdr, PktTy, TunnelAuthPkt, TunnelAuthRespPkt, TunnelReqPkt, TunnelRespPkt,
};
pub use self::rpch::RpchStream;
pub use self::rpch_client::RpchClient;
pub use self::udp::{
    AaSynData, AaSynDataResp, ConnectPkt, ConnectPktResp, DataPkt, DiscPkt, GwUdpOffer, MAX_CONNECT_REQ_FRAGMENT_SIZE,
    UdpCorrelationInfo, UdpPacketHeader, UdpPktType, encode_connect_request, fragment_connect_pkt,
};

/// Smart-card credentials used for HTTP Negotiate Kerberos PKINIT authentication.
///
/// This type owns application-supplied identity material and reader metadata.
/// It does not perform smart-card I/O or prompt for a PIN.
#[derive(Clone)]
pub struct GwSmartCardCredentials {
    /// User principal name supplied to Kerberos.
    pub username: String,
    /// PIN used to unlock the smart card.
    pub pin: String,
    /// DER-encoded X.509 certificate identifying the user.
    pub certificate: Vec<u8>,
    /// PKCS#1 private key for an emulated smart card.
    ///
    /// Set this to `None` to use the Windows smart-card API.
    pub private_key: Option<Vec<u8>>,
    /// Smart-card reader name.
    pub reader_name: String,
    /// Optional smart-card name.
    pub card_name: Option<String>,
    /// Optional key container name.
    pub container_name: Option<String>,
    /// Optional cryptographic service provider name.
    pub csp_name: Option<String>,
}

impl fmt::Debug for GwSmartCardCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GwSmartCardCredentials")
            .field("username", &"<redacted>")
            .field("pin", &"<redacted>")
            .field("certificate", &"<redacted>")
            .field("private_key", &self.private_key.as_ref().map(|_| "<redacted>"))
            .field("reader_name", &self.reader_name)
            .field("card_name", &self.card_name)
            .field("container_name", &self.container_name)
            .field("csp_name", &self.csp_name)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct GwConnectTarget {
    /// Gateway host with an optional port.
    ///
    /// Omitted ports use the HTTPS default of 443.
    /// Bracket IPv6 literals, such as `[2001:db8::1]:8443`.
    pub gw_endpoint: String,
    pub gw_user: String,
    pub gw_pass: String,
    /// Optional smart-card credentials for HTTP Negotiate Kerberos PKINIT authentication.
    pub smart_card: Option<Box<GwSmartCardCredentials>>,

    pub server: String,
}

/// Policy parameters reported by the gateway during [tunnel authorization][MS-TSGU 2.2.10.17].
///
/// IronRDP exposes these values but does not enforce device redirection restrictions or client-side idle timeouts.
///
/// [MS-TSGU 2.2.10.17]: https://winprotocoldocs-bhdugrdyduf5h2e4.b02.azurefd.net/MS-TSGU/%5bMS-TSGU%5d.pdf#page=70
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GwTunnelPolicy {
    /// Device redirection flags supplied by the gateway, if any.
    pub redirection_flags: Option<u32>,
    /// Idle timeout in minutes supplied by the gateway, if any.
    pub idle_timeout_minutes: Option<u32>,
    /// Statement of health response supplied by the gateway, if any.
    pub soh_response: Option<Vec<u8>>,
}

/// Device-redirection flags returned by `TsProxyAuthorizeTunnel` over MS-RPCH.
///
/// Unlike the HTTP gateway policy, MS-RPCH returns these values as individual booleans.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GwRpchRedirectionFlags {
    /// The gateway enabled all device redirections.
    pub enable_all: bool,
    /// The gateway disabled all device redirections.
    pub disable_all: bool,
    /// The gateway disabled drive redirection.
    pub drive_disabled: bool,
    /// The gateway disabled printer redirection.
    pub printer_disabled: bool,
    /// The gateway disabled port redirection.
    pub port_disabled: bool,
    /// The gateway disabled clipboard redirection.
    pub clipboard_disabled: bool,
    /// The gateway disabled Plug and Play device redirection.
    pub pnp_disabled: bool,
}

/// Synchronously decides whether to accept a gateway consent message.
///
/// The callback receives the UTF-16LE consent message decoded from
/// [HTTP_TUNNEL_RESPONSE_OPTIONAL][MS-TSGU 2.2.10.21] as an [HTTP_UNICODE_STRING][MS-TSGU 2.2.10.22].
/// Returning `false` declines the gateway consent and stops tunnel setup.
///
/// A consent message received during later background reauthentication is declined because this
/// borrowed callback is no longer available.
///
/// [MS-TSGU 2.2.10.21]: https://winprotocoldocs-bhdugrdyduf5h2e4.b02.azurefd.net/MS-TSGU/%5bMS-TSGU%5d.pdf#page=72
/// [MS-TSGU 2.2.10.22]: https://winprotocoldocs-bhdugrdyduf5h2e4.b02.azurefd.net/MS-TSGU/%5bMS-TSGU%5d.pdf#page=73
pub type GwConsentCallback<'a> = dyn FnMut(&str) -> bool + Send + 'a;

type Error = ironrdp_error::Error<GwErrorKind>;

/// Gateway authentication selected for the current HTTP connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GwSessionAuthentication {
    /// Authentication completed during the HTTP or WebSocket setup.
    #[default]
    Http,
    /// NTLM authentication completed with `HTTP_EXTENDED_AUTH_PACKET` messages.
    NtlmSspi,
}

/// An extended authentication method advertised by the gateway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GwExtendedAuthentication {
    SmartCard,
    PluggableAuthentication,
    NtlmSspi,
    Unknown(u16),
}

#[derive(Debug)]
#[non_exhaustive]
pub enum GwErrorKind {
    InvalidGwTarget,
    InvalidCertificateValidation,
    Connect,
    /// A nonzero HRESULT returned by the gateway during control setup.
    GatewayCode(u32),
    HttpStatus(u16),
    PacketEof,
    UnsupportedFeature,
    UnsupportedExtendedAuthentication(GwExtendedAuthentication),
    ConsentDeclined,
    Custom,
    Encode,
    Decode,
}

trait GwErrorExt {
    fn custom<E>(context: &'static str, e: E) -> Self
    where
        E: core::error::Error + Sync + Send + 'static;
}

impl GwErrorExt for ironrdp_error::Error<GwErrorKind> {
    #[track_caller]
    fn custom<E>(context: &'static str, e: E) -> Self
    where
        E: core::error::Error + Sync + Send + 'static,
    {
        Self::new(context, GwErrorKind::Custom).with_source(e)
    }
}

impl Display for GwErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let x = match self {
            GwErrorKind::InvalidGwTarget => "invalid GW Target",
            GwErrorKind::InvalidCertificateValidation => "invalid certificate validation configuration",
            GwErrorKind::Connect => "connection error",
            GwErrorKind::GatewayCode(code) => match gateway_code_label(*code) {
                Some(label) => return write!(f, "gateway error 0x{code:08x} ({label})"),
                None => return write!(f, "gateway error 0x{code:08x}"),
            },
            GwErrorKind::HttpStatus(status) => return write!(f, "unexpected http status {status}"),
            GwErrorKind::PacketEof => "PacketEOF",
            GwErrorKind::UnsupportedFeature => "unsupported feature",
            GwErrorKind::UnsupportedExtendedAuthentication(method) => {
                return write!(f, "unsupported extended authentication method {method:?}");
            }
            GwErrorKind::ConsentDeclined => "gateway consent declined",
            GwErrorKind::Custom => "custom",
            GwErrorKind::Encode => "encode",
            GwErrorKind::Decode => "decode",
        };
        f.write_str(x)
    }
}

impl core::error::Error for GwErrorKind {}

struct GwConn {
    client_name: String,
    target: GwConnectTarget,
    /// Target resource port presented in HTTP_CHANNEL_PACKET (`port`).
    ///
    /// Common values are `3389` for ordinary RDP and `2179` for Hyper-V VMConnect.
    server_port: u16,
    io: PacketIo,
}

type TransportFactory =
    Box<dyn FnMut() -> Pin<Box<dyn Future<Output = Result<GatewayTransport, Error>> + Send>> + Send>;
type ReauthenticationFuture = Pin<Box<dyn Future<Output = Result<(), Error>> + Send>>;

#[derive(Clone, Copy)]
enum ConsentFallback {
    Accept,
    Reject,
}

fn network_transport_factory(
    target: GwConnectTarget,
    certificate_validation: CertificateValidation,
    certificate_validation_callback: Option<CertificateValidationCallback>,
) -> TransportFactory {
    Box::new(move || {
        let target = target.clone();
        let certificate_validation_callback = certificate_validation_callback.clone();
        Box::pin(async move {
            open_gateway_transport(&target, certificate_validation, certificate_validation_callback)
                .await
                .map(|(transport, _)| transport)
        })
    })
}

pub struct GwClient {
    work: tokio::task::JoinHandle<Result<(), Error>>,
    /// Set once the work task has completed; its `JoinHandle` must not be polled again
    /// (tokio panics if a completed `JoinHandle` is polled).
    work_done: bool,
    rx: tokio::sync::mpsc::Receiver<Bytes>,
    rx_buf: Bytes,
    tx: PollSender<Bytes>,
    policy: GwTunnelPolicy,
    session_authentication: GwSessionAuthentication,
}

impl Drop for GwClient {
    fn drop(&mut self) {
        self.work.abort();
    }
}

impl GwClient {
    /// Open an MS-TSGU tunnel, presenting port `3389` to the gateway.
    ///
    /// Use [`Self::connect_with_port`] when the target resource is not on the ordinary RDP port
    /// (for example Hyper-V VMConnect on `2179`).
    pub async fn connect(
        target: &GwConnectTarget,
        client_name: &str,
    ) -> Result<(GwClient, core::net::SocketAddr), Error> {
        Self::connect_with_certificate_validation(target, client_name, CertificateValidation::default(), None).await
    }

    /// Open an MS-TSGU tunnel with an explicit TLS certificate-validation configuration.
    ///
    /// This presents port `3389` to the gateway.
    ///
    /// Certificate-validation callbacks require the Rustls TLS backend and cannot be
    /// combined with [`CertificateValidation::DangerouslyAcceptInvalidCertificate`].
    pub async fn connect_with_certificate_validation(
        target: &GwConnectTarget,
        client_name: &str,
        certificate_validation: CertificateValidation,
        certificate_validation_callback: Option<CertificateValidationCallback>,
    ) -> Result<(GwClient, core::net::SocketAddr), Error> {
        Self::connect_with_port_and_certificate_validation(
            target,
            client_name,
            3389,
            certificate_validation,
            certificate_validation_callback,
        )
        .await
    }

    /// Open an MS-TSGU tunnel and decide a gateway consent message synchronously.
    ///
    /// The callback is invoked once for each consent message returned while creating the initial tunnel.
    /// Returning `false` stops tunnel setup with [`GwErrorKind::ConsentDeclined`].
    pub async fn connect_with_consent(
        target: &GwConnectTarget,
        client_name: &str,
        consent_callback: &mut GwConsentCallback<'_>,
    ) -> Result<(GwClient, core::net::SocketAddr), Error> {
        Self::connect_with_port_and_consent(target, client_name, 3389, consent_callback).await
    }

    /// Open an MS-TSGU tunnel, presenting `server_port` as HTTP_CHANNEL_PACKET `port`.
    pub async fn connect_with_port(
        target: &GwConnectTarget,
        client_name: &str,
        server_port: u16,
    ) -> Result<(GwClient, core::net::SocketAddr), Error> {
        Self::connect_with_port_and_certificate_validation(
            target,
            client_name,
            server_port,
            CertificateValidation::default(),
            None,
        )
        .await
    }

    /// Open an MS-TSGU tunnel with an explicit TLS certificate-validation configuration.
    ///
    /// Certificate-validation callbacks require the Rustls TLS backend and cannot be
    /// combined with [`CertificateValidation::DangerouslyAcceptInvalidCertificate`].
    pub async fn connect_with_port_and_certificate_validation(
        target: &GwConnectTarget,
        client_name: &str,
        server_port: u16,
        certificate_validation: CertificateValidation,
        certificate_validation_callback: Option<CertificateValidationCallback>,
    ) -> Result<(GwClient, core::net::SocketAddr), Error> {
        if certificate_validation == CertificateValidation::DangerouslyAcceptInvalidCertificate
            && certificate_validation_callback.is_some()
        {
            return Err(Error::new(
                "certificate validation",
                GwErrorKind::InvalidCertificateValidation,
            ));
        }

        Self::connect_with_port_and_optional_consent(
            target,
            client_name,
            server_port,
            certificate_validation,
            certificate_validation_callback,
            None,
        )
        .await
    }

    /// Open an MS-TSGU tunnel and decide a gateway consent message synchronously.
    ///
    /// The callback is invoked once for each consent message returned while creating the initial tunnel.
    /// Returning `false` stops tunnel setup with [`GwErrorKind::ConsentDeclined`].
    pub async fn connect_with_port_and_consent(
        target: &GwConnectTarget,
        client_name: &str,
        server_port: u16,
        consent_callback: &mut GwConsentCallback<'_>,
    ) -> Result<(GwClient, core::net::SocketAddr), Error> {
        Self::connect_with_port_and_optional_consent(
            target,
            client_name,
            server_port,
            CertificateValidation::default(),
            None,
            Some(consent_callback),
        )
        .await
    }

    async fn connect_with_port_and_optional_consent(
        target: &GwConnectTarget,
        client_name: &str,
        server_port: u16,
        certificate_validation: CertificateValidation,
        certificate_validation_callback: Option<CertificateValidationCallback>,
        consent_callback: Option<&mut GwConsentCallback<'_>>,
    ) -> Result<(GwClient, core::net::SocketAddr), Error> {
        let (transport, client_addr) =
            open_gateway_transport(target, certificate_validation, certificate_validation_callback.clone()).await?;
        Self::connect_ws_with_reauth(
            target.clone(),
            client_name,
            server_port,
            transport,
            network_transport_factory(target.clone(), certificate_validation, certificate_validation_callback),
            consent_callback,
        )
        .await
        .map(|x| (x, client_addr))
    }

    #[cfg(feature = "test-support")]
    async fn connect_ws(
        target: GwConnectTarget,
        client_name: &str,
        server_port: u16,
        transport: GatewayTransport,
        consent_callback: Option<&mut GwConsentCallback<'_>>,
    ) -> Result<GwClient, Error> {
        Self::connect_ws_with_reauth(
            target,
            client_name,
            server_port,
            transport,
            Box::new(|| {
                Box::pin(core::future::ready(Err(Error::new(
                    "gateway reauthentication requires a network transport",
                    GwErrorKind::UnsupportedFeature,
                ))))
            }),
            consent_callback,
        )
        .await
    }

    async fn connect_ws_with_reauth(
        target: GwConnectTarget,
        client_name: &str,
        server_port: u16,
        transport: GatewayTransport,
        mut open_transport: TransportFactory,
        consent_callback: Option<&mut GwConsentCallback<'_>>,
    ) -> Result<GwClient, Error> {
        let mut gw = GwConn {
            client_name: client_name.to_owned(),
            target,
            server_port,
            io: transport.io,
        };

        let session_authentication = gw.handshake(transport.session_authentication).await?;
        let reauthentication_consent_fallback = if consent_callback.is_some() {
            ConsentFallback::Reject
        } else {
            ConsentFallback::Accept
        };
        gw.tunnel(None, consent_callback, ConsentFallback::Accept).await?;
        let policy = gw.tunnel_auth().await?;
        gw.channel().await?;

        let (in_tx, in_rx) = tokio::sync::mpsc::channel(16);
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Bytes>(4);

        let work = tokio::spawn(async move {
            // Poll both halves independently. A pending socket write must survive reads,
            // and a slow desktop consumer must never block input or keepalives.
            let (request_close, mut closing) = tokio::sync::oneshot::channel::<()>();
            let writer = async {
                let iv = Duration::from_secs(15 * 60);
                let mut keepalive = tokio::time::interval_at(tokio::time::Instant::now() + iv, iv);
                loop {
                    let mut wsbuf = [0u8; PACKET_BUFFER_SIZE];
                    let mut cur = WriteCursor::new(&mut wsbuf);
                    let mut finish = false;
                    tokio::select! {
                        biased;
                        _ = &mut closing => {
                            ChannelClosePkt { status_code: 0 }
                                .encode_as(PktTy::ChannelCloseResponse, &mut cur)
                                .map_err(|e| custom_err!("PktEncode", e))?;
                            finish = true;
                        }
                        _ = keepalive.tick() => {
                            KeepalivePkt.encode(&mut cur).map_err(|e| custom_err!("PktEncode", e))?;
                        }
                        next = out_rx.recv() => {
                            let Some(next) = next else {
                                return tokio::time::timeout(Duration::from_secs(5), gw.io.writer.close())
                                    .await.map_err(|e| custom_err!("gateway close timeout", e))?;
                            };
                            HttpDataPkt { data: &next }.encode(&mut cur).map_err(|e| custom_err!("PktEncode", e))?;
                        }
                    }
                    let pos = cur.pos();
                    tokio::time::timeout(Duration::from_secs(30), gw.io.writer.send_bytes(&wsbuf[..pos]))
                        .await
                        .map_err(|e| custom_err!("gateway write timeout", e))??;
                    if finish {
                        return Ok(());
                    }
                }
            };
            tokio::pin!(writer);
            let mut inbound_open = true;
            let mut pending_data = None;
            let mut reauthentication: Option<ReauthenticationFuture> = None;

            loop {
                tokio::select!(
                    result = &mut writer => return result,
                    result = async {
                        match &mut reauthentication {
                            Some(reauthentication) => Some(reauthentication.await),
                            None => core::future::pending().await,
                        }
                    } => {
                        reauthentication = None;
                        match result.expect("reauthentication future is present") {
                            Ok(()) => warn!("RD Gateway reauthentication completed"),
                            Err(error) => warn!("RD Gateway reauthentication failed: {error}"),
                        }
                    },
                    // Bound pending damage while still polling reauthentication.
                    slot = in_tx.reserve(), if pending_data.is_some() => {
                        let data = pending_data.take().expect("a pending packet");
                        match slot {
                            Ok(permit) => permit.send(data),
                            Err(_) => inbound_open = false,
                        }
                    },
                    next = gw.io.reader.read_packet_buf(), if pending_data.is_none() => {
                        // A clean close or an exhausted stream ends the work task with
                        // `Ok`, so readers observe end-of-stream rather than an error.
                        let Some(msg) = next? else {
                            return Ok(());
                        };
                        let mut cur = ReadCursor::new(&msg);
                        let hdr = PktHdr::decode(&mut cur).map_err(|e| custom_err!("Header Decode", e))?;

                        let header_length = usize::try_from(hdr.length).map_err(|_| Error::new("PktHdr too big", GwErrorKind::Decode))?;
                        assert!(cur.len() >= header_length - hdr.size());
                        match hdr.ty {
                            PktTy::Keepalive => {
                                continue;
                            },
                            PktTy::Data => {
                                let p = HttpDataPkt::decode(&mut cur).map_err(|e| custom_err!("PktDecode", e))?;
                                if inbound_open && !p.data.is_empty() {
                                    // Keep the WebSocket payload in place and bypass the extra
                                    // select iteration whenever the consumer has capacity.
                                    match in_tx.try_send(msg.slice_ref(p.data)) {
                                        Ok(()) => {}
                                        Err(tokio::sync::mpsc::error::TrySendError::Full(data)) => pending_data = Some(data),
                                        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => inbound_open = false,
                                    }
                                }
                            },
                            PktTy::ServiceMessage => {
                                let msg = ServiceMessagePkt::decode(&mut cur).map_err(|e| custom_err!("PktDecode", e))?;
                                warn!("RD Gateway service message: {}", msg.message);
                            },
                            PktTy::ReauthMessage => {
                                let msg = ReauthMessagePkt::decode(&mut cur).map_err(|e| custom_err!("PktDecode", e))?;
                                if reauthentication.is_some() {
                                    return Err(Error::new("gateway reauthentication already pending", GwErrorKind::Connect));
                                }

                                let client_name = gw.client_name.clone();
                                let target = gw.target.clone();
                                let server_port = gw.server_port;
                                let reauth_tunnel_context = msg.reauth_tunnel_context;
                                let transport = open_transport();
                                reauthentication = Some(Box::pin(async move {
                                    let transport = transport.await?;
                                    let session_authentication = transport.session_authentication;
                                    let mut secondary = GwConn {
                                        client_name,
                                        target,
                                        server_port,
                                        io: transport.io,
                                    };
                                    secondary.handshake(session_authentication).await?;
                                    secondary
                                        .tunnel(Some(reauth_tunnel_context), None, reauthentication_consent_fallback)
                                        .await?;
                                    secondary.tunnel_auth().await?;
                                    secondary.channel().await?;

                                    // A reauthentication channel only updates authorization state for the
                                    // original connection and never carries application data.
                                    Ok(())
                                }));
                                warn!(
                                    "RD Gateway requested reauthentication (context 0x{:016x})",
                                    msg.reauth_tunnel_context
                                );
                            },
                            PktTy::ChannelClose | PktTy::ChannelCloseResponse => {
                                let close = ChannelClosePkt::decode(&mut cur).map_err(|e| custom_err!("PktDecode", e))?;
                                match gateway_code_label(close.status_code) {
                                    Some(label) => warn!("RD Gateway closed the channel ({label})"),
                                    None => warn!("RD Gateway closed the channel (0x{:08x})", close.status_code),
                                }
                                if hdr.ty == PktTy::ChannelClose {
                                    let _ = request_close.send(());
                                    return writer.await;
                                }
                                return Ok(());
                            },
                            x => {
                                warn!("Unhandled gw packet type {x:?}");
                            }
                        }
                    },

                );
            }
        });

        Ok(GwClient {
            work,
            work_done: false,
            rx: in_rx,
            rx_buf: Bytes::new(),
            tx: PollSender::new(out_tx),
            policy,
            session_authentication,
        })
    }

    /// Policy parameters reported by the gateway during tunnel authorization.
    pub fn tunnel_policy(&self) -> &GwTunnelPolicy {
        &self.policy
    }

    /// Authentication selected for the initial gateway connection.
    pub fn session_authentication(&self) -> GwSessionAuthentication {
        self.session_authentication
    }
}

impl GwConn {
    async fn send_packet<E: Encode>(&mut self, payload: &E) -> Result<(), Error> {
        let mut buf = vec![0; payload.size()];
        let pos = {
            let mut cur = WriteCursor::new(&mut buf);
            payload
                .encode(&mut cur)
                .map_err(|e| Error::new("packet encode", GwErrorKind::Encode).with_source(e))?;
            cur.pos()
        };
        self.io.send_bytes(&buf[..pos]).await
    }

    async fn read_packet(&mut self) -> Result<(PktHdr, Bytes), Error> {
        let mut msg = self
            .io
            .read_packet_buf()
            .await?
            .ok_or_else(|| Error::new("Stream closed", GwErrorKind::Connect))?;
        let mut cur = ReadCursor::new(&msg);

        let hdr = PktHdr::decode(&mut cur).map_err(|_| Error::new("PktHdr", GwErrorKind::Decode))?;

        let header_length =
            usize::try_from(hdr.length).map_err(|_| Error::new("PktHdr too big", GwErrorKind::Decode))?;
        if cur.len() != header_length - hdr.size() {
            return Err(Error::new("read_packet", GwErrorKind::PacketEof));
        }

        Ok((hdr, msg.split_off(cur.pos())))
    }

    async fn handshake(
        &mut self,
        session_authentication: GwSessionAuthentication,
    ) -> Result<GwSessionAuthentication, Error> {
        let hs = HandshakeReqPkt {
            ver_major: 1,
            ver_minor: 0,
            extended_auth: match session_authentication {
                GwSessionAuthentication::Http => HttpExtendedAuth::HTTP_EXTENDED_AUTH_NONE,
                GwSessionAuthentication::NtlmSspi => HttpExtendedAuth::HTTP_EXTENDED_AUTH_SSPI_NTLM,
            },
            ..HandshakeReqPkt::default()
        };
        self.send_packet(&hs).await?;
        let (hdr, bytes) = self.read_packet().await?;
        if hdr.ty != PktTy::HandshakeResp {
            return Err(Error::new("Handshake", GwErrorKind::Decode));
        }

        let mut cur = ReadCursor::new(&bytes);
        let resp = HandshakeRespPkt::decode(&mut cur).map_err(|_| Error::new("Handshake", GwErrorKind::Decode))?;
        if resp.error_code != 0 {
            return Err(Error::new("Handshake", GwErrorKind::GatewayCode(resp.error_code)));
        }
        if resp.ver_major != 1 || resp.ver_minor != 0 || resp.server_version != 0 {
            return Err(Error::new("Handshake", GwErrorKind::Connect));
        }
        if !cur.eof() {
            return Err(Error::new("Handshake", GwErrorKind::Decode));
        }

        match session_authentication {
            GwSessionAuthentication::NtlmSspi
                if !resp
                    .extended_auth
                    .contains(HttpExtendedAuth::HTTP_EXTENDED_AUTH_SSPI_NTLM) =>
            {
                return Err(Error::new(
                    "Handshake",
                    GwErrorKind::UnsupportedExtendedAuthentication(GwExtendedAuthentication::NtlmSspi),
                ));
            }
            GwSessionAuthentication::NtlmSspi => self.extended_auth_sspi_ntlm().await?,
            GwSessionAuthentication::Http => {}
        }

        Ok(session_authentication)
    }

    async fn extended_auth_sspi_ntlm(&mut self) -> Result<(), Error> {
        let mut auth = http_auth::GatewayHttpAuth::new_extended_auth_ntlm(&self.target.gw_user, &self.target.gw_pass)?;
        let (token, mut complete) = auth.step_extended_auth(None)?;
        self.send_packet(&ExtendedAuthPkt {
            error_code: 0,
            auth_blob: token,
        })
        .await?;

        loop {
            let (hdr, bytes) = self.read_packet().await?;
            if hdr.ty != PktTy::ExtendedAuth {
                return Err(Error::new("extended authentication response", GwErrorKind::Decode));
            }

            let mut cur = ReadCursor::new(&bytes);
            let response = ExtendedAuthPkt::decode(&mut cur)
                .map_err(|_| Error::new("extended authentication", GwErrorKind::Decode))?;
            if !cur.eof() {
                return Err(Error::new("extended authentication", GwErrorKind::Decode));
            }
            if response.error_code != 0 {
                return Err(Error::new(
                    "extended authentication",
                    GwErrorKind::GatewayCode(response.error_code),
                ));
            }
            if complete {
                if response.auth_blob.is_empty() {
                    return Ok(());
                }
                return Err(Error::new("extended authentication", GwErrorKind::Connect));
            }
            if response.auth_blob.is_empty() {
                return Err(Error::new("extended authentication", GwErrorKind::Connect));
            }

            let (token, is_complete) = auth.step_extended_auth(Some(&response.auth_blob))?;
            if token.is_empty() {
                return Err(Error::new("extended authentication", GwErrorKind::Connect));
            }
            self.send_packet(&ExtendedAuthPkt {
                error_code: 0,
                auth_blob: token,
            })
            .await?;
            complete = is_complete;
        }
    }

    async fn tunnel(
        &mut self,
        reauth_tunnel_context: Option<u64>,
        consent_callback: Option<&mut GwConsentCallback<'_>>,
        default_consent: ConsentFallback,
    ) -> Result<(), Error> {
        let req = TunnelReqPkt {
            // No observed server works without this capability.
            caps: HttpCapsTy::MessagingConsentSign.as_u32() | HttpCapsTy::Reauth.as_u32(),
            fields_present: 0,
            reauth_tunnel_context,
            ..TunnelReqPkt::default()
        };
        self.send_packet(&req).await?;

        let (_hdr, bytes) = self.read_packet().await?;
        let mut cur = ReadCursor::new(&bytes);

        let resp = TunnelRespPkt::decode(&mut cur).map_err(|_| Error::new("TunnelDecode", GwErrorKind::Decode))?;
        if resp.status_code != 0 {
            return Err(Error::new("Tunnel", GwErrorKind::GatewayCode(resp.status_code)));
        }
        assert!(cur.eof());
        evaluate_consent_message(&resp.consent_msg, consent_callback, default_consent)?;
        Ok(())
    }

    async fn tunnel_auth(&mut self) -> Result<GwTunnelPolicy, Error> {
        let req = TunnelAuthPkt {
            fields_present: 0,
            client_name: self.client_name.clone(),
        };
        self.send_packet(&req).await?;

        let (_hdr, bytes) = self.read_packet().await?;
        let mut cur = ReadCursor::new(&bytes);
        let resp: TunnelAuthRespPkt =
            TunnelAuthRespPkt::decode(&mut cur).map_err(|_| Error::new("TunnelAuth", GwErrorKind::Decode))?;

        if resp.error_code != 0 {
            return Err(Error::new("TunnelAuth", GwErrorKind::GatewayCode(resp.error_code)));
        }
        Ok(GwTunnelPolicy {
            redirection_flags: resp.redirection_flags,
            idle_timeout_minutes: resp.idle_timeout_minutes,
            soh_response: resp.soh_response,
        })
    }

    async fn channel(&mut self) -> Result<ChannelResp, Error> {
        let req = ChannelPkt {
            resources: vec![self.target.server.clone()],
            port: self.server_port,
            protocol: 3,
        };
        self.send_packet(&req).await?;

        let (hdr, bytes) = self.read_packet().await?;
        assert!(hdr.ty == PktTy::ChannelResp);
        let mut cur: ReadCursor<'_> = ReadCursor::new(&bytes);
        let resp: ChannelResp =
            ChannelResp::decode(&mut cur).map_err(|_| Error::new("ChannelResp", GwErrorKind::Decode))?;
        if resp.error_code() != 0 {
            return Err(Error::new("ChannelCreate", GwErrorKind::GatewayCode(resp.error_code())));
        }
        assert!(cur.eof());
        Ok(resp)
    }
}

fn decode_consent_message(bytes: &[u8]) -> Result<String, Error> {
    if !bytes.len().is_multiple_of(2) {
        return Err(Error::new("TunnelConsent", GwErrorKind::Decode));
    }

    let code_units = bytes
        .chunks_exact(2)
        .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
        .collect::<Vec<_>>();
    let message = String::from_utf16(&code_units).map_err(|_| Error::new("TunnelConsent", GwErrorKind::Decode))?;
    Ok(message.strip_suffix('\0').unwrap_or(&message).to_owned())
}

fn evaluate_consent_message(
    consent_message: &[u8],
    consent_callback: Option<&mut GwConsentCallback<'_>>,
    default_consent: ConsentFallback,
) -> Result<(), Error> {
    if consent_message.is_empty() {
        return Ok(());
    }

    let message = decode_consent_message(consent_message)?;
    if let Some(consent_callback) = consent_callback {
        if consent_callback(&message) {
            return Ok(());
        }
        return Err(Error::new("TunnelConsent", GwErrorKind::ConsentDeclined));
    }

    if matches!(default_consent, ConsentFallback::Reject) {
        Err(Error::new("TunnelConsent", GwErrorKind::ConsentDeclined))
    } else {
        Ok(())
    }
}

const PACKET_BUFFER_SIZE: usize = 8192;

impl AsyncRead for GwClient {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        // Propagate error or premature exit (?)
        if !self.work_done {
            match self.work.poll_unpin(cx) {
                Poll::Ready(Err(e)) => {
                    self.work_done = true;
                    return Poll::Ready(Err(io::Error::other(e)));
                }
                Poll::Ready(Ok(Err(e))) => {
                    self.work_done = true;
                    return Poll::Ready(Err(io::Error::other(e)));
                }
                Poll::Ready(Ok(Ok(()))) => {
                    self.work_done = true;
                }
                Poll::Pending => (),
            }
        }

        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        // Drain immediately available packets in one read, keeping just one partial
        // packet. Never wait for a second packet after returning useful data.
        let before = buf.remaining();
        for _ in 0..16 {
            if self.rx_buf.is_empty() {
                let Poll::Ready(Some(packet)) = self.rx.poll_recv(cx) else { break };
                self.rx_buf = packet;
            }
            let count = buf.remaining().min(self.rx_buf.len());
            buf.put_slice(&self.rx_buf.split_to(count));
            if buf.remaining() == 0 {
                break;
            }
        }
        if buf.remaining() < before {
            return Poll::Ready(Ok(()));
        }
        if self.work_done {
            // The work task ended and no data is buffered: the gateway stream is closed.
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "gateway tunnel closed",
            )));
        }
        Poll::Pending
    }
}

impl AsyncWrite for GwClient {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, io::Error>> {
        // Propagate error or premature exit (?)
        if !self.work_done {
            match self.work.poll_unpin(cx) {
                Poll::Ready(Err(e)) => {
                    self.work_done = true;
                    return Poll::Ready(Err(io::Error::other(e)));
                }
                Poll::Ready(Ok(Err(e))) => {
                    self.work_done = true;
                    return Poll::Ready(Err(io::Error::other(e)));
                }
                Poll::Ready(Ok(Ok(()))) => {
                    self.work_done = true;
                }
                Poll::Pending => (),
            }
        }

        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        // Report a partial write so the caller retries the rest in subsequent packets.
        let overhead = HttpDataPkt { data: &[] }.size();
        let buf = &buf[..buf.len().min(PACKET_BUFFER_SIZE - overhead)];
        match self.tx.poll_reserve(cx) {
            Poll::Ready(Ok(())) => {
                if self.tx.send_item(Bytes::copy_from_slice(buf)).is_err() {
                    return Poll::Ready(Err(io::Error::other("Sender closed")));
                }
                return Poll::Ready(Ok(buf.len()));
            }
            Poll::Ready(Err(err)) => {
                return Poll::Ready(Err(io::Error::other(err)));
            }
            Poll::Pending => (),
        }

        Poll::Pending
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut core::task::Context<'_>) -> Poll<Result<(), io::Error>> {
        // TODO: call flush on the backing sink (e.g. websocket, but atleast for that backend doesnt seem to matter)?
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut core::task::Context<'_>) -> Poll<Result<(), io::Error>> {
        // Closing the outbound sender ends the write queue. Closing the inbound
        // receiver releases any pending receive permit when the caller is not
        // reading, so the work task can close the WebSocket and finish.
        self.tx.close();
        self.rx.close();
        if self.work_done {
            return Poll::Ready(Ok(()));
        }
        match self.work.poll_unpin(cx) {
            Poll::Ready(Ok(Ok(()))) => {
                self.work_done = true;
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Ok(Err(e))) => {
                self.work_done = true;
                Poll::Ready(Err(io::Error::other(e)))
            }
            Poll::Ready(Err(e)) => {
                self.work_done = true;
                Poll::Ready(Err(io::Error::other(e)))
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

#[cfg(test)]
mod pump_tests {
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::Role;

    use super::*;

    fn packet(kind: u16, body: &[u8]) -> Message {
        let length = u32::try_from(body.len() + 8).expect("a short packet").to_le_bytes();
        Message::Binary([&kind.to_le_bytes()[..], &[0, 0], &length, body].concat().into())
    }

    fn data(bytes: &[u8]) -> Message {
        let length = u16::try_from(bytes.len()).expect("a short packet").to_le_bytes();
        packet(10, &[&length[..], bytes].concat())
    }

    /// A tunnel, and the gateway's end of it after the handshake.
    async fn tunnel() -> (GwClient, WebSocketStream<tokio::io::DuplexStream>) {
        let (local, remote) = tokio::io::duplex(16 * 1024);
        let gateway = tokio::spawn(async move {
            let mut socket = WebSocketStream::from_raw_socket(remote, Role::Server, None).await;
            loop {
                let request = socket.next().await.expect("a request").expect("a request").into_data();
                let (kind, body) = match request[0] {
                    1 => (2, vec![0, 0, 0, 0, 1, 0, 0, 0, 0, 0]),
                    4 => (5, [&[0; 6][..], &[3, 0, 0, 0], &[1, 0, 0, 0], &[0; 4]].concat()),
                    6 => (7, vec![0; 8]),
                    _ => (9, vec![0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]),
                };
                socket.send(packet(kind, &body)).await.expect("send");
                if kind == 9 {
                    return socket;
                }
            }
        });
        let stream: packet_io::GatewayStream = Box::new(local);
        let (sink, stream) = WebSocketStream::from_raw_socket(stream, Role::Client, None)
            .await
            .split();
        let transport = GatewayTransport {
            io: PacketIo::websocket(sink, stream),
            session_authentication: GwSessionAuthentication::Http,
        };
        let target = GwConnectTarget {
            gw_endpoint: "gateway.test:443".to_owned(),
            gw_user: String::new(),
            gw_pass: String::new(),
            smart_card: None,
            server: "server.test".to_owned(),
        };
        let reopen: TransportFactory = Box::new(|| Box::pin(core::future::pending()));
        let client = GwClient::connect_ws_with_reauth(target, "test", 3389, transport, reopen, None)
            .await
            .expect("connect");
        (client, gateway.await.expect("gateway"))
    }

    /// In-memory WebSocket, no TLS or real network. Compare like-for-like builds.
    #[tokio::test]
    #[ignore = "manual throughput and round-trip benchmark"]
    async fn gateway_speed() {
        for _ in 0..7 {
            let (mut client, mut gateway) = tunnel().await;
            let packet = data(&[7; 1024]);
            let start = std::time::Instant::now();
            let send = async {
                for _ in 0..16384 {
                    gateway.send(packet.clone()).await.expect("send");
                }
            };
            let receive = async {
                let mut buf = [0; 16384];
                for _ in 0..1024 {
                    client.read_exact(&mut buf).await.expect("read");
                }
            };
            tokio::join!(send, receive);
            let speed = 16.0 / start.elapsed().as_secs_f64();
            let start = std::time::Instant::now();
            for _ in 0..1000 {
                client.write_all(&[1; 20]).await.expect("input");
                gateway.next().await.expect("data").expect("frame");
                gateway.send(data(&[2])).await.expect("reply");
                client.read_exact(&mut [0]).await.expect("read");
            }
            println!("{speed:.2} MiB/s, {:.2} us/round trip", start.elapsed().as_secs_f64()*1000.0);
        }
    }

    #[tokio::test]
    async fn sending_goes_on_while_received_data_waits() {
        let (mut client, gateway) = tunnel().await;
        let (mut to_client, mut from_client) = gateway.split();
        let sender = tokio::spawn(async move {
            for _ in 0..200 {
                to_client.send(data(&[7; 1000])).await.expect("send");
            }
            to_client
        });
        let receiver = tokio::spawn(async move {
            let mut count = 0;
            while count < 50 * 100 {
                count += from_client.next().await.expect("data").expect("data").len() - 10;
            }
        });
        // Let the received data pile up first, as a burst of graphics does.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let exchange = async {
            for _ in 0..50 {
                client.write_all(&[1; 100]).await.expect("write");
            }
            let mut received = vec![0; 200 * 1000];
            client.read_exact(&mut received).await.expect("read");
            assert!(received.iter().all(|&byte| byte == 7));
            receiver.await.expect("receiver");
        };
        tokio::time::timeout(Duration::from_secs(5), exchange)
            .await
            .expect("the tunnel got stuck");
        let _ = sender.await.expect("sender");
    }

    #[tokio::test]
    async fn stalled_writer_does_not_block_display() {
        let (client, mut gateway) = tunnel().await;
        let (mut read, mut write) = tokio::io::split(client);
        let writer = tokio::spawn(async move {
            write.write_all(&[9; 100_000]).await.expect("write");
        });
        // The peer refuses to read. Its 16 KiB receive buffer fills first.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!writer.is_finished());
        gateway.send(data(&[1, 2, 3])).await.expect("send");
        let mut received = [0; 3];
        tokio::time::timeout(Duration::from_secs(2), read.read_exact(&mut received))
            .await
            .expect("read blocked behind write")
            .expect("read");
        assert_eq!(received, [1, 2, 3]);
        writer.abort();
    }

    #[tokio::test]
    async fn empty_packets_do_not_stop_reading() {
        let (mut client, mut gateway) = tunnel().await;
        let reader = tokio::spawn(async move {
            let mut received = [0; 3];
            client.read_exact(&mut received).await.expect("read");
            received
        });
        for bytes in [&[][..], &[1, 2, 3]] {
            tokio::time::sleep(Duration::from_millis(50)).await;
            gateway.send(data(bytes)).await.expect("send");
        }
        let received = tokio::time::timeout(Duration::from_secs(5), reader)
            .await
            .expect("reading got stuck");
        assert_eq!(received.expect("reader"), [1, 2, 3]);
    }

    #[tokio::test]
    async fn long_writes_arrive_whole() {
        let (mut client, mut gateway) = tunnel().await;
        let sent: Vec<u8> = (0..100_000u32).map(|index| index.to_le_bytes()[0]).collect();
        let expected = sent.clone();
        let writer = tokio::spawn(async move {
            client.write_all(&sent).await.expect("write");
            client
        });
        let mut received = Vec::new();
        while received.len() < expected.len() {
            let message = tokio::time::timeout(Duration::from_secs(5), gateway.next())
                .await
                .expect("writing got stuck");
            received.extend_from_slice(&message.expect("data").expect("data").into_data()[10..]);
        }
        assert!(received == expected);
        writer.await.expect("writer");
    }
}

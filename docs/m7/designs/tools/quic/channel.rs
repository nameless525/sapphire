//! D40 host-only check. Run with cargo test --locked --test channel.
//! All packets move between memory buffers. The addresses are TEST-NET labels.
//!
//! The codec writes the 3 B v3.1 header. D40's `WireV32Hdr8` takes 8 B, so add 5 B for each
//! datagram (2,500 B over 1,000 ticks) to compare with v3.2.
//! The decoder flags missing batches, but nothing here retransmits them. After an unannounced
//! drop at K=1, recovery waits for the next keyframe. `NW0` prototypes the one-RTT selective retransmit and `NW2` ships it.
#![forbid(unsafe_code)]

use bytes::BytesMut;
use quinn_proto::{
    ClientConfig, Connection, ConnectionHandle, DatagramEvent, Endpoint, Event, ServerConfig,
    crypto::rustls::{QuicClientConfig, QuicServerConfig},
};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair,
    PKCS_ECDSA_P256_SHA256,
};
use rustls::{
    RootCertStore, SignatureAlgorithm, SignatureScheme,
    crypto::ring::default_provider,
    pki_types::{PrivatePkcs8KeyDer, SubjectPublicKeyInfoDer},
    sign::{CertifiedKey, Signer, SigningKey, SingleCertAndKey},
    version::TLS13,
};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

const HOST: &str = "coop.invalid";
const PAYLOAD: usize = 27;
const MIN_WIRE_V32_DATAGRAM: usize = 128; // D40 3.2 "Channel selection": minimum QUIC DATAGRAM PMTUD floor
const CLIENT: u8 = 1;
const SERVER: u8 = 2;
const MTU_SLAB: usize = 1500;
const MAX_TX_PER_STEP: usize = 64;
const RING_SLOTS: usize = MAX_TX_PER_STEP;
const SLAB_BYTES: usize = MTU_SLAB * 16;

/// Fixed-capacity zero-allocation packet staging ring (`[u8; 1500]` slabs + destination).
struct PacketRing {
    slots: [[u8; MTU_SLAB]; RING_SLOTS],
    lens: [usize; RING_SLOTS],
    dests: [SocketAddr; RING_SLOTS],
    head: usize,
    tail: usize,
    len: usize,
}

impl PacketRing {
    fn new() -> Self {
        Self {
            slots: [[0u8; MTU_SLAB]; RING_SLOTS],
            lens: [0; RING_SLOTS],
            dests: [SocketAddr::from(([0, 0, 0, 0], 0)); RING_SLOTS],
            head: 0,
            tail: 0,
            len: 0,
        }
    }

    fn is_full(&self) -> bool {
        self.len == RING_SLOTS
    }

    fn push(&mut self, dest: SocketAddr, data: &[u8]) -> bool {
        if self.len == RING_SLOTS || data.len() > MTU_SLAB {
            return false;
        }
        self.slots[self.tail][..data.len()].copy_from_slice(data);
        self.lens[self.tail] = data.len();
        self.dests[self.tail] = dest;
        self.tail = (self.tail + 1) % RING_SLOTS;
        self.len += 1;
        true
    }

    fn pop_into(&mut self, out: &mut [u8; MTU_SLAB]) -> Option<(SocketAddr, usize)> {
        if self.len == 0 {
            return None;
        }
        let n = self.lens[self.head];
        let dest = self.dests[self.head];
        out[..n].copy_from_slice(&self.slots[self.head][..n]);
        self.head = (self.head + 1) % RING_SLOTS;
        self.len -= 1;
        Some((dest, n))
    }
}

/// Preallocated `BytesMut` slab whose backing pointer range `[base .. base + cap)` is
/// tracked on every slice so ANY fresh heap reallocation (even <= initial cap) is caught.
struct TrackedSlab {
    buf: BytesMut,
    base_ptr: usize,
    base_cap: usize,
    reallocs: usize,
}

impl TrackedSlab {
    fn new(cap: usize) -> Self {
        let buf = BytesMut::with_capacity(cap);
        let base_ptr = buf.as_ptr() as usize;
        let base_cap = buf.capacity();
        Self {
            buf,
            base_ptr,
            base_cap,
            reallocs: 0,
        }
    }

    fn slice(&mut self, data: &[u8]) -> BytesMut {
        // Eagerly rewind to base_ptr whenever half the slab has been consumed and no
        // prior split is pinned, keeping >= SLAB_BYTES/2 cushion for multi-packet bursts.
        if self.buf.capacity() < self.base_cap / 2 {
            let _ = self.buf.try_reclaim(self.base_cap);
        }
        if self.buf.capacity() < data.len() {
            if !self.buf.try_reclaim(data.len()) {
                self.buf.reserve(data.len());
            }
        }
        let ptr = self.buf.as_ptr() as usize;
        if ptr < self.base_ptr || ptr >= self.base_ptr + self.base_cap {
            self.reallocs += 1;
            self.base_ptr = ptr;
            self.base_cap = self.buf.capacity();
        }
        self.buf.extend_from_slice(data);
        self.buf.split()
    }
}

// Quinn hides rustls' handshake_kind. In rustls 0.23.46 server/tls13.rs,
// emit_certificate_verify_tls13 selects a signer only for a full handshake.
// Delegate every operation to the original key, observing only the count.
#[derive(Debug)]
struct ObservedKey {
    key: Arc<dyn SigningKey>,
    selections: AtomicUsize,
}
impl SigningKey for ObservedKey {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        let signer = self.key.choose_scheme(offered)?;
        self.selections.fetch_add(1, Relaxed);
        Some(signer)
    }
    fn algorithm(&self) -> SignatureAlgorithm {
        self.key.algorithm()
    }
    fn public_key(&self) -> Option<SubjectPublicKeyInfoDer<'_>> {
        self.key.public_key()
    }
}

type Configs = (ClientConfig, Arc<ServerConfig>, Arc<ObservedKey>);

fn configs(resume: bool) -> Result<Configs, Box<dyn std::error::Error>> {
    let mut root = CertificateParams::default();
    root.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    root.distinguished_name
        .push(DnType::CommonName, "D40 ephemeral test CA");
    let ca = CertifiedIssuer::self_signed(root, KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?)?;
    let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
    let leaf = CertificateParams::new(vec![HOST.into()])?.signed_by(&leaf_key, &ca)?;

    let provider = Arc::new(default_provider());
    let mut roots = RootCertStore::empty();
    roots.add(ca.der().clone())?;
    let mut client = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth();
    client.enable_early_data = false;
    if !resume {
        client.resumption = rustls::client::Resumption::disabled();
    }

    // Normal WebPKI server authentication. D40 roster authentication is out of scope.
    let mut cert = CertifiedKey::from_der(
        vec![leaf.der().clone()],
        PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into(),
        &provider,
    )?;
    let observed = Arc::new(ObservedKey {
        key: cert.key,
        selections: AtomicUsize::new(0),
    });
    cert.key = observed.clone();
    let mut server = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(SingleCertAndKey::from(cert)));
    server.max_early_data_size = 0;
    let client = ClientConfig::new(Arc::new(QuicClientConfig::try_from(client)?));
    let server = ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(server)?));
    Ok((client, Arc::new(server), observed))
}

#[derive(Debug, PartialEq, Eq)]
enum SendError {
    NotConnected,
    ExceedsPmtud { payload: usize, max_size: usize },
    Transport(String),
}

struct Peer {
    endpoint: Endpoint,
    addr: SocketAddr,
    session: Option<(ConnectionHandle, Connection)>,
    connected: bool,
    marker: u8,
    auto_send_marker: bool,
    /// Preallocated reusable buffers — zero per-step harness heap allocations in steady state.
    response_buf: Vec<u8>,
    tx_buf: Vec<u8>,
    rx_slab: TrackedSlab,
    tx_payload_slab: TrackedSlab,
    last_max_datagram: Option<usize>,
    dropped_malformed: usize,
    stateless_responses: usize,
    tx_wire_bytes: usize,
    tx_packets: usize,
    tx_ring: PacketRing,
    tx_scratch: [u8; MTU_SLAB],
    connection_lost: Option<String>,
    last_send_error: Option<SendError>,
    path_migrations: usize,
    dropped_stale_path: usize,
    last_tx_destination: Option<SocketAddr>,
}

impl Peer {
    fn new(id: u8, server: Option<Arc<ServerConfig>>) -> Self {
        Self::with_auto_marker(id, server, true)
    }

    fn with_auto_marker(id: u8, server: Option<Arc<ServerConfig>>, auto_send_marker: bool) -> Self {
        Self {
            endpoint: Endpoint::new(Default::default(), server, false, None),
            addr: SocketAddr::from(([192, 0, 2, id], 4433)),
            session: None,
            connected: false,
            marker: id,
            auto_send_marker,
            response_buf: Vec::with_capacity(MTU_SLAB),
            tx_buf: Vec::with_capacity(MTU_SLAB),
            rx_slab: TrackedSlab::new(SLAB_BYTES),
            tx_payload_slab: TrackedSlab::new(SLAB_BYTES),
            last_max_datagram: None,
            dropped_malformed: 0,
            stateless_responses: 0,
            tx_wire_bytes: 0,
            tx_packets: 0,
            tx_ring: PacketRing::new(),
            tx_scratch: [0u8; MTU_SLAB],
            connection_lost: None,
            last_send_error: None,
            path_migrations: 0,
            dropped_stale_path: 0,
            last_tx_destination: None,
        }
    }

    /// Handle NAT rebinding / Wi-Fi<->5G path migration cleanly without panicking.
    fn on_path_migrated(&mut self, new_addr: SocketAddr) {
        self.addr = new_addr;
        self.path_migrations += 1;
        if let Some((_, conn)) = self.session.as_mut() {
            self.last_max_datagram = conn.datagrams().max_size();
        }
    }

    fn send_datagram(&mut self, payload: &[u8]) -> Result<(), SendError> {
        let Some((_, conn)) = self.session.as_mut() else {
            return Err(SendError::NotConnected);
        };
        // Re-query PMTUD datagram limit on every send so path-MTU shrink never panics.
        let max_size = conn.datagrams().max_size().unwrap_or(0);
        self.last_max_datagram = Some(max_size);
        if payload.len() > max_size {
            return Err(SendError::ExceedsPmtud {
                payload: payload.len(),
                max_size,
            });
        }
        let bytes = self.tx_payload_slab.slice(payload).freeze();
        conn.datagrams()
            .send(bytes, false)
            .map_err(|e| SendError::Transport(e.to_string()))
    }

    fn receive(&mut self, now: Instant, from: SocketAddr, data: &[u8]) {
        self.response_buf.clear();
        let pkt = self.rx_slab.slice(data);
        // Non-panicking malformed-UDP guard.
        let Some(event) =
            self.endpoint
                .handle(now, from, None, None, pkt, &mut self.response_buf)
        else {
            self.dropped_malformed += 1;
            return;
        };
        match event {
            DatagramEvent::NewConnection(incoming) => {
                if self.session.is_some() {
                    self.dropped_malformed += 1;
                    return;
                }
                self.response_buf.clear();
                match self
                    .endpoint
                    .accept(incoming, now, &mut self.response_buf, None)
                {
                    Ok(pair) => self.session = Some(pair),
                    Err(_) => self.dropped_malformed += 1,
                }
            }
            DatagramEvent::ConnectionEvent(id, event) => {
                if let Some((expected, conn)) = self.session.as_mut()
                    && *expected == id
                {
                    conn.handle_event(event);
                } else {
                    self.dropped_malformed += 1;
                }
            }
            DatagramEvent::Response(_) => {
                self.stateless_responses += 1;
            }
        }
    }

    /// Drain all pending endpoint events, connection events, and bounded burst transmits
    /// per step (fixing 1-event/ms throttling) with zero per-packet Vec allocations.
    fn step(&mut self, now: Instant, peer: &mut Peer) {
        self.step_with_drop(now, peer, |_| false);
    }

    fn step_with_drop<F>(&mut self, now: Instant, peer: &mut Peer, mut should_drop: F)
    where
        F: FnMut(&[u8]) -> bool,
    {
        let mut send_marker = false;
        {
            let Some((id, conn)) = self.session.as_mut() else {
                return;
            };
            assert!(!conn.has_0rtt() && !conn.accepted_0rtt());
            if conn.poll_timeout().is_some_and(|t| t <= now) {
                conn.handle_timeout(now);
            }
            while let Some(event) = conn.poll_endpoint_events() {
                if let Some(reply) = self.endpoint.handle_event(*id, event) {
                    conn.handle_event(reply);
                }
            }
            while let Some(ev) = conn.poll() {
                match ev {
                    Event::Connected => {
                        self.connected = true;
                        let max_sz = conn.datagrams().max_size().unwrap_or(0);
                        self.last_max_datagram = Some(max_sz);
                        assert!(max_sz >= PAYLOAD && max_sz >= MIN_WIRE_V32_DATAGRAM);
                        if self.auto_send_marker {
                            send_marker = true;
                        }
                    }
                    Event::ConnectionLost { reason } => {
                        self.connected = false;
                        self.connection_lost = Some(reason.to_string());
                    }
                    _ => {
                        // Re-check PMTUD limit on any path/state event.
                        self.last_max_datagram = conn.datagrams().max_size();
                    }
                }
            }
        }
        if send_marker {
            let marker = [self.marker; PAYLOAD];
            if let Err(err) = self.send_datagram(&marker) {
                self.last_send_error = Some(err);
            }
        }
        if let Some((_, conn)) = self.session.as_mut() {
            for _ in 0..MAX_TX_PER_STEP {
                if self.tx_ring.is_full() {
                    break;
                }
                self.tx_buf.clear();
                let Some(tx) = conn.poll_transmit(now, 1, &mut self.tx_buf) else {
                    break;
                };
                self.last_tx_destination = Some(tx.destination);
                self.tx_wire_bytes += tx.size;
                self.tx_packets += 1;
                assert!(self.tx_ring.push(tx.destination, &self.tx_buf[..tx.size]));
            }
        }
        while let Some((dest, n)) = self.tx_ring.pop_into(&mut self.tx_scratch) {
            // Migration-safe routing: packets aimed at a stale pre-migration
            // NAT binding are dropped cleanly instead of panicking on `dest != peer.addr`.
            if dest != peer.addr {
                self.dropped_stale_path += 1;
                continue;
            }
            if !should_drop(&self.tx_scratch[..n]) {
                peer.receive(now, self.addr, &self.tx_scratch[..n]);
            }
        }
    }

    fn finish(mut self, expected: u8) -> [u8; 32] {
        assert!(self.connected);
        let (_, mut conn) = self.session.take().unwrap();
        assert!(!conn.is_closed() && !conn.is_handshaking());
        assert!(!conn.has_0rtt() && !conn.accepted_0rtt());
        if self.marker == CLIENT {
            assert_eq!(conn.crypto_session().early_data_accepted(), Some(false));
        }
        assert_eq!(
            conn.datagrams().recv().unwrap().as_ref(),
            &[expected; PAYLOAD]
        );
        let mut binding = [0; 32];
        conn.crypto_session()
            .export_keying_material(&mut binding, b"EXPORTER-Channel-Binding", b"")
            .unwrap();
        binding
    }
}

/// Canonical 6-byte per-tick primary input matching D40 §3.2 fields:
///   lane 0 (byte 0):   buttons_lo (8 bits)
///   lane 1 (byte 1):   buttons_hi + stage/ext/urgent masks
///   lane 2 (byte 2):   move X (`i8`)
///   lane 3 (byte 3):   move Z (`i8`)
///   lane 4 (byte 4):   lean (`i8`)
///   lane 5 (byte 5, lo nibble): stance/modifier
///   lane 6 (byte 5, hi nibble): action_ext flags
/// Note: 4 ticks of D40 Wire v3 pack into a 21 B (constant buttons) or 23 B (changing buttons)
/// source datagram plus 2 × 27 B Cauchy repair datagrams = 75–77 B per 4-tick group
/// (18,750–19,250 B protected / 5,250–5,750 B unprotected over 1,000 ticks = 250 groups).
const SAMPLE_BYTES: usize = 6;
const BATCH_TICKS: usize = 2; // 30 Hz 2-tick batch cadence (500 datagrams / 1,000 ticks)
const WIRE_V31_VERSION: u8 = 0x30;
const KEYFRAME_BATCH_INTERVAL: u32 = 60; // every 2.0 s @ 30 Hz
const MAX_G2_IN_FLIGHT_GROUPS: u8 = 12; // D40 Wire v3.2 G=2 cap (12 < 32, zero u5 wrap!)
const CREDIT_U5_MASK: u8 = 0x1F;        // 5-bit modulo-32 cumulative retirement credit

/// 5-bit (mod-32) window retirement credit tracker for G=2 (cap 12 in-flight groups).
/// Prevents the legacy 4-bit (mod-16) credit wrap where 16 % 16 == 0 deadlocked.
#[derive(Clone, Copy, Debug)]
struct WindowCreditU5 {
    retired_u5: u8,
    in_flight: u8,
    max_in_flight: u8,
}

impl WindowCreditU5 {
    const fn new_g2() -> Self {
        Self {
            retired_u5: 0,
            in_flight: 0,
            max_in_flight: MAX_G2_IN_FLIGHT_GROUPS,
        }
    }

    fn try_send_group(&mut self) -> bool {
        if self.in_flight >= self.max_in_flight {
            return false;
        }
        self.in_flight += 1;
        true
    }

    fn retire_groups(&mut self, count: u8) -> u8 {
        self.retired_u5 = self.retired_u5.wrapping_add(count) & CREDIT_U5_MASK;
        self.retired_u5
    }

    /// Compute unambiguous cumulative retirement delta modulo 32.
    const fn credit_delta(reported_u5: u8, previous_u5: u8) -> u8 {
        reported_u5.wrapping_sub(previous_u5) & CREDIT_U5_MASK
    }

    fn apply_ack(&mut self, reported_u5: u8, previous_u5: u8) -> u8 {
        let delta = Self::credit_delta(reported_u5, previous_u5);
        self.in_flight = self.in_flight.saturating_sub(delta);
        delta
    }
}

/// Per-tick lane mask over the 6-byte D40 primary sample (bit 7 reserved = 0).
const TICK_LANES: [(usize, usize, u8); 7] = [
    (0, 1, 0xFF), // lane 0: buttons_lo
    (1, 2, 0xFF), // lane 1: buttons_hi + masks
    (2, 3, 0xFF), // lane 2: move X
    (3, 4, 0xFF), // lane 3: move Z
    (4, 5, 0xFF), // lane 4: lean
    (5, 6, 0x0F), // lane 5: stance/modifier nibble
    (5, 6, 0xF0), // lane 6: action_ext nibble
];

type BatchSamples = [[u8; SAMPLE_BYTES]; BATCH_TICKS];

struct WireV31Encoder {
    history: [BatchSamples; 4],
    have_history: usize,
    loss_ewma_permille: u32,
}

impl WireV31Encoder {
    fn new() -> Self {
        Self {
            history: [[[0u8; SAMPLE_BYTES]; BATCH_TICKS]; 4],
            have_history: 0,
            loss_ewma_permille: 0,
        }
    }

    fn update_loss_permille(&mut self, sample_permille: u32) {
        // Fixed-point EWMA: 3/4 prior + 1/4 sample for responsive K adaptation.
        self.loss_ewma_permille = (self.loss_ewma_permille * 3 + sample_permille) / 4;
    }

    fn adaptive_k(&self) -> usize {
        if self.loss_ewma_permille < 5 {
            1
        } else if self.loss_ewma_permille < 30 {
            2
        } else {
            3
        }
    }

    fn encode_tick_delta(prev: &[u8; SAMPLE_BYTES], cur: &[u8; SAMPLE_BYTES], out: &mut [u8]) -> usize {
        let mut mask = 0u8;
        let mut pos = 1;
        for (bit, &(lo, hi, lane_mask)) in TICK_LANES[..5].iter().enumerate() {
            let changed = (lo..hi).any(|i| ((prev[i] ^ cur[i]) & lane_mask) != 0);
            if changed {
                mask |= 1u8 << bit;
                for i in lo..hi {
                    out[pos] = cur[i] ^ prev[i];
                    pos += 1;
                }
            }
        }
        let b5_diff = cur[5] ^ prev[5];
        let lo_changed = (b5_diff & 0x0F) != 0;
        let hi_changed = (b5_diff & 0xF0) != 0;
        if lo_changed {
            mask |= 1u8 << 5;
        }
        if hi_changed {
            mask |= 1u8 << 6;
        }
        if lo_changed || hi_changed {
            // Pack both nibbles of byte 5 into a single byte when both change.
            out[pos] = b5_diff;
            pos += 1;
        }
        out[0] = mask;
        pos
    }

    /// Encode a 2-tick batch relative to `anchor_tick`.
    /// When both ticks match `anchor_tick` (steady hold), emits 1 byte (`0x00` dual-hold marker).
    fn encode_batch_delta(
        anchor: &[u8; SAMPLE_BYTES],
        batch: &BatchSamples,
        out: &mut [u8],
    ) -> usize {
        if batch[0] == *anchor && batch[1] == *anchor {
            out[0] = 0x00; // dual-hold compact sentinel (bit 7 = 0, subflag = 0)
            return 1;
        }
        // Tag byte 0x01 precedes two tick deltas.
        out[0] = 0x01;
        let mut pos = 1;
        pos += Self::encode_tick_delta(anchor, &batch[0], &mut out[pos..]);
        pos += Self::encode_tick_delta(&batch[0], &batch[1], &mut out[pos..]);
        pos
    }

    /// Encode 30 Hz 2-tick batch `batch_id` with adaptive `K=1..3` piggybacked history
    /// into a single datagram (`[u8; MTU_SLAB]`). Zero heap allocations.
    fn encode_batch(
        &mut self,
        batch_id: u32,
        batch: &BatchSamples,
        force_keyframe: bool,
        out: &mut [u8; MTU_SLAB],
    ) -> usize {
        let prev_count = self.have_history;
        for i in (1..4).rev() {
            self.history[i] = self.history[i - 1];
        }
        self.history[0] = *batch;
        self.have_history = (prev_count + 1).min(4);

        let k = self.adaptive_k().min(self.have_history);
        let keyframe = force_keyframe
            || prev_count == 0
            || (batch_id % KEYFRAME_BATCH_INTERVAL == 0)
            || (k >= self.have_history);

        // 3 B header: [version(4) | (k-1)(2) | rsv(1) | keyframe(1), batch_lo: u16 LE]
        out[0] = WIRE_V31_VERSION | ((k as u8 - 1) << 2) | u8::from(keyframe);
        out[1..3].copy_from_slice(&(batch_id as u16).to_le_bytes());
        let mut pos = 3;

        let oldest = k - 1;
        if keyframe {
            // Full 2-tick oldest batch (`12 B`), then delta-encoded newer batches `oldest-1 ..= 0`.
            out[pos..pos + SAMPLE_BYTES].copy_from_slice(&self.history[oldest][0]);
            pos += SAMPLE_BYTES;
            out[pos..pos + SAMPLE_BYTES].copy_from_slice(&self.history[oldest][1]);
            pos += SAMPLE_BYTES;
            for idx in (0..oldest).rev() {
                pos += Self::encode_batch_delta(
                    &self.history[idx + 1][BATCH_TICKS - 1],
                    &self.history[idx],
                    &mut out[pos..],
                );
            }
        } else {
            for idx in (0..=oldest).rev() {
                pos += Self::encode_batch_delta(
                    &self.history[idx + 1][BATCH_TICKS - 1],
                    &self.history[idx],
                    &mut out[pos..],
                );
            }
        }
        pos
    }
}

struct WireV31Decoder {
    last_batch: Option<u32>,
    contiguous_batch: Option<u32>,
    last_sample: [u8; SAMPLE_BYTES],
    missing_nack_mask: u16,
    gap_start: Option<u32>,
    gap_count: u32,
}

impl WireV31Decoder {
    fn new() -> Self {
        Self {
            last_batch: None,
            contiguous_batch: None,
            last_sample: [0u8; SAMPLE_BYTES],
            missing_nack_mask: 0,
            gap_start: None,
            gap_count: 0,
        }
    }

    fn missing_nack_mask(&self) -> u16 {
        self.missing_nack_mask
    }

    fn gap_range(&self) -> Option<(u32, u32)> {
        self.gap_start.map(|s| (s, self.gap_count))
    }

    /// Batches of the gap that the 16-bit NACK mask can name, so a gap of any length costs at most 16 steps.
    fn masked_batches(base: u32, start_bid: u32, end_exclusive: u32) -> std::ops::Range<u32> {
        start_bid.max(base)..end_exclusive.min(base.saturating_add(16))
    }

    fn record_missing_range(&mut self, start_bid: u32, end_exclusive: u32) {
        if end_exclusive <= start_bid {
            return;
        }
        let base = self.contiguous_batch.map_or(start_bid, |c| c + 1);
        for bid in Self::masked_batches(base, start_bid, end_exclusive) {
            self.missing_nack_mask |= 1u16 << (bid - base);
        }
        match self.gap_start {
            None => {
                self.gap_start = Some(start_bid);
                self.gap_count = end_exclusive - start_bid;
            }
            Some(existing_start) => {
                let lo = existing_start.min(start_bid);
                let hi = (existing_start + self.gap_count).max(end_exclusive);
                self.gap_start = Some(lo);
                self.gap_count = hi - lo;
            }
        }
    }

    /// Advance the contiguous frontier once a reliable repair fills a gap. The caller supplies it.
    fn ack_gap_repaired(&mut self, repaired_up_to: u32) {
        self.contiguous_batch = Some(match self.contiguous_batch {
            Some(c) => c.max(repaired_up_to),
            None => repaired_up_to,
        });
        if let Some(gs) = self.gap_start {
            let ge = gs + self.gap_count;
            if repaired_up_to + 1 >= ge {
                self.gap_start = None;
                self.gap_count = 0;
                self.missing_nack_mask = 0;
                // Advance contiguous_batch through any batches already decoded past the repaired gap.
                self.contiguous_batch = Some(
                    self.last_batch
                        .map_or(repaired_up_to, |lb| lb.max(repaired_up_to)),
                );
            } else if repaired_up_to + 1 > gs {
                let new_start = repaired_up_to + 1;
                self.gap_start = Some(new_start);
                self.gap_count = ge - new_start;
                self.missing_nack_mask = 0;
                self.record_missing_range(new_start, ge);
            }
        }
    }

    /// XOR of one tick delta and its length. Only the form of `encode_tick_delta` is read: bit 7 is zero,
    /// and a lane or nibble with a mask bit has a nonzero XOR.
    fn tick_delta(src: &[u8]) -> Option<([u8; SAMPLE_BYTES], usize)> {
        let mask = *src.first()?;
        if mask & 0x80 != 0 {
            return None;
        }
        let mut xor = [0u8; SAMPLE_BYTES];
        let mut pos = 1;
        for (bit, &(lo, hi, _)) in TICK_LANES[..5].iter().enumerate() {
            if (mask & (1u8 << bit)) != 0 {
                let lane = src.get(pos..pos + (hi - lo))?;
                if lane.iter().all(|&d| d == 0) {
                    return None;
                }
                xor[lo..hi].copy_from_slice(lane);
                pos += hi - lo;
            }
        }
        if (mask & 0x60) != 0 {
            let d = *src.get(pos)?;
            // Byte 5 holds both nibbles. Each one is nonzero exactly when its mask bit is set.
            if (d & 0x0F != 0) != (mask & 0x20 != 0) || (d & 0xF0 != 0) != (mask & 0x40 != 0) {
                return None;
            }
            xor[5] = d;
            pos += 1;
        }
        Some((xor, pos))
    }

    /// XOR of each tick of one batch delta against the tick before it, and the length. Tag `0x01` without a
    /// change is refused: the one-byte tag `0x00` is its only form.
    fn batch_delta(src: &[u8]) -> Option<(BatchSamples, usize)> {
        match *src.first()? {
            0x00 => Some(([[0u8; SAMPLE_BYTES]; BATCH_TICKS], 1)),
            0x01 => {
                let (d0, n0) = Self::tick_delta(&src[1..])?;
                let (d1, n1) = Self::tick_delta(&src[1 + n0..])?;
                if n0 == 1 && n1 == 1 {
                    return None;
                }
                Some(([d0, d1], 1 + n0 + n1))
            }
            _ => None,
        }
    }

    fn skip_batch_delta(src: &[u8]) -> Option<usize> {
        Self::batch_delta(src).map(|(_, used)| used)
    }

    fn apply_batch_delta(
        anchor: &[u8; SAMPLE_BYTES],
        src: &[u8],
    ) -> Option<(BatchSamples, usize)> {
        let (mut batch, used) = Self::batch_delta(src)?;
        let mut base = *anchor;
        for tick in &mut batch {
            for (d, b) in tick.iter_mut().zip(base) {
                *d ^= b;
            }
            base = *tick;
        }
        Some((batch, used))
    }

    /// Decode a Wire v3.1 30 Hz 2-tick datagram into `out_batches[..n]` in chronological order.
    /// Signed half-window (`delta <= 32_767`) reconstruction allows keyframe recovery across
    /// arbitrary gaps (`delta > 16`, preventing permanent deadlock on K=1 single drop
    /// and K=3 3-packet burst drop) while reporting explicit gaps and `missing_nack_mask`.
    /// Nothing answers that mask here. Batches before the keyframe's history stay missing.
    fn decode_datagram(
        &mut self,
        pkt: &[u8],
        out_batches: &mut [(u32, BatchSamples); 3],
    ) -> Option<usize> {
        if pkt.len() < 3 || (pkt[0] & 0xF0) != WIRE_V31_VERSION || (pkt[0] & 0x02) != 0 {
            return None;
        }
        let k = (((pkt[0] >> 2) & 0x03) + 1) as usize;
        if !(1..=3).contains(&k) {
            return None;
        }
        let keyframe = (pkt[0] & 1) != 0;
        let batch_lo = u16::from_le_bytes([pkt[1], pkt[2]]);
        let batch_id = match self.last_batch {
            None => u32::from(batch_lo),
            Some(prev) => {
                let delta = batch_lo.wrapping_sub(prev as u16);
                // Signed half-window: reject duplicates (0) and stale/reordered (> 32_767),
                // but NEVER reject forward keyframes with delta > 16.
                if delta == 0 || delta > 32_767 {
                    return None;
                }
                prev.checked_add(u32::from(delta))?
            }
        };
        // Checked underflow guard: rejects malformed (batch_id=0, k=3, keyframe=1) without panic.
        let first_batch = batch_id.checked_add(1)?.checked_sub(k as u32)?;

        let mut pos = 3;
        let mut decoded = [[[0u8; SAMPLE_BYTES]; BATCH_TICKS]; 3];
        if keyframe {
            if pos + SAMPLE_BYTES * BATCH_TICKS > pkt.len() {
                return None;
            }
            decoded[0][0].copy_from_slice(&pkt[pos..pos + SAMPLE_BYTES]);
            pos += SAMPLE_BYTES;
            decoded[0][1].copy_from_slice(&pkt[pos..pos + SAMPLE_BYTES]);
            pos += SAMPLE_BYTES;
            for i in 1..k {
                let (next, used) =
                    Self::apply_batch_delta(&decoded[i - 1][BATCH_TICKS - 1], &pkt[pos..])?;
                decoded[i] = next;
                pos += used;
            }
            if pos != pkt.len() {
                return None;
            }
            if let Some(prev) = self.last_batch {
                if first_batch > prev + 1 {
                    // Explicit gap & selective NACK tracking: NEVER silently skip missing batches!
                    self.record_missing_range(prev + 1, first_batch);
                } else if self.contiguous_batch == Some(prev) {
                    self.contiguous_batch = Some(batch_id);
                    self.missing_nack_mask = 0;
                    self.gap_start = None;
                    self.gap_count = 0;
                }
            } else {
                self.contiguous_batch = Some(batch_id);
            }
            let mut emitted = 0;
            for i in 0..k {
                let bid = first_batch + i as u32;
                if self.last_batch.is_none_or(|p| bid > p) {
                    out_batches[emitted] = (bid, decoded[i]);
                    emitted += 1;
                }
            }
            self.last_batch = Some(batch_id);
            self.last_sample = decoded[k - 1][BATCH_TICKS - 1];
            Some(emitted)
        } else {
            let prev_batch = self.last_batch?;
            let gap = batch_id.checked_sub(prev_batch)? as usize;
            if gap == 0 {
                return None;
            }
            if gap > k {
                // Validate framing before signalling an explicit gap / selective NACK.
                let mut check_pos = pos;
                for _ in 0..k {
                    check_pos += Self::skip_batch_delta(&pkt[check_pos..])?;
                }
                if check_pos != pkt.len() {
                    return None;
                }
                self.record_missing_range(prev_batch + 1, batch_id);
                return None;
            }
            let skip = k - gap;
            for _ in 0..skip {
                pos += Self::skip_batch_delta(&pkt[pos..])?;
            }
            let mut anchor = self.last_sample;
            for i in 0..gap {
                let (next, used) = Self::apply_batch_delta(&anchor, &pkt[pos..])?;
                decoded[i] = next;
                anchor = next[BATCH_TICKS - 1];
                pos += used;
            }
            if pos != pkt.len() {
                return None;
            }
            for i in 0..gap {
                out_batches[i] = (prev_batch + 1 + i as u32, decoded[i]);
            }
            self.last_batch = Some(batch_id);
            if self.contiguous_batch == Some(prev_batch) {
                self.contiguous_batch = Some(batch_id);
                self.missing_nack_mask = 0;
                self.gap_start = None;
                self.gap_count = 0;
            }
            self.last_sample = anchor;
            Some(gap)
        }
    }
}

/// Drops in the lossy window: one every 20 batches, and 2-packet bursts every 50 once K is 3.
fn drops_batch(bid: usize, k: usize) -> bool {
    (108..348).contains(&bid) && ((bid % 20 == 8) || (k == 3 && (bid % 50 == 25 || bid % 50 == 26)))
}

/// Realistic 60 Hz D40 co-op input stream exercising ALL 7 lanes across 1,000 ticks:
///   buttons_lo, buttons_hi+masks, move X, move Z, lean, stance nibble, action_ext nibble.
/// ~80% of 2-tick windows hold steady axes (aligned with D40 §3.2 recorded M6 corpus where
/// 20,689 / 22,634 = 91.4% of 4-tick groups repeat axes), with regular changes across all 7 lanes.
fn synthetic_d40_stream(ticks: usize) -> Vec<[u8; SAMPLE_BYTES]> {
    let mut out = Vec::with_capacity(ticks);
    let mut cur = [0u8; SAMPLE_BYTES];
    for t in 0..ticks {
        if t == 0 {
            cur = [0x01, 0x00, 48, 0, 0, 0x00];
        } else {
            match t % 40 {
                4 => cur[2] = cur[2].wrapping_add(12),          // lane 2: move X
                10 => cur[3] = cur[3].wrapping_sub(9),          // lane 3: move Z
                16 => cur[0] ^= 0x06,                           // lane 0: buttons_lo
                22 => cur[4] = ((t / 20) as u8 & 7).wrapping_sub(3), // lane 4: lean
                28 => cur[1] ^= 0x11,                           // lane 1: buttons_hi + masks
                34 => cur[5] = (cur[5] & 0xF0) | (((t / 30) as u8) & 0x0F), // lane 5: stance
                38 => cur[5] = (cur[5] & 0x0F) | ((((t / 30) as u8) & 0x0F) << 4), // lane 6: ext
                _ => {}
            }
        }
        out.push(cur);
    }
    out
}

fn association(client: ClientConfig, server: Arc<ServerConfig>) -> [u8; 32] {
    let mut a = Peer::new(CLIENT, None);
    let mut b = Peer::new(SERVER, Some(server));
    let mut now = Instant::now();
    a.session = Some(a.endpoint.connect(now, client, b.addr, HOST).unwrap());
    for _ in 0..128 {
        a.step(now, &mut b);
        b.step(now, &mut a);
        now += Duration::from_millis(1);
    }
    let binding = a.finish(SERVER);
    assert!(binding == b.finish(CLIENT), "peer exporters disagree");
    binding
}

fn check_handshakes(resume: bool) {
    let (client, server, key) = configs(resume).unwrap();
    let first = association(client.clone(), server.clone());
    assert_eq!(key.selections.load(Relaxed), 1);
    let second = association(client, server);
    assert_eq!(key.selections.load(Relaxed), if resume { 1 } else { 2 });
    assert!(first != second, "exporter repeated across associations");
}

fn establish_pair(client: ClientConfig, server: Arc<ServerConfig>) -> (Peer, Peer, Instant, usize) {
    let mut a = Peer::with_auto_marker(CLIENT, None, false);
    let mut b = Peer::with_auto_marker(SERVER, Some(server), false);
    let mut now = Instant::now();
    a.session = Some(a.endpoint.connect(now, client, b.addr, HOST).unwrap());
    let mut handshake_steps = 0;
    for step in 1..=64 {
        a.step(now, &mut b);
        b.step(now, &mut a);
        now += Duration::from_millis(1);
        if a.connected && b.connected {
            handshake_steps = step;
            break;
        }
    }
    assert!(a.connected && b.connected);
    // Drain post-connect TLS 1.3 NewSessionTicket / handshake ACK before steady-state phase.
    for _ in 0..4 {
        a.step(now, &mut b);
        b.step(now, &mut a);
        now += Duration::from_millis(1);
    }
    // Reset fresh preallocated steady-state slabs so handshake slices never pin steady-state slabs.
    a.rx_slab = TrackedSlab::new(SLAB_BYTES);
    a.tx_payload_slab = TrackedSlab::new(SLAB_BYTES);
    b.rx_slab = TrackedSlab::new(SLAB_BYTES);
    b.tx_payload_slab = TrackedSlab::new(SLAB_BYTES);
    (a, b, now, handshake_steps)
}

#[test]
fn full_then_resumed() {
    check_handshakes(true);
}

#[test]
fn full_twice_with_resumption_disabled() {
    check_handshakes(false);
}

#[test]
fn malformed_udp_codec_underflow_and_pmtud_no_panic() {
    let (client, server, _) = configs(true).unwrap();
    let mut a = Peer::new(CLIENT, None);
    let mut b = Peer::new(SERVER, Some(server));
    let mut now = Instant::now();
    let rogue = SocketAddr::from(([198, 51, 100, 9], 9999));

    // Malformed Wire v3.1 datagrams: underflow (batch_lo=0, k=3, keyframe=1),
    // (batch_lo=1, k=3, keyframe=1), and reserved bit 7 (0x80) inside skipped delta.
    let mut dec = WireV31Decoder::new();
    let mut out = [(0u32, [[0u8; SAMPLE_BYTES]; BATCH_TICKS]); 3];
    let mut bad_kf = [0u8; 3 + SAMPLE_BYTES * BATCH_TICKS + 2];
    bad_kf[0] = WIRE_V31_VERSION | (2 << 2) | 1; // k=3, keyframe=1
    bad_kf[1..3].copy_from_slice(&0u16.to_le_bytes()); // batch_id=0 -> 0+1-3 underflows!
    assert!(dec.decode_datagram(&bad_kf, &mut out).is_none());
    bad_kf[1..3].copy_from_slice(&1u16.to_le_bytes()); // batch_id=1 -> 1+1-3 underflows!
    assert!(dec.decode_datagram(&bad_kf, &mut out).is_none());
    // Seed valid batch 0, then feed k=2 delta whose skipped entry has illegal mask 0x80.
    let mut enc = WireV31Encoder::new();
    let mut wb = [0u8; MTU_SLAB];
    let n0 = enc.encode_batch(0, &[[1; SAMPLE_BYTES]; BATCH_TICKS], true, &mut wb);
    assert_eq!(dec.decode_datagram(&wb[..n0], &mut out), Some(1));
    let bad_skip = [WIRE_V31_VERSION | (1 << 2), 1, 0, 0x01, 0x80, 0x00, 0x00];
    assert!(dec.decode_datagram(&bad_skip, &mut out).is_none());

    // Inject malformed UDP datagrams BEFORE handshake (empty, truncated, garbage, bad version).
    let garbage: &[&[u8]] = &[
        b"",
        b"\x00",
        b"\x40\x01\x02",
        &[0xff; 16],
        &[0xc0, 0xde, 0xad, 0xbe, 0xef, 0x00, 0x00, 0x00],
        &[0x80; 64],
    ];
    for pkt in garbage {
        b.receive(now, rogue, pkt);
        a.receive(now, rogue, pkt);
    }
    assert!(b.dropped_malformed + b.stateless_responses >= garbage.len());
    assert!(a.dropped_malformed + a.stateless_responses >= garbage.len());

    // Connection must establish cleanly despite malformed packets interleaved every tick.
    a.session = Some(a.endpoint.connect(now, client, b.addr, HOST).unwrap());
    for i in 0..32 {
        b.receive(now, rogue, garbage[i % garbage.len()]);
        a.step(now, &mut b);
        b.step(now, &mut a);
        now += Duration::from_millis(1);
    }
    assert!(a.connected && b.connected);

    // PMTUD re-check: oversized payload must return Err(ExceedsPmtud), never panic.
    let max_sz = a.last_max_datagram.unwrap();
    let oversized = vec![0xab; max_sz + 1];
    assert_eq!(
        a.send_datagram(&oversized),
        Err(SendError::ExceedsPmtud {
            payload: max_sz + 1,
            max_size: max_sz,
        })
    );

    let binding = a.finish(SERVER);
    assert_eq!(binding, b.finish(CLIENT));
}

#[test]
fn wire_v31_adaptive_redundancy_zero_alloc_and_bench() {
    const TICKS: usize = 1000;
    const BATCHES: usize = TICKS / BATCH_TICKS; // 500 30 Hz batches
    const V3_GROUPS: usize = TICKS / 4;         // 250 15 Hz D40 Wire v3 4-tick groups
    let stream = synthetic_d40_stream(TICKS);

    // Assert ALL 7 lanes actually vary across the 1,000-tick stream (no dead-zero lanes).
    let mut seen_lanes = 0u8;
    for w in stream.windows(2) {
        for (bit, &(lo, hi, lmask)) in TICK_LANES.iter().enumerate() {
            if (lo..hi).any(|i| ((w[0][i] ^ w[1][i]) & lmask) != 0) {
                seen_lanes |= 1u8 << bit;
            }
        }
    }
    assert_eq!(seen_lanes, 0x7F, "all 7 input lanes must be exercised");

    let (client, server, _) = configs(true).unwrap();

    // Baseline 0: Real D40 §3.2 Wire v3 protected (250 groups × [21 B source + 2 × 27 B repair]
    // = 18,750 B app across 750 datagrams) measured LIVE over the same quinn-proto connection
    // so actual QUIC wire `tx.size` bytes are compared apples-to-apples!
    let (mut v3a, mut v3b, mut v3_now, _) = establish_pair(client.clone(), server.clone());
    let v3_wire_start = v3a.tx_wire_bytes;
    let mut v3_app_bytes = 0usize;
    let src_frame = [0x11u8; 21];
    let rep_frame = [0x22u8; 27];
    for _ in 0..V3_GROUPS {
        v3a.send_datagram(&src_frame).unwrap();
        v3a.send_datagram(&rep_frame).unwrap();
        v3a.send_datagram(&rep_frame).unwrap();
        v3_app_bytes += 21 + 27 + 27;
        v3a.step(v3_now, &mut v3b);
        v3b.step(v3_now, &mut v3a);
        v3_now += Duration::from_millis(66);
        let (_, conn) = v3b.session.as_mut().unwrap();
        while conn.datagrams().recv().is_some() {}
    }
    let v3_protected_quic_wire = v3a.tx_wire_bytes - v3_wire_start;
    let v3_unprotected_app = V3_GROUPS * 21; // 5,250 B
    assert_eq!(v3_app_bytes, 18_750);

    // 1. Clean-link (0% loss, adaptive K=1, 30 Hz 2-tick batches) LIVE over QUIC.
    let (mut a, mut b, mut now, handshake_steps) = establish_pair(client.clone(), server.clone());
    assert!(handshake_steps <= 8, "expected drained handshake <= 8 steps, got {handshake_steps}");

    // Snapshot steady-state buffer capacities & pointer-range realloc counters.
    let a_resp_cap = a.response_buf.capacity();
    let a_tx_cap = a.tx_buf.capacity();
    let b_resp_cap = b.response_buf.capacity();
    let b_tx_cap = b.tx_buf.capacity();
    a.rx_slab.reallocs = 0;
    a.tx_payload_slab.reallocs = 0;
    b.rx_slab.reallocs = 0;
    b.tx_payload_slab.reallocs = 0;
    let clean_wire_start = a.tx_wire_bytes;

    let mut enc_clean = WireV31Encoder::new();
    let mut dec_clean = WireV31Decoder::new();
    let mut wire_buf = [0u8; MTU_SLAB];
    let mut out_batches = [(0u32, [[0u8; SAMPLE_BYTES]; BATCH_TICKS]); 3];
    let mut clean_app_bytes = 0usize;
    let mut clean_recovered_ticks = 0usize;

    let t0 = Instant::now();
    for bid in 0..BATCHES {
        let batch = [stream[bid * 2], stream[bid * 2 + 1]];
        enc_clean.update_loss_permille(0);
        assert_eq!(enc_clean.adaptive_k(), 1);
        let n = enc_clean.encode_batch(bid as u32, &batch, false, &mut wire_buf);
        clean_app_bytes += n;
        a.send_datagram(&wire_buf[..n]).unwrap();
        a.step(now, &mut b);
        b.step(now, &mut a);
        now += Duration::from_millis(33);

        let (_, b_conn) = b.session.as_mut().unwrap();
        while let Some(dgram) = b_conn.datagrams().recv() {
            let count = dec_clean
                .decode_datagram(dgram.as_ref(), &mut out_batches)
                .expect("clean-link decode failed");
            for &(got_bid, got_batch) in &out_batches[..count] {
                let idx = got_bid as usize * 2;
                assert_eq!(got_batch[0], stream[idx]);
                assert_eq!(got_batch[1], stream[idx + 1]);
                clean_recovered_ticks += 2;
            }
        }
    }
    let clean_ns = t0.elapsed().as_nanos();
    let clean_quic_wire = a.tx_wire_bytes - clean_wire_start;
    assert_eq!(clean_recovered_ticks, TICKS);

    // Pointer-range + capacity proof of ZERO harness buffer reallocations across all 500 live QUIC steps.
    assert_eq!(a.response_buf.capacity(), a_resp_cap);
    assert_eq!(a.tx_buf.capacity(), a_tx_cap);
    assert_eq!(b.response_buf.capacity(), b_resp_cap);
    assert_eq!(b.tx_buf.capacity(), b_tx_cap);
    assert_eq!(a.rx_slab.reallocs, 0);
    assert_eq!(a.tx_payload_slab.reallocs, 0);
    assert_eq!(b.rx_slab.reallocs, 0);
    assert_eq!(b.tx_payload_slab.reallocs, 0);

    // 2. Dynamic K=1 -> 2 -> 3 -> 1 adaptation LIVE over QUIC using `Peer::step_with_drop`:
    //    - Batches 0..100:   clean (0% loss, K=1)
    //    - Batches 100..350: 5% loss with single + 2-packet burst drops (K adapts 1 -> 2 -> 3)
    //    - Batches 350..500: clean recovery (0% loss, K decays 3 -> 2 -> 1)
    let (mut la, mut lb, mut lnow, _) = establish_pair(client, server);
    let lossy_wire_start = la.tx_wire_bytes;
    let mut enc_dyn = WireV31Encoder::new();
    let mut dec_dyn = WireV31Decoder::new();
    let mut lossy_app_bytes = 0usize;
    let mut lossy_recovered_ticks = 0usize;
    let mut dropped_quic_packets = 0usize;
    let mut k_visited = 0u8;
    let mut k_returned_to_one = false;

    for bid in 0..BATCHES {
        let batch = [stream[bid * 2], stream[bid * 2 + 1]];
        // Announced loss: the signal starts eight batches before the first drop, so K is already 3.
        // This arm tests redundancy only. `receipt_loss_signal_waits_for_next_keyframe` derives it.
        let link_loss_permille = if (100..350).contains(&bid) { 50 } else { 0 };
        enc_dyn.update_loss_permille(link_loss_permille);
        let k = enc_dyn.adaptive_k();
        k_visited |= 1u8 << k;
        if bid > 420 && k == 1 {
            k_returned_to_one = true;
        }
        let n = enc_dyn.encode_batch(bid as u32, &batch, false, &mut wire_buf);
        lossy_app_bytes += n;
        la.send_datagram(&wire_buf[..n]).unwrap();

        // Inject real QUIC UDP packet drops through `step_with_drop` during the lossy window.
        let drop_this = drops_batch(bid, k);
        let mut dropped_here = false;
        la.step_with_drop(lnow, &mut lb, |_| {
            if drop_this && !dropped_here {
                dropped_here = true;
                dropped_quic_packets += 1;
                true
            } else {
                false
            }
        });
        lb.step(lnow, &mut la);
        lnow += Duration::from_millis(33);

        let (_, lb_conn) = lb.session.as_mut().unwrap();
        while let Some(dgram) = lb_conn.datagrams().recv() {
            let count = dec_dyn
                .decode_datagram(dgram.as_ref(), &mut out_batches)
                .expect("live QUIC lossy decode failed");
            for &(got_bid, got_batch) in &out_batches[..count] {
                let idx = got_bid as usize * 2;
                assert_eq!(got_batch[0], stream[idx], "tick {idx} mismatch");
                assert_eq!(got_batch[1], stream[idx + 1], "tick {} mismatch", idx + 1);
                lossy_recovered_ticks += 2;
            }
        }
    }
    let lossy_quic_wire = la.tx_wire_bytes - lossy_wire_start;
    assert_eq!(k_visited, (1 << 1) | (1 << 2) | (1 << 3), "expected K to visit 1, 2, and 3");
    assert!(k_returned_to_one, "expected K to decay back to 1 after loss subsided");
    assert!(dropped_quic_packets >= 20, "expected >=20 dropped QUIC packets, got {dropped_quic_packets}");
    assert_eq!(lossy_recovered_ticks, TICKS, "expected 100% bit-exact recovery over live QUIC");

    // 3. Pure Wire v3.1 codec benchmark (10,000 batches = 20,000 ticks, zero allocs).
    let mut bench_enc = WireV31Encoder::new();
    let mut bench_dec = WireV31Decoder::new();
    let c0 = Instant::now();
    let mut checksum = 0usize;
    for round in 0..20 {
        for bid in 0..BATCHES {
            let batch = [stream[bid * 2], stream[bid * 2 + 1]];
            let abs_bid = (round * BATCHES + bid) as u32;
            let n = bench_enc.encode_batch(abs_bid, &batch, false, &mut wire_buf);
            let c = bench_dec.decode_datagram(&wire_buf[..n], &mut out_batches).unwrap();
            checksum += n + c;
        }
    }
    let codec_ns = c0.elapsed().as_nanos();
    assert!(checksum > 0);

    let clean_app_vs_prot = 100.0 * (1.0 - clean_app_bytes as f64 / v3_app_bytes as f64);
    let clean_app_vs_unprot = 100.0 * (1.0 - clean_app_bytes as f64 / v3_unprotected_app as f64);
    let lossy_app_vs_prot = 100.0 * (1.0 - lossy_app_bytes as f64 / v3_app_bytes as f64);
    let clean_quic_vs_prot = 100.0 * (1.0 - clean_quic_wire as f64 / v3_protected_quic_wire as f64);
    let lossy_quic_vs_prot = 100.0 * (1.0 - lossy_quic_wire as f64 / v3_protected_quic_wire as f64);
    let header_v32 = 5 * BATCHES; // WireV32Hdr8 (8 B) less this 3 B header
    println!(
        "QUIC Wire v3.1 (30Hz 2-tick, 1000 ticks, all 7 lanes): handshake_steps={handshake_steps}\n  \
         App bytes:  D40_v3_prot={v3_app_bytes}B (unprot={v3_unprotected_app}B) | \
         clean_k1={clean_app_bytes}B (-{clean_app_vs_prot:.2}% vs prot, -{clean_app_vs_unprot:.2}% vs unprot) | \
         dyn_k1231={lossy_app_bytes}B (-{lossy_app_vs_prot:.2}% vs prot, {dropped_quic_packets} live QUIC drops after an announced loss signal -> 100% exact)\n  \
         Header:     v3.1 header; add {header_v32}B for v3.2 (clean {}B, dynamic {}B)\n  \
         Unannounced K=1 drop: recovery waits for the next keyframe (no retransmit here)\n  \
         QUIC wire:  D40_v3_prot={v3_protected_quic_wire}B | \
         clean_k1={clean_quic_wire}B (-{clean_quic_vs_prot:.2}%) | \
         dyn_k1231={lossy_quic_wire}B (-{lossy_quic_vs_prot:.2}%)\n  \
         Timing:     quic_batch={} ns/batch codec_rt={} ns/batch slab_reallocs=0",
        clean_app_bytes + header_v32,
        lossy_app_bytes + header_v32,
        clean_ns / BATCHES as u128,
        codec_ns / (20 * BATCHES as u128),
    );
}

/// Every tick delta has one encoding: a mask bit over an unchanged lane is refused, and so is tag 0x01
/// without a change.
#[test]
fn wire_v31_refuses_a_second_encoding_of_the_same_samples() {
    let base = [0x11u8, 0x22, 48, 7, 5, 0x3C];
    // All 128 masks with 0x01 in each lane: decode, then encode to the same bytes.
    for mask in 0..0x80u8 {
        let mut src = vec![mask];
        src.extend(std::iter::repeat_n(0x01, (mask & 0x1F).count_ones() as usize));
        if mask & 0x60 != 0 {
            src.push(if mask & 0x20 != 0 { 0x05 } else { 0 } | if mask & 0x40 != 0 { 0xA0 } else { 0 });
        }
        let (xor, used) = WireV31Decoder::tick_delta(&src).unwrap();
        assert_eq!(used, src.len());
        let cur: [u8; SAMPLE_BYTES] = std::array::from_fn(|i| base[i] ^ xor[i]);
        let mut again = [0u8; 8];
        let n = WireV31Encoder::encode_tick_delta(&base, &cur, &mut again);
        assert_eq!(&again[..n], &src[..], "mask {mask:#04x}");
        // A zero lane or nibble under a set bit, a value under a clear nibble bit, a cut, and bit 7.
        for at in 1..src.len() {
            let mut bad = src.clone();
            bad[at] = 0;
            assert_eq!(WireV31Decoder::tick_delta(&bad), None, "mask {mask:#04x} lane at {at}");
            assert_eq!(WireV31Decoder::tick_delta(&src[..at]), None, "mask {mask:#04x} cut to {at} B");
        }
        if mask & 0x60 != 0 {
            for byte5 in [0x05, 0xA0, 0xA5] {
                let mut bad = src.clone();
                bad[src.len() - 1] = byte5;
                let read = WireV31Decoder::tick_delta(&bad).is_some();
                assert_eq!(read, bad == src, "mask {mask:#04x} byte 5 {byte5:#04x}");
            }
        }
        src[0] |= 0x80;
        assert_eq!(WireV31Decoder::tick_delta(&src), None);
    }
    assert_eq!(WireV31Decoder::tick_delta(&[]), None);

    // One unchanged tick beside a changed one is legal. Two are the one-byte hold.
    assert_eq!(WireV31Decoder::apply_batch_delta(&base, &[0x00]), Some(([base; 2], 1)));
    assert_eq!(WireV31Decoder::apply_batch_delta(&base, &[0x01, 0x00, 0x00]), None);
    let mut moved = base;
    moved[2] ^= 9;
    assert_eq!(WireV31Decoder::apply_batch_delta(&base, &[0x01, 0x00, 0x04, 9]), Some(([base, moved], 4)));
    assert_eq!(WireV31Decoder::apply_batch_delta(&base, &[0x01, 0x04, 9, 0x00]), Some(([moved, moved], 4)));
    assert_eq!(WireV31Decoder::apply_batch_delta(&base, &[0x02]), None);

    // Whole datagrams of K = 1 to 3: a flipped bit or a cut that is refused leaves the decoder
    // unchanged. Bits of the header can report a gap, so only the bits behind it are flipped.
    let stream = synthetic_d40_stream(16);
    let batch = |bid: usize| [stream[bid * 2], stream[bid * 2 + 1]];
    for (loss, k) in [(0, 1usize), (20, 2), (100, 3)] {
        for keyframe in [true, false] {
            let mut enc = WireV31Encoder::new();
            enc.loss_ewma_permille = loss;
            let mut dec = WireV31Decoder::new();
            let mut buf = [0u8; MTU_SLAB];
            let mut out = [(0u32, [[0u8; SAMPLE_BYTES]; BATCH_TICKS]); 3];
            for bid in 0..5u32 {
                let n = enc.encode_batch(bid, &batch(bid as usize), false, &mut buf);
                dec.decode_datagram(&buf[..n], &mut out).unwrap();
            }
            let n = enc.encode_batch(5, &batch(5), keyframe, &mut buf);
            assert_eq!((enc.adaptive_k(), buf[0] & 1 == 1), (k, keyframe));
            let state = |d: &WireV31Decoder| {
                (d.last_batch, d.contiguous_batch, d.last_sample, d.missing_nack_mask, d.gap_range())
            };
            let try_decode = |pkt: &[u8]| {
                let mut d = WireV31Decoder { ..dec };
                let mut out = [(0u32, [[0u8; SAMPLE_BYTES]; BATCH_TICKS]); 3];
                let got = d.decode_datagram(pkt, &mut out);
                (got, state(&d), out)
            };
            let (got, _, out) = try_decode(&buf[..n]);
            assert_eq!((got, out[0]), (Some(1), (5, batch(5))));
            for bit in 24..8 * n {
                let mut bad = buf[..n].to_vec();
                bad[bit >> 3] ^= 1 << (bit & 7);
                let (got, after, _) = try_decode(&bad);
                if got.is_none() {
                    assert_eq!(after, state(&dec), "K = {k}, keyframe {keyframe}, bit {bit}");
                }
            }
            for cut in 0..n {
                let (got, after, _) = try_decode(&buf[..cut]);
                assert_eq!((got, after), (None, state(&dec)), "K = {k}, keyframe {keyframe}, cut to {cut} B");
            }
        }
    }
}

/// The NACK mask covers 16 batches. A long gap costs no more than a short one and gives the same mask.
#[test]
fn wire_v31_long_gap_fills_the_mask_in_16_steps() {
    let slow = |base: u32, start: u32, end: u32| {
        (start..end).filter(|&b| b >= base && b - base < 16).fold(0u16, |m, b| m | 1 << (b - base))
    };
    let gaps = [
        (None, 5, 6),
        (None, 5, 40_000),
        (Some(3), 4, 9),
        (Some(3), 10, 32_770),
        (Some(3), 30, 60),
        (Some(50), 4, 60),
    ];
    for (contiguous, start, end) in gaps {
        let base = contiguous.map_or(start, |c| c + 1);
        let mask = slow(base, start, end);
        // One step for each bit of the mask, so never more than 16.
        assert_eq!(WireV31Decoder::masked_batches(base, start, end).count(), mask.count_ones() as usize);
        let mut dec = WireV31Decoder::new();
        dec.contiguous_batch = contiguous;
        dec.record_missing_range(start, end);
        assert_eq!(dec.missing_nack_mask(), mask);
        assert_eq!(dec.gap_range(), Some((start, end - start)));
    }
    let mut dec = WireV31Decoder::new();
    dec.record_missing_range(u32::MAX - 3, u32::MAX);
    assert_eq!(dec.missing_nack_mask(), 0b111);
}

#[test]
fn receipt_loss_signal_waits_for_next_keyframe() {
    // The sender infers a drop only when the receipt for the following batch arrives, so batch n
    // can react to losses up to n-2 at best. The signal is the lost share of 40 such batches.
    const BATCHES: usize = 500;
    const WINDOW: usize = 40;
    let stream = synthetic_d40_stream(BATCHES * BATCH_TICKS);
    let mut enc = WireV31Encoder::new();
    let mut dec = WireV31Decoder::new();
    let mut wire = [0u8; MTU_SLAB];
    let mut out = [(0u32, [[0u8; SAMPLE_BYTES]; BATCH_TICKS]); 3];
    let mut arrived = [true; BATCHES];
    let mut decoded = [false; BATCHES];
    let mut k_at_drop = Vec::new();
    for bid in 0..BATCHES {
        let known = bid.saturating_sub(1);
        let window = &arrived[known.saturating_sub(WINDOW)..known];
        let lost = window.iter().filter(|&&ok| !ok).count();
        enc.update_loss_permille((1000 * lost / WINDOW) as u32);
        let k = enc.adaptive_k();
        let batch = [stream[bid * 2], stream[bid * 2 + 1]];
        let n = enc.encode_batch(bid as u32, &batch, false, &mut wire);
        if drops_batch(bid, k) {
            arrived[bid] = false;
            k_at_drop.push(k);
            continue;
        }
        let count = dec.decode_datagram(&wire[..n], &mut out).unwrap_or(0);
        for &(got, samples) in &out[..count] {
            let got = got as usize;
            assert_eq!(samples, [stream[got * 2], stream[got * 2 + 1]]);
            decoded[got] = true;
        }
    }
    // Batch 108 drops at K=1. Keyframe 120 carries batch 119 too, because K has reached 2.
    let missing: Vec<usize> = (0..BATCHES).filter(|&bid| !decoded[bid]).collect();
    assert_eq!(missing, (108..119).collect::<Vec<_>>());
    assert_eq!(k_at_drop[0], 1);
    assert!(k_at_drop.len() >= 20 && k_at_drop[1..].iter().all(|&k| k >= 2));
    assert_eq!(dec.gap_range(), Some((108, 11)));
    assert_eq!(enc.adaptive_k(), 1, "K must fall back after the window empties");
}

#[test]
fn surprise_k1_drop_and_k3_burst_recover_no_deadlock() {
    let stream = synthetic_d40_stream(200);
    let mut wb = [0u8; MTU_SLAB];
    let mut out = [(0u32, [[0u8; SAMPLE_BYTES]; BATCH_TICKS]); 3];

    // 1. Surprise single-packet drop at K=1 (batch 11 dropped on clean link):
    //    Old decoder permanently deadlocked at keyframe batch 60 because delta=50 > 16!
    let mut enc1 = WireV31Encoder::new();
    let mut dec1 = WireV31Decoder::new();
    for bid in 0..=10u32 {
        let batch = [stream[bid as usize * 2], stream[bid as usize * 2 + 1]];
        let n = enc1.encode_batch(bid, &batch, false, &mut wb);
        assert_eq!(dec1.decode_datagram(&wb[..n], &mut out), Some(1));
    }
    assert_eq!(enc1.adaptive_k(), 1);
    assert_eq!(dec1.missing_nack_mask(), 0);

    // Drop batch 11; batch 12 arrives with gap = 2 > K = 1 -> explicit NACK mask, no panic!
    let b11 = [stream[22], stream[23]];
    let _dropped11 = enc1.encode_batch(11, &b11, false, &mut wb);
    let b12 = [stream[24], stream[25]];
    let n12 = enc1.encode_batch(12, &b12, false, &mut wb);
    assert!(dec1.decode_datagram(&wb[..n12], &mut out).is_none());
    assert_eq!(dec1.missing_nack_mask() & 1, 1, "batch 11 must be flagged in selective NACK mask");
    assert_eq!(dec1.gap_range(), Some((11, 1)));

    // Continue through batches 13..=59 (delta-encoded, still unrecoverable until keyframe at 60).
    for bid in 13..60u32 {
        let batch = [stream[bid as usize * 2], stream[bid as usize * 2 + 1]];
        let n = enc1.encode_batch(bid, &batch, false, &mut wb);
        assert!(dec1.decode_datagram(&wb[..n], &mut out).is_none());
    }
    // Periodic keyframe at batch 60 (delta = 50 > 16!) MUST recover cleanly and record explicit gap!
    let b60 = [stream[120], stream[121]];
    let n60 = enc1.encode_batch(60, &b60, false, &mut wb);
    assert_eq!(dec1.decode_datagram(&wb[..n60], &mut out), Some(1));
    assert_eq!(out[0], (60, b60));
    assert_eq!(dec1.gap_range(), Some((11, 49)), "keyframe must report explicit gap 11..60, never silent skip");
    // Subsequent delta batches 61..=70 MUST decode bit-exact (0 deadlock!).
    for bid in 61..=70u32 {
        let batch = [stream[bid as usize * 2], stream[bid as usize * 2 + 1]];
        let n = enc1.encode_batch(bid, &batch, false, &mut wb);
        assert_eq!(dec1.decode_datagram(&wb[..n], &mut out), Some(1));
        assert_eq!(out[0], (bid, batch));
    }
    dec1.ack_gap_repaired(59);
    assert_eq!(dec1.missing_nack_mask(), 0);
    assert_eq!(dec1.gap_range(), None);
    assert_eq!(dec1.contiguous_batch, Some(70), "contiguous_batch must advance through already-decoded batches");

    // Verify a second drop AFTER gap repair still sets missing_nack_mask bit 0 cleanly!
    let b71 = [stream[142], stream[143]];
    let n71 = enc1.encode_batch(71, &b71, false, &mut wb);
    assert_eq!(dec1.decode_datagram(&wb[..n71], &mut out), Some(1));
    assert_eq!(dec1.contiguous_batch, Some(71));
    let b72 = [stream[144], stream[145]];
    let _dropped72 = enc1.encode_batch(72, &b72, false, &mut wb);
    let b73 = [stream[146], stream[147]];
    let n73 = enc1.encode_batch(73, &b73, false, &mut wb);
    assert!(dec1.decode_datagram(&wb[..n73], &mut out).is_none());
    assert_eq!(dec1.missing_nack_mask() & 1, 1, "post-repair drop at batch 72 must flag bit 0 in NACK mask");
    assert_eq!(dec1.gap_range(), Some((72, 1)));

    // 2. 3-consecutive-packet burst drop at K=3 (batches 20, 21, 22 dropped -> gap = 4 > K = 3):
    let mut enc3 = WireV31Encoder::new();
    let mut dec3 = WireV31Decoder::new();
    for _ in 0..8 {
        enc3.update_loss_permille(50);
    }
    assert_eq!(enc3.adaptive_k(), 3);
    for bid in 0..=19u32 {
        let batch = [stream[bid as usize * 2], stream[bid as usize * 2 + 1]];
        let n = enc3.encode_batch(bid, &batch, false, &mut wb);
        assert!(dec3.decode_datagram(&wb[..n], &mut out).is_some());
    }
    for bid in 20..=22u32 {
        let batch = [stream[bid as usize * 2], stream[bid as usize * 2 + 1]];
        let _dropped = enc3.encode_batch(bid, &batch, false, &mut wb);
    }
    // Batch 23 arrives (gap = 4 > 3) -> flags batches 20, 21, 22 in selective NACK mask!
    let b23 = [stream[46], stream[47]];
    let n23 = enc3.encode_batch(23, &b23, false, &mut wb);
    assert!(dec3.decode_datagram(&wb[..n23], &mut out).is_none());
    assert_eq!(dec3.missing_nack_mask() & 0b111, 0b111, "all 3 dropped batches must be NACKed");
    // Advance to periodic keyframe at batch 60 (delta = 41 > 16!) and verify full recovery!
    for bid in 24..60u32 {
        let batch = [stream[bid as usize * 2], stream[bid as usize * 2 + 1]];
        let n = enc3.encode_batch(bid, &batch, false, &mut wb);
        let _ = dec3.decode_datagram(&wb[..n], &mut out);
    }
    let b60_3 = [stream[120], stream[121]];
    let n60_3 = enc3.encode_batch(60, &b60_3, false, &mut wb);
    let emitted = dec3.decode_datagram(&wb[..n60_3], &mut out).expect("K=3 keyframe recovery failed");
    assert_eq!(emitted, 3);
    assert_eq!(out[2], (60, b60_3));
    assert!(dec3.gap_range().is_some());
    for bid in 61..=68u32 {
        let batch = [stream[bid as usize * 2], stream[bid as usize * 2 + 1]];
        let n = enc3.encode_batch(bid, &batch, false, &mut wb);
        assert_eq!(dec3.decode_datagram(&wb[..n], &mut out), Some(1));
        assert_eq!(out[0], (bid, batch));
    }

    // 3. Packed dual-nibble encoding: changing BOTH byte-5 nibbles uses 1 byte, not 2!
    let base = [0x10, 0x20, 0x30, 0x40, 0x50, 0x12];
    let both_nibs = [0x10, 0x20, 0x30, 0x40, 0x50, 0xA9];
    let mut tick_buf = [0u8; 16];
    let used = WireV31Encoder::encode_tick_delta(&base, &both_nibs, &mut tick_buf);
    assert_eq!(used, 2, "mask (1 B) + packed dual nibble byte (1 B) must equal 2 B");
    assert_eq!(tick_buf[0], 0x60);
    let (xor, dec_used) = WireV31Decoder::tick_delta(&tick_buf[..used]).unwrap();
    let decoded_tick: [u8; SAMPLE_BYTES] = std::array::from_fn(|i| base[i] ^ xor[i]);
    assert_eq!(dec_used, used);
    assert_eq!(decoded_tick, both_nibs);
}

#[test]
fn u5_credit_g2_12group_no_wrap() {
    let mut w = WindowCreditU5::new_g2();
    for _ in 0..MAX_G2_IN_FLIGHT_GROUPS {
        assert!(w.try_send_group());
    }
    assert!(!w.try_send_group(), "G=2 window must cap at 12 in-flight groups");
    assert_eq!(w.in_flight, 12);

    // Retiring all 12 in-flight groups at once stays strictly < 32 (zero u5 wrap ambiguity!),
    // including across the 31 -> 0 u5 boundary!
    let mut prev_ack = 0u8;
    for round in 0..8u8 {
        let reported = w.retire_groups(12);
        let delta = w.apply_ack(reported, prev_ack);
        assert_eq!(delta, 12, "round {round}: u5 credit must never wrap to 0 on 12-group burst");
        assert_eq!(w.in_flight, 0);
        prev_ack = reported;
        for _ in 0..12 {
            assert!(w.try_send_group());
        }
    }
    // Negative control: legacy u4 mod-16 wraps 16 retired groups to 0 (deadlock), while u5 yields 16!
    assert_eq!(16u8.wrapping_sub(0) & 0x0F, 0);
    assert_eq!(WindowCreditU5::credit_delta(16, 0), 16);
}

#[test]
fn path_migration_no_panic() {
    let (client, server, _) = configs(true).unwrap();
    let (mut a, mut b, mut now, _) = establish_pair(client, server);

    // Simulate client NAT rebind / Wi-Fi -> 5G path migration.
    let migrated_addr = SocketAddr::from(([198, 51, 100, 42], 51234));
    a.on_path_migrated(migrated_addr);
    assert_eq!(a.path_migrations, 1);
    assert!(a.last_max_datagram.unwrap_or(0) >= MIN_WIRE_V32_DATAGRAM);

    // Send datagrams from migrated client -> server and server -> migrated client.
    let payload_c2s = [0x5Au8; PAYLOAD];
    let payload_s2c = [0xA5u8; PAYLOAD];
    a.send_datagram(&payload_c2s).unwrap();
    let mut got_c2s = false;
    let mut got_s2c = false;
    for step in 0..32 {
        if step == 4 {
            b.send_datagram(&payload_s2c).unwrap();
        }
        a.step(now, &mut b);
        b.step(now, &mut a);
        now += Duration::from_millis(5);
        if let Some((_, b_conn)) = b.session.as_mut() {
            while let Some(d) = b_conn.datagrams().recv() {
                if d.as_ref() == payload_c2s {
                    got_c2s = true;
                }
            }
        }
        if let Some((_, a_conn)) = a.session.as_mut() {
            while let Some(d) = a_conn.datagrams().recv() {
                if d.as_ref() == payload_s2c {
                    got_s2c = true;
                }
            }
        }
    }
    assert!(a.connection_lost.is_none() && b.connection_lost.is_none());
    assert!(got_c2s, "server must receive datagram from migrated client path");
    assert!(got_s2c, "migrated client must receive datagram on new path");
    assert_eq!(b.last_tx_destination, Some(migrated_addr));
}

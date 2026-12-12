//! (minelib) Acknowledgements that ride in the next packet.
//!
//! A game host sends each guest an update every few milliseconds (application datagrams),
//! and each guest sends its inputs just as often. Upstream, an ACK that becomes due (the
//! ack-eliciting threshold reached, or the `max_ack_delay` timer) is sent at once, most of
//! the time in a packet of its own: nothing else is queued at that instant. Through a relay
//! server that counts every packet (34 bytes of framing on top), those ACK-only packets cost a
//! host with nine guests about 100 packets a second.
//!
//! With a hold (`set_ack_hold`), an ACK that upstream would send when the `max_ack_delay`
//! timer fires (no urgency) becomes due a little earlier, and waits until that same instant
//! for a packet that leaves anyway, and rides in it (a few bytes instead of a packet). If
//! nothing leaves in time, it goes on its own exactly when upstream would have sent it: never
//! later than promised to the peer (RFC 9000, 13.2.1), never later than upstream. How much
//! earlier: `set_ack_hold` at least, a quarter more than the usual gap between two packets the
//! connection sends (a game host at 32 updates a second: 39 ms). What upstream sends at once
//! is never held and ends a hold: the ack-eliciting threshold reached (a bulk transfer, whose
//! ACKs pace the sender), a packet received out of order (a possible loss), an ACK asked for
//! explicitly (IMMEDIATE_ACK, a congestion mark, abandoned paths), the handshake. The hold is
//! process-wide: every connection of the program uses it. Zero (the default) is upstream
//! behaviour.
//!
//! Changed in the crate (look for « minelib »): `connection/spaces.rs` (`PendingAcks::held_until`,
//! `hold`, `is_held`, `wants_packet`; `packet_received` and `on_max_ack_delay_timeout` take
//! the window and `max_ack_delay`, and return when to arm the timer; `PacketSpace::can_send`
//! asks `wants_packet`), `connection/mod.rs` (`ack_ride_last`, `ack_ride_gap`, `ack_window`,
//! `note_sent_for_acks`, the `MaxAckDelay` timer armed where they say, the debug check on
//! ACK-only packets), `connection/packet_builder.rs` (`note_sent_for_acks` for each
//! ack-eliciting packet), `lib.rs` (`set_ack_hold`).

use core::sync::atomic::{AtomicU64, Ordering};
use core::time::Duration;

static ACK_HOLD_MICROS: AtomicU64 = AtomicU64::new(0);

/// How long, at least, an ACK due without urgency may wait for a packet that leaves anyway
/// (never past `max_ack_delay`), for every connection of this program (zero: not held,
/// upstream behaviour).
pub fn set_ack_hold(hold: Duration) {
    ACK_HOLD_MICROS.store(
        u64::try_from(hold.as_micros()).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
}

/// The hold set by `set_ack_hold`.
pub(crate) fn ack_hold() -> Duration {
    Duration::from_micros(ACK_HOLD_MICROS.load(Ordering::Relaxed))
}

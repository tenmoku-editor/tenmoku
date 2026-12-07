//! A resumable stream's state (D § 7, "Resumable streams"), apart from any
//! one link: the bytes this side has sent and keeps until the peer
//! acknowledges them, where its reading has got to (`recv_next`), and what
//! waits to be read. The mux holds it while a link is up
//! ([`crate::ResumableStream`]); while the link is down it waits here, and
//! the next link's mux takes it up again ([`crate::Mux::resume`]).
//!
//! Offsets count the stream's own bytes, a chunk's `bytes`, not frame or
//! body bytes. Credit still counts body bytes (§ 2.4).

use crate::{Chunk, Status};
use std::collections::VecDeque;

/// What a resumable stream's reader gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    /// The stream's next bytes, one chunk's worth, exactly once and in
    /// order across links.
    Data(Vec<u8>),
    /// The peer's buffer passed its cap while the link was down: this many
    /// bytes, which come before the next `Data`, are gone (§ 7, "Overflow").
    Gap(u64),
    /// The last event: the peer ended its direction, or the stream failed
    /// (a protocol error on it: `Status::Error`).
    End(Status),
}

/// What a sender does with new bytes while its link is down and its buffer
/// is at its cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Overflow {
    /// The server's: the producer keeps going, the oldest bytes go, and the
    /// resume answers with a `Gap` (§ 7: a pty's output, a language
    /// server's).
    DropOldest,
    /// The client's: its own input is never lost, so a send that would pass
    /// the cap is refused until the link is back (§ 7: "at most a window").
    Refuse,
}

/// One sent chunk kept for resending.
#[derive(Debug)]
struct Kept {
    offset: u64,
    bytes: Vec<u8>,
}

impl Kept {
    fn end(&self) -> u64 {
        self.offset + self.bytes.len() as u64
    }
}

/// The bytes a sender keeps until an acknowledgement covers them.
///
/// While the link is up a chunk joins it only once it has the credit to go,
/// so it holds what's in flight: at most the window and the grant the
/// acknowledgement waits on. While the link is down, new bytes join it up
/// to `cap`, with [`Overflow`] deciding what happens past that.
#[derive(Debug)]
pub(crate) struct ResendBuffer {
    kept: VecDeque<Kept>,
    /// The bytes in `kept`.
    held: u64,
    /// The offset of the next byte sent.
    next: u64,
    /// The offset up to which `kept` has been queued on the current link.
    queued: u64,
    cap: u64,
    overflow: Overflow,
    /// The resume answered ([`ResendBuffer::answer`]): from then until
    /// the resume, its `lost` stays exact. Nothing below its `start` is
    /// resent, and nothing from `start` on is dropped.
    answered: Option<Answer>,
    /// This side ended its direction with this status: the `End` follows
    /// the last chunk, and is sent again on each link until the stream is
    /// done.
    pub(crate) ended: Option<Status>,
    /// The `End` is queued on the current link.
    pub(crate) end_queued: bool,
}

/// A resume answered: the peer's `recv_next`, and where the resend was
/// promised to start, past what the cap drops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Answer {
    recv_next: u64,
    start: u64,
}

impl ResendBuffer {
    pub(crate) fn new(cap: u64, overflow: Overflow) -> ResendBuffer {
        ResendBuffer {
            kept: VecDeque::new(),
            held: 0,
            next: 0,
            queued: 0,
            cap,
            overflow,
            answered: None,
            ended: None,
            end_queued: false,
        }
    }

    /// The offset of the oldest byte kept: the peer's `recv_next` can't be
    /// resent to from before it.
    pub(crate) fn base(&self) -> u64 {
        self.kept.front().map_or(self.next, |k| k.offset)
    }

    pub(crate) fn held(&self) -> u64 {
        self.held
    }

    pub(crate) fn next(&self) -> u64 {
        self.next
    }

    pub(crate) fn cap(&self) -> u64 {
        self.cap
    }

    /// Whether everything kept has been queued on the current link.
    pub(crate) fn caught_up(&self) -> bool {
        self.queued == self.next
    }

    fn keep(&mut self, bytes: Vec<u8>) -> u64 {
        let offset = self.next;
        self.next += bytes.len() as u64;
        self.held += bytes.len() as u64;
        self.kept.push_back(Kept { offset, bytes });
        offset
    }

    /// Keeps `bytes`, queued on the current link at once: the caller
    /// checked the link has caught up and has the credit.
    pub(crate) fn send(&mut self, bytes: Vec<u8>) -> u64 {
        debug_assert!(self.caught_up());
        let offset = self.keep(bytes);
        self.queued = self.next;
        offset
    }

    /// Whether `n` more bytes may join. Where the oldest may go past the
    /// cap they always may. A buffer that can't drop them (with
    /// [`Overflow::Refuse`]) takes only what keeps it within the cap, on
    /// the link or off it, so a cut never leaves it over. So does one whose
    /// answer stands ([`ResendBuffer::answer`]), counting from the start it
    /// promised, since dropping more would make its count wrong.
    pub(crate) fn fits(&self, n: u64) -> bool {
        match self.answered {
            Some(a) => self.held_from(a.start) + n <= self.cap,
            None => self.overflow == Overflow::DropOldest || self.held + n <= self.cap,
        }
    }

    /// The bytes kept from `start` on.
    fn held_from(&self, start: u64) -> u64 {
        self.kept
            .iter()
            .filter(|k| k.offset >= start)
            .map(|k| k.bytes.len() as u64)
            .sum()
    }

    /// Where the resend would start were the cap applied now: past the
    /// oldest whole chunks that hold it over.
    fn capped_base(&self) -> u64 {
        let mut held = self.held;
        let mut base = self.base();
        for k in &self.kept {
            if held <= self.cap {
                break;
            }
            held -= k.bytes.len() as u64;
            base = k.end();
        }
        base
    }

    /// Drops the kept chunks wholly below `start`.
    fn drop_below(&mut self, start: u64) {
        while self.kept.front().is_some_and(|k| k.end() <= start) {
            let k = self.kept.pop_front().expect("just seen");
            self.held -= k.bytes.len() as u64;
        }
    }

    /// Keeps `bytes` while the link is down. Past the cap the oldest chunks
    /// go, or, where they can't ([`ResendBuffer::can_trim`]), this does
    /// nothing and says no.
    pub(crate) fn send_detached(&mut self, bytes: Vec<u8>) -> bool {
        if !self.fits(bytes.len() as u64) {
            return false;
        }
        self.keep(bytes);
        self.trim();
        true
    }

    /// With the link down: drops the oldest chunks while more than the cap
    /// is kept, where the policy lets it. While an answer stands, it drops
    /// only what the answer said was lost.
    fn trim(&mut self) {
        match self.answered {
            Some(a) => self.drop_below(a.start),
            None if self.overflow == Overflow::DropOldest => {
                let base = self.capped_base();
                self.drop_below(base);
            }
            None => {}
        }
    }

    /// The peer has every byte before `recv_next`: what's kept below it
    /// goes. An acknowledgement of bytes never sent is the peer's error.
    pub(crate) fn ack(&mut self, recv_next: u64) -> Result<(), String> {
        if recv_next > self.next {
            return Err(format!(
                "an acknowledgement of byte {recv_next}, past the {} sent",
                self.next
            ));
        }
        self.drop_below(recv_next);
        // What the peer has needs no sending: a resend still behind it (the
        // peer read further on the old link) skips it.
        self.queued = self.queued.max(self.base());
        Ok(())
    }

    /// The bytes lost to the peer whose `recv_next` this is: 0 when this
    /// side can resend from it, else how far past it the resend starts,
    /// the cap applied. Nothing is dropped yet: on a link still up every
    /// byte is kept until it's acknowledged, so a withdrawn answer costs
    /// nothing. What the count left out goes once the link is down or at
    /// [`ResendBuffer::resume_at`], and the count stays exact meanwhile:
    /// sends that would take the bytes from the promised start past the
    /// cap are refused.
    pub(crate) fn answer(&mut self, recv_next: u64) -> Result<u64, String> {
        if recv_next > self.next {
            return Err(format!(
                "the peer expects byte {recv_next}, past the {} sent",
                self.next
            ));
        }
        let start = self.capped_base();
        self.answered = Some(Answer { recv_next, start });
        Ok(start.saturating_sub(recv_next))
    }

    /// A new link starts: the peer expects `recv_next`. What's below it is
    /// acknowledged, and everything kept from there is to be sent again.
    /// Resending from past it is refused unless [`ResendBuffer::answer`]
    /// told the peer so.
    pub(crate) fn resume_at(&mut self, recv_next: u64) -> Result<(), String> {
        self.ack(recv_next)?;
        let answered = self.answered.filter(|a| a.recv_next == recv_next);
        if let Some(a) = answered {
            self.drop_below(a.start);
        }
        let base = self.base();
        if base > recv_next && answered.is_none() {
            return Err(format!(
                "the peer expects byte {recv_next}, and the {} bytes before byte {base} \
                 are gone",
                base - recv_next
            ));
        }
        // No trim past the answer: the peer was told the resend starts at
        // `base`. Acknowledgements bring it down.
        self.answered = None;
        self.queued = base;
        self.end_queued = false;
        Ok(())
    }

    /// The answer's resume isn't coming (its handshake failed): nothing it
    /// promised is dropped, and the cap's policy applies again, while the
    /// link is down.
    pub(crate) fn withdraw_answer(&mut self, detached: bool) {
        self.answered = None;
        if detached {
            self.trim();
        }
    }

    /// The link went down: nothing is queued on any link now, and the cap
    /// holds from here, on what was in flight too.
    pub(crate) fn detach(&mut self) {
        self.trim();
        self.queued = self.base();
        self.end_queued = false;
    }

    /// The next kept chunk not yet queued on this link: its offset and
    /// bytes.
    pub(crate) fn unqueued(&self) -> Option<(u64, &[u8])> {
        let i = self.kept.partition_point(|k| k.offset < self.queued);
        let k = self.kept.get(i)?;
        Some((k.offset, &k.bytes))
    }

    /// The chunk [`ResendBuffer::unqueued`] gave is queued.
    pub(crate) fn queued_through(&mut self, end: u64) {
        self.queued = end;
    }
}

/// What to do with a chunk that arrived.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    /// It starts at `recv_next`: deliver it.
    Next,
    /// It's all below `recv_next`, sent again: drop it.
    Duplicate,
}

/// Where a receiver has got to: the next byte it expects. A chunk is taken
/// only whole and only there (§ 7, "Offsets").
pub(crate) fn arrival(recv_next: u64, chunk: &Chunk) -> Result<Arrival, String> {
    let end = chunk.offset.checked_add(chunk.bytes.len() as u64);
    match end {
        None => Err(format!("a chunk at {} overflows the offset", chunk.offset)),
        Some(_) if chunk.offset == recv_next => Ok(Arrival::Next),
        Some(end) if end <= recv_next && chunk.offset < recv_next => Ok(Arrival::Duplicate),
        Some(end) if chunk.offset < recv_next => Err(format!(
            "a chunk at {}..{end} straddles the next byte expected, {recv_next}",
            chunk.offset
        )),
        Some(_) => Err(format!(
            "a chunk at {} jumps past the next byte expected, {recv_next}",
            chunk.offset
        )),
    }
}

/// One event waiting to be read, with the credit its frame took and the
/// link it came on: credit goes back only to that link's mux.
#[derive(Debug)]
pub(crate) struct Waiting {
    pub(crate) event: StreamEvent,
    pub(crate) credit: usize,
    pub(crate) epoch: u64,
}

/// A resumable stream's state on one side, whatever link carries it.
///
/// Two positions in what the peer sends: `arrive_next`, the next byte to
/// arrive, which orders the chunks on a link; and `recv_next`, the next
/// byte the reader hasn't taken, which is what this side acknowledges and
/// resumes from (§ 7's `recv_next`). What arrived and wasn't read is dropped at a resume and
/// sent again, since the peer keeps it until it's acknowledged: so what
/// waits to be read is never more than one link's window.
#[derive(Debug)]
pub(crate) struct StreamState {
    pub(crate) sending: ResendBuffer,
    pub(crate) arrive_next: u64,
    pub(crate) recv_next: u64,
    /// The `recv_next` this side last gave the peer for a resume
    /// (`Hello.resume` or `Welcome.streams`): the peer resends from there,
    /// whatever was read since.
    pub(crate) advertised: Option<u64>,
    pub(crate) inbox: VecDeque<Waiting>,
    /// The peer's `End` has arrived (and waits in the inbox, or was read).
    pub(crate) closed_in: bool,
    /// The reader has taken the `End`.
    pub(crate) finished: bool,
    /// The peer cancelled: sends fail.
    pub(crate) stopped: bool,
    /// The stream broke the protocol: it ends, and never resumes.
    pub(crate) failed: Option<String>,
    /// Counts the links the stream has been on; credit is returned to a
    /// link only for what came on it.
    pub(crate) epoch: u64,
}

impl StreamState {
    pub(crate) fn new(cap: u64, overflow: Overflow) -> StreamState {
        StreamState {
            sending: ResendBuffer::new(cap, overflow),
            arrive_next: 0,
            recv_next: 0,
            advertised: None,
            inbox: VecDeque::new(),
            closed_in: false,
            finished: false,
            stopped: false,
            failed: None,
            epoch: 0,
        }
    }

    /// The reader took `event`.
    pub(crate) fn taken(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::Data(bytes) => self.recv_next += bytes.len() as u64,
            StreamEvent::Gap(lost) => self.recv_next += lost,
            StreamEvent::End(_) => self.finished = true,
        }
    }

    /// Nobody reads any more: what arrives counts as read.
    pub(crate) fn unread_dropped(&mut self) {
        self.inbox.clear();
        self.recv_next = self.arrive_next;
    }

    /// What waits to be read, in stream bytes.
    pub(crate) fn unread(&self) -> u64 {
        (self.inbox.iter())
            .map(|w| match &w.event {
                StreamEvent::Data(bytes) => bytes.len() as u64,
                _ => 0,
            })
            .sum()
    }

    /// `recv_next`, given the peer for a resume.
    pub(crate) fn advertise(&mut self) -> u64 {
        self.advertised = Some(self.recv_next);
        self.recv_next
    }

    /// A new link takes the stream up. The peer resends from what this side
    /// advertised, `lost` bytes later if its buffer passed its cap. What
    /// arrived and wasn't read is dropped, to come again; what was read
    /// past the resend's start is dropped as duplicates when it does; and
    /// a gap between what was read and the resend's start is delivered as
    /// one. Returns `None` if the offsets overflow.
    pub(crate) fn restart_receiving(&mut self, lost: u64) -> Option<()> {
        let start = self.advertised.take().unwrap_or(self.recv_next);
        let start = start.checked_add(lost)?;
        self.inbox.clear();
        if !self.finished {
            // An End not read yet comes again after the resend.
            self.closed_in = false;
        }
        self.arrive_next = self.recv_next.max(start);
        let gap = start.saturating_sub(self.recv_next);
        if gap > 0 {
            self.deliver(StreamEvent::Gap(gap), 0);
        }
        Some(())
    }

    pub(crate) fn deliver(&mut self, event: StreamEvent, credit: usize) {
        let epoch = self.epoch;
        self.inbox.push_back(Waiting {
            event,
            credit,
            epoch,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(offset: u64, bytes: &[u8]) -> Chunk {
        Chunk {
            offset,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn a_chunk_is_taken_only_at_recv_next() {
        assert_eq!(arrival(3, &chunk(3, b"abc")), Ok(Arrival::Next));
        assert_eq!(arrival(3, &chunk(0, b"abc")), Ok(Arrival::Duplicate));
        assert!(arrival(3, &chunk(2, b"ab")).is_err());
        assert!(arrival(3, &chunk(4, b"a")).is_err());
        assert!(arrival(0, &chunk(u64::MAX, b"ab")).is_err());
    }

    #[test]
    fn an_ack_drops_only_whole_chunks_it_covers() {
        let mut b = ResendBuffer::new(1 << 20, Overflow::DropOldest);
        b.send(b"abc".to_vec());
        b.send(b"de".to_vec());
        b.ack(4).unwrap();
        assert_eq!((b.base(), b.held()), (3, 2));
        b.ack(5).unwrap();
        assert_eq!((b.base(), b.held()), (5, 0));
        assert!(b.ack(6).is_err());
    }

    #[test]
    fn past_the_cap_the_oldest_go_and_the_answer_counts_them() {
        let mut b = ResendBuffer::new(4, Overflow::DropOldest);
        b.send(b"ab".to_vec());
        b.detach();
        assert!(b.send_detached(b"cd".to_vec()));
        assert!(b.send_detached(b"ef".to_vec()));
        assert_eq!((b.base(), b.held()), (2, 4));
        assert_eq!(b.answer(1), Ok(1));
        // While the answer stands nothing goes, and past the cap a send is
        // refused.
        assert!(!b.send_detached(b"gh".to_vec()));
        assert_eq!((b.base(), b.held()), (2, 4));
        b.resume_at(1).unwrap();
        assert_eq!(b.unqueued(), Some((2, &b"cd"[..])));
        assert!(b.resume_at(0).is_err(), "never answered for 0");
    }

    #[test]
    fn detaching_holds_what_was_in_flight_to_the_cap() {
        let mut b = ResendBuffer::new(3, Overflow::DropOldest);
        b.send(b"ab".to_vec());
        b.send(b"cd".to_vec());
        b.detach();
        assert_eq!((b.base(), b.held()), (2, 2));
        // The client never drops, so it never takes more than the cap.
        let mut b = ResendBuffer::new(3, Overflow::Refuse);
        assert!(b.fits(2));
        b.send(b"ab".to_vec());
        assert!(!b.fits(2));
        // Nor does a server while its answer stands, counting from where
        // it promised the resend starts.
        let mut b = ResendBuffer::new(3, Overflow::DropOldest);
        b.send(b"ab".to_vec());
        b.send(b"cd".to_vec());
        assert!(b.fits(2), "on the link, the cut trims");
        assert_eq!(b.answer(0), Ok(2));
        // On a link still up, nothing goes until it's acknowledged.
        assert_eq!((b.base(), b.held()), (0, 4));
        assert!(!b.fits(2));
        assert!(b.fits(1));
        b.detach();
        assert_eq!((b.base(), b.held()), (2, 2));
    }

    #[test]
    fn a_withdrawn_answer_on_a_live_link_drops_nothing() {
        let mut b = ResendBuffer::new(3, Overflow::DropOldest);
        b.send(b"ab".to_vec());
        b.send(b"cd".to_vec());
        assert_eq!(b.answer(0), Ok(2));
        b.withdraw_answer(false);
        assert_eq!((b.base(), b.held()), (0, 4));
        b.ack(4).unwrap();
        assert_eq!((b.base(), b.held()), (4, 0));
        // And at a resume the answer stood for, what it counted goes.
        let mut b = ResendBuffer::new(3, Overflow::DropOldest);
        b.send(b"ab".to_vec());
        b.send(b"cd".to_vec());
        assert_eq!(b.answer(0), Ok(2));
        b.resume_at(0).unwrap();
        assert_eq!(b.unqueued(), Some((2, &b"cd"[..])));
    }

    #[test]
    fn an_ack_past_the_resend_moves_it_on() {
        let mut b = ResendBuffer::new(1 << 20, Overflow::DropOldest);
        b.send(b"ab".to_vec());
        b.send(b"cd".to_vec());
        b.send(b"ef".to_vec());
        b.detach();
        b.resume_at(2).unwrap();
        // The resend has queued "cd" when the peer acknowledges all of it,
        // having read ahead on the old link.
        assert_eq!(b.unqueued(), Some((2, &b"cd"[..])));
        b.queued_through(4);
        b.ack(6).unwrap();
        assert!(b.caught_up());
        assert_eq!(b.unqueued(), None);
    }

    #[test]
    fn a_restart_drops_what_was_unread_and_counts_a_gap_from_what_was_read() {
        let mut st = StreamState::new(1 << 20, Overflow::Refuse);
        for bytes in [b"abc", b"def", b"ghi"] {
            st.arrive_next += 3;
            st.deliver(StreamEvent::Data(bytes.to_vec()), 3);
        }
        let ev = st.inbox.pop_front().unwrap().event;
        st.taken(&ev);
        assert_eq!(st.advertise(), 3);
        let ev = st.inbox.pop_front().unwrap().event;
        st.taken(&ev);
        // Advertised 3, read 6; the peer resends from 3 + 5.
        st.restart_receiving(5).unwrap();
        assert_eq!((st.recv_next, st.arrive_next), (6, 8));
        let events: Vec<_> = st.inbox.drain(..).map(|w| w.event).collect();
        assert_eq!(events, vec![StreamEvent::Gap(2)]);
        // From 3 with no gap: what was read comes again as duplicates.
        st.advertise();
        st.restart_receiving(0).unwrap();
        assert_eq!((st.recv_next, st.arrive_next), (6, 6));
        assert!(st.inbox.is_empty());
    }

    #[test]
    fn refuse_keeps_the_cap() {
        let mut b = ResendBuffer::new(3, Overflow::Refuse);
        b.detach();
        assert!(b.send_detached(b"ab".to_vec()));
        assert!(!b.send_detached(b"cd".to_vec()));
        assert_eq!((b.base(), b.held(), b.next()), (0, 2, 2));
    }
}

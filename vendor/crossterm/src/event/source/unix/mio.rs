use std::{
    collections::VecDeque,
    io,
    time::{Duration, Instant},
};

use mio::{unix::SourceFd, Events, Interest, Poll, Token};
use signal_hook_mio::v1_0::Signals;

#[cfg(feature = "event-stream")]
use crate::event::sys::Waker;
use crate::event::{
    source::EventSource, sys::unix::parse::parse_event, timeout::PollTimeout, Event, InternalEvent,
    KeyCode,
};
use crate::terminal::sys::file_descriptor::{tty_fd, FileDesc};

// Tokens to identify file descriptor
const TTY_TOKEN: Token = Token(0);
const SIGNAL_TOKEN: Token = Token(1);
#[cfg(feature = "event-stream")]
const WAKE_TOKEN: Token = Token(2);

// I (@zrzka) wasn't able to read more than 1_022 bytes when testing
// reading on macOS/Linux -> we don't need bigger buffer and 1k of bytes
// is enough.
const TTY_BUFFER_SIZE: usize = 1_024;

/// How long a read boundary holding exactly `ESC ESC` waits for the rest of
/// a Meta-prefixed sequence (`ESC ESC O R` is Alt+F3) before falling back to
/// one Esc key.
const ESC_ESC_TIMEOUT: Duration = Duration::from_millis(50);

fn combined_poll_timeout(caller: Option<Duration>, pending: Option<Duration>) -> Option<Duration> {
    match pending {
        Some(remaining) => Some(match caller {
            Some(left) if !left.is_zero() => left.min(remaining),
            _ => remaining,
        }),
        None => caller,
    }
}

pub(crate) struct UnixInternalEventSource {
    poll: Poll,
    events: Events,
    parser: Parser,
    tty_buffer: [u8; TTY_BUFFER_SIZE],
    tty_fd: FileDesc<'static>,
    signals: Signals,
    #[cfg(feature = "event-stream")]
    waker: Waker,
}

impl UnixInternalEventSource {
    pub fn new() -> io::Result<Self> {
        UnixInternalEventSource::from_file_descriptor(tty_fd()?)
    }

    pub(crate) fn from_file_descriptor(input_fd: FileDesc<'static>) -> io::Result<Self> {
        let poll = Poll::new()?;
        let registry = poll.registry();

        let tty_raw_fd = input_fd.raw_fd();
        let mut tty_ev = SourceFd(&tty_raw_fd);
        registry.register(&mut tty_ev, TTY_TOKEN, Interest::READABLE)?;

        let mut signals = Signals::new([signal_hook::consts::SIGWINCH])?;
        registry.register(&mut signals, SIGNAL_TOKEN, Interest::READABLE)?;

        #[cfg(feature = "event-stream")]
        let waker = Waker::new(registry, WAKE_TOKEN)?;

        Ok(UnixInternalEventSource {
            poll,
            events: Events::with_capacity(3),
            parser: Parser::default(),
            tty_buffer: [0u8; TTY_BUFFER_SIZE],
            tty_fd: input_fd,
            signals,
            #[cfg(feature = "event-stream")]
            waker,
        })
    }
}

impl EventSource for UnixInternalEventSource {
    fn try_read(&mut self, timeout: Option<Duration>) -> io::Result<Option<InternalEvent>> {
        if let Some(event) = self.parser.next() {
            return Ok(Some(event));
        }
        if let Some(event) = self.parser.take_expired_esc_esc() {
            return Ok(Some(event));
        }

        let timeout = PollTimeout::new(timeout);

        loop {
            if let Some(event) = self.parser.take_expired_esc_esc() {
                return Ok(Some(event));
            }
            let poll_timeout =
                combined_poll_timeout(timeout.leftover(), self.parser.esc_esc_wait());
            if let Err(e) = self.poll.poll(&mut self.events, poll_timeout) {
                // Mio will throw an interrupted error in case of cursor position retrieval. We need to retry until it succeeds.
                // Previous versions of Mio (< 0.7) would automatically retry the poll call if it was interrupted (if EINTR was returned).
                // https://docs.rs/mio/0.7.0/mio/struct.Poll.html#notes
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                } else {
                    return Err(e);
                }
            };

            if self.events.is_empty() {
                // No readiness events: a pending ESC ESC deadline or the
                // caller timeout expired.
                if let Some(event) = self.parser.take_expired_esc_esc() {
                    return Ok(Some(event));
                }
                return Ok(None);
            }

            for token in self.events.iter().map(|x| x.token()) {
                match token {
                    TTY_TOKEN => {
                        loop {
                            match self.tty_fd.read(&mut self.tty_buffer) {
                                Ok(0) => {
                                    return Err(io::Error::new(
                                        io::ErrorKind::UnexpectedEof,
                                        "terminal input closed",
                                    ));
                                }
                                Ok(read_count) => {
                                    self.parser.advance(
                                        &self.tty_buffer[..read_count],
                                        read_count == TTY_BUFFER_SIZE,
                                    );
                                }
                                Err(e) => {
                                    // No more data to read at the moment. We will receive another event
                                    if e.kind() == io::ErrorKind::WouldBlock {
                                        break;
                                    }
                                    // once more data is available to read.
                                    else if e.kind() == io::ErrorKind::Interrupted {
                                        continue;
                                    }
                                    return Err(e);
                                }
                            };

                            if let Some(event) = self.parser.next() {
                                return Ok(Some(event));
                            }
                            // croft patch: the bytes were consumed without
                            // forming an event — an XTWINOPS report (recorded
                            // by the parser), another swallowed terminal
                            // report, or a partial key sequence. The tty fd is
                            // blocking, so looping straight into another read
                            // would block past the caller's poll timeout (and
                            // freeze the UI until a key arrives). Return to the
                            // mio poll loop instead, which waits with the
                            // remaining timeout and keeps ESC ESC deadlines.
                            break;
                        }
                    }
                    SIGNAL_TOKEN => {
                        if self.signals.pending().next() == Some(signal_hook::consts::SIGWINCH) {
                            // TODO Should we remove tput?
                            //
                            // This can take a really long time, because terminal::size can
                            // launch new process (tput) and then it parses its output. It's
                            // not a really long time from the absolute time point of view, but
                            // it's a really long time from the mio, async-std/tokio executor, ...
                            // point of view.
                            let new_size = crate::terminal::size()?;
                            return Ok(Some(InternalEvent::Event(Event::Resize(
                                new_size.0, new_size.1,
                            ))));
                        }
                    }
                    #[cfg(feature = "event-stream")]
                    WAKE_TOKEN => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::Interrupted,
                            "Poll operation was woken up by `Waker::wake`",
                        ));
                    }
                    _ => unreachable!("Synchronize Evented handle registration & token handling"),
                }
            }

            if let Some(event) = self.parser.take_expired_esc_esc() {
                return Ok(Some(event));
            }
            // Processing above can take some time, check if timeout expired
            if timeout.elapsed() && self.parser.esc_esc_wait().is_none() {
                return Ok(None);
            }
        }
    }

    #[cfg(feature = "event-stream")]
    fn waker(&self) -> Waker {
        self.waker.clone()
    }
}

//
// Following `Parser` structure exists for two reasons:
//
//  * mimic anes Parser interface
//  * move the advancing, parsing, ... stuff out of the `try_read` method
//
#[derive(Debug)]
struct Parser {
    buffer: Vec<u8>,
    internal_events: VecDeque<InternalEvent>,
    /// When `buffer` was left holding exactly `ESC ESC` at a read boundary,
    /// the instant that pair arrived. `advance` holds it for the next read
    /// (Meta-prefixed SS3/CSI) or the timeout fallback to Esc.
    esc_esc_since: Option<Instant>,
}

impl Default for Parser {
    fn default() -> Self {
        Parser {
            // This buffer is used for -> 1 <- ANSI escape sequence. Are we
            // aware of any ANSI escape sequence that is bigger? Can we make
            // it smaller?
            //
            // Probably not worth spending more time on this as "there's a plan"
            // to use the anes crate parser.
            buffer: Vec::with_capacity(256),
            // TTY_BUFFER_SIZE is 1_024 bytes. How many ANSI escape sequences can
            // fit? What is an average sequence length? Let's guess here
            // and say that the average ANSI escape sequence length is 8 bytes. Thus
            // the buffer size should be 1024/8=128 to avoid additional allocations
            // when processing large amounts of data.
            //
            // There's no need to make it bigger, because when you look at the `try_read`
            // method implementation, all events are consumed before the next TTY_BUFFER
            // is processed -> events pushed.
            internal_events: VecDeque::with_capacity(128),
            esc_esc_since: None,
        }
    }
}

impl Parser {
    fn advance(&mut self, buffer: &[u8], more: bool) {
        for (idx, byte) in buffer.iter().enumerate() {
            let more = idx + 1 < buffer.len() || more;

            self.buffer.push(*byte);

            // croft patch: two leading ESCs can be the Meta prefix of an SS3
            // or CSI key (Alt+F3 is ESC ESC O R). parse_event waits on a lone
            // ESC ESC when more input follows; when the third byte is not O
            // or [, that pair was just double-Esc: emit Esc and parse the
            // third byte as its own event instead of swallowing it.
            if self.buffer.len() == 3
                && self.buffer[0] == 0x1B
                && self.buffer[1] == 0x1B
                && !matches!(self.buffer[2], b'O' | b'[')
            {
                self.internal_events
                    .push_back(InternalEvent::Event(Event::Key(KeyCode::Esc.into())));
                self.buffer.clear();
                self.buffer.push(*byte);
            }

            // croft patch: a read boundary can split a Meta-prefixed key into
            // `ESC ESC` then `O R` (Alt+F3). Hold the pair for the next read
            // (or the timeout fallback) instead of letting parse_event turn it
            // into Esc immediately when no more input is available.
            if !more && self.buffer.len() == 2 && self.buffer[0] == 0x1B && self.buffer[1] == 0x1B {
                continue;
            }

            match parse_event(&self.buffer, more) {
                Ok(Some(ie)) => {
                    self.internal_events.push_back(ie);
                    self.buffer.clear();
                }
                Ok(None) => {
                    // Event can't be parsed, because we don't have enough bytes for
                    // the current sequence. Keep the buffer and process next bytes.
                }
                Err(_) => {
                    // Event can't be parsed (not enough parameters, parameter is not a number, ...).
                    // Clear the buffer and continue with another sequence.
                    self.buffer.clear();
                }
            }
        }

        self.esc_esc_since =
            if self.buffer.len() == 2 && self.buffer[0] == 0x1B && self.buffer[1] == 0x1B {
                Some(self.esc_esc_since.unwrap_or_else(Instant::now))
            } else {
                None
            };
    }

    /// Time left before a buffered `ESC ESC` pair falls back to Esc.
    fn esc_esc_wait(&self) -> Option<Duration> {
        self.esc_esc_since
            .map(|since| ESC_ESC_TIMEOUT.saturating_sub(since.elapsed()))
    }

    /// Fall back a buffered `ESC ESC` pair whose wait has elapsed to one Esc.
    fn take_expired_esc_esc(&mut self) -> Option<InternalEvent> {
        if !self.esc_esc_wait()?.is_zero() {
            return None;
        }
        if self.buffer.len() != 2 || self.buffer[0] != 0x1B || self.buffer[1] != 0x1B {
            self.esc_esc_since = None;
            return None;
        }
        self.buffer.clear();
        self.esc_esc_since = None;
        Some(InternalEvent::Event(Event::Key(KeyCode::Esc.into())))
    }
}

impl Iterator for Parser {
    type Item = InternalEvent;

    fn next(&mut self) -> Option<Self::Item> {
        self.internal_events.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use serial_test::serial;

    use super::*;
    use crate::event::{KeyEvent, KeyModifiers};

    fn take(parser: &mut Parser) -> Vec<InternalEvent> {
        let mut events = Vec::new();
        while let Some(event) = parser.next() {
            events.push(event);
        }
        events
    }

    fn alt_key(code: KeyCode) -> InternalEvent {
        InternalEvent::Event(Event::Key(KeyEvent::new(code, KeyModifiers::ALT)))
    }

    fn plain_key(code: KeyCode) -> InternalEvent {
        InternalEvent::Event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
    }

    /// croft patch: a read carrying only an XTWINOPS report (no input event)
    /// must return promptly under a zero timeout instead of looping into a
    /// blocking read for more tty data.
    #[cfg(unix)]
    #[serial]
    #[test]
    fn xtwinops_report_does_not_block_a_zero_timeout_poll() {
        use std::io::Write as _;
        #[cfg(not(feature = "libc"))]
        use std::os::fd::FromRawFd as _;
        use std::os::fd::IntoRawFd as _;
        let (reader, mut writer) = std::os::unix::net::UnixStream::pair().expect("socketpair");
        writer.write_all(b"\x1B[6;20;10t").expect("write report");
        let raw = reader.into_raw_fd();
        #[cfg(feature = "libc")]
        let file = FileDesc::new(raw, true);
        #[cfg(not(feature = "libc"))]
        let file = FileDesc::Owned(unsafe { std::os::fd::OwnedFd::from_raw_fd(raw) });
        let mut source = UnixInternalEventSource::from_file_descriptor(file).expect("event source");
        while crate::event::take_cell_pixel_report().is_some() {}
        let started = Instant::now();
        let event = source.try_read(Some(Duration::ZERO)).expect("try_read");
        assert!(event.is_none());
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "try_read blocked on the no-event report for {:?}",
            started.elapsed()
        );
        assert_eq!(crate::event::take_cell_pixel_report(), Some((10, 20)));
    }

    #[test]
    fn meta_prefixed_function_keys_and_csi_parse_as_alt() {
        for (seq, code) in [
            (&b"\x1B\x1BOP"[..], KeyCode::F(1)),
            (&b"\x1B\x1BOQ"[..], KeyCode::F(2)),
            (&b"\x1B\x1BOR"[..], KeyCode::F(3)),
            (&b"\x1B\x1BOS"[..], KeyCode::F(4)),
            (&b"\x1B\x1B[D"[..], KeyCode::Left),
        ] {
            let mut parser = Parser::default();
            parser.advance(seq, false);
            assert_eq!(take(&mut parser), vec![alt_key(code)], "{seq:?}");
        }
    }

    #[test]
    fn double_esc_at_read_boundary_is_pending_and_keeps_the_next_key() {
        // more=false: a chunk ending at ESC ESC must be held for the next
        // read, not turned into Esc while clearing the buffer.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1B", false);
        assert!(take(&mut parser).is_empty());
        parser.advance(b"j", false);
        assert_eq!(
            take(&mut parser),
            vec![plain_key(KeyCode::Esc), plain_key(KeyCode::Char('j'))]
        );

        // In the same chunk, ESC ESC j already splits immediately.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1Bj", false);
        assert_eq!(
            take(&mut parser),
            vec![plain_key(KeyCode::Esc), plain_key(KeyCode::Char('j'))]
        );

        // Three ESCs in one chunk still yield two Escs.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1B\x1B", false);
        assert_eq!(
            take(&mut parser),
            vec![plain_key(KeyCode::Esc), plain_key(KeyCode::Esc)]
        );

        // A key after a completed Meta sequence keeps its own bytes too.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1BORj", false);
        assert_eq!(
            take(&mut parser),
            vec![alt_key(KeyCode::F(3)), plain_key(KeyCode::Char('j'))]
        );

        // The split must not break a multi-byte UTF-8 key after Esc Esc.
        let mut parser = Parser::default();
        parser.advance("\x1B\x1Bé".as_bytes(), false);
        assert_eq!(
            take(&mut parser),
            vec![plain_key(KeyCode::Esc), plain_key(KeyCode::Char('é'))]
        );
    }

    #[test]
    fn pending_esc_esc_falls_back_to_esc_after_the_timeout() {
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1B", false);
        assert!(take(&mut parser).is_empty());
        assert!(parser.esc_esc_wait().is_some());
        parser.esc_esc_since = Some(Instant::now() - ESC_ESC_TIMEOUT - Duration::from_millis(1));
        assert_eq!(parser.take_expired_esc_esc(), Some(plain_key(KeyCode::Esc)));
        assert!(parser.esc_esc_wait().is_none());
        assert!(take(&mut parser).is_empty());

        // After the fallback, the next key is plain.
        parser.advance(b"j", false);
        assert_eq!(take(&mut parser), vec![plain_key(KeyCode::Char('j'))]);

        // A Meta key arriving before the timeout resolves as Alt+F3.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1B", false);
        assert!(take(&mut parser).is_empty());
        assert!(parser.esc_esc_wait().is_some_and(|wait| !wait.is_zero()));
        parser.advance(b"OR", false);
        assert_eq!(take(&mut parser), vec![alt_key(KeyCode::F(3))]);
        assert!(parser.esc_esc_wait().is_none());
    }

    #[test]
    fn meta_prefixed_f3_waits_across_chunk_boundaries() {
        // Real event sources pass more=false for a normal read: ESC ESC is
        // held until the next read (or timeout), then OR completes Alt+F3.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1B", false);
        assert!(take(&mut parser).is_empty());
        parser.advance(b"OR", false);
        assert_eq!(take(&mut parser), vec![alt_key(KeyCode::F(3))]);

        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1BO", false);
        assert!(take(&mut parser).is_empty());
        parser.advance(b"R", false);
        assert_eq!(take(&mut parser), vec![alt_key(KeyCode::F(3))]);

        // The same boundary with a plain key: the held ESC ESC chunk must
        // split into Esc plus that key.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1B", false);
        assert!(take(&mut parser).is_empty());
        parser.advance(b"j", false);
        assert_eq!(
            take(&mut parser),
            vec![plain_key(KeyCode::Esc), plain_key(KeyCode::Char('j'))]
        );

        // The more=true path (a full TTY buffer) keeps working as well.
        let mut parser = Parser::default();
        parser.advance(b"\x1B\x1B", true);
        assert!(take(&mut parser).is_empty());
        parser.advance(b"OR", false);
        assert_eq!(take(&mut parser), vec![alt_key(KeyCode::F(3))]);
    }
}

#[cfg(feature = "libc")]
use std::os::unix::prelude::AsRawFd;
use std::{
    collections::VecDeque,
    io,
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

#[cfg(not(feature = "libc"))]
use rustix::fd::{AsFd, AsRawFd};

use signal_hook::low_level::pipe;

use crate::event::timeout::PollTimeout;
use crate::event::Event;
use filedescriptor::{poll, pollfd, POLLIN};

#[cfg(feature = "event-stream")]
use crate::event::sys::Waker;
use crate::event::{source::EventSource, sys::unix::parse::parse_event, InternalEvent, KeyCode};
use crate::terminal::sys::file_descriptor::{tty_fd, FileDesc};

/// Holds a prototypical Waker and a receiver we can wait on when doing select().
#[cfg(feature = "event-stream")]
struct WakePipe {
    receiver: UnixStream,
    waker: Waker,
}

#[cfg(feature = "event-stream")]
impl WakePipe {
    fn new() -> io::Result<Self> {
        let (receiver, sender) = nonblocking_unix_pair()?;
        Ok(WakePipe {
            receiver,
            waker: Waker::new(sender),
        })
    }
}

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
    parser: Parser,
    tty_buffer: [u8; TTY_BUFFER_SIZE],
    tty: FileDesc<'static>,
    winch_signal_receiver: UnixStream,
    #[cfg(feature = "event-stream")]
    wake_pipe: WakePipe,
}

fn nonblocking_unix_pair() -> io::Result<(UnixStream, UnixStream)> {
    let (receiver, sender) = UnixStream::pair()?;
    receiver.set_nonblocking(true)?;
    sender.set_nonblocking(true)?;
    Ok((receiver, sender))
}

impl UnixInternalEventSource {
    pub fn new() -> io::Result<Self> {
        UnixInternalEventSource::from_file_descriptor(tty_fd()?)
    }

    pub(crate) fn from_file_descriptor(input_fd: FileDesc<'static>) -> io::Result<Self> {
        Ok(UnixInternalEventSource {
            parser: Parser::default(),
            tty_buffer: [0u8; TTY_BUFFER_SIZE],
            tty: input_fd,
            winch_signal_receiver: {
                let (receiver, sender) = nonblocking_unix_pair()?;
                // Unregistering is unnecessary because EventSource is a singleton
                #[cfg(feature = "libc")]
                pipe::register(libc::SIGWINCH, sender)?;
                #[cfg(not(feature = "libc"))]
                pipe::register(rustix::process::Signal::WINCH.as_raw(), sender)?;
                receiver
            },
            #[cfg(feature = "event-stream")]
            wake_pipe: WakePipe::new()?,
        })
    }
}

/// read_complete reads from a non-blocking file descriptor
/// until the buffer is full or it would block.
///
/// Similar to `std::io::Read::read_to_end`, except this function
/// only fills the given buffer and does not read beyond that.
fn read_complete(fd: &FileDesc, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match fd.read(buf) {
            Ok(x) => return Ok(x),
            Err(e) => match e.kind() {
                io::ErrorKind::WouldBlock => return Ok(0),
                io::ErrorKind::Interrupted => continue,
                _ => return Err(e),
            },
        }
    }
}

impl EventSource for UnixInternalEventSource {
    fn try_read(&mut self, timeout: Option<Duration>) -> io::Result<Option<InternalEvent>> {
        let timeout = PollTimeout::new(timeout);

        fn make_pollfd<F: AsRawFd>(fd: &F) -> pollfd {
            pollfd {
                fd: fd.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            }
        }

        #[cfg(not(feature = "event-stream"))]
        let mut fds = [
            make_pollfd(&self.tty),
            make_pollfd(&self.winch_signal_receiver),
        ];

        #[cfg(feature = "event-stream")]
        let mut fds = [
            make_pollfd(&self.tty),
            make_pollfd(&self.winch_signal_receiver),
            make_pollfd(&self.wake_pipe.receiver),
        ];

        loop {
            // check if there are buffered events from the last read, or a
            // read-boundary ESC ESC prefix whose wait has expired
            if let Some(event) = self.parser.next() {
                return Ok(Some(event));
            }
            if let Some(event) = self.parser.take_expired_esc_esc() {
                return Ok(Some(event));
            }
            let poll_timeout =
                combined_poll_timeout(timeout.leftover(), self.parser.esc_esc_wait());
            match poll(&mut fds, poll_timeout) {
                Err(filedescriptor::Error::Poll(e)) | Err(filedescriptor::Error::Io(e)) => {
                    match e.kind() {
                        // retry on EINTR
                        io::ErrorKind::Interrupted => continue,
                        _ => return Err(e),
                    }
                }
                Err(e) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        format!("got unexpected error while polling: {:?}", e),
                    ))
                }
                Ok(_) => (),
            };
            if fds[0].revents & POLLIN != 0 {
                loop {
                    let read_count = read_complete(&self.tty, &mut self.tty_buffer)?;
                    if read_count > 0 {
                        self.parser.advance(
                            &self.tty_buffer[..read_count],
                            read_count == TTY_BUFFER_SIZE,
                        );
                    }

                    if let Some(event) = self.parser.next() {
                        return Ok(Some(event));
                    }

                    if read_count == 0 {
                        break;
                    }
                }
            }
            if fds[1].revents & POLLIN != 0 {
                #[cfg(feature = "libc")]
                let fd = FileDesc::new(self.winch_signal_receiver.as_raw_fd(), false);
                #[cfg(not(feature = "libc"))]
                let fd = FileDesc::Borrowed(self.winch_signal_receiver.as_fd());
                // drain the pipe
                while read_complete(&fd, &mut [0; 1024])? != 0 {}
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

            #[cfg(feature = "event-stream")]
            if fds[2].revents & POLLIN != 0 {
                #[cfg(feature = "libc")]
                let fd = FileDesc::new(self.wake_pipe.receiver.as_raw_fd(), false);
                #[cfg(not(feature = "libc"))]
                let fd = FileDesc::Borrowed(self.wake_pipe.receiver.as_fd());
                // drain the pipe
                while read_complete(&fd, &mut [0; 1024])? != 0 {}

                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "Poll operation was woken up by `Waker::wake`",
                ));
            }
            if let Some(event) = self.parser.take_expired_esc_esc() {
                return Ok(Some(event));
            }
            if timeout.elapsed() && self.parser.esc_esc_wait().is_none() {
                return Ok(None);
            }
        }
    }

    #[cfg(feature = "event-stream")]
    fn waker(&self) -> Waker {
        self.wake_pipe.waker.clone()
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

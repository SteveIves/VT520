//! Telnet (RFC 854) option negotiation, kept free of I/O so it can be tested.
//!
//! The filter strips IAC sequences from the received stream and produces the replies a terminal
//! should send: it accepts ECHO and SUPPRESS-GO-AHEAD from the host, offers TERMINAL-TYPE and
//! NAWS (window size), and refuses everything else.

pub const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const OPT_BINARY: u8 = 0;
const OPT_ECHO: u8 = 1;
const OPT_SGA: u8 = 3;
const OPT_TTYPE: u8 = 24;
const OPT_NAWS: u8 = 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Data,
    Iac,
    Verb(u8),
    Sub,
    SubIac,
}

pub struct TelnetFilter {
    state: State,
    sub: Vec<u8>,
    terminal_type: String,
    cols: u16,
    rows: u16,
    naws: bool,
    /// The host agreed to binary transmission (so CR need not be followed by NUL).
    pub binary_out: bool,
    sent_will: [bool; 256],
    /// We announced TERMINAL-TYPE again; the host's DO in answer needs no second WILL.
    renegotiating_ttype: bool,
}

impl TelnetFilter {
    pub fn new(terminal_type: &str, cols: u16, rows: u16) -> Self {
        TelnetFilter {
            state: State::Data,
            sub: Vec::new(),
            terminal_type: terminal_type.to_string(),
            cols,
            rows,
            naws: false,
            binary_out: false,
            sent_will: [false; 256],
            renegotiating_ttype: false,
        }
    }

    /// Process bytes from the host. Returns (data for the terminal, bytes to send back).
    pub fn input(&mut self, bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut data = Vec::with_capacity(bytes.len());
        let mut reply = Vec::new();
        for &b in bytes {
            match self.state {
                State::Data => {
                    if b == IAC {
                        self.state = State::Iac;
                    } else {
                        data.push(b);
                    }
                }
                State::Iac => match b {
                    IAC => {
                        data.push(IAC);
                        self.state = State::Data;
                    }
                    WILL | WONT | DO | DONT => self.state = State::Verb(b),
                    SB => {
                        self.sub.clear();
                        self.state = State::Sub;
                    }
                    _ => self.state = State::Data, // NOP, GA, and the rest are ignored
                },
                State::Verb(v) => {
                    self.verb(v, b, &mut reply);
                    self.state = State::Data;
                }
                State::Sub => {
                    if b == IAC {
                        self.state = State::SubIac;
                    } else if self.sub.len() < 256 {
                        self.sub.push(b);
                    }
                }
                State::SubIac => {
                    if b == SE {
                        self.subnegotiation(&mut reply);
                        self.state = State::Data;
                    } else {
                        if b == IAC && self.sub.len() < 256 {
                            self.sub.push(IAC);
                        }
                        self.state = State::Sub;
                    }
                }
            }
        }
        (data, reply)
    }

    fn verb(&mut self, verb: u8, opt: u8, reply: &mut Vec<u8>) {
        match (verb, opt) {
            (WILL, OPT_ECHO | OPT_SGA | OPT_BINARY) => reply.extend([IAC, DO, opt]),
            (WILL, _) => reply.extend([IAC, DONT, opt]),
            (DO, OPT_TTYPE) if self.renegotiating_ttype => self.renegotiating_ttype = false,
            (DO, OPT_TTYPE) => self.will(opt, reply),
            (DO, OPT_NAWS) => {
                self.will(opt, reply);
                self.naws = true;
                self.send_size(reply);
            }
            (DO, OPT_SGA) => self.will(opt, reply),
            (DO, OPT_BINARY) => {
                self.will(opt, reply);
                self.binary_out = true;
            }
            (DO, _) => reply.extend([IAC, WONT, opt]),
            (DONT, OPT_BINARY) => {
                self.binary_out = false;
                reply.extend([IAC, WONT, opt]);
            }
            // WONT and DONT for options we never enabled need no answer (that would loop).
            _ => {}
        }
    }

    /// Answer DO with WILL once (a repeated DO must not be answered again).
    fn will(&mut self, opt: u8, reply: &mut Vec<u8>) {
        if !self.sent_will[usize::from(opt)] {
            self.sent_will[usize::from(opt)] = true;
            reply.extend([IAC, WILL, opt]);
        }
    }

    /// The terminal type changed while connected. If the host has already negotiated TERMINAL-TYPE, announce it
    /// again (an unsolicited WILL) so that a host which is willing asks for the name afresh; it replies DO and then
    /// SEND, and the answer carries the new name. Returns what to send; nothing if the name is the same or the host
    /// never negotiated the option. Many hosts read the type only at login, so this is a best effort.
    pub fn set_terminal_type(&mut self, name: &str) -> Vec<u8> {
        let name = name.to_ascii_uppercase();
        if name == self.terminal_type {
            return Vec::new();
        }
        self.terminal_type = name;
        if !self.sent_will[usize::from(OPT_TTYPE)] {
            return Vec::new();
        }
        self.renegotiating_ttype = true;
        vec![IAC, WILL, OPT_TTYPE]
    }

    fn subnegotiation(&mut self, reply: &mut Vec<u8>) {
        // TERMINAL-TYPE SEND (1) -> IS (0) name.
        if self.sub.first() == Some(&OPT_TTYPE) && self.sub.get(1) == Some(&1) {
            reply.extend([IAC, SB, OPT_TTYPE, 0]);
            reply.extend(self.terminal_type.bytes());
            reply.extend([IAC, SE]);
        }
    }

    fn send_size(&self, reply: &mut Vec<u8>) {
        reply.extend([IAC, SB, OPT_NAWS]);
        for v in [self.cols, self.rows] {
            for b in v.to_be_bytes() {
                reply.push(b);
                if b == IAC {
                    reply.push(IAC);
                }
            }
        }
        reply.extend([IAC, SE]);
    }

    /// The terminal size changed: tell the host if it asked for window sizes.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Vec<u8> {
        self.cols = cols;
        self.rows = rows;
        let mut out = Vec::new();
        if self.naws {
            self.send_size(&mut out);
        }
        out
    }

    /// Encode bytes typed by the user for the wire: IAC is doubled, and (outside binary mode) a bare CR
    /// becomes CR NUL, as the Network Virtual Terminal requires.
    pub fn output(&self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            out.push(b);
            if b == IAC {
                out.push(IAC);
            } else if b == 0x0D && !self.binary_out {
                if bytes.get(i + 1) == Some(&0x0A) {
                    out.push(0x0A);
                    i += 1;
                } else {
                    out.push(0);
                }
            }
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter() -> TelnetFilter {
        TelnetFilter::new("VT520", 80, 24)
    }

    #[test]
    fn plain_data_passes_through_and_iac_iac_is_a_literal_255() {
        let mut f = filter();
        let (d, r) = f.input(b"hello\xff\xffworld");
        assert_eq!(d, b"hello\xffworld");
        assert!(r.is_empty());
    }

    #[test]
    fn sequences_split_across_reads_are_handled() {
        let mut f = filter();
        let (d1, r1) = f.input(b"a\xff");
        let (d2, r2) = f.input(&[251, OPT_ECHO, b'b']);
        assert_eq!((d1, d2), (b"a".to_vec(), b"b".to_vec()));
        assert!(r1.is_empty());
        assert_eq!(r2, [IAC, DO, OPT_ECHO]);
    }

    #[test]
    fn echo_and_sga_are_accepted_and_other_options_refused() {
        let mut f = filter();
        assert_eq!(f.input(&[IAC, WILL, OPT_SGA]).1, [IAC, DO, OPT_SGA]);
        assert_eq!(f.input(&[IAC, WILL, 39]).1, [IAC, DONT, 39]);
        assert_eq!(f.input(&[IAC, DO, 39]).1, [IAC, WONT, 39]);
        assert_eq!(f.input(&[IAC, WONT, 39]).1, [0u8; 0], "no answer to WONT: that would loop");
    }

    #[test]
    fn a_new_terminal_type_is_announced_again_and_reported_when_asked() {
        let mut f = filter();
        assert!(f.set_terminal_type("vt525").is_empty(), "the host has not negotiated the option yet");
        f.set_terminal_type("VT520");
        assert_eq!(f.input(&[IAC, DO, OPT_TTYPE]).1, [IAC, WILL, OPT_TTYPE]);
        assert!(f.set_terminal_type("vt520").is_empty(), "the same name changes nothing");
        assert_eq!(f.set_terminal_type("vt525"), [IAC, WILL, OPT_TTYPE]);
        // The host's DO in answer is not answered with a second WILL, then SEND gets the new name.
        assert_eq!(f.input(&[IAC, DO, OPT_TTYPE]).1, [0u8; 0]);
        let r = f.input(&[IAC, SB, OPT_TTYPE, 1, IAC, SE]).1;
        let mut want = vec![IAC, SB, OPT_TTYPE, 0];
        want.extend(b"VT525");
        want.extend([IAC, SE]);
        assert_eq!(r, want);
        // A later, unprompted DO is treated as before.
        assert_eq!(f.input(&[IAC, DO, OPT_TTYPE]).1, [0u8; 0]);
    }

    #[test]
    fn terminal_type_is_offered_and_reported() {
        let mut f = filter();
        assert_eq!(f.input(&[IAC, DO, OPT_TTYPE]).1, [IAC, WILL, OPT_TTYPE]);
        assert_eq!(f.input(&[IAC, DO, OPT_TTYPE]).1, [0u8; 0], "a repeated DO is not answered twice");
        let r = f.input(&[IAC, SB, OPT_TTYPE, 1, IAC, SE]).1;
        let mut want = vec![IAC, SB, OPT_TTYPE, 0];
        want.extend(b"VT520");
        want.extend([IAC, SE]);
        assert_eq!(r, want);
    }

    #[test]
    fn naws_sends_the_size_now_and_on_resize() {
        let mut f = filter();
        let r = f.input(&[IAC, DO, OPT_NAWS]).1;
        assert_eq!(r, [IAC, WILL, OPT_NAWS, IAC, SB, OPT_NAWS, 0, 80, 0, 24, IAC, SE]);
        assert_eq!(f.resize(132, 24), [IAC, SB, OPT_NAWS, 0, 132, 0, 24, IAC, SE]);
        // A size containing 255 is escaped.
        assert_eq!(f.resize(255, 24), [IAC, SB, OPT_NAWS, 0, IAC, IAC, 0, 24, IAC, SE]);
    }

    #[test]
    fn no_naws_means_no_size_on_resize() {
        let mut f = filter();
        assert!(f.resize(132, 24).is_empty());
    }

    #[test]
    fn output_escapes_iac_and_bare_cr() {
        let mut f = filter();
        assert_eq!(f.output(b"a\rb"), b"a\r\0b");
        assert_eq!(f.output(b"a\r\nb"), b"a\r\nb");
        assert_eq!(f.output(&[IAC]), [IAC, IAC]);
        f.input(&[IAC, DO, OPT_BINARY]);
        assert!(f.binary_out);
        assert_eq!(f.output(b"a\rb"), b"a\rb");
    }
}

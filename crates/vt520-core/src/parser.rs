//! DEC-compatible escape sequence parser (after Paul Williams' state machine for
//! the VT500 series). Works on bytes: the VT520 is an 8-bit machine, not UTF-8.

const MAX_PARAMS: usize = 16;
const MAX_PARAM_VALUE: u16 = 16383;
const MAX_STRING: usize = 4096;

/// Numeric parameters of a control sequence. A parameter may be omitted (`None`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params {
    values: Vec<Option<u16>>,
    /// Parallel to `values`: the parameter followed a colon, so it is a sub-parameter of the one before
    /// it (`38:2::255:0:0`). Only `CSI ... m` accepts colons; other sequences with one are ignored.
    subs: Vec<bool>,
}

impl Params {
    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// The raw value, `None` if the parameter was omitted or absent.
    pub fn raw(&self, i: usize) -> Option<u16> {
        self.values.get(i).copied().flatten()
    }

    /// Value with omitted treated as 0 (selective-function style, e.g. `ED`).
    pub fn get0(&self, i: usize) -> u16 {
        self.raw(i).unwrap_or(0)
    }

    /// Value for count-style parameters: omitted or 0 means `default`.
    pub fn num(&self, i: usize, default: u16) -> u16 {
        match self.raw(i) {
            None | Some(0) => default,
            Some(v) => v,
        }
    }

    /// Whether parameter `i` is a colon-separated sub-parameter of the parameter before it.
    pub fn is_sub(&self, i: usize) -> bool {
        self.subs.get(i).copied().unwrap_or(false)
    }

    pub fn iter(&self) -> impl Iterator<Item = Option<u16>> + '_ {
        self.values.iter().copied()
    }
}

/// Receiver of parser events.
pub trait Perform {
    /// A graphic character. `b` is the raw byte (0x20..=0x7E for GL, 0xA0..=0xFF for GR).
    fn print(&mut self, b: u8);
    /// A C0 or C1 control character.
    fn execute(&mut self, b: u8);
    fn csi(&mut self, params: &Params, intermediates: &[u8], marker: Option<u8>, final_byte: u8);
    fn esc(&mut self, intermediates: &[u8], final_byte: u8);
    fn dcs_hook(&mut self, params: &Params, intermediates: &[u8], marker: Option<u8>, final_byte: u8);
    fn dcs_put(&mut self, b: u8);
    fn dcs_unhook(&mut self);
    /// A completed OSC (`b']'`), APC (`b'_'`), PM (`b'^'`) or SOS (`b'X'`) string.
    fn string(&mut self, kind: u8, data: &[u8]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    DcsEntry,
    DcsParam,
    DcsIntermediate,
    DcsPassthrough,
    DcsIgnore,
    /// OSC, APC, PM, SOS: `kind` says which.
    String,
}

pub struct Parser {
    state: State,
    params: Params,
    current: Option<u16>,
    seen_param_byte: bool,
    /// The next parameter pushed follows a colon.
    next_is_sub: bool,
    /// A colon appeared in this CSI sequence.
    colon_seen: bool,
    intermediates: Vec<u8>,
    marker: Option<u8>,
    string_kind: u8,
    string_buf: Vec<u8>,
    /// Interpret bytes 0x80..=0x9F as C1 controls (8-bit data path).
    c1: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        Parser {
            state: State::Ground,
            params: Params::default(),
            current: None,
            seen_param_byte: false,
            next_is_sub: false,
            colon_seen: false,
            intermediates: Vec::new(),
            marker: None,
            string_kind: 0,
            string_buf: Vec::new(),
            c1: true,
        }
    }

    pub fn set_c1(&mut self, enabled: bool) {
        self.c1 = enabled;
    }

    /// Abort whatever sequence is in progress (used by reset).
    pub fn reset(&mut self) {
        self.state = State::Ground;
        self.clear();
    }

    fn clear(&mut self) {
        self.params.values.clear();
        self.params.subs.clear();
        self.current = None;
        self.seen_param_byte = false;
        self.next_is_sub = false;
        self.colon_seen = false;
        self.intermediates.clear();
        self.marker = None;
    }

    fn push_param(&mut self) {
        if self.params.values.len() < MAX_PARAMS {
            self.params.values.push(self.current);
            self.params.subs.push(self.next_is_sub);
        }
        self.next_is_sub = false;
        self.current = None;
    }

    fn param_byte(&mut self, b: u8) {
        self.seen_param_byte = true;
        match b {
            b'0'..=b'9' => {
                let d = u16::from(b - b'0');
                let v = self.current.unwrap_or(0).saturating_mul(10).saturating_add(d);
                self.current = Some(v.min(MAX_PARAM_VALUE));
            }
            b';' => self.push_param(),
            _ => {}
        }
    }

    fn finish_params(&mut self) {
        if self.seen_param_byte {
            self.push_param();
        }
    }

    /// Leave a string state: dispatch it or unhook it.
    fn exit_state<P: Perform>(&mut self, p: &mut P, cancelled: bool) {
        match self.state {
            State::DcsPassthrough => p.dcs_unhook(),
            State::String if !cancelled => {
                let data = std::mem::take(&mut self.string_buf);
                p.string(self.string_kind, &data);
            }
            _ => {}
        }
        self.string_buf.clear();
    }

    /// True when no escape or control sequence is in progress.
    pub fn is_ground(&self) -> bool {
        self.state == State::Ground
    }

    pub fn advance<P: Perform>(&mut self, p: &mut P, b: u8) {
        // "Anywhere" transitions.
        match b {
            0x18 | 0x1A => {
                self.exit_state(p, true);
                p.execute(b);
                self.state = State::Ground;
                self.clear();
                return;
            }
            0x1B => {
                self.exit_state(p, false);
                self.state = State::Escape;
                self.clear();
                return;
            }
            0x80..=0x9F if self.c1 => {
                self.c1_control(p, b);
                return;
            }
            _ => {}
        }

        match self.state {
            State::Ground => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => p.execute(b),
                0x20..=0x7E | 0xA0..=0xFF | 0x80..=0x9F => p.print(b),
                _ => {} // DEL
            },
            State::Escape => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => p.execute(b),
                0x20..=0x2F => {
                    self.intermediates.push(b);
                    self.state = State::EscapeIntermediate;
                }
                b'P' => self.enter(State::DcsEntry),
                b'X' | b'^' | b'_' => self.enter_string(b),
                b']' => self.enter_string(b),
                b'[' => self.enter(State::CsiEntry),
                0x30..=0x7E => {
                    p.esc(&self.intermediates, b);
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::EscapeIntermediate => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => p.execute(b),
                0x20..=0x2F => self.intermediates.push(b),
                0x30..=0x7E => {
                    p.esc(&self.intermediates, b);
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::CsiEntry | State::CsiParam => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => p.execute(b),
                0x20..=0x2F => {
                    self.finish_params_if_needed();
                    self.intermediates.push(b);
                    self.state = State::CsiIntermediate;
                }
                0x30..=0x39 | b';' => {
                    self.param_byte(b);
                    self.state = State::CsiParam;
                }
                b':' => {
                    // A sub-parameter separator. Whether the sequence is one that takes them is
                    // decided at the final byte.
                    self.seen_param_byte = true;
                    self.colon_seen = true;
                    self.push_param();
                    self.next_is_sub = true;
                    self.state = State::CsiParam;
                }
                0x3C..=0x3F => {
                    if self.state == State::CsiEntry {
                        self.marker = Some(b);
                        self.state = State::CsiParam;
                    } else {
                        self.state = State::CsiIgnore;
                    }
                }
                0x40..=0x7E => {
                    self.finish_params();
                    // Only SGR takes sub-parameters; any other sequence containing a colon is ignored.
                    if !self.colon_seen || (b == b'm' && self.marker.is_none()) {
                        p.csi(&self.params, &self.intermediates, self.marker, b);
                    }
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::CsiIntermediate => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => p.execute(b),
                0x20..=0x2F => self.intermediates.push(b),
                0x30..=0x3F => self.state = State::CsiIgnore,
                0x40..=0x7E => {
                    if !self.colon_seen {
                        p.csi(&self.params, &self.intermediates, self.marker, b);
                    }
                    self.state = State::Ground;
                }
                _ => {}
            },
            State::CsiIgnore => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => p.execute(b),
                0x40..=0x7E => self.state = State::Ground,
                _ => {}
            },
            State::DcsEntry | State::DcsParam => match b {
                0x20..=0x2F => {
                    self.finish_params_if_needed();
                    self.intermediates.push(b);
                    self.state = State::DcsIntermediate;
                }
                0x30..=0x39 | b';' => {
                    self.param_byte(b);
                    self.state = State::DcsParam;
                }
                b':' => self.state = State::DcsIgnore,
                0x3C..=0x3F => {
                    if self.state == State::DcsEntry {
                        self.marker = Some(b);
                        self.state = State::DcsParam;
                    } else {
                        self.state = State::DcsIgnore;
                    }
                }
                0x40..=0x7E => {
                    self.finish_params();
                    p.dcs_hook(&self.params, &self.intermediates, self.marker, b);
                    self.state = State::DcsPassthrough;
                }
                _ => {}
            },
            State::DcsIntermediate => match b {
                0x20..=0x2F => self.intermediates.push(b),
                0x30..=0x3F => self.state = State::DcsIgnore,
                0x40..=0x7E => {
                    p.dcs_hook(&self.params, &self.intermediates, self.marker, b);
                    self.state = State::DcsPassthrough;
                }
                _ => {}
            },
            State::DcsPassthrough => match b {
                0x7F => {}
                _ => p.dcs_put(b),
            },
            State::DcsIgnore => {}
            State::String => match b {
                // xterm's way of ending an OSC string (a window title, say) is BEL instead of ST. Every
                // Windows console program, ConPTY and shell prompt uses it; without this the text that
                // follows is swallowed until the next ESC.
                0x07 if self.string_kind == b']' => {
                    self.exit_state(p, false);
                    self.state = State::Ground;
                    self.clear();
                }
                0x20..=0x7E | 0xA0..=0xFF => {
                    if self.string_buf.len() < MAX_STRING {
                        self.string_buf.push(b);
                    }
                }
                _ => {}
            },
        }
    }

    fn finish_params_if_needed(&mut self) {
        // Intermediates after parameters terminate the parameter list.
        self.finish_params();
        self.seen_param_byte = false;
    }

    fn enter(&mut self, s: State) {
        self.clear();
        self.state = s;
    }

    fn enter_string(&mut self, kind: u8) {
        self.clear();
        self.string_kind = kind;
        self.string_buf.clear();
        self.state = State::String;
    }

    fn c1_control<P: Perform>(&mut self, p: &mut P, b: u8) {
        match b {
            0x90 => {
                self.exit_state(p, false);
                self.enter(State::DcsEntry);
            }
            0x98 => self.start_c1_string(p, b'X'),
            0x9E => self.start_c1_string(p, b'^'),
            0x9F => self.start_c1_string(p, b'_'),
            0x9D => self.start_c1_string(p, b']'),
            0x9B => {
                self.exit_state(p, false);
                self.enter(State::CsiEntry);
            }
            0x9C => {
                // ST
                self.exit_state(p, false);
                self.state = State::Ground;
                self.clear();
            }
            _ => {
                self.exit_state(p, true);
                p.execute(b);
                self.state = State::Ground;
                self.clear();
            }
        }
    }

    fn start_c1_string<P: Perform>(&mut self, p: &mut P, kind: u8) {
        self.exit_state(p, false);
        self.enter_string(kind);
    }
}

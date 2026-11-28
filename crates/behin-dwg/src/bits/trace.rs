//! A [`BitIo`] wrapper that logs every primitive with its stream position, for
//! diagnosing object layouts (`Object::decode_traced`).

use super::io::{BitIo, Ctx, Rest};
use super::types::HandleRef;
use super::writer::BitWriter;
use crate::error::Result;

/// Wraps a [`BitIo`] stream `S` and records each primitive read or written in [`Traced::log`].
pub struct Traced<S> {
    /// The wrapped stream that does the actual work.
    pub inner: S,
    /// One line per primitive: `data_bit handle_bit kind value`.
    pub log: Vec<String>,
}

impl<S: BitIo> Traced<S> {
    /// Wraps `inner` with an empty log.
    pub fn new(inner: S) -> Self {
        Traced {
            inner,
            log: Vec::new(),
        }
    }

    fn record(&mut self, before: (u64, u64), kind: &str, value: String) {
        self.log
            .push(format!("{:6} {:6} {kind:4} {value}", before.0, before.1));
    }
}

macro_rules! traced {
    ($($name:ident: $t:ty),* $(,)?) => {
        $(fn $name(&mut self, v: &mut $t) -> Result<()> {
            let before = self.inner.positions();
            let r = self.inner.$name(v);
            self.record(before, stringify!($name), format!("{v:?}{}", if r.is_err() { " ERR" } else { "" }));
            r
        })*
    };
}

impl<S: BitIo> BitIo for Traced<S> {
    fn ctx(&self) -> Ctx {
        self.inner.ctx()
    }

    fn is_reading(&self) -> bool {
        self.inner.is_reading()
    }

    fn positions(&self) -> (u64, u64) {
        self.inner.positions()
    }

    traced!(b: bool, bb: u8, b3: u8, bs: i16, bl: i32, bll: u64, bd: f64, rc: u8, rs: i16, rl: i32,
        rll: u64, rd: f64, mc: i64, umc: u64, ms: u32, ot: u16, handle: HandleRef,
        data_handle: HandleRef, t: String, tu: String);

    fn dd(&mut self, v: &mut f64, default: f64) -> Result<()> {
        let before = self.inner.positions();
        let r = self.inner.dd(v, default);
        self.record(before, "dd", format!("{v:?}"));
        r
    }

    fn bytes(&mut self, v: &mut Vec<u8>, n: usize) -> Result<()> {
        let before = self.inner.positions();
        let r = self.inner.bytes(v, n);
        self.record(before, "raw", format!("{n} bytes"));
        r
    }

    fn sentinel(&mut self, s: &[u8; 16], what: &'static str) -> Result<()> {
        self.inner.sentinel(s, what)
    }

    fn rest(&mut self, r: &mut Rest) -> Result<()> {
        self.inner.rest(r)
    }

    fn handles_remaining(&self) -> u64 {
        self.inner.handles_remaining()
    }

    fn opaque_data(&mut self, v: &mut BitWriter) -> Result<()> {
        let before = self.inner.positions();
        let r = self.inner.opaque_data(v);
        self.record(before, "opaq", format!("{} bits", v.bit_len()));
        r
    }
}

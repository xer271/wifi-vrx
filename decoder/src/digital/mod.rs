//! Digital video receiver, following digitalrx from p4vrx (https://github.com/zerowidth/p4vrx). Batch for now: a capture in,
//! frames out.

pub mod codec;
pub mod consts;
pub mod detect;
pub mod fft;
pub mod frame;
pub mod modes;
pub mod resample;
pub mod rows;
pub mod stream;
pub mod sync;

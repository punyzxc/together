//! Overlay cards: borderless always-on-top windows that show a cropped, shaped part of a
//! captured source, rendered with D3D11 into a DirectComposition swap chain.
//!
//! All windows live on one dedicated overlay thread (MTA, own message loop). The public types
//! are thread-safe handles that talk to it over a channel and a wake-up event.

mod aspect;
mod gfx;
mod host;
mod mask;
mod window;

pub use gfx::Readback;
pub use host::{
    CardBounds, CardConfig, CardHandle, FpsCap, FrameInput, FrameSlot, OverlayError, OverlayEvent,
    OverlayHost, Result,
};
pub use window::MIN_CARD_SIZE;

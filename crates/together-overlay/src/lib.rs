//! Overlay cards: borderless always-on-top windows that show a cropped, shaped part of a
//! captured source, rendered with D3D11 into a DirectComposition swap chain.
//!
//! Each card is two windows on one dedicated overlay thread (MTA, own message loop):
//! a click-through *visual* window (video, shadow, decor; larger than the video rect) and an
//! invisible *grip* window over the video rect, clipped to the card shape, that takes the input.
//! The public types are thread-safe handles that talk to the thread over a channel and a
//! wake-up event.

mod aspect;
mod decor;
mod geom;
mod gfx;
mod host;
mod mask;
mod window;

pub use decor::{Anchor, CardLook, Decor, DecorLayer, FacePoint, FacePose, SpriteImage};
pub use geom::fill_crop;
pub use gfx::Readback;
pub use host::{
    CardBounds, CardConfig, CardHandle, EventCallback, FpsCap, FrameInput, FrameSlot, OverlayError,
    OverlayEvent, OverlayHost, OverlayStats, Result,
};
pub use window::MIN_CARD_SIZE;

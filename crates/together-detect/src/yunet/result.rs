//! Trimmed from upstream `result.rs`: only the face record is kept (the C
//! result buffer is not used here).

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub score: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub landmarks: [f32; 10],
}

//! SDK-independent transport and command-line contracts for the Windows media host.
pub mod audio;
#[cfg(test)]
mod contracts;
pub mod fec;
#[cfg(any(feature = "native", feature = "direct"))]
pub mod feedback;
pub mod options;
#[cfg(feature = "direct")]
pub mod opus_audio;
pub mod phase;
pub mod rtp;
#[cfg(any(feature = "native", feature = "direct"))]
pub mod runtime;
#[cfg(feature = "gpu-load")]
pub mod scene;
#[cfg(feature = "gpu-load")]
pub mod scene_display;
pub mod wire;

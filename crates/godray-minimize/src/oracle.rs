use std::path::{Path, PathBuf};

use thiserror::Error as ThisError;

#[derive(Debug, ThisError)]
pub enum Error {
    #[error("format: {0}")]
    Format(#[from] godray_format::Error),
    #[error("minimize does not support {0} captures")]
    UnsupportedApi(godray_core::GraphicsApi),
    #[error("frame: {0}")]
    Frame(#[from] godray_vulkan::frame::Error),
    #[error("direct3d: {0}")]
    Direct3D(#[from] godray_direct3d::Error),
    #[error("opengl: {0}")]
    OpenGL(#[from] godray_opengl::Error),
    #[error("query: {0}")]
    Query(#[from] godray_query::adapter::Error),
    #[error("capture names graphics API {actual}, expected {expected}")]
    UnexpectedApi {
        actual: godray_core::GraphicsApi,
        expected: godray_core::GraphicsApi,
    },
    #[error("recording {recording} command stream: {source}")]
    Recording {
        recording: u32,
        source: godray_vulkan::frame::Error,
    },
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("model: {0}")]
    Model(#[from] godray_model::Error),
    #[error("binary: {0}")]
    Binary(#[from] godray_core::binary::Error),
    #[error("the capture holds no frame")]
    NoFrame,
    #[error("the capture has no frame {0}")]
    MissingFrame(u32),
    #[error("the oracle never held on the full capture, so nothing can be minimized")]
    NeverHeld,
    #[error("oracle child process failed to spawn: {0}")]
    Spawn(String),
    #[error("oracle child process output is not decodable")]
    OracleOutput,
    #[error("the capture holds no submitted command buffers to minimize")]
    EmptyUniverse,
    #[error("the recordings section carries no command index")]
    MissingCommandIndex,
    #[error("frame level pruning broke the oracle on the untouched capture, so pruning is unsound")]
    PruneUnsound,
    #[error("the final minimized capture no longer satisfies the oracle")]
    FinalOracle,
    #[error("destination exists: {0}")]
    DestinationExists(std::path::PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Holds,
    Fails,
    Unknown,
}

pub trait Oracle {
    fn test(&mut self, candidate: &Path) -> Verdict;

    fn test_batch(&mut self, candidates: &[PathBuf]) -> Vec<Verdict> {
        candidates
            .iter()
            .map(|candidate| self.test(candidate))
            .collect()
    }

    fn calibrate(&mut self, input: &Path) -> Verdict {
        self.test(input)
    }
}

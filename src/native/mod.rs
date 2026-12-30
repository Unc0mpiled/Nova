//! Native source lowering. The emitted Rust is compiled by the bundled LLVM
//! toolchain. No Nova instructions or evaluator are emitted.
mod lower;
mod toolchain;

pub use lower::generate;
pub use toolchain::{BuildMode, build, doctor, run};

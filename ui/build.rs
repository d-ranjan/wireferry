//! Compiles the window (`*.slint`) into Rust. slint-build tells Cargo to run
//! this again whenever one of the .slint files or fonts changes.

fn main() {
    slint_build::compile_with_config(
        "app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("the Slint UI doesn't compile");
}

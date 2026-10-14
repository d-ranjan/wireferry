fn main() {
    slint_build::compile_with_config(
        "app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("the Slint UI doesn't compile");
}

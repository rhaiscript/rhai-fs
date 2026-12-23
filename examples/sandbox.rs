//! A sandboxed filesystem example.

use std::path::Path;

use rhai::{packages::Package, Engine};
use rhai_fs::{Access, SandboxedFilesystemPackage};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = Engine::new();

    // Scripts can only read what is inside `examples/sandbox`.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/sandbox");
    let package = SandboxedFilesystemPackage::new(dir, Access::ReadOnly)?;
    package.register_into_engine(&mut engine);

    engine.run(
        r#"
    print("inside: " + open_file("hello.txt", "r").read_string());

    try {
        open_file("../hello.txt", "r");
    } catch (err) {
        print("outside: " + err);
    }"#,
    )?;

    Ok(())
}

# About `rhai-fs`

[![License](https://img.shields.io/crates/l/rhai-fs)](https://github.com/license/rhaiscript/rhai-fs)
[![crates.io](https://img.shields.io/crates/v/rhai-fs?logo=rust)](https://crates.io/crates/rhai-fs/)
[![crates.io](https://img.shields.io/crates/d/rhai-fs?logo=rust)](https://crates.io/crates/rhai-fs/)
[![API Docs](https://docs.rs/rhai-fs/badge.svg?logo=docs-rs)](https://docs.rs/rhai-fs/)

This crate provides filesystem access for the [Rhai] scripting language.

## Usage

### `Cargo.toml`

```toml
[dependencies]
rhai-fs = "0.1.5"
```

### [Rhai] script

```js
// Create a file or open and truncate if file is already created
let file = open_file("example.txt");
let blob_buf = file.read_blob();
print("file contents: " + blob_buf);
blob_buf.write_utf8(0..=0x20, "foobar");
print("new file contents: " + blob_buf);
file.write(blob_buf);
```

### Rust source

```rust
use rhai::{Engine, EvalAltResult};
use rhai::packages::Package;
use rhai_fs::FilesystemPackage;

fn main() -> Result<(), Box<EvalAltResult>> {
    // Create Rhai scripting engine
    let mut engine = Engine::new();

    // Create filesystem package and add the package into the engine
    let package = FilesystemPackage::new();
    package.register_into_engine(&mut engine);

    // Print the contents of the file `Cargo.toml`.
    let contents = engine.eval::<String>(r#"open_file("Cargo.toml", "r").read_string()"#)?;
    println!("{}", contents);

    Ok(())
}
```

### Limit scripts to one directory

`FilesystemPackage` can reach every file that the host process can. With the `sandbox` feature,
`SandboxedFilesystemPackage` offers the same functions for a single directory:

```rust,ignore
use rhai::module_resolvers::DummyModuleResolver;
use rhai_fs::{Access, SandboxedFilesystemPackage};

let package = SandboxedFilesystemPackage::new("./data", Access::ReadOnly).unwrap();
package.register_into_engine(&mut engine);
// Without this, scripts could `import` `.rhai` files from anywhere.
engine.set_module_resolver(DummyModuleResolver::new());
```

Paths are relative to that directory. Paths that lead out of it through `..` or a symbolic link
raise an error, and so do all absolute paths. [`cap-std`](https://crates.io/crates/cap-std) checks
this while opening the file.
Use `Access::ReadWrite` to let scripts change files as well.

Register only one filesystem package per engine. Next to `FilesystemPackage`, scripts may get past
the limit.

## Features

|  Feature   | Default  | Description                                          |
| :--------: | :------: | ---------------------------------------------------- |
| `no_index` | disabled | Enables support for `no_index` builds of [Rhai]      |
|   `sync`   | disabled | Enables support for `sync` builds of [Rhai]          |
| `metadata` | disabled | Enables support for generating package documentation |
| `sandbox`  | disabled | Enables `SandboxedFilesystemPackage`                 |

[Rhai]: https://rhai.rs

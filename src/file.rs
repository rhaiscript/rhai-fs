#[allow(unused_imports)]
use rhai::plugin::*;
use rhai::{EvalAltResult, ImmutableString, Locked, NativeCallContext, Shared};

use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::prelude::*;
use std::ops::DerefMut;

fn convert_to_int(
    val: impl TryInto<rhai::INT> + Copy + Display,
) -> Result<rhai::INT, Box<EvalAltResult>> {
    val.try_into()
        .map_err(|_| format!("Error converting number {val} to Rhai integer type").into())
}

#[inline(always)]
fn borrow_mut(file: &Shared<Locked<File>>) -> impl DerefMut<Target = File> + '_ {
    #[cfg(not(feature = "sync"))]
    return file.borrow_mut();

    #[cfg(feature = "sync")]
    return file.write().unwrap();
}

/// Functions that take a path.
#[export_module]
pub mod file_path_functions {
    use super::file_functions::SharedFile;
    use std::path::PathBuf;

    /// Creates or opens a file for reading and writing.
    #[rhai_fn(return_raw)]
    pub fn open_file(path: PathBuf) -> Result<SharedFile, Box<EvalAltResult>> {
        open_file_with_opts(path, "w+")
    }

    /// Helper function for `open_file(path)` that takes a string instead of `PathBuf`.
    #[rhai_fn(return_raw, name = "open_file")]
    pub fn open_file_str(
        ctx: NativeCallContext,
        path_raw: ImmutableString,
    ) -> Result<SharedFile, Box<EvalAltResult>> {
        let path = ctx.call_native_fn::<PathBuf>("path", (path_raw,))?;
        open_file(path)
    }

    /// Available options for opening a file.
    ///
    /// | Flag | Access        | Creation |
    /// | :--: | ------------- | :------: |
    /// | r    | Read only     | No       |
    /// | r+   | Read & write  | No       |
    /// | w    | Write only    | Yes      |
    /// | wx   | Write only    | Required |
    /// | w+   | Read & write  | Yes      |
    /// | a    | Append only   | Yes      |
    /// | ax   | Append only   | Required |
    /// | a+   | Read & append | Yes      |
    /// | ax+  | Read & append | Required |
    ///
    #[rhai_fn(return_raw, name = "open_file")]
    pub fn open_file_with_opts(
        path: PathBuf,
        options: &str,
    ) -> Result<SharedFile, Box<EvalAltResult>> {
        let mut opts = OpenOptions::new();
        let final_opts = match options {
            "r" => opts.read(true),
            "r+" => opts.read(true).write(true),
            "w" => opts.write(true).create(true),
            "wx" => opts.write(true).create_new(true),
            "w+" => opts.read(true).write(true).create(true),
            "a" => opts.append(true).create(true),
            "ax" => opts.append(true).create_new(true),
            "a+" => opts.read(true).append(true).create(true),
            "ax+" => opts.read(true).append(true).create_new(true),
            _ => &mut opts,
        };
        match final_opts.open(path) {
            Ok(file) => Ok(Shared::new(Locked::new(file))),
            Err(e) => Err(e.to_string().into()),
        }
    }

    /// Helper function for `open_file(path, options)` that takes a string instead of `PathBuf`.
    #[rhai_fn(return_raw, name = "open_file")]
    pub fn open_file_with_opts_str(
        ctx: NativeCallContext,
        path_raw: ImmutableString,
        options: &str,
    ) -> Result<SharedFile, Box<EvalAltResult>> {
        let path = ctx.call_native_fn::<PathBuf>("path", (path_raw,))?;
        open_file_with_opts(path, options)
    }

    /// Remove a file at the given path.
    ///
    /// Throws an exception when:
    /// - The path points to a directory.
    /// - The file doesn't exist.
    /// - The user lacks permissions to remove the file.
    #[rhai_fn(return_raw)]
    pub fn remove_file(path: PathBuf) -> Result<(), Box<EvalAltResult>> {
        std::fs::remove_file(path).map_err(|e| e.to_string().into())
    }

    /// Helper function for `remove_file` that takes a string instead of `PathBuf`.
    #[rhai_fn(return_raw)]
    pub fn remove_file_str(
        ctx: NativeCallContext,
        path_raw: ImmutableString,
    ) -> Result<(), Box<EvalAltResult>> {
        let path = ctx.call_native_fn::<PathBuf>("path", (path_raw,))?;
        std::fs::remove_file(path).map_err(|e| e.to_string().into())
    }
}

/// Functions of an open file.
///
/// `SandboxedFilesystemPackage` has them too, so they must never take a path to open.
#[export_module]
pub mod file_functions {
    pub type SharedFile = Shared<Locked<File>>;

    /// Resizes the file to the specified length.
    ///
    /// If `len` is less than the current file size, the file will be truncated.
    /// If `len` is greater than the current file size, the file will be extended and the new portion filled with zeros.
    #[rhai_fn(global, return_raw)]
    pub fn set_file_len(
        file: &mut SharedFile,
        len: rhai::INT,
    ) -> Result<rhai::INT, Box<EvalAltResult>> {
        let new_len = if len <= 0 {
            0
        } else {
            // `u64` should be able to hold `i64` and `i32`
            u64::try_from(len).expect("converting to `u64` should not fail")
        };

        match borrow_mut(file).set_len(new_len) {
            Ok(_) => Ok(len),
            Err(e) => Err(e.to_string().into()),
        }
    }

    /// Truncates the file to zero size.
    #[rhai_fn(global, return_raw)]
    pub fn truncate_file(file: &mut SharedFile) -> Result<rhai::INT, Box<EvalAltResult>> {
        set_file_len(file, 0)
    }

    /// Reads from the current stream position until EOF and returns it as a string, respects the engine's `max_string_size`.
    ///
    /// Throws an exception when:
    /// - The read function encounters an I/O error.
    #[rhai_fn(global, pure, return_raw, name = "read_string")]
    pub fn read_to_string(
        ctx: NativeCallContext,
        file: &mut SharedFile,
    ) -> Result<String, Box<EvalAltResult>> {
        read_to_string_with_len(ctx, file, 0)
    }

    /// Reads from the current stream position up to the passed `len` and returns it as a string, respects the engine's `max_string_size`.
    ///
    /// Throws an exception when:
    /// - The read function encounters an I/O error.
    #[rhai_fn(global, pure, return_raw, name = "read_string")]
    pub fn read_to_string_with_len(
        ctx: NativeCallContext,
        file: &mut SharedFile,
        len: rhai::INT,
    ) -> Result<String, Box<EvalAltResult>> {
        let mut buf: Vec<u8> = Vec::new();

        let max_len = ctx.engine().max_string_size();
        let res = match max_len {
            0 if len == 0 => borrow_mut(file).read_to_end(&mut buf),
            0 if len > 0 => {
                // Handle 32-bit `usize` with `i64`
                let len = usize::try_from(len)
                    .or_else(|_| usize::try_from(rhai::INT::MAX))
                    .expect("converting to `usize` should not fail");

                buf.resize(len, 0);
                borrow_mut(file).read(&mut buf)
            }
            _ if len == 0 => {
                buf.resize(max_len, 0);
                borrow_mut(file).read(&mut buf)
            }
            _ => {
                // Handle 32-bit `usize` with `i64`
                let len = usize::try_from(len)
                    .or_else(|_| usize::try_from(rhai::INT::MAX))
                    .expect("converting to `usize` should not fail");

                buf.resize(max_len.min(len), 0);
                borrow_mut(file).read(&mut buf)
            }
        };

        match res {
            Ok(read_len) => {
                buf.truncate(read_len);
                String::from_utf8(buf).map_err(|e| e.to_string().into())
            }
            Err(e) => Err(e.to_string().into()),
        }
    }

    /// Writes the string into the file at the current stream position.
    ///
    /// Throws an exception when:
    /// - The write function encounters an I/O error.
    #[rhai_fn(global, pure, return_raw, name = "write")]
    pub fn write_with_string(
        file: &mut SharedFile,
        str: &str,
    ) -> Result<rhai::INT, Box<EvalAltResult>> {
        match borrow_mut(file).write(str.as_bytes()) {
            Ok(len) => convert_to_int(len),
            Err(e) => Err(e.to_string().into()),
        }
    }

    /// Sets the stream to the provided position, relative to the start of the file.
    ///
    /// Throws an exception when:
    /// - Seeking to a negative position.
    #[rhai_fn(global, pure, return_raw)]
    pub fn seek(file: &mut SharedFile, pos: rhai::INT) -> Result<rhai::INT, Box<EvalAltResult>> {
        let pos = if pos <= 0 {
            0
        } else {
            // `u64` should be able to hold `i64` and `i32`
            u64::try_from(pos).expect("converting to `u64` should not fail")
        };

        match borrow_mut(file).seek(std::io::SeekFrom::Start(pos)) {
            Ok(new_pos) => convert_to_int(new_pos),
            Err(e) => Err(e.to_string().into()),
        }
    }

    /// Returns the current stream position.
    #[rhai_fn(global, pure, return_raw)]
    pub fn position(file: &mut SharedFile) -> Result<rhai::INT, Box<EvalAltResult>> {
        match borrow_mut(file).stream_position() {
            Ok(pos) => convert_to_int(pos),
            Err(e) => Err(e.to_string().into()),
        }
    }

    /// Returns the size of the file, in bytes.
    #[rhai_fn(global, pure, return_raw)]
    pub fn bytes(file: &mut SharedFile) -> Result<rhai::INT, Box<EvalAltResult>> {
        match borrow_mut(file).metadata() {
            Ok(md) => convert_to_int(md.len()),
            Err(e) => Err(e.to_string().into()),
        }
    }

    #[cfg(not(feature = "no_index"))]
    pub mod blob_functions {
        use rhai::Blob;

        /// Reads from the current stream position until EOF and returns it as a `Blob`, respects the engine's `max_array_size`.
        #[rhai_fn(global, pure, return_raw, name = "read_blob")]
        pub fn read_to_blob(
            ctx: NativeCallContext,
            file: &mut SharedFile,
        ) -> Result<Blob, Box<EvalAltResult>> {
            read_to_blob_with_len(ctx, file, 0)
        }

        /// Reads from the current stream position up to the passed `len` and returns it as a `Blob`, respects the engine's `max_array_size`.
        #[rhai_fn(global, pure, return_raw, name = "read_blob")]
        pub fn read_to_blob_with_len(
            ctx: NativeCallContext,
            file: &mut SharedFile,
            len: rhai::INT,
        ) -> Result<Blob, Box<EvalAltResult>> {
            let mut buf: Vec<u8> = Vec::new();

            let max_len = ctx.engine().max_array_size();
            let res = match max_len {
                0 if len == 0 => borrow_mut(file).read_to_end(&mut buf),
                0 if len > 0 => {
                    // Handle 32-bit `usize` with `i64`
                    let len = usize::try_from(len)
                        .or_else(|_| usize::try_from(rhai::INT::MAX))
                        .expect("converting to `usize` should not fail");

                    buf.resize(len, 0);
                    borrow_mut(file).read(&mut buf)
                }
                _ if len == 0 => {
                    buf.resize(max_len, 0);
                    borrow_mut(file).read(&mut buf)
                }
                _ => {
                    // Handle 32-bit `usize` with `i64`
                    let len = usize::try_from(len)
                        .or_else(|_| usize::try_from(rhai::INT::MAX))
                        .expect("converting to `usize` should not fail");

                    buf.resize(max_len.min(len), 0);
                    borrow_mut(file).read(&mut buf)
                }
            };

            match res {
                Ok(_) => Ok(buf),
                Err(e) => Err(e.to_string().into()),
            }
        }

        /// Reads from the current stream position into the provided `Blob` with the read length being returned.
        #[rhai_fn(global, return_raw)]
        pub fn read_from_file(
            blob: &mut Blob,
            mut file: SharedFile,
        ) -> Result<rhai::INT, Box<EvalAltResult>> {
            match borrow_mut(&mut file).read(blob) {
                Ok(len) => convert_to_int(len),
                Err(e) => Err(e.to_string().into()),
            }
        }

        /// Writes the blob into the file at the current stream position.
        #[rhai_fn(global, pure, return_raw)]
        pub fn write_to_file(
            blob: &mut Blob,
            mut file: SharedFile,
        ) -> Result<rhai::INT, Box<EvalAltResult>> {
            match borrow_mut(&mut file).write(blob) {
                Ok(len) => convert_to_int(len),
                Err(e) => Err(e.to_string().into()),
            }
        }
    }
}

use std::io;
use std::path::{Path, PathBuf};

use cap_std::ambient_authority;
use cap_std::fs::{Dir, Metadata, OpenOptions};
use rhai::packages::Package;
use rhai::plugin::*;
use rhai::{Dynamic, EvalAltResult, ImmutableString, Locked, Module, Shared};

use crate::file::file_functions::SharedFile;

/// What scripts may do inside the directory of a [`SandboxedFilesystemPackage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Access {
    /// Read files and list directories. Scripts have to use `open_file(path, "r")`, because
    /// `open_file(path)` also opens the file for writing.
    ReadOnly,
    /// Also create, change and remove files and directories.
    ReadWrite,
}

/// Package with the functions of [`FilesystemPackage`][crate::FilesystemPackage], limited to one
/// directory. The [crate page][crate#api] lists the functions.
///
/// Paths are relative to that directory. Paths that lead out of it through `..` or a symbolic link
/// raise an error, and `exists`, `is_dir` and `is_file` are `false` for them. The same goes for all
/// absolute paths and links with an absolute target, even if they point inside. `cwd()` returns `.`
/// and `canonicalize` a relative path, so scripts do not learn where the directory is.
///
/// Only the paths in these functions are limited. `Engine::new()` also lets scripts `import`
/// `.rhai` files from anywhere, unless you set another module resolver, as in the example. For
/// scripts that you do not trust, also set the limits of the engine, such as `set_max_operations`,
/// `set_max_string_size` and `set_max_array_size`. Nothing limits how much they write to the disk.
///
/// Register only one filesystem package per engine, even under different namespaces. Next to
/// `FilesystemPackage`, scripts could get past the limit. With two sandboxed packages, `exists`,
/// `is_dir`, `is_file`, `is_symlink` and `canonicalize` would only look into one of them.
///
/// The package cannot be the base of a package made with `def_package!`, which would then have none
/// of these functions.
///
/// # Example
///
/// ```
/// use rhai::{module_resolvers::DummyModuleResolver, packages::Package, Engine};
/// use rhai_fs::{Access, SandboxedFilesystemPackage};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mut engine = Engine::new();
/// let package = SandboxedFilesystemPackage::new("tests/fixtures", Access::ReadOnly)?;
/// package.register_into_engine(&mut engine);
/// // Scripts cannot `import` other scripts.
/// engine.set_module_resolver(DummyModuleResolver::new());
///
/// assert!(engine.eval::<bool>(r#"path("bar").is_dir"#)?);
/// assert!(engine.run(r#"open_file("../../Cargo.toml", "r")"#).is_err());
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct SandboxedFilesystemPackage(Shared<Module>);

impl SandboxedFilesystemPackage {
    /// Creates the package for an existing directory.
    ///
    /// The directory stays open as long as the package or an engine with it exists. On Windows it
    /// cannot be renamed or deleted during that time. Elsewhere, if it is deleted and created
    /// again, scripts only reach the new one through a new package.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory cannot be opened.
    pub fn new(dir: impl AsRef<Path>, access: Access) -> io::Result<Self> {
        let dir = Shared::new(Dir::open_ambient_dir(dir, ambient_authority())?);

        let mut module = Module::new();
        combine_with_exported_module!(&mut module, "rhai_fs_path", crate::path::path_functions);
        combine_with_exported_module!(&mut module, "rhai_fs_file", crate::file::file_functions);
        register(&mut module, &dir, access);
        module.build_index();

        Ok(Self(module.into()))
    }
}

impl Package for SandboxedFilesystemPackage {
    /// Does nothing, because the functions need the directory and are registered in
    /// [`SandboxedFilesystemPackage::new`].
    fn init(_module: &mut Module) {}

    fn as_shared_module(&self) -> Shared<Module> {
        self.0.clone()
    }
}

/// Result of a function for scripts.
type Res<T> = Result<T, Box<EvalAltResult>>;

/// Turns an I/O error into an exception.
fn raise<T>(result: io::Result<T>) -> Res<T> {
    result.map_err(|e| e.to_string().into())
}

/// Raises an exception if scripts may only read.
fn check_write(access: Access) -> Res<()> {
    match access {
        Access::ReadOnly => Err("the directory is read-only".into()),
        Access::ReadWrite => Ok(()),
    }
}

/// Raises an exception for a `:` on Windows. It marks a drive or a stream there and is never part
/// of a file name.
fn check_path(path: &Path) -> Res<&Path> {
    if cfg!(windows) && path.to_string_lossy().contains(':') {
        return Err("a path with `:` could lead outside of the filesystem".into());
    }
    Ok(path)
}

/// Tests the metadata of a path. Like in `std::path`, an error means `false`, except for `ENFILE`
/// (23) and `EMFILE` (24). They mean that no file descriptor is free, and only `cap-std` needs one
/// here, so `false` would be wrong for a file that exists.
fn lookup(metadata: io::Result<Metadata>, test: fn(&Metadata) -> bool) -> Res<bool> {
    match metadata {
        Ok(metadata) => Ok(test(&metadata)),
        Err(e) if cfg!(unix) && matches!(e.raw_os_error(), Some(23 | 24)) => raise(Err(e)),
        Err(_) => Ok(false),
    }
}

/// Takes the same options as `open_file` of `FilesystemPackage`.
fn open_file(dir: &Dir, access: Access, path: &Path, options: &str) -> Res<SharedFile> {
    let mut opts = OpenOptions::new();
    match options {
        "r" => opts.read(true),
        "r+" => opts.read(true).write(true),
        "w" => opts.write(true).create(true),
        "wx" => opts.write(true).create_new(true),
        "w+" => opts.read(true).write(true).create(true),
        "a" => opts.append(true).create(true),
        "ax" => opts.append(true).create_new(true),
        "a+" => opts.read(true).append(true).create(true),
        "ax+" => opts.read(true).append(true).create_new(true),
        _ => return Err(format!("unknown option for opening a file: {options}").into()),
    };
    if options != "r" {
        check_write(access)?;
    }
    let file = raise(dir.open_with(path, &opts))?;
    Ok(Shared::new(Locked::new(file.into_std())))
}

/// Returns the paths of the entries of a directory.
fn open_dir(dir: &Dir, path: &Path) -> Res<rhai::Array> {
    Ok(raise(dir.read_dir(path))?
        .filter_map(|e| e.ok())
        .map(|e| Dynamic::from(path.join(e.file_name())))
        .collect())
}

/// Registers the functions that access the filesystem.
fn register(module: &mut Module, dir: &Shared<Dir>, access: Access) {
    // Registers a function for a `PathBuf` and for a string.
    macro_rules! path_fn {
        ($name:literal, |$dir:ident, $path:ident $(, $arg:ident: $ty:ty)?| $body:expr) => {{
            let $dir = dir.clone();
            module.set_native_fn($name, move |path: PathBuf $(, $arg: $ty)?| {
                let $path = check_path(&path)?;
                $body
            });
            let $dir = dir.clone();
            module.set_native_fn($name, move |path: ImmutableString $(, $arg: $ty)?| {
                let $path = check_path(Path::new(path.as_str()))?;
                $body
            });
        }};
    }
    macro_rules! path_getter {
        ($name:literal, $metadata:ident, $test:expr) => {{
            let dir = dir.clone();
            module.set_getter_fn($name, move |path: &mut PathBuf| {
                check_path(path).map_or(Ok(false), |path| lookup(dir.$metadata(path), $test))
            });
        }};
    }

    path_fn!("open_file", |dir, path| open_file(&dir, access, path, "w+"));
    path_fn!("open_file", |dir, path, options: ImmutableString| {
        open_file(&dir, access, path, &options)
    });
    let d = dir.clone();
    module.set_native_fn("remove_file", move |path: PathBuf| {
        check_write(access)?;
        raise(d.remove_file(check_path(&path)?))
    });
    let d = dir.clone();
    module.set_native_fn("remove_file_str", move |path: ImmutableString| {
        check_write(access)?;
        raise(d.remove_file(check_path(Path::new(path.as_str()))?))
    });
    path_fn!("create_dir", |dir, path| {
        check_write(access)?;
        // `create_dir_all` calls itself for each missing parent and could overflow the stack.
        if path.components().count() > 256 {
            return Err("the path has too many parts".into());
        }
        raise(dir.create_dir_all(path))
    });
    path_fn!("remove_dir", |dir, path| {
        check_write(access)?;
        // Without the trailing slash of `sub/`, which `cap-std` does not accept here.
        raise(dir.remove_dir(path.components().as_path()))
    });
    path_fn!("open_dir", |dir, path| open_dir(&dir, path));

    module.set_native_fn("cwd", || Ok(PathBuf::from(".")));
    let d = dir.clone();
    let hash = module.set_native_fn("canonicalize", move |path: &mut PathBuf| {
        raise(d.canonicalize(check_path(path)?))
    });
    // `p.canonicalize()` has to work if the package is registered under a namespace. The
    // replacement for this method, `FuncRegistration`, needs Rhai 1.17.
    #[allow(deprecated)]
    module.update_fn_namespace(hash, FnNamespace::Global);
    path_getter!("exists", metadata, |_| true);
    path_getter!("is_dir", metadata, Metadata::is_dir);
    path_getter!("is_file", metadata, Metadata::is_file);
    path_getter!("is_symlink", symlink_metadata, Metadata::is_symlink);
}

#[cfg(unix)]
#[test]
fn test_lookup_errors() {
    let exists = |code| lookup(Err(io::Error::from_raw_os_error(code)), |_| true);
    assert!(!exists(13).unwrap(), "EACCES");
    assert!(exists(23).is_err(), "ENFILE");
    assert!(exists(24).is_err(), "EMFILE");
}

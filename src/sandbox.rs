use std::io;
use std::path::{Path, PathBuf};

use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use rhai::packages::Package;
use rhai::plugin::*;
use rhai::{Dynamic, EvalAltResult, ImmutableString, Locked, Module, Shared};

use crate::file::file_functions::SharedFile;

/// What scripts may do inside the directory of a [`SandboxedFilesystemPackage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Access {
    /// Read files and list directories.
    ReadOnly,
    /// Also create, change and remove files and directories.
    ReadWrite,
}

/// Package with the functions of [`FilesystemPackage`][crate::FilesystemPackage], limited to one
/// directory.
///
/// Paths are relative to that directory. Paths that lead out of it through `..` or a symbolic link
/// raise an error, and `exists`, `is_dir` and `is_file` are `false` for them. The same goes for all
/// absolute paths and links with an absolute target, even if they point inside. `cwd()` returns `.`
/// and `canonicalize` a relative path, so scripts do not learn where the directory is.
///
/// Do not register this package and `FilesystemPackage` in the same engine, because scripts could
/// then reach the functions without a limit. It also cannot be the base of a package made with
/// `def_package!`, which would then have none of these functions.
///
/// # Example
///
/// ```
/// use rhai::packages::Package;
/// use rhai::Engine;
/// use rhai_fs::{Access, SandboxedFilesystemPackage};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mut engine = Engine::new();
/// let package = SandboxedFilesystemPackage::new("tests/fixtures", Access::ReadOnly)?;
/// package.register_into_engine(&mut engine);
///
/// assert!(engine.eval::<bool>(r#"path("bar").is_dir"#)?);
/// assert!(engine.run(r#"open_file("../../Cargo.toml", "r")"#).is_err());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct SandboxedFilesystemPackage(Shared<Module>);

impl SandboxedFilesystemPackage {
    /// Creates the package for an existing directory.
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

type Res<T> = Result<T, Box<EvalAltResult>>;

fn raise<T>(result: io::Result<T>) -> Res<T> {
    result.map_err(|e| e.to_string().into())
}

fn check_write(access: Access) -> Res<()> {
    match access {
        Access::ReadOnly => Err("the directory is read-only".into()),
        Access::ReadWrite => Ok(()),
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
                let $path = path.as_path();
                $body
            });
            let $dir = dir.clone();
            module.set_native_fn($name, move |path: ImmutableString $(, $arg: $ty)?| {
                let $path = Path::new(path.as_str());
                $body
            });
        }};
    }
    macro_rules! path_getter {
        ($name:literal, |$dir:ident, $path:ident| $body:expr) => {{
            let $dir = dir.clone();
            module.set_getter_fn($name, move |$path: &mut PathBuf| Ok($body));
        }};
    }

    path_fn!("open_file", |dir, path| open_file(&dir, access, path, "w+"));
    path_fn!("open_file", |dir, path, options: ImmutableString| {
        open_file(&dir, access, path, &options)
    });
    let d = dir.clone();
    module.set_native_fn("remove_file", move |path: PathBuf| {
        check_write(access)?;
        raise(d.remove_file(path))
    });
    let d = dir.clone();
    module.set_native_fn("remove_file_str", move |path: ImmutableString| {
        check_write(access)?;
        raise(d.remove_file(path.as_str()))
    });
    path_fn!("create_dir", |dir, path| {
        check_write(access)?;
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
        raise(d.canonicalize(path))
    });
    // `p.canonicalize()` has to work if the package is registered under a namespace. The
    // replacement for this method, `FuncRegistration`, needs Rhai 1.17.
    #[allow(deprecated)]
    module.update_fn_namespace(hash, FnNamespace::Global);
    path_getter!("exists", |dir, path| dir.exists(path));
    path_getter!("is_dir", |dir, path| dir.is_dir(path));
    path_getter!("is_file", |dir, path| dir.is_file(path));
    path_getter!("is_symlink", |dir, path| dir
        .symlink_metadata(path)
        .map_or(false, |m| m.is_symlink()));
}

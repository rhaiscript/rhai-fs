#![cfg(feature = "sandbox")]

use std::fs;

use rhai::{packages::Package, Engine, Scope};
use rhai_fs::{Access, SandboxedFilesystemPackage};
use tempfile::TempDir;

/// Creates `secret.txt` and next to it the directory `data`, which the engine may use.
fn setup(access: Access) -> (TempDir, Engine) {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("secret.txt"), "secret").unwrap();
    fs::create_dir_all(temp.path().join("data/sub")).unwrap();
    fs::write(temp.path().join("data/a.txt"), "hello").unwrap();

    let mut engine = Engine::new();
    SandboxedFilesystemPackage::new(temp.path().join("data"), access)
        .unwrap()
        .register_into_engine(&mut engine);
    (temp, engine)
}

#[test]
fn test_read_only() {
    let (temp, engine) = setup(Access::ReadOnly);

    for script in [
        r#"open_file("a.txt", "r").read_string() == "hello""#,
        r#"open_file(path("sub") + "../a.txt", "r").read_string() == "hello""#,
        r#"path("a.txt").exists && path("a.txt").is_file && !path("a.txt").is_dir"#,
        r#"path("sub").is_dir && !path("sub").is_symlink && !path("missing").exists"#,
        r#"path("sub/../a.txt").canonicalize().to_string() == "a.txt""#,
        r#"open_dir("sub").len == 0 && open_dir(cwd()).len == 2"#,
        r#"open_dir(cwd()).all(|p| p.exists)"#,
    ] {
        assert!(engine.eval::<bool>(script).unwrap(), "{script}");
    }

    for script in [
        r#"open_file("a.txt")"#,
        r#"open_file("a.txt", "r").write("x")"#,
        r#"open_file("a.txt", "r").truncate_file()"#,
        r#"remove_file("a.txt")"#,
        r#"remove_file_str("a.txt")"#,
        r#"create_dir("new")"#,
        r#"remove_dir("sub")"#,
    ] {
        assert!(engine.run(script).is_err(), "{script}");
    }
    for option in ["r+", "w", "wx", "w+", "a", "ax", "a+", "ax+"] {
        for name in ["a.txt", "new.txt"] {
            let script = format!(r#"open_file("{name}", "{option}")"#);
            let error = engine.run(&script).unwrap_err().to_string();
            assert!(error.contains("read-only"), "{script}: {error}");
        }
    }

    let data = temp.path().join("data");
    assert_eq!(fs::read_to_string(data.join("a.txt")).unwrap(), "hello");
    assert_eq!(fs::read_dir(data).unwrap().count(), 2);
}

#[test]
fn test_read_write() {
    let (temp, engine) = setup(Access::ReadWrite);

    engine
        .run(
            r#"
            create_dir("x/y");
            open_file("x/y/new.txt").write("new");
            open_file(path("a.txt"), "a").write(" world");
            remove_dir(path("sub"));
            "#,
        )
        .unwrap();

    let data = temp.path().join("data");
    assert_eq!(fs::read_to_string(data.join("x/y/new.txt")).unwrap(), "new");
    assert_eq!(
        fs::read_to_string(data.join("a.txt")).unwrap(),
        "hello world"
    );
    assert!(!data.join("sub").exists());

    engine
        .run(r#"remove_file("a.txt"); remove_file(path("x/y/new.txt"));"#)
        .unwrap();
    assert!(!data.join("a.txt").exists() && !data.join("x/y/new.txt").exists());
}

/// Checks that no function reaches `secret.txt` or `empty` in `outside`, the parent directory.
fn assert_blocked(engine: &Engine, outside: &str) {
    let mut scope = Scope::new();
    scope.push_constant("OUTSIDE", format!("{outside}/"));

    for script in [
        r#"open_file(OUTSIDE + "secret.txt", "r")"#,
        r#"open_file(path(OUTSIDE) + "secret.txt", "r")"#,
        r#"open_file(path("sub") + "../" + OUTSIDE + "secret.txt", "r")"#,
        r#"open_file(OUTSIDE + "secret.txt", "w")"#,
        r#"open_file(OUTSIDE + "secret.txt")"#,
        r#"open_file(OUTSIDE + "new.txt")"#,
        r#"remove_file(OUTSIDE + "secret.txt")"#,
        r#"remove_file(path(OUTSIDE) + "secret.txt")"#,
        r#"remove_file_str(OUTSIDE + "secret.txt")"#,
        r#"open_dir(OUTSIDE)"#,
        r#"create_dir(OUTSIDE + "new")"#,
        r#"remove_dir(OUTSIDE + "empty")"#,
        r#"path(OUTSIDE + "secret.txt").canonicalize()"#,
    ] {
        let error = engine
            .run_with_scope(&mut scope.clone(), script)
            .expect_err(script)
            .to_string();
        assert!(
            error.contains("outside of the filesystem"),
            "{script} with {outside}: {error}"
        );
    }
    for script in [
        r#"path(OUTSIDE + "secret.txt").exists"#,
        r#"path(OUTSIDE + "secret.txt").is_file"#,
        r#"path(OUTSIDE + "empty").is_dir"#,
        r#"path(OUTSIDE + "link").is_symlink"#,
    ] {
        let result = engine.eval_with_scope::<bool>(&mut scope.clone(), script);
        assert!(!result.unwrap(), "{script} with {outside}");
    }
}

#[test]
fn test_outside_is_blocked() {
    let (temp, engine) = setup(Access::ReadWrite);
    fs::create_dir(temp.path().join("empty")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("secret.txt", temp.path().join("link")).unwrap();
        symlink("..", temp.path().join("data/parent")).unwrap();
        symlink(temp.path(), temp.path().join("data/absolute")).unwrap();
    }

    assert_blocked(&engine, "..");
    assert_blocked(&engine, temp.path().to_str().unwrap());
    #[cfg(unix)]
    for link in ["parent", "absolute"] {
        assert_blocked(&engine, link);
    }

    let secret = fs::read_to_string(temp.path().join("secret.txt")).unwrap();
    assert_eq!(secret, "secret");
    assert!(temp.path().join("empty").exists());
    assert!(!temp.path().join("new").exists() && !temp.path().join("new.txt").exists());
}

#[cfg(unix)]
#[test]
fn test_symlink_inside() {
    let (temp, engine) = setup(Access::ReadOnly);
    std::os::unix::fs::symlink("a.txt", temp.path().join("data/link")).unwrap();

    assert!(engine
        .eval::<bool>(
            r#"path("link").is_symlink && open_file("link", "r").read_string() == "hello""#
        )
        .unwrap());
}

#[test]
fn test_namespace() {
    let temp = tempfile::tempdir().unwrap();
    let mut engine = Engine::new();
    SandboxedFilesystemPackage::new(temp.path(), Access::ReadOnly)
        .unwrap()
        .register_into_engine_as(&mut engine, "fs");

    assert!(engine
        .eval::<bool>(r#"let p = fs::path("."); p.canonicalize().exists"#)
        .unwrap());
}

#[test]
fn test_missing_directory() {
    let temp = tempfile::tempdir().unwrap();
    assert!(SandboxedFilesystemPackage::new(temp.path().join("x"), Access::ReadOnly).is_err());
}

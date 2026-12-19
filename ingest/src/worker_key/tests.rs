use super::*;

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kbl-key-test-{}",
        crate::lease::instance().unwrap()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_new_key_is_private_and_loads_back() {
    let dir = scratch();
    let path = dir.join("worker.key");
    let made = create(&path).unwrap();
    assert!(create(&path).is_err(), "an existing key is never replaced");
    let loaded = load(&path).unwrap();
    assert_eq!(made.public(), loaded.public());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = load(&path).unwrap_err().to_string();
        assert!(e.contains("readable by others"), "{e}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opened_secrets_keep_the_last_two_and_clear_on_drop() {
    let mut opened = Opened::new();
    let one = opened.write("gh", 1, b"t1").unwrap();
    let two = opened.write("gh", 2, b"t2").unwrap();
    let three = opened.write("gh", 3, b"t3").unwrap();
    assert!(!one.exists() && two.exists() && three.exists());
    assert_eq!(std::fs::read(&three).unwrap(), b"t3");
    let dir = three.parent().unwrap().to_owned();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let mode = std::fs::metadata(&three).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    drop(opened);
    assert!(!dir.exists());
}

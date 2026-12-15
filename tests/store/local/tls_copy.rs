use crate::support;

use support::test_dir::TestDir;
use wayfinder::store::TlsCopy;

#[test]
fn tls_copy_round_trips_and_is_absent_when_never_saved() {
    let dir = TestDir::new();
    let copy = TlsCopy::new(&dir.0.join("data"));
    assert!(copy.load().unwrap().is_none());

    copy.save(b"cert one", b"key one").unwrap();
    assert_eq!(
        copy.load().unwrap(),
        Some((b"cert one".to_vec(), b"key one".to_vec()))
    );
    copy.save(b"cert two", b"key two").unwrap();
    assert_eq!(
        copy.load().unwrap(),
        Some((b"cert two".to_vec(), b"key two".to_vec()))
    );
    assert!(dir.0.join("data/tls/cert.pem").exists());
    assert!(dir.0.join("data/tls/key.pem").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in ["cert.pem", "key.pem"] {
            let mode = std::fs::metadata(dir.0.join("data/tls").join(f))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{f}");
        }
    }
}

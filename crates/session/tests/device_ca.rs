//! The desktop app's device sign-in trusts the CA of `PERUSAL_CA_FILE`, like every other request. Its own test binary:
//! the variable is process-wide.
use perusal_providers::auth::DeviceCode;

#[test]
fn device_sign_in_reads_the_private_ca() {
    std::env::set_var("PERUSAL_CA_FILE", "/nonexistent/ca.pem");
    let e = perusal_session::device_start("127.0.0.1:1", "id", true).unwrap_err();
    assert!(e.to_string().contains("CA file"), "{e}");
    let d = DeviceCode {
        device_code: "d".into(),
        user_code: "u".into(),
        verification_uri: "v".into(),
        interval: 5,
    };
    let e = perusal_session::device_wait("127.0.0.1:1", "id", &d, true).unwrap_err();
    assert!(e.to_string().contains("CA file"), "{e}");
    // `PERUSAL_CA_FILE=` means no private CA, not a file without a name
    std::env::set_var("PERUSAL_CA_FILE", "");
    let e = perusal_session::device_start("127.0.0.1:1", "id", true).unwrap_err();
    assert!(!e.to_string().contains("CA file"), "{e}");
}
